import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fromBinary, toBinary } from "@bufbuild/protobuf";
import {
  TaskSchema,
  TaskState,
} from "../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/runtime_pb.ts";

const task = fromBinary(TaskSchema, readFileSync(0));
assert.equal(task.tagRevision, 9007199254740993n);
assert.equal(task.result, "");
assert.equal(task.attemptId, undefined);
assert.equal(task.state, TaskState.RUNNING);
task.tagRevision += 1n;
task.attemptId = "typescript-attempt";
task.state = TaskState.SUCCEEDED;
task.result = "✓ verified";
process.stdout.write(toBinary(TaskSchema, task));
