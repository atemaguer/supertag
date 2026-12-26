from __future__ import annotations

import os
import selectors
import subprocess
import sys
from contextlib import ExitStack, contextmanager, suppress
from dataclasses import dataclass
from pathlib import Path
from uuid import uuid4

import grpc
import pytest

from supertag._runtime_v2 import negotiation_pb2, negotiation_pb2_grpc, runtime_pb2_grpc
from supertag.gateway_client import (
    _PROTOCOL,
    GatewayClient,
    GatewayClientSync,
    GatewayProtocolError,
    Negotiation,
    ProtocolMinorError,
    ReachedControlPlaneError,
    _selected,
    artifacts,
    runtime,
)

TOKEN = "fixture-operator-token"
HOST_TOKEN = "stcr_" + "b" * 64
GATEWAY_CREDENTIAL = "stcr_" + "a" * 64


@pytest.mark.parametrize(
    ("url", "token", "error"),
    [
        ("http://192.0.2.1:3434", TOKEN, "loopback"),
        ("http://localhost:3434", TOKEN, "loopback"),
        ("http://[::1]tail:3434", TOKEN, "Gateway URL"),
        ("http://127.0.0.1:0", TOKEN, "Gateway URL"),
        ("https://user:password@gateway.test", TOKEN, "Gateway URL"),
        ("https://gateway.test?", TOKEN, "Gateway URL"),
        ("https://gateway.test", TOKEN + "\n", "operator token"),
    ],
)
def test_gateway_client_rejects_invalid_connection_options(url, token, error):
    with pytest.raises(ValueError, match=error):
        GatewayClientSync(url, token)


class _OldGateway(negotiation_pb2_grpc.ProtocolNegotiationServicer):
    def __init__(self) -> None:
        self.calls: list[str] = []

    def Negotiate(self, request, context):  # noqa: N802
        self.calls.append(dict(context.invocation_metadata()).get("authorization", ""))
        assert request.role == negotiation_pb2.SERVICE_ROLE_CLIENT
        assert list(request.protocol_versions) == [11]
        context.abort(
            grpc.StatusCode.FAILED_PRECONDITION,
            "incompatible SuperTag protocol: this Gateway (SuperTag 0.3.0) speaks protocol "
            "versions [2], but the connecting operator client (SuperTag supertag-python) "
            "offered [3]; run the same SuperTag release on both services",
        )


@contextmanager
def old_gateway():
    from concurrent import futures

    server = grpc.server(futures.ThreadPoolExecutor(max_workers=2))
    handler = _OldGateway()
    negotiation_pb2_grpc.add_ProtocolNegotiationServicer_to_server(handler, server)
    port = server.add_insecure_port("127.0.0.1:0")
    server.start()
    try:
        yield f"http://127.0.0.1:{port}", handler
    finally:
        server.stop(None)


def test_sync_client_refuses_a_gateway_from_another_protocol_epoch():
    with old_gateway() as (url, handler), GatewayClientSync(url, TOKEN) as client:
        with pytest.raises(GatewayProtocolError, match="refused this operator client"):
            client.operator.ListTags(runtime.ListTagsRequest(), timeout=5)
        # Negotiation carries no credential, and no operator call was sent.
        assert handler.calls == [""]


async def test_async_client_refuses_a_gateway_from_another_protocol_epoch():
    with old_gateway() as (url, handler):
        async with GatewayClient(url, TOKEN) as client:
            with pytest.raises(GatewayProtocolError, match="offered \\[3\\]"):
                await client.operator.ListTags(runtime.ListTagsRequest(), timeout=5)
        assert handler.calls == [""]


_EPOCH_REFUSAL = (
    "incompatible SuperTag protocol: this Gateway (SuperTag 0.2.0) was replaced; negotiate again"
)


