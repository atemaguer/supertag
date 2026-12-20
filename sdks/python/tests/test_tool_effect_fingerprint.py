import hashlib
import json
import unittest
from dataclasses import asdict

from supertag import tools


class FakeInvoker:
    id = "fake"

    def __init__(self):
        self.calls = 0
        self.lose_response = False

    def supports(self, tool_input):
        return True

    async def invoke(self, tool_input, request, cancellation=None):
        self.calls += 1
        if self.lose_response:
            raise RuntimeError("lost response")
        return tools.ToolInvocationResult({"sequence": self.calls})


class ToolEffectFingerprintTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.invoker = FakeInvoker()
        self.journal = tools.MemoryToolEffectJournal()
        self.registry = tools.ReliableToolInvokerRegistry(
            [self.invoker], self.journal
        )
        self.tool = tools.ToolInput(
            "notes",
            tools.ToolCapability(
                "notes",
                "notes",
                (
                    tools.ToolOperation("save", "write", ("notes:save",)),
                    tools.ToolOperation("get", "read", ("notes:get",)),
                ),
                tools.ToolAuthorization(
                    "notes", (tools.ToolAuthorizationResource("account", "book:1"),)
                ),
            ),
            tools.NativeToolBinding("notes", "fake"),
        )

    async def invoke(self, arguments, operation="save"):
        request = tools.ToolInvocationRequest(
            "call", "native", "notes", operation, arguments, "same-key"
        )
        return await self.registry.invoke([self.tool], request)

    async def test_non_retryable_failure_preserves_original_record(self):
        self.invoker.lose_response = True
        arguments = {"body": "hello"}
        with self.assertRaisesRegex(RuntimeError, "lost response"):
            await self.invoke(arguments)
        original = self.journal.records["same-key"]
        self.assertEqual(original.state, "failed")
        self.assertIs(original.retryable, False)
        self.assertEqual(original.error, "lost response")

        with self.assertRaises(RuntimeError):
            await self.invoke(arguments)
        self.assertEqual(self.invoker.calls, 1)
        self.assertIs(self.journal.records["same-key"], original)

    async def test_explicitly_retryable_failure_can_succeed(self):
        self.invoker.lose_response = True
        arguments = {"body": "hello"}
        with self.assertRaisesRegex(RuntimeError, "lost response"):
            await self.invoke(arguments)
        original = self.journal.records["same-key"]
        await self.journal.fail(
            original.key, original.fingerprint, original.failed_at, original.error, True
        )

        self.invoker.lose_response = False
        call, result, replayed = await self.invoke(arguments)
        self.assertFalse(replayed)
        self.assertEqual(await self.invoke(arguments), (call, result, True))
        self.assertEqual(self.invoker.calls, 2)

    async def test_changed_oversized_write_is_rejected(self):
        await self.invoke({"body": "A" * 16001})
        with self.assertRaisesRegex(ValueError, "another tool effect"):
            await self.invoke({"body": "B" * 16001})
        self.assertEqual(self.invoker.calls, 1)

    async def test_identical_oversized_write_replays_with_bounded_description(self):
        arguments = {"body": "A" * 16001}
        call, result, replayed = await self.invoke(arguments)
        self.assertFalse(replayed)
        self.assertEqual(call.arguments, {"omitted": "arguments exceeded 16000 bytes"})
        self.assertEqual(await self.invoke(arguments), (call, result, True))
        self.assertEqual(self.invoker.calls, 1)

    async def test_reordered_keys_replay(self):
        await self.invoke({"body": "A" * 16001, "id": 1})
        _, _, replayed = await self.invoke({"id": 1, "body": "A" * 16001})
        self.assertTrue(replayed)
        self.assertEqual(self.invoker.calls, 1)

    async def test_reads_execute_each_time(self):
        for _ in range(2):
            _, _, replayed = await self.invoke({"body": "A" * 16001}, "get")
            self.assertFalse(replayed)
        self.assertEqual(self.invoker.calls, 2)

    async def test_small_write_keeps_existing_fingerprint(self):
        call, _, _ = await self.invoke({"id": 1, "body": "hello"})
        serialized = json.dumps(asdict(call), separators=(",", ":"), sort_keys=True)
        expected = hashlib.sha256(serialized.encode("utf-8")).hexdigest()
        acquired, record = await self.journal.begin("same-key", expected, "unused")
        self.assertFalse(acquired)
        self.assertEqual(record.fingerprint, expected)
