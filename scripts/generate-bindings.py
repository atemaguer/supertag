# /// script
# requires-python = ">=3.10"
# dependencies = [
#   "grpcio==1.85.1",
#   "grpcio-tools==1.85.1",
#   "protobuf==7.36.2",
# ]
# ///
"""Generate the TypeScript and Python bindings for the Rust runtime API."""

from __future__ import annotations

import argparse
import json
import subprocess
import sys
from pathlib import Path
from tempfile import TemporaryDirectory

REPO = Path(__file__).resolve().parents[1]
PROTO_ROOT = REPO / "proto"
MODULES = ("runtime", "policy", "workspaces", "workspace_landings", "mcp", "artifact", "workspace_volume", "negotiation", "access", "placement", "reply_progress", "spend", "metrics", "changed_paths", "effects", "operator_notifications", "objective_overview", "tag_sessions", "schedules", "memories", "triggers")
PROTO_FILES = tuple(f"supertag/runtime/v2/{module}.proto" for module in MODULES)
# Where each language's one checked-in copy lives: inside the package that ships it.
PYTHON_SDK = REPO / "sdks/python/src/supertag/_runtime_v2"
TYPESCRIPT_SDK = REPO / "harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2"
PYTHON_SUFFIXES = ("_pb2.py", "_pb2.pyi", "_pb2_grpc.py")


def generate(output: Path) -> dict[Path, bytes]:
    """Generate into `output` and return each checked-in path with its content."""
    template = {
        "version": "v2",
        "plugins": [
            {
                "local": "protoc-gen-es",
                "out": str(output / "typescript"),
                "opt": ["target=ts", "import_extension=js"],
            },
        ],
    }
    subprocess.run(
        [
            "pnpm", "exec", "buf", "generate", str(PROTO_ROOT),
            *(value for file in PROTO_FILES for value in ("--path", str(PROTO_ROOT / file))),
            "--template", json.dumps(template),
        ],
        cwd=REPO,
        check=True,
    )
    python_output = output / "python"
    python_output.mkdir(parents=True)
    subprocess.run(
        [
            sys.executable,
            "-m",
            "grpc_tools.protoc",
            f"-I{PROTO_ROOT}",
            f"--python_out={python_output}",
            f"--pyi_out={python_output}",
            f"--grpc_python_out={python_output}",
            *PROTO_FILES,
        ],
        cwd=PROTO_ROOT,
        check=True,
    )

    files = {}
    for binding in (output / "typescript").rglob("*_pb.ts"):
        files[TYPESCRIPT_SDK / binding.name] = binding.read_bytes().rstrip(b"\n") + b"\n"
    # The Python package ships the bindings as supertag._runtime_v2, so they import each other
    # relatively and register under that module name.
    for module in MODULES:
        original = f"'supertag.runtime.v2.{module}_pb2'".encode()
        for suffix in PYTHON_SUFFIXES:
            name = f"{module}{suffix}"
            messages = (python_output / "supertag/runtime/v2" / name).read_bytes()
            if suffix == "_pb2.py":
                if messages.count(original) != 1:
                    raise SystemExit(f"Unexpected Python protobuf module name in {name}")
                messages = messages.replace(original, f"'supertag._runtime_v2.{module}_pb2'".encode())
            files[PYTHON_SDK / name] = messages.replace(
                b"from supertag.runtime.v2 import ", b"from . import "
            )
    return files


def checked_in() -> set[Path]:
    return {*TYPESCRIPT_SDK.glob("*_pb.ts"), *PYTHON_SDK.glob("*_pb2*")}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true", help="fail on missing or stale bindings")
    args = parser.parse_args()

    with TemporaryDirectory(prefix="supertag-runtime-bindings-") as temporary:
        expected = generate(Path(temporary))
    if len(expected) != 4 * len(MODULES):
        raise SystemExit(f"unexpected generated file count: {len(expected)}")
    stale = checked_in() - expected.keys()
    if args.check:
        changed = sorted(
            path.relative_to(REPO)
            for path in expected.keys() | stale
            if not path.is_file() or path.read_bytes() != expected.get(path)
        )
        if changed:
            raise SystemExit(
                "Stale runtime bindings: " + ", ".join(map(str, changed))
                + ". Run uv run --python 3.13 --script scripts/generate-bindings.py."
            )
        print("TypeScript and Python runtime bindings match the protobuf source.")
        return

    for path in stale:
        path.unlink()
    for path, content in expected.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)


if __name__ == "__main__":
    main()