class _ReplacedGateway(
    negotiation_pb2_grpc.ProtocolNegotiationServicer,
    runtime_pb2_grpc.OperatorServicer,
    runtime_pb2_grpc.OperatorEventsServicer,
):
    """Refuses the first operator call and the first Watch with a protocol
    refusal, as a Gateway replaced by another release does, then serves."""

    def __init__(self) -> None:
        self.negotiations = 0
        self.minors: list[int] = []
        self.refused: set[str] = set()

    def Negotiate(self, request, context):  # noqa: N802
        self.negotiations += 1
        self.minors.append(request.protocol_minor)
        # A Gateway that answers the legacy fields alone: the legacy major and no protocol_minor.
        return negotiation_pb2.NegotiateProtocolResponse(
            role=negotiation_pb2.SERVICE_ROLE_GATEWAY,
            protocol_version=11,
            protocol_versions=[11],
            build_version="fixture",
        )

    def _refuse_once(self, method: str, context) -> None:
        if method not in self.refused:
            self.refused.add(method)
            context.abort(grpc.StatusCode.FAILED_PRECONDITION, _EPOCH_REFUSAL)

    def ListTags(self, request, context):  # noqa: N802
        self._refuse_once("ListTags", context)
        return runtime.ListTagsResponse()

    def Watch(self, request, context):  # noqa: N802
        self._refuse_once("Watch", context)
        return iter(())


@contextmanager
def replaced_gateway():
    from concurrent import futures

    server = grpc.server(futures.ThreadPoolExecutor(max_workers=4))
    handler = _ReplacedGateway()
    negotiation_pb2_grpc.add_ProtocolNegotiationServicer_to_server(handler, server)
    runtime_pb2_grpc.add_OperatorServicer_to_server(handler, server)
    runtime_pb2_grpc.add_OperatorEventsServicer_to_server(handler, server)
    port = server.add_insecure_port("127.0.0.1:0")
    server.start()
    try:
        yield f"http://127.0.0.1:{port}", handler
    finally:
        server.stop(None)


def test_sync_client_negotiates_again_after_a_protocol_refusal():
    with replaced_gateway() as (url, handler), GatewayClientSync(url, TOKEN) as client:
        with pytest.raises(grpc.RpcError) as refused:
            client.operator.ListTags(runtime.ListTagsRequest(), timeout=5)
        assert refused.value.code() == grpc.StatusCode.FAILED_PRECONDITION
        client.operator.ListTags(runtime.ListTagsRequest(), timeout=5)
        assert handler.negotiations == 2
        with pytest.raises(grpc.RpcError):
            list(client.events.Watch(runtime.WatchRequest(), timeout=5))
        assert list(client.events.Watch(runtime.WatchRequest(), timeout=5)) == []
        assert handler.negotiations == 3


async def test_async_client_negotiates_again_after_a_protocol_refusal():
    import asyncio

    with replaced_gateway() as (url, handler):
        async with GatewayClient(url, TOKEN) as client:
            with pytest.raises(grpc.aio.AioRpcError) as refused:
                await client.operator.ListTags(runtime.ListTagsRequest(), timeout=5)
            assert refused.value.code() == grpc.StatusCode.FAILED_PRECONDITION
            await client.operator.ListTags(runtime.ListTagsRequest(), timeout=5)
            assert handler.negotiations == 2
            with pytest.raises(grpc.aio.AioRpcError):
                async for _ in client.events.Watch(runtime.WatchRequest(), timeout=5):
                    pass
            # A done callback observes the stream's refusal; let it run.
            await asyncio.sleep(0.1)
            watch = client.events.Watch(runtime.WatchRequest(), timeout=5)
            assert [event async for event in watch] == []
            assert handler.negotiations == 3


def test_a_gateway_without_a_minor_connects_at_minor_0_and_a_newer_call_names_the_fix():
    with replaced_gateway() as (url, handler), GatewayClientSync(url + "/", TOKEN) as client:
        agreed = client.negotiation()
        assert handler.minors == [8]
        assert agreed == Negotiation(
            major=11, minor=0, gateway_minor=0, gateway_build="fixture", endpoint=url
        )
        assert agreed.version == "legacy 11.0"
        assert agreed.protocol is None
        assert agreed.status == "current"
        agreed.require_minor(0)
        with pytest.raises(ProtocolMinorError) as refused:
            agreed.require_minor(1, "this command")
        assert str(refused.value) == (
            f"This client (supertag-python) speaks SuperTag protocol {_PROTOCOL}, but the "
            f"Gateway at {url} runs SuperTag fixture (legacy protocol 11.0), and this command "
            "needs legacy protocol 11.1. Upgrade the Gateway."
        )
        assert isinstance(refused.value, GatewayProtocolError)


async def test_async_client_reports_the_negotiated_version():
    with replaced_gateway() as (url, _):
        async with GatewayClient(url, TOKEN) as client:
            assert (await client.negotiation()).version == "legacy 11.0"


