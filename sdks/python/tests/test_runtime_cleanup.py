import unittest
from types import SimpleNamespace
from unittest.mock import AsyncMock

from supertag import ExecutionCleanupError
from supertag.models import (
    CancellationToken,
    EnvironmentLifetime,
    ExecutionConfiguration,
    HarnessCapabilities,
    HarnessPlan,
    ProviderConfiguration,
    WorkerProfile,
    WorkerProfileRef,
)
from supertag.runtime import WorkerOptions, create_worker

if __package__:
    from .helpers import attempt_spec
else:
    from helpers import attempt_spec


class FakeExecution:
    def __init__(self) -> None:
        self.close = AsyncMock()

    async def run(self, cancellation: CancellationToken):
        yield {"type": "output.message", "text": "done"}

    async def session_state(self) -> None:
        return None


def environment(name: str):
    return SimpleNamespace(id=name, placement="local", prepare=AsyncMock(), dispose=AsyncMock())


class RuntimeCleanupTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self) -> None:
        self.execution = FakeExecution()
        self.environment = environment("execution")
        self.runtime = environment("runtime")

    def make_worker(self, *, split: bool = False):
        config = ExecutionConfiguration("local", EnvironmentLifetime("attempt"))
        profile = WorkerProfile(
            ref=WorkerProfileRef("runtime", "1"),
            worker_type="runtime",
            harness=ProviderConfiguration("fake"),
            execution=config,
            runtime=config if split else None,
        )
        provider = SimpleNamespace(
            id="local",
            capabilities=(),
            provision=AsyncMock(return_value=self.environment),
            provision_runtime=AsyncMock(return_value=self.runtime),
        )
        harness = SimpleNamespace(
            id="fake",
            describe=AsyncMock(
                return_value=HarnessCapabilities(
                    "fake", "1", (), True, True, "none", split_execution=True
                )
            ),
            plan=AsyncMock(return_value=HarnessPlan()),
            start=AsyncMock(return_value=self.execution),
        )
        return create_worker(
            WorkerOptions(
                id="test",
                profiles=(profile,),
                harnesses=(harness,),
                environments=(provider,),
                harness_runtimes=(provider,),
            )
        )

    def stream(self, worker):
        return worker.execute(attempt_spec(profile_id="runtime"), CancellationToken())

    async def start(self, worker):
        stream = self.stream(worker)
        self.assertEqual((await anext(stream))["type"], "execution.started")
        self.assertEqual((await anext(stream))["type"], "runtime-inputs.resolved")
        return stream

    async def assert_cleanup_failure(self, worker, message: str) -> None:
        stream = await self.start(worker)
        with self.subTest(operation="aclose"):
            with self.assertRaisesRegex(ExecutionCleanupError, message):
                await stream.aclose()
        with self.subTest(operation="reuse"):
            with self.assertRaisesRegex(ExecutionCleanupError, message):
                await anext(self.stream(worker))

    async def test_shared_environment_disposal_failure_blocks_reuse(self) -> None:
        self.environment.dispose.side_effect = RuntimeError("ownership unresolved")
        await self.assert_cleanup_failure(self.make_worker(), "ownership unresolved")
        self.execution.close.assert_awaited_once()
        self.environment.dispose.assert_awaited_once_with("failed")

    async def test_close_failure_still_disposes_both_environments_and_blocks_reuse(self) -> None:
        self.execution.close.side_effect = RuntimeError("close failed")
        await self.assert_cleanup_failure(self.make_worker(split=True), "close failed")
        self.execution.close.assert_awaited_once()
        self.environment.dispose.assert_awaited_once_with("failed")
        self.runtime.dispose.assert_awaited_once_with("failed")

    async def test_successful_early_close_allows_completion_on_reuse(self) -> None:
        worker = self.make_worker()
        stream = await self.start(worker)
        await stream.aclose()
        self.execution.close.assert_awaited_once()
        self.environment.dispose.assert_awaited_once_with("failed")
        events = [event["type"] async for event in self.stream(worker)]
        self.assertEqual(events[-1], "execution.completed")
        self.environment.dispose.assert_awaited_with("completed")
