import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fromBinary, toBinary } from "@bufbuild/protobuf";
import {
  RunSchema,
  RunState,
} from "../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2/runtime_pb.ts";

const run = fromBinary(RunSchema, readFileSync(0));
assert.equal(run.provenance?.attemptHosts.attempt, "host");
assert.equal(run.provenance?.ownDirectInputId, "input");
assert.equal(run.tagRevision, 9007199254740993n);
assert.equal(run.result, "");
assert.equal(run.attemptId, undefined);
assert.equal(run.state, RunState.RUNNING);
run.tagRevision += 1n;
run.attemptId = "typescript-attempt";
run.state = RunState.SUCCEEDED;
run.result = "✓ verified";
process.stdout.write(toBinary(RunSchema, run));