@pytest.mark.parametrize(
    ("gateway_minor", "required", "fix"),
    [
        (10, 9, "Upgrade this client."),
        (8, 9, "Upgrade both."),
    ],
)
def test_a_call_that_needs_a_newer_minor_names_which_side_to_upgrade(gateway_minor, required, fix):
    agreed = Negotiation(
        major=11,
        minor=min(8, gateway_minor),
        gateway_minor=gateway_minor,
        gateway_build="0.4.0",
        endpoint="https://gateway.test",
    )
    with pytest.raises(ProtocolMinorError) as refused:
        agreed.require_minor(required)
    assert str(refused.value) == (
        f"This client (supertag-python) speaks SuperTag protocol {_PROTOCOL}, but the Gateway "
        f"at https://gateway.test runs SuperTag 0.4.0 (legacy protocol 11.{gateway_minor}), and "
        f"this call needs legacy protocol 11.{required}. {fix}"
    )


def _answer(**fields) -> negotiation_pb2.NegotiateProtocolResponse:
    return negotiation_pb2.NegotiateProtocolResponse(
        **{
            "role": negotiation_pb2.SERVICE_ROLE_GATEWAY,
            "protocol_version": 11,
            "protocol_versions": [11],
            "protocol_minor": 8,
            "build_version": "0.5.0",
            **fields,
        }
    )


_MAJOR, _MINOR, _PATCH = (int(part) for part in _PROTOCOL.split("."))
_LATER = f"0.{_MINOR}.{_PATCH + 1}" if _MAJOR == 0 else f"{_MAJOR}.{_MINOR + 1}.0"
_NEXT_UNIT = f"0.{_MINOR + 1}.0" if _MAJOR == 0 else f"{_MAJOR + 1}.0.0"


def test_a_gateway_that_deprecates_this_version_says_when_and_what_to_install():
    agreed = _selected(
        _answer(
            protocol=_LATER,
            status=negotiation_pb2.PROTOCOL_STATUS_DEPRECATED,
            sunset_at_ms=1_800_000_000_000,
            minimum_version=_PROTOCOL,
            upgrade_to="SuperTag 0.5.0\x07",
        ),
        "https://gateway.test/",
    )
    assert agreed == Negotiation(
        major=11,
        minor=8,
        gateway_minor=8,
        gateway_build="0.5.0",
        endpoint="https://gateway.test",
        protocol=_PROTOCOL,
        gateway_protocol=_LATER,
        status="deprecated",
        sunset_at_ms=1_800_000_000_000,
        minimum_version=_PROTOCOL,
        upgrade_to="SuperTag 0.5.0",
    )
    assert agreed.version == _PROTOCOL
    current = _selected(
        _answer(protocol=_PROTOCOL, status=negotiation_pb2.PROTOCOL_STATUS_CURRENT),
        "https://gateway.test",
    )
    assert (current.status, current.sunset_at_ms, current.upgrade_to) == ("current", None, None)


def test_a_gateway_that_no_longer_accepts_this_version_names_the_minimum():
    with pytest.raises(GatewayProtocolError) as refused:
        _selected(
            _answer(
                protocol=_LATER,
                status=negotiation_pb2.PROTOCOL_STATUS_UNSUPPORTED,
                minimum_version=_LATER,
                upgrade_to="SuperTag 0.5.0",
            ),
            "https://gateway.test",
        )
    assert str(refused.value) == (
        f"The Gateway at https://gateway.test no longer accepts this client's protocol "
        f"{_PROTOCOL}: it needs protocol {_LATER} or later. Upgrade this client: install "
        "SuperTag 0.5.0."
    )


def test_a_gateway_in_another_unit_is_refused_even_on_the_same_legacy_major():
    with pytest.raises(
        GatewayProtocolError, match=f"protocol {_NEXT_UNIT}\\); upgrade this client"
    ):
        _selected(_answer(protocol=_NEXT_UNIT), "https://gateway.test")


def test_a_control_plane_address_names_where_the_gateway_usually_is():
    with pytest.raises(ReachedControlPlaneError) as reached:
        _selected(
            _answer(role=negotiation_pb2.SERVICE_ROLE_CONTROL_PLANE, protocol=_PROTOCOL),
            "https://supertag.example.com/",
        )
    assert reached.value.gateway_url == "https://supertag.example.com/gateway"
    assert str(reached.value) == (
        "https://supertag.example.com is the SuperTag Control Plane's address, but this client "
        "needs a Gateway. Clients connect to the deployment's Gateway, typically the same URL "
        "plus /gateway: https://supertag.example.com/gateway"
    )


