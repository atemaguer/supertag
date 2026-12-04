#!/bin/sh
# The check a SuperTag deployment that develops SuperTag runs on each Session's merge before `main`
# moves (`check` in supertag.yaml; see docs/guides/workspaces.md). It runs the fast, decisive gates
# in the merged checkout: the TypeScript build, formatting, generated bindings, clippy, the tests of the Rust crates the
# merge changes, the harness process tests when a harness or the Worker changes, `pnpm check`, and
# vitest. CI on `main` stays the full gate.
#
# The check's environment holds only PATH, HOME, and a few others, so pnpm, node, and uv must be on
# the PATH `supertag up` ran with; the script adds rustup's ~/.cargo/bin itself. Builds share one
# target directory across checks: SUPERTAG_CHECK_TARGET_DIR, or
# ~/.cache/supertag-landing-check/target. With a PostgreSQL test URL in
# ~/.local/state/supertag-check-pg-url, changes to the Control Plane's store also run its PostgreSQL
# cases.
set -eu

# Rust installed with rustup, even when `supertag up` started without it on its PATH.
if [ -d "$HOME/.cargo/bin" ]; then PATH="$HOME/.cargo/bin:$PATH"; export PATH; fi
CARGO_TARGET_DIR="${SUPERTAG_CHECK_TARGET_DIR:-$HOME/.cache/supertag-landing-check/target}"
export CARGO_TARGET_DIR
# A check needs no debugger: without debug info and incremental state, the shared target
# directory is about half the size.
CARGO_PROFILE_DEV_DEBUG=0
CARGO_PROFILE_TEST_DEBUG=0
CARGO_INCREMENTAL=0
export CARGO_PROFILE_DEV_DEBUG CARGO_PROFILE_TEST_DEBUG CARGO_INCREMENTAL
manifest=core/Cargo.toml

step() { printf '\n== %s\n' "$*"; }

# The merge's first parent is the target before it; a first landing compares with nothing.
if git rev-parse --verify --quiet HEAD^1 >/dev/null; then
  changed=$(git diff --name-only HEAD^1 HEAD)
else
  changed=$(git ls-files)
fi

step "pnpm install"
pnpm install --frozen-lockfile --silent

# The CLI's process tests run the TypeScript harness bridges from their built dist/.
step "pnpm build"
pnpm build

step "cargo fmt"
cargo fmt --manifest-path "$manifest" --all -- --check

step "generated bindings"
uv run --python 3.13 --script scripts/generate-bindings.py --check

step "protocol lock"
cargo test --manifest-path "$manifest" --locked -p supertag-protocol --test protocol_lock

step "clippy"
cargo clippy --manifest-path "$manifest" --locked --workspace --all-targets --all-features -- -D warnings

crates=$(printf '%s\n' "$changed" | sed -n 's#^core/crates/\([^/]*\)/.*#\1#p' | sort -u)
for crate in $crates; do
  [ -f "core/crates/$crate/Cargo.toml" ] || continue
  package=$(sed -n 's/^name = "\(.*\)"/\1/p' "core/crates/$crate/Cargo.toml" | head -n 1)
  step "cargo test -p $package"
  cargo test --manifest-path "$manifest" --locked -p "$package" --all-features
done

# A change to a harness or to the Worker that drives it runs the CLI's process tests of every
# harness with a Node.js bridge, which skip themselves without SUPERTAG_RUST_TEST_NODE. Without
# this, a Worker change that stopped every Claude Code Task landed (efc09bb58).
if printf '%s\n' "$changed" | grep -q -E '^(harnesses/|core/crates/worker-host/|proto/)'; then
  step "harness process tests"
  SUPERTAG_RUST_TEST_NODE="$(command -v node)" SUPERTAG_RUST_TEST_REQUIRE=node \
    cargo test --manifest-path "$manifest" --locked -p supertag-cli --features test-fixtures \
    --test language_runtime -- --include-ignored
fi

pg_url_file="$HOME/.local/state/supertag-check-pg-url"
if printf '%s\n' "$changed" | grep -q -E '^core/crates/control-plane/(migrations|src/store)' \
  && [ -f "$pg_url_file" ]; then
  step "Control Plane on PostgreSQL"
  SUPERTAG_RUST_TEST_POSTGRES_URL_FILE="$pg_url_file" SUPERTAG_RUST_TEST_REQUIRE=postgres \
    cargo test --manifest-path "$manifest" --locked -p supertag-control-plane --all-features \
    -- --include-ignored
fi

step "pnpm check"
pnpm check

step "vitest"
pnpm test
