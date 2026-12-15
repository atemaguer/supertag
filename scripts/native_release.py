# /// script
# requires-python = ">=3.13"
# dependencies = ["PyYAML==6.0.3"]
# ///
"""Assemble a complete unpublished native release from an exact clean commit.

Builds happen in disposable source, HOME, and Cargo target directories. With
--cargo-cache, Cargo's registry and target directory live in that directory instead, so CI can
restore third-party dependency builds; every workspace crate is still rebuilt from the snapshot.
The output includes the CLI, the terminal UI (compiled by the Bun pinned in .bun-version),
mascc at the release mascc.lock pins (from --mascc-dir, or downloaded from mascc's public GitHub
Release, and checked against the lock before the build starts), and the private Node runtime helpers.
Node 22.13+ (22.x), Git, and optional provider credentials remain external.
macOS binaries, and the native library the terminal UI embeds, are signed only with --sign-command. No upload, registry publication, or state migration is performed.
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import time
import tomllib

from native_archive import (ArchiveError, REPO, SHIP_TUI, build_cli, build_tui, bun_version, check_mascc, check_tui,
                            check_versions, copy_bounded, copy_tui_notices, digest, mascc_lock, native_platform,
                            publish_files, require, stage_mascc, version_from_repo, MASCC_LOCK, MAX_BINARY_BYTES,
                            MAX_LICENSE_BYTES, PLATFORMS)
from node_bridges import PACKAGES, stage_workspace
from release_archive import BINARIES, create_release, extract_release, validate_release


def snapshot(repo, commit, scratch):
    require(re.fullmatch(r"[a-f0-9]{40}", commit), "provide the full expected source commit")
    actual = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, text=True).strip()
    require(actual == commit, "source HEAD differs from the expected commit")
    dirty = subprocess.check_output(["git", "status", "--porcelain", "--untracked-files=no"], cwd=repo)
    require(not dirty, "source has tracked changes; commit or use a clean source checkout")
    archive = scratch / "source.tar"
    subprocess.run(["git", "archive", "--format=tar", "-o", archive, commit], cwd=repo, check=True)
    source = scratch / "source"
    with tarfile.open(archive) as contents:
        contents.extractall(source, filter="data")
    identity = {"commit": commit, "archive_sha256": digest(archive), "lockfiles": {
        name: digest(source / name) for name in ("pnpm-lock.yaml", "core/Cargo.lock")}}
    archive.unlink()
    return source, identity


def build_environment(scratch, cargo_cache=None):
    home = scratch / "home"
    home.mkdir(mode=0o700)
    # Build tools can use caches only below the disposable HOME, or the named Cargo cache. Do not
    # inherit npm config, Node injection hooks, compiler flags, Git config, or credentials.
    env = {"PATH": os.environ.get("PATH", os.defpath), "HOME": str(home), "LANG": "C.UTF-8",
           "CI": "true", "CARGO_BUILD_JOBS": "2",
           "CARGO_TARGET_DIR": str(scratch / "cargo-target"), "NODE_OPTIONS": "--max-old-space-size=4096"}
    if cargo_cache is not None:
        cargo_home, target = cargo_cache / "home", cargo_cache / "target"
        for directory in (cargo_home, target):
            directory.mkdir(mode=0o700, parents=True, exist_ok=True)
            require(directory.is_dir() and not directory.is_symlink(), "Cargo cache must be a real directory")
        # The cache supplies downloaded crates and compiled dependencies, never Cargo configuration.
        for name in ("config", "config.toml", "credentials", "credentials.toml"):
            require(not (cargo_home / name).exists(), f"Cargo cache must not carry {name}")
        env["CARGO_HOME"], env["CARGO_TARGET_DIR"] = str(cargo_home), str(target)
    # rustup is a toolchain selector. Its installation may live outside HOME;
    # Cargo's package/config directory intentionally does not pass through.
    rustup = os.environ.get("RUSTUP_HOME") or str(Path.home() / ".rustup")
    if Path(rustup).is_dir():
        env["RUSTUP_HOME"] = rustup
    return env


def tool_versions(source, env, platform):
    """Record the tools that run, and reject mixed-architecture native builds early."""
    def probe(command):
        return subprocess.check_output(command, cwd=source, env=env, text=True, timeout=30).strip()
    rust_output = probe(["rustc", "-vV"])
    rust = dict(line.split(": ", 1) for line in rust_output.splitlines() if ": " in line)
    expected_host = {"linux-arm64": "aarch64-unknown-linux-gnu", "linux-amd64": "x86_64-unknown-linux-gnu",
                     "darwin-arm64": "aarch64-apple-darwin", "darwin-amd64": "x86_64-apple-darwin"}[platform]
    pinned = tomllib.loads((source / "core/rust-toolchain.toml").read_text())["toolchain"]["channel"]
    require(rust.get("host") == expected_host, "Rust host does not match the expected platform")
    require(rust.get("release") == pinned, "Rust version differs from the source pin")
    cargo = probe(["cargo", "--version"])
    require(cargo.startswith(f"cargo {pinned} "), "Cargo version differs from the source pin")
    node = json.loads(probe(["node", "-p", "JSON.stringify({version:process.version,platform:process.platform,arch:process.arch})"]))
    system, arch = platform.split("-")
    require(node.get("platform") == system and node.get("arch") == {"amd64": "x64", "arm64": "arm64"}[arch],
            "Node interpreter does not match the expected platform")
    match = re.fullmatch(r"v22\.(\d+)\.\d+", node.get("version", ""))
    require(match and int(match[1]) >= 13, "Node 22.13 or later in the Node 22 line is required")
    pnpm = probe(["pnpm", "--version"])
    require(json.loads((source / "package.json").read_text())["packageManager"] == f"pnpm@{pnpm}",
            "pnpm version differs from the source pin")
    bun = probe(["bun", "--version"])
    require(bun == bun_version(source), "Bun version differs from the source pin")
    bun_target = json.loads(probe(["bun", "-e", "console.log(JSON.stringify({platform:process.platform,arch:process.arch}))"]))
    require(bun_target == {"platform": system, "arch": {"amd64": "x64", "arm64": "arm64"}[arch]},
            "Bun does not match the expected platform")
    return {"rust": rust, "cargo": cargo, "node": node, "pnpm": pnpm, "bun": bun, "python": sys.version.split()[0]}


SIGNING_VARIABLES = ("APPLE_DEVELOPER_ID_P12", "APPLE_DEVELOPER_ID_P12_PASSWORD", "APPLE_NOTARY_KEY",
                     "APPLE_NOTARY_KEY_ID", "APPLE_NOTARY_ISSUER_ID")


def signing_environment():
    # Only the signing credentials and the runner's tool locations pass through.
    return {name: os.environ[name] for name in ("PATH", "HOME", "TMPDIR", "RUNNER_TEMP", *SIGNING_VARIABLES)
            if name in os.environ}


def sign_binaries(command, stage, version, lock):
    """Sign and notarize the staged macOS binaries, mascc included, before the archive records
    their digests."""
    env = signing_environment()
    subprocess.run([str(command), str(stage), *BINARIES, "mascc"], env=env, check=True)
    check_versions(stage / "supertag", stage / "supertag-tui" if SHIP_TUI else None, version)
    check_mascc(stage / "mascc", lock)
    if SHIP_TUI:
        check_tui(stage / "supertag-tui", native_platform())


def mark_sources_changed(source):
    """Give every snapshot file a modification time after any cached build output.

    git archive stamps files with the commit time, which can predate a cached output built from
    another commit. Cargo compares workspace crates by modification time, so a cached target could
    otherwise pass off an older crate build as current.
    """
    now = time.time()
    for parent, _directories, files in os.walk(source, followlinks=False):
        for name in files:
            path = Path(parent) / name
            if not path.is_symlink():
                os.utime(path, (now, now))


def assemble(repo, commit, output, profile="release", *, smoke=False, install_smoke=False, expected_platform=None,
             sign_command=None, cargo_cache=None, mascc_dir=None):
    platform = native_platform()
    require(expected_platform is None or platform == expected_platform, "builder does not match the expected platform")
    require(sign_command is None or platform.startswith("darwin-"), "only macOS binaries are signed")
    output = output.resolve()
    with tempfile.TemporaryDirectory(prefix="supertag-release-build-") as temporary:
        scratch = Path(temporary)
        source, identity = snapshot(repo, commit, scratch)
        # The commit's mascc.lock pins mascc; a tarball that differs refuses the build before it starts.
        mascc = stage_mascc(platform, scratch / "mascc", mascc_dir, source)
        if cargo_cache is not None:
            mark_sources_changed(source)
        env = build_environment(scratch, cargo_cache)
        env["RUSTUP_TOOLCHAIN"] = tomllib.loads((source / "core/rust-toolchain.toml").read_text())["toolchain"]["channel"]
        tools = tool_versions(source, env, platform)
        stage = scratch / "release"
        stage.mkdir()
        cli = build_cli(profile, [], source, env)
        # The terminal UI's native library is signed with the release identity before Bun embeds it.
        sign_library = None if sign_command is None else (lambda library: subprocess.run(
            [str(sign_command), "--library", str(library)], env=signing_environment(), check=True))
        # The terminal UI ships only with SHIP_TUI (native_archive.py).
        tui = build_tui(scratch / "tui" / "supertag-tui", source, env, sign_library=sign_library) if SHIP_TUI else None
        version = version_from_repo(source)
        check_versions(cli, tui, version)
        if tui is not None:
            check_tui(tui, platform)
        binaries = [("supertag", cli)]
        if tui is not None:
            binaries.append(("supertag-tui", tui))
        for name, path in binaries:
            copy_bounded(path, stage / name, MAX_BINARY_BYTES)
            (stage / name).chmod(0o755)
        copy_bounded(mascc / "mascc", stage / "mascc", MAX_BINARY_BYTES)
        (stage / "mascc").chmod(0o755)
        (stage / "licenses/mascc").mkdir(parents=True)
        for name in ("LICENSE", "THIRD-PARTY-LICENSES"):
            copy_bounded(mascc / name, stage / "licenses/mascc" / name, MAX_LICENSE_BYTES)
            (stage / "licenses/mascc" / name).chmod(0o644)
        if sign_command is not None:
            sign_binaries(sign_command, stage, version, mascc_lock(source))
        for name in ("LICENSE", "NOTICE"):
            copy_bounded(source / name, stage / name, 1024 * 1024)
            (stage / name).chmod(0o644)
        # The terminal UI embeds OpenTUI's native library; NOTICE points to these.
        if tui is not None:
            copy_tui_notices(source, platform, stage / "licenses/opentui")
        _helpers, node = stage_workspace(stage / "node-bridges", PACKAGES, source, env)
        # Stage on the destination filesystem so publication can use atomic,
        # no-overwrite links, but expose nothing final until smoke has passed.
        output.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(prefix=".supertag-release-candidate-", dir=output) as candidate_dir:
            archive = create_release(stage, Path(candidate_dir), version=version, platform=platform,
                                     profile=profile, source=identity)
            files = [archive, Path(str(archive) + ".sha256")]
            if smoke or install_smoke:
                smoke_built_release(archive, source, env, profile, node, install_smoke=install_smoke)
                files.append(Path(str(archive) + ".smoke.json"))
                if install_smoke:
                    files.append(Path(str(archive) + ".install-smoke.json"))
            receipt = Path(str(archive) + ".build.json")
            receipt.write_text(json.dumps({"format": "supertag-native-build-v1", "source": identity,
                "archive_sha256": digest(archive), "platform": platform, "profile": profile,
                "tools": tools, "terminal_ui": SHIP_TUI, "cargo_cache": cargo_cache is not None, "extracted_smoke": smoke or install_smoke,
                "installed_smoke": install_smoke}, indent=2, sort_keys=True) + "\n")
            files.append(receipt)
            final_archive = output / archive.name
            publish_files([(path, output / path.name) for path in files])
    return final_archive


def prune_build_scratch(scratch):
    """Release disposable build inputs before smoke extracts another full copy."""
    require(scratch.name.startswith("supertag-release-build-") and scratch.is_dir()
            and not scratch.is_symlink(), "cleanup requires owned build scratch")
    for name in ("source", "release", "tui", "cargo-target", "home"):
        path = scratch / name
        if path.is_symlink():
            path.unlink()
        elif path.exists():
            # Some dependency caches are read-only. Make only owned real directories
            # removable; never traverse or chmod a dependency symlink target.
            path.chmod(0o700)
            for parent, directories, _files in os.walk(path, followlinks=False):
                for directory in directories:
                    child = Path(parent) / directory
                    if not child.is_symlink():
                        child.chmod(0o700)
            shutil.rmtree(path)


def smoke_built_release(archive, source, env, profile, node, *, install_smoke=False):
    # Test equipment is built separately after the production binary was
    # captured. No test feature or fixture binary enters the archive. The
    # fixture-adapter feature enables no dependency features, so this reuses
    # the release build's compiled crates and compiles only the adapter;
    # test-fixtures would rebuild every workspace crate it changes.
    command = ["cargo", "build", "--locked", "--manifest-path", str(source / "core/Cargo.toml"),
               "-p", "supertag-cli", "--features", "fixture-adapter", "--bin", "supertag-fixture-adapter"]
    if profile == "release":
        command.append("--release")
    subprocess.run(command, cwd=source, env=env, check=True)
    fixture = Path(env["CARGO_TARGET_DIR"]) / ("release" if profile == "release" else "debug") / "supertag-fixture-adapter"
    scratch = source.parent
    require(source == scratch / "source", "smoke requires the owned build scratch")
    equipment = scratch / "smoke-equipment"
    equipment.mkdir(mode=0o700)
    retained = {}
    for name, path, limit in (
        ("fixture", fixture, MAX_BINARY_BYTES), ("node", Path(node), MAX_BINARY_BYTES),
        ("native-opencode.mjs", source / "harnesses/opencode/fixtures/native-opencode.mjs", 1024 * 1024),
    ):
        retained[name] = equipment / name
        copy_bounded(path, retained[name], limit)
        retained[name].chmod(0o700 if name in ("fixture", "node") else 0o600)
    # The archive has already been validated and the exact smoke equipment is
    # retained. Keeping Cargo, pnpm and unpacked helper trees here doubles
    # peak disk use without adding evidence to extracted/installed verification.
    # A --cargo-cache directory is not scratch and stays for the caller to save.
    prune_build_scratch(scratch)
    fixture, node = retained["fixture"], retained["node"]
    native_fixture = retained["native-opencode.mjs"]
    from smoke_native_release import smoke_release
    receipt = smoke_release(archive, fixture, node, native_fixture)
    with Path(str(archive) + ".smoke.json").open("x") as target:
        json.dump(receipt, target, indent=2, sort_keys=True)
        target.write("\n")
    if install_smoke:
        from smoke_native_install import smoke_install
        installed = smoke_install(archive, fixture, node, native_fixture)
        with Path(str(archive) + ".install-smoke.json").open("x") as target:
            json.dump(installed, target, indent=2, sort_keys=True)
            target.write("\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    package = commands.add_parser("package")
    package.add_argument("--repo", type=Path, default=REPO)
    package.add_argument("--commit", required=True, help="full expected clean source HEAD")
    package.add_argument("--output", type=Path, required=True)
    package.add_argument("--profile", choices=("dev", "release"), default="release")
    package.add_argument("--expect-platform", choices=sorted(PLATFORMS), help="require the builder and runtime tools to match this platform")
    package.add_argument("--install-smoke", action="store_true", help="also verify fresh install/reinstall before publishing local output; implies --smoke")
    package.add_argument("--smoke", action="store_true", help="also build test equipment and verify the extracted CLI, terminal UI, and helpers")
    package.add_argument("--cargo-cache", type=Path, help="keep Cargo's registry and target directory in DIR (home/, target/) so third-party dependency builds can be reused; workspace crates are always rebuilt")
    package.add_argument("--mascc-dir", type=Path, metavar="DIR",
                         help=f"take the mascc tarball {MASCC_LOCK} pins from DIR instead of downloading it")
    package.add_argument("--sign-command", type=Path, help="macOS only: run COMMAND --library PATH to sign the terminal UI's native library before it is embedded, and COMMAND STAGE BINARY... to sign and notarize the binaries before archiving")
    verify = commands.add_parser("verify")
    verify.add_argument("archive", type=Path)
    extract = commands.add_parser("extract")
    extract.add_argument("archive", type=Path)
    extract.add_argument("--destination", type=Path, required=True)
    args = parser.parse_args()
    try:
        if args.command == "package":
            print(assemble(args.repo.resolve(), args.commit, args.output, args.profile, smoke=args.smoke, install_smoke=args.install_smoke,
                           expected_platform=args.expect_platform,
                           sign_command=args.sign_command.resolve(strict=True) if args.sign_command else None,
                           cargo_cache=args.cargo_cache.resolve() if args.cargo_cache else None,
                           mascc_dir=args.mascc_dir.resolve(strict=True) if args.mascc_dir else None))
        elif args.command == "verify":
            manifest = validate_release(args.archive)
            print(json.dumps({key: value for key, value in manifest.items() if key != "entries"}, indent=2))
        else:
            print(extract_release(args.archive, args.destination))
    except (ArchiveError, OSError, ValueError, tarfile.TarError, subprocess.SubprocessError) as error:
        parser.exit(1, f"native release: {error}\n")


if __name__ == "__main__":
    main()