@dataclass(frozen=True)
class Deployment:
    """A Control Plane and the Gateway in front of it."""

    control_plane: str
    gateway: str


@contextmanager
def service(binary: str, args: list[str], env: dict[str, str], addresses: int = 1):
    """Starts a SuperTag service and yields the URLs of the addresses it reports binding."""
    process = subprocess.Popen(
        [binary, *args], env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, text=True
    )
    try:
        assert process.stdout is not None
        with selectors.DefaultSelector() as ready:
            ready.register(process.stdout, selectors.EVENT_READ)
            assert ready.select(10), "SuperTag service did not bind"
        # A service reports every address it bound together, so only the first is awaited.
        urls = []
        for _ in range(addresses):
            endpoint = process.stdout.readline().strip()
            assert endpoint.startswith("127.0.0.1:"), "SuperTag service did not bind"
            urls.append("http://" + endpoint)
        yield urls[0] if addresses == 1 else urls
    finally:
        if process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
        if process.stdout is not None:
            process.stdout.close()


@pytest.fixture
def deployment(tmp_path: Path):
    binary = os.environ.get("SUPERTAG_RUST_TEST_CLI")
    if not binary:
        pytest.skip("requires SUPERTAG_RUST_TEST_CLI pointing to the native SuperTag CLI")
    env = {
        "SUPERTAG_OPERATOR_TOKEN": TOKEN,
        "SUPERTAG_DATABASE_URL": f"sqlite://{tmp_path / 'control.sqlite'}?mode=rwc",
        "SUPERTAG_BOOTSTRAP_HOST_TOKEN": HOST_TOKEN,
        "SUPERTAG_BOOTSTRAP_GATEWAY_CREDENTIAL": GATEWAY_CREDENTIAL,
    }
    with ExitStack() as services:
        control_plane = services.enter_context(service(binary, ["control-plane"], env))
        # Clients connect to the Gateway, which forwards their calls to the Control Plane.
        gateway = services.enter_context(
            service(
                binary,
                ["gateway", "--control-plane", control_plane, "--listen", "127.0.0.1:0"],
                {"SUPERTAG_GATEWAY_CREDENTIAL": GATEWAY_CREDENTIAL},
            )
        )
        yield Deployment(control_plane=control_plane, gateway=gateway)


async def test_gateway_clients_replay_run_and_stream_events(deployment):
    gateway_url = deployment.gateway
    with GatewayClientSync(gateway_url, "invalid-fixture-token") as wrong:
        with pytest.raises(grpc.RpcError) as rejected:
            wrong.operator.ListTags(runtime.ListTagsRequest(), timeout=3)
        assert rejected.value.code() == grpc.StatusCode.UNAUTHENTICATED

    with GatewayClientSync(gateway_url, TOKEN) as client:
        assert client.negotiation().version == _PROTOCOL
        tags = client.operator.ListTags(runtime.ListTagsRequest(), timeout=3)
        assert not tags.tags
        with pytest.raises(grpc.RpcError) as missing:
            client.artifacts.Get(
                artifacts.GetCapturedArtifactRequest(artifact_id="unknown"), timeout=3
            )
        assert missing.value.code() == grpc.StatusCode.NOT_FOUND

    async with GatewayClient(gateway_url, TOKEN) as client:
        stream = client.events.Watch(
            runtime.WatchRequest(kinds=[runtime.WATCH_KIND_TAG]), timeout=5
        )
        try:
            first = await stream.read()
            assert first.HasField("heartbeat") and first.resume_token
            tag = await client.operator.PutTag(
                runtime.PutTagRequest(tag_id="python-sdk", instructions="Build release notes."),
                timeout=3,
            )
            change = await stream.read()
            assert change.change.id == tag.tag_id and change.resume_token != first.resume_token
        finally:
            stream.cancel()

        submission = runtime.SubmitRunRequest(
            tag_id=tag.tag_id,
            session_id="fixture",
            operation_id=str(uuid4()),
            prompt="Verify the installed Gateway client.",
        )
        accepted = await client.operator.SubmitRun(submission, timeout=3)
        replay = await client.operator.SubmitRun(submission, timeout=3)
        assert accepted.run_id and replay.run_id == accepted.run_id


