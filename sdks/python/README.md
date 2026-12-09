# SuperTag Python SDK

The Python SDK has three parts:

- `supertag.harness_adapter`: write a harness adapter that a SuperTag Worklet starts to run one
  Task Attempt.
- `supertag.openai_agents_adapter`: the OpenAI Agents harness adapter that a Worklet starts for
  a Tag whose harness is `openai-agents`.
- `supertag.gateway_client`: call a SuperTag Gateway from Python.

It also contains the Worker composition interfaces (`create_worker`, harnesses, execution
environments, Runtime Inputs, and Session continuity) that the OpenAI Agents adapter is built on.

For the SuperTag CLI, Control Plane, and Gateway, see [Requirements](../../docs/operations/requirements.md).
Python dependencies are declared in [pyproject.toml](pyproject.toml).

Install the published SDK from PyPI, pinned to the version of your CLI:

```sh
python -m pip install 'supertag==0.3.36'
python -m pip install 'supertag[runtime]==0.3.36'
```

The `runtime` extra installs gRPC and protobuf for the adapter and Gateway clients. Add the
harness integrations you use:

```sh
python -m pip install 'supertag[agents]==0.3.36'
```

`agents` installs the OpenAI Agents SDK. For source development, see [CONTRIBUTING.md](../../CONTRIBUTING.md).

## Run a Python harness adapter with a Worker Host

A Worker Host is the machine or sandbox that provides execution. Its Worklet, the
`supertag worklet` program, launches a harness adapter to run one Task Attempt, which is a
single try at completing a unit of work. Install the SDK with its `runtime` extra. Pass the
executable to the Worklet through its `--adapter` option.

```python
import asyncio
import sys

from supertag.harness_adapter import open_harness, runtime

async def main():
    async with open_harness(sys.stdin.buffer) as harness:
        run = await harness.client.Attach(runtime.HarnessAttachRequest(), timeout=5)
        result = f"Received work for {run.task.tag_id}"
        await harness.client.Publish(
            runtime.HarnessPublishRequest(
                sequence=1, text=result, kind=runtime.TASK_EVENT_KIND_MESSAGE
            ),
            timeout=5,
        )
        await harness.client.Complete(
            runtime.HarnessCompleteRequest(succeeded=True, result=result), timeout=5
        )

asyncio.run(main())
```

The Worklet supplies a private execution connection on standard input. It records the
outcome after the adapter exits successfully. Reuse the same sequence number and request
body when retrying an event.

The OpenAI Agents adapter runs as `python -m supertag.openai_agents_adapter`; the Worklet starts
it for a Tag whose harness is `openai-agents`. It needs `OPENAI_API_KEY` and the `agents` extra.

## Call the Gateway

Use `supertag.gateway_client`. The `runtime` extra installs gRPC and protobuf. This example
lists Tags, the persistent, proactive, multiplayer AI actors in your organization.

```python
import os

from supertag.gateway_client import GatewayClientSync, runtime

with GatewayClientSync(
    os.environ["SUPERTAG_GATEWAY_URL"], os.environ["SUPERTAG_OPERATOR_TOKEN"]
) as client:
    response = client.operator.ListTags(runtime.ListTagsRequest(), timeout=5)
    for tag in response.tags:
        print(tag.name)
```

`GatewayClient` exposes the same services with `async with` and awaitable unary calls.
The generated gRPC methods use the protobuf RPC names, such as `ListTags` and `Watch`.
Pass a `timeout` in seconds to bound a call. Watch streams can resume from their last
`resume_token`.

The Gateway URL is `https://`, or `http://` on a loopback IP address, and may carry a path,
such as `https://gateway.example.com/supertag`. Creating a client sends one WebSocket upgrade
to the URL. When the Gateway answers with a tunnel, as one behind Cloudflare or Modal does,
the client starts a thread that listens on a loopback port and carries each gRPC connection
through its own tunnel; `close()` stops it. Any other answer means the URL serves gRPC itself,
and the client connects to it directly. The client picks direct gRPC or the tunnel once,
when it is created, so creating one waits on the network: about 5 seconds to connect, and up
to 30 seconds if the platform holds the upgrade. A client created while the Gateway was
unreachable keeps using direct gRPC; create a new client after the Gateway comes back. Pass a PEM `ca` for private TLS and a PEM certificate chain and key as
`identity=(cert, key)` if the Gateway requires mutual TLS. A client with a `ca` requires the
Gateway's own TLS inside the tunnel and raises `ConnectionError` for a tunnel without it.
The first call negotiates the
SuperTag protocol version with the Gateway and raises `GatewayProtocolError` when the
Gateway speaks an incompatible version. Compatibility follows the protocol version, never the
release. A Control Plane's address raises `ReachedControlPlaneError`, whose `gateway_url` is
where the deployment's Gateway typically answers: the same URL plus `/gateway`.
`negotiation()` returns what was agreed, such as `version == "0.1.0"`, and what the Gateway
says about this client's version: `status` is `current` or `deprecated`, with `sunset_at_ms`,
`minimum_version`, and `upgrade_to`. A Gateway that no longer accepts this version raises
`GatewayProtocolError` naming the minimum. Before a call that needs a newer legacy minor,
which only a Gateway before protocol versions lacks, `negotiation().require_minor(2,
"this command")` raises `ProtocolMinorError`, which names both versions and which side to
upgrade.

## Compose a Worker in process

`create_worker(WorkerOptions(...))` composes Worker Profiles, harnesses, execution environment
providers, and optional `RuntimeInputProvider` values into the `Worker` contract, and
`LocalWorklet` runs Workers in the same process. The OpenAI Agents adapter uses them to run one
Task Attempt; they do not connect to a Control Plane by themselves.

Each `HarnessPlan` separates private `runtime` staging from workspace `execution` staging. A
harness receives both accesses. `ContextResolver`, `WorkspaceResolver`, and `ToolProvider` are
focused convenience interfaces built on Runtime Inputs. A `ToolAdapter` turns an allowed
`ToolInput` into the configuration expected by a particular harness. Pass an
`InMemorySessionStateStore` or a `FileSessionStateStore` for Session continuity.

The built-in local environment provider is attempt-scoped and gives child processes only common
process-launch plumbing variables plus values explicitly projected by the provider or process
specification. It supports `supertag.process-output-streaming` version 1: pass
`ProcessSpec(stream_output=True)` and consume `async for chunk in process.output()`. POSIX
processes run in owned process groups; cancellation and timeouts escalate from termination to kill
before cleanup. An environment must raise `ExecutionCleanupError` when it cannot confirm cleanup.

Custom harnesses can emit `TaskProgress(...).event()` to provide a bounded progress summary and
checklist. Progress is a complete latest-wins snapshot, not a reasoning trace: never include
prompts, commands, tool arguments, credentials, or runtime identifiers.
