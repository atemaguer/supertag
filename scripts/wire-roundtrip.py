# /// script
# requires-python = ">=3.10"
# dependencies = ["grpcio==1.85.1", "protobuf==7.36.2"]
# ///
"""Exercise the same protobuf Run across the Python and TypeScript bindings."""

from __future__ import annotations

import importlib
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[1]


def main() -> None:
    sys.dont_write_bytecode = True
    sys.path.insert(0, str(REPO / "sdks/python/src"))
    wire = importlib.import_module("supertag._runtime_v2.runtime_pb2")
    importlib.import_module("supertag._runtime_v2.runtime_pb2_grpc")
    importlib.import_module("supertag._runtime_v2.policy_pb2_grpc")

    run = wire.Run(
        run_id="first-run",
        provenance={"attempt_hosts": {"attempt": "host"}, "own_direct_input_id": "input"},
        tag_id="builder",
        session_id="workspace",
        prompt="Fix the café example",
        allowed_actions=["read", "write"],
        tag_revision=9007199254740993,
        state=wire.RUN_STATE_RUNNING,
        result="",
        policy_snapshot={
            "version": 1,
            "permission_sets": [{"set_id": "release", "name": "Release", "revision": 3}],
            "execution": {"harness": "codex", "models": ["fixture-model"]},
        },
        execution_limits={
            "max_reported_tokens": 1_000_000,
            "max_reported_cost": {"currency": "USD", "amount_minor": 0},
            "max_native_agents": 0,
        },
        execution_selection={"model": "fixture-model", "effort": "high"},
        attempt_execution={
            "selection": {"model": "fixture-model", "effort": "high"},
            "model_source": wire.MODEL_SOURCE_RUN,
            "harness_kind": wire.HARNESS_KIND_CODEX,
            "effort_applied": True,
        },
    )
    typescript_bytes = subprocess.run(
        ["pnpm", "exec", "tsx", str(REPO / "scripts/wire-roundtrip.mjs")],
        cwd=REPO,
        input=run.SerializeToString(),
        stdout=subprocess.PIPE,
        check=True,
    ).stdout

    run.tag_revision += 1
    run.attempt_id = "typescript-attempt"
    run.state = wire.RUN_STATE_SUCCEEDED
    run.result = "✓ verified"
    actual = wire.Run.FromString(typescript_bytes)
    if actual != run:
        raise AssertionError(f"protobuf Run changed unexpectedly: {actual}")
    print("Python and TypeScript preserved the Run, policy, limits, execution selection, and optional fields.")


if __name__ == "__main__":
    main()