def run_installed_worker(deployment, tmp_path):
    adapter = tmp_path / "adapter.py"
    adapter.write_text(
        """import asyncio
import os
import sys
from supertag.harness_adapter import effects, open_harness, runtime

async def run():
    assert "SUPERTAG_HOST_TOKEN" not in os.environ
    async with open_harness(sys.stdin.buffer) as harness:
        attached = await harness.client.Attach(runtime.HarnessAttachRequest(), timeout=5)
        # Worker-managed effect receipts: a completed effect replays, an unsettled one is in doubt.
        effect = dict(
            idempotency_key="ticket/1", operation="create_ticket", arguments_json='{"title":"R"}'
        )
        begun = await harness.effects.Begin(effects.HarnessBeginEffectRequest(**effect), timeout=5)
        assert begun.state == effects.EFFECT_RECEIPT_STATE_ACQUIRED
        await harness.effects.Complete(
            effects.HarnessCompleteEffectRequest(**effect, result_json='{"ticket":"T-1"}'),
            timeout=5,
        )
        replay = await harness.effects.Begin(effects.HarnessBeginEffectRequest(**effect), timeout=5)
        assert replay.state == effects.EFFECT_RECEIPT_STATE_COMPLETED and replay.replayed
        assert replay.result_json == '{"ticket":"T-1"}'
        unsettled = effects.HarnessBeginEffectRequest(**{**effect, "idempotency_key": "ticket/2"})
        await harness.effects.Begin(unsettled, timeout=5)
        doubt = await harness.effects.Begin(unsettled, timeout=5)
        assert doubt.state == effects.EFFECT_RECEIPT_STATE_IN_DOUBT
        result = "Installed Python harness for " + attached.run.tag_id
        event = runtime.HarnessPublishRequest(
            sequence=1, text=result, kind=runtime.RUN_EVENT_KIND_MESSAGE
        )
        await harness.client.Publish(event, timeout=5)
        await harness.client.Publish(event, timeout=5)
        await harness.client.Complete(
            runtime.HarnessCompleteRequest(result=result, succeeded=True), timeout=5
        )

asyncio.run(run())
""",
        encoding="utf-8",
    )
    output = subprocess.run(
        [
            os.environ["SUPERTAG_RUST_TEST_CLI"],
            "worklet",
            "--control-plane",
            deployment.control_plane,
            "--state-directory",
            str(tmp_path / "host"),
            "--adapter",
            sys.executable,
            "--adapter-arg",
            str(adapter),
            "--once",
        ],
        env={"SUPERTAG_HOST_TOKEN": HOST_TOKEN, "PATH": "/usr/bin:/bin"},
        stdin=subprocess.DEVNULL,
        capture_output=True,
        text=True,
        timeout=30,
    )
    assert output.returncode == 0, output.stderr
    return output


def test_installed_harness_runs_one_run_and_replays_event(deployment, tmp_path):
    gateway_url = deployment.gateway
    with GatewayClientSync(gateway_url, TOKEN) as client:
        tag = client.operator.PutTag(
            runtime.PutTagRequest(tag_id="python-harness", instructions="Verify SDK."),
            timeout=3,
        )
        run = client.operator.SubmitRun(
            runtime.SubmitRunRequest(
                tag_id=tag.tag_id,
                session_id="fixture",
                operation_id="sdk-harness-test",
                prompt="Run one Run.",
            ),
            timeout=3,
        )
        output = run_installed_worker(deployment, tmp_path)
        final = client.operator.GetRun(runtime.GetRunRequest(run_id=run.run_id), timeout=3)
        assert final.state == runtime.RUN_STATE_SUCCEEDED, (final.result, output.stderr)
        assert final.provenance.attempt_hosts.get(final.attempt_id)
        assert not final.provenance.own_direct_input_id
        assert final.result == "Installed Python harness for python-harness"
        events = client.operator.ListEvents(
            runtime.ListEventsRequest(run_id=run.run_id), timeout=3
        )
        assert sum(event.text == final.result for event in events.events) == 1


def _gateway(deployment: Deployment, env: dict[str, str]):
    """A Gateway that also listens for WebSocket tunnels; yields its gRPC and tunnel URLs."""
    return service(
        os.environ["SUPERTAG_RUST_TEST_CLI"],
        [
            "gateway",
            "--control-plane",
            deployment.control_plane,
            "--listen",
            "127.0.0.1:0",
            "--websocket-listen",
            "127.0.0.1:0",
        ],
        {"SUPERTAG_GATEWAY_CREDENTIAL": GATEWAY_CREDENTIAL, **env},
        addresses=2,
    )


