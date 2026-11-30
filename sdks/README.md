# SDKs and generated bindings

Each directory holds one language's hand-written SDK. The bindings generated from the
`supertag.runtime.v2` protos in [`proto/`](../proto) are checked in once per language, inside the
package that ships them.

| Directory | SDK | Generated bindings |
| --- | --- | --- |
| [`typescript/`](typescript/README.md) | `supertag-ai` on npm (`src/`) | [`harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2`](../harnesses/sdk/src/rust-harness/gen/supertag/runtime/v2) (protobuf-es messages and service descriptors), in the Worker SDK that `supertag-ai` bundles |
| [`python/`](python/README.md) | `supertag` on PyPI (`src/supertag`) | `src/supertag/_runtime_v2` (messages and gRPC stubs), shipped as `supertag._runtime_v2` |

The Gateway and Control Plane refuse every call that does not name a negotiated protocol version.
A client first calls `ProtocolNegotiation.Negotiate` with its role (`SERVICE_ROLE_CLIENT` for an
operator application) and the versions it speaks, then sends the selected version in the
`x-supertag-protocol` metadata header on every other call. Only negotiation and the standard gRPC
health service are exempt.

## Regenerate and check

Install the repository's locked Node dependencies and `uv`, then run these commands
from the repository root.

```sh
uv run --python 3.13 --script scripts/generate-bindings.py
uv run --python 3.13 --script scripts/generate-bindings.py --check
uv run --python 3.13 --script scripts/wire-roundtrip.py
```

Generation uses the repository's Buf version and the Python generators pinned in the script. It
writes each language's bindings into the package that ships them: `supertag._runtime_v2` in the
Python SDK, and the Worker SDK's `harnesses/sdk/src/rust-harness/gen`, which `supertag-ai` bundles.
The check regenerates every language into a temporary directory and compares the generated files.
The round trip passes a Task with optional fields, Unicode, repeated values, and a revision above
JavaScript's safe integer range from Python to TypeScript and back.