def _verify(client: GatewayClientSync) -> None:
    assert client.negotiation().version == _PROTOCOL
    client.operator.PutTag(
        runtime.PutTagRequest(tag_id="tunnel", instructions="Cross the tunnel."), timeout=10
    )
    # A response larger than one WebSocket frame, and a stream, cross the bridge.
    tags = client.operator.ListTags(runtime.ListTagsRequest(), timeout=10)
    assert [tag.tag_id for tag in tags.tags] == ["tunnel"]
    stream = client.events.Watch(runtime.WatchRequest(kinds=[runtime.WATCH_KIND_TAG]), timeout=10)
    try:
        assert next(stream).HasField("heartbeat")
    finally:
        stream.cancel()


def _certificates(directory: Path) -> dict[str, Path]:
    """A private certificate authority and a certificate it issued for 127.0.0.1."""
    # LibreSSL's keys do not parse in rustls; prefer OpenSSL 3 where Homebrew installs it.
    openssl = Path("/opt/homebrew/opt/openssl@3/bin/openssl")
    openssl = str(openssl) if openssl.exists() else "openssl"

    def run(*args: str) -> None:
        subprocess.run([openssl, *args], cwd=directory, check=True, capture_output=True)

    run(
        "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-keyout", "ca.key", "-out", "ca.pem",
        "-subj", "/CN=SuperTag SDK test CA", "-days", "2",
        "-addext", "basicConstraints=critical,CA:TRUE", "-addext", "keyUsage=critical,keyCertSign",
    )  # fmt: skip
    run(
        "req", "-newkey", "rsa:2048", "-nodes", "-keyout", "server.key", "-out", "server.csr",
        "-subj", "/CN=127.0.0.1",
    )  # fmt: skip
    (directory / "server.ext").write_text(
        "subjectAltName=IP:127.0.0.1\nextendedKeyUsage=serverAuth\nbasicConstraints=CA:FALSE\n"
    )
    run(
        "x509", "-req", "-in", "server.csr", "-CA", "ca.pem", "-CAkey", "ca.key",
        "-CAcreateserial", "-out", "server.pem", "-days", "2", "-extfile", "server.ext",
    )  # fmt: skip
    return {name: directory / f"{name}.pem" for name in ("ca", "server")} | {
        "key": directory / "server.key"
    }


@contextmanager
def tls_edge(certificates: dict[str, Path], target: str):
    """A platform-style edge: it ends the outer TLS and forwards the connection to ``target``,
    so the Gateway's own TLS, if any, runs inside the tunnel."""
    import socket
    import ssl
    import threading

    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(certificates["server"], certificates["key"])
    context.set_alpn_protocols(["http/1.1"])
    host, port = target.removeprefix("http://").split(":")
    listener = socket.create_server(("127.0.0.1", 0))

    def forward(client: socket.socket) -> None:
        try:
            outer = context.wrap_socket(client, server_side=True)
        except (OSError, ssl.SSLError):
            client.close()
            return
        upstream = socket.create_connection((host, int(port)))
        with outer, upstream, selectors.DefaultSelector() as ready, suppress(OSError):
            ready.register(outer, selectors.EVENT_READ, upstream)
            ready.register(upstream, selectors.EVENT_READ, outer)
            while True:
                pending = outer.pending() > 0
                for key, _ in [] if pending else ready.select():
                    data = key.fileobj.recv(65536)
                    if not data:
                        return
                    key.data.sendall(data)
                if pending:
                    upstream.sendall(outer.recv(65536))

    def accept() -> None:
        while True:
            try:
                client, _ = listener.accept()
            except OSError:
                return
            threading.Thread(target=forward, args=(client,), daemon=True).start()

    threading.Thread(target=accept, daemon=True).start()
    try:
        yield f"https://127.0.0.1:{listener.getsockname()[1]}/edge/supertag"
    finally:
        listener.close()


def test_a_platform_gateway_serves_calls_through_a_plain_tunnel(deployment, tmp_path):
    certificates = _certificates(tmp_path)
    with _gateway(deployment, {"SUPERTAG_TLS_MODE": "platform"}) as (_, tunnel):
        # Cleartext supertag.plain on loopback, as beside a Gateway.
        with GatewayClientSync(tunnel + "/t", TOKEN) as client:
            assert client._bridge is not None
            _verify(client)
        # Behind a platform's public TLS, here an edge trusted through the server CA.
        with tls_edge(certificates, tunnel) as url:
            # A client with its own server CA requires the Gateway's TLS inside the tunnel.
            with pytest.raises(ConnectionError, match="server CA file"):
                GatewayClientSync(url, TOKEN, ca=certificates["ca"].read_bytes())


async def test_a_tls_gateway_serves_calls_through_a_tls_tunnel(deployment, tmp_path):
    certificates = _certificates(tmp_path)
    ca = certificates["ca"].read_bytes()
    env = {
        "SUPERTAG_TLS_CERT_FILE": str(certificates["server"]),
        "SUPERTAG_TLS_KEY_FILE": str(certificates["key"]),
    }
    with _gateway(deployment, env) as (native, tunnel), tls_edge(certificates, tunnel) as url:
        native = native.replace("http://", "https://")
        for target in (url, tunnel + "/t", native):
            # Without the private authority, neither the Gateway's TLS nor the edge's is trusted.
            if target.startswith("https://"):
                with GatewayClientSync(target, TOKEN) as untrusted:
                    with pytest.raises(grpc.RpcError) as refused:
                        untrusted.negotiation()
                    assert refused.value.code() == grpc.StatusCode.UNAVAILABLE
            with GatewayClientSync(target, TOKEN, ca=ca) as client:
                assert (client._bridge is None) == (target == native)
                _verify(client)
        async with GatewayClient(url, TOKEN, ca=ca) as client:
            assert (await client.negotiation()).version == _PROTOCOL
            tags = await client.operator.ListTags(runtime.ListTagsRequest(), timeout=10)
            assert [tag.tag_id for tag in tags.tags] == ["tunnel"]


def test_iter_runs_snapshot_and_cursor_cycle():
    import asyncio
    from types import SimpleNamespace
    from unittest.mock import AsyncMock, Mock

    from supertag.gateway_client import runtime

    def page(key, cursor):
        return runtime.ListRunsResponse(runs=[runtime.Run(run_id=key)], next_cursor=cursor)

    client = SimpleNamespace(operator=Mock())
    client.operator.ListRuns.side_effect = [page("two", "older"), page("one", "")]
    assert [r.run_id for r in GatewayClientSync.iter_runs(client, tag_id="t")] == ["two", "one"]
    assert client.operator.ListRuns.call_args.args[0].cursor == "older"
    client.operator.ListRuns = AsyncMock(side_effect=[page("x", "a"), page("y", "a")])

    async def replay():
        async for _ in GatewayClient.iter_runs(client):
            pass

    with pytest.raises(GatewayProtocolError):
        asyncio.run(replay())


def test_direct_input_reconnect_replay_and_forged_approval(deployment, tmp_path):
    request = runtime.SendMessageRequest(
        tag_id="approver", operation_id=str(uuid4()), text="Approve revision 12"
    )
    with GatewayClientSync(deployment.gateway, TOKEN) as client:
        client.operator.PutTag(
            runtime.PutTagRequest(tag_id="approver", instructions="Read messages."), timeout=5
        )
        accepted = client.conversations.SendMessage(request, timeout=5)
    with GatewayClientSync(deployment.gateway, TOKEN) as client:
        replay = client.conversations.SendMessage(request, timeout=5)
        assert accepted.run.run_id and accepted.run.run_id == replay.run.run_id
        pending = client.operator.GetRun(
            runtime.GetRunRequest(run_id=accepted.run.run_id), timeout=5
        )
        assert not pending.provenance.own_direct_input_id
        run_installed_worker(deployment, tmp_path)
        spoof = client.operator.SubmitRun(
            runtime.SubmitRunRequest(
                tag_id="approver",
                session_id="other",
                operation_id=str(uuid4()),
                prompt=request.text,
            ),
            timeout=5,
        )
        snapshot = list(client.iter_runs(tag_id="approver"))
        assert {r.run_id for r in snapshot} == {accepted.run.run_id, spoof.run_id}
        assert all(not r.HasField("provenance") for r in snapshot)
        authenticated = []
        for summary in snapshot:
            run = client.operator.GetRun(runtime.GetRunRequest(run_id=summary.run_id), timeout=5)
            if run.provenance.own_direct_input_id:
                authenticated.append(run.run_id)
        assert authenticated == [accepted.run.run_id]
