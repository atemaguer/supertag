"""Operator clients for the SuperTag Gateway's gRPC API."""

from __future__ import annotations

import asyncio
import re
import threading
from ipaddress import ip_address
from typing import Any, NamedTuple
from urllib.parse import urlsplit

try:
    import grpc
except ImportError as error:
    raise ImportError(
        "The Gateway client needs the runtime extra: pip install 'supertag[runtime]'"
    ) from error

from . import _tunnel
from ._runtime_v2 import artifact_pb2 as artifacts
from ._runtime_v2 import (
    artifact_pb2_grpc,
    negotiation_pb2,
    negotiation_pb2_grpc,
    policy_pb2_grpc,
    runtime_pb2_grpc,
    workspace_landings_pb2_grpc,
    workspaces_pb2_grpc,
)
from ._runtime_v2 import policy_pb2 as policy
from ._runtime_v2 import runtime_pb2 as runtime
from ._runtime_v2 import workspace_landings_pb2 as workspace_landings
from ._runtime_v2 import workspaces_pb2 as workspaces

__all__ = [
    "GatewayClient",
    "GatewayClientSync",
    "GatewayProtocolError",
    "Negotiation",
    "ProtocolMinorError",
    "artifacts",
    "policy",
    "runtime",
    "workspace_landings",
    "workspaces",
]

_MAX_MESSAGE_BYTES = 1024 * 1024
_CHANNEL_OPTIONS = (
    ("grpc.max_receive_message_length", _MAX_MESSAGE_BYTES),
    ("grpc.max_send_message_length", _MAX_MESSAGE_BYTES),
)


_URL_ERROR = (
    "Gateway URL must be https://, or http:// on a loopback IP address, with an optional path"
)


class _Connection(NamedTuple):
    target: str
    transport: grpc.ChannelCredentials
    credentials: grpc.ChannelCredentials
    options: tuple
    bridge: _tunnel.Bridge | None


def _connection(url: str, token: str, *, ca: bytes | None, identity: tuple[bytes, bytes] | None):
    if not re.fullmatch(r"https?://[^/?#@\\\s]+(?:/[^?#\\\s]*)?", url):
        raise ValueError(_URL_ERROR)
    try:
        parts = urlsplit(url)
        host, port = parts.hostname, parts.port
    except ValueError:
        raise ValueError(_URL_ERROR) from None
    if (
        host is None
        or port == 0
        or not re.fullmatch(r"(?:\[[0-9a-fA-F:.]+\]|[^:\[\]]+)(?::[0-9]{1,5})?", parts.netloc)
    ):
        raise ValueError(_URL_ERROR)
    if len(token) > 512 or not re.fullmatch(r"[A-Za-z0-9._~+/\-]+=*", token):
        raise ValueError("Invalid operator token")
    secure = parts.scheme == "https"
    if not secure:
        try:
            loopback = "%" not in host and ip_address(host).is_loopback
        except ValueError:
            loopback = False
        if not loopback:
            raise ValueError("Cleartext Gateway URL must use a loopback IP address")

    address = f"[{host}]" if ":" in host else host.encode("idna").decode("ascii")
    if ":" not in host and not re.fullmatch(r"[A-Za-z0-9._-]+", address):
        raise ValueError("Gateway URL has an invalid host")
    port = port or (443 if secure else 80)
    authority = f"{address}:{port}"
    cert, key = identity if identity is not None else (None, None)
    endpoint = _tunnel.Endpoint(host, port, parts.path, secure, ca)
    # The upgrade decides, once per client, whether grpcio reaches the Gateway through a tunnel.
    subprotocol = _tunnel.probe(endpoint)
    options = _CHANNEL_OPTIONS
    bridge = None
    if subprotocol is None:
        target = authority
        if not secure:
            options += (("grpc.enable_http_proxy", 0),)
    else:
        bridge = _tunnel.Bridge(endpoint, subprotocol)
        target = f"127.0.0.1:{bridge.port}"
        options += (("grpc.enable_http_proxy", 0), ("grpc.default_authority", authority))
    if subprotocol == _tunnel.TLS or (subprotocol is None and secure):
        # Inside a supertag.tls tunnel, grpcio's TLS checks the Gateway's name, not the bridge's.
        transport = grpc.ssl_channel_credentials(ca, private_key=key, certificate_chain=cert)
        if bridge is not None:
            options += (("grpc.ssl_target_name_override", host),)
    else:
        transport = grpc.local_channel_credentials()
    credentials = grpc.composite_channel_credentials(
        transport, grpc.access_token_call_credentials(token)
    )
    return _Connection(target, transport, credentials, options, bridge)


# Every call names the protocol major this client negotiated with the Gateway, which
# refuses a call without it.
_PROTOCOL_HEADER = "x-supertag-protocol"
_PROTOCOL_VERSIONS = (8,)
# This client's minor of its newest major: the additions to the protocol since it began.
_PROTOCOL_MINOR = 8
_BUILD_VERSION = "supertag-python"
_NEGOTIATION_TIMEOUT = 5.0


class GatewayProtocolError(RuntimeError):
    """The Gateway runs an incompatible SuperTag release or refused this client's role."""


class ProtocolMinorError(GatewayProtocolError):
    """A call needs a newer protocol minor than this client and the Gateway agreed. Retrying
    cannot help: the message names both versions, both releases, and which side to upgrade."""


class Negotiation(NamedTuple):
    """What this client and the Gateway agreed while negotiating."""

    major: int
    """The protocol major every call names."""
    minor: int
    """The minor both sides may use: the lower of this client's and the Gateway's."""
    gateway_minor: int
    """The Gateway's own minor; 0 for a release before minors existed."""
    gateway_build: str
    """The Gateway's SuperTag release, such as ``0.3.17``."""
    endpoint: str
    """The Gateway URL this client was given."""

    @property
    def version(self) -> str:
        """The agreed version, such as ``8.1``."""
        return f"{self.major}.{self.minor}"

    def require_minor(self, minor: int, what: str = "this call") -> None:
        """Raises ProtocolMinorError unless both sides speak ``minor`` of the agreed major.
        ``what`` names the caller in the error, such as ``"this command"``. Check it before a
        call an older Gateway would answer UNIMPLEMENTED, or before relying on a field it would
        ignore."""
        if self.minor >= minor:
            return
        old_client, old_gateway = _PROTOCOL_MINOR < minor, self.gateway_minor < minor
        if old_client and old_gateway:
            fix = "Upgrade both."
        elif old_client:
            fix = "Upgrade this client."
        else:
            fix = "Upgrade the Gateway."
        raise ProtocolMinorError(
            f"This client ({_BUILD_VERSION}) speaks SuperTag protocol "
            f"{self.major}.{_PROTOCOL_MINOR}, but the Gateway at {self.endpoint} runs SuperTag "
            f"{self.gateway_build} (protocol {self.major}.{self.gateway_minor}), and {what} "
            f"needs protocol {self.major}.{minor}. {fix}"
        )


def _negotiation_request() -> negotiation_pb2.NegotiateProtocolRequest:
    return negotiation_pb2.NegotiateProtocolRequest(
        role=negotiation_pb2.SERVICE_ROLE_CLIENT,
        protocol_versions=_PROTOCOL_VERSIONS,
        build_version=_BUILD_VERSION,
        protocol_minor=_PROTOCOL_MINOR,
    )


def _printable(build: str) -> str:
    """Up to 64 visible ASCII characters of a peer's release, as the Rust client keeps them."""
    kept = "".join(c for c in build if " " < c < "\x7f")[:64]
    return kept or "unknown"


def _refusal(error: grpc.RpcError) -> Exception:
    code, details = error.code(), error.details() or ""
    if code == grpc.StatusCode.UNIMPLEMENTED:
        return GatewayProtocolError(
            "incompatible SuperTag protocol: the Gateway does not offer SuperTag protocol "
            "negotiation"
        )
    if code in (
        grpc.StatusCode.FAILED_PRECONDITION,
        grpc.StatusCode.PERMISSION_DENIED,
        grpc.StatusCode.INVALID_ARGUMENT,
    ):
        return GatewayProtocolError(f"the SuperTag Gateway refused this operator client: {details}")
    return error


def _protocol_refusal(code: grpc.StatusCode | None, details: str | None) -> bool:
    """A Gateway replaced by another release refuses the version this client holds."""
    details = details or ""
    return code == grpc.StatusCode.FAILED_PRECONDITION and (
        details.startswith("incompatible SuperTag protocol")
        or "did not negotiate a protocol version" in details
    )


def _selected(answer: negotiation_pb2.NegotiateProtocolResponse, endpoint: str) -> Negotiation:
    if answer.role != negotiation_pb2.SERVICE_ROLE_GATEWAY:
        raise GatewayProtocolError(
            "this operator client expected a SuperTag Gateway but reached another service"
        )
    version = answer.protocol_version
    if version not in _PROTOCOL_VERSIONS or version not in answer.protocol_versions:
        raise GatewayProtocolError(
            "incompatible SuperTag protocol: the Gateway selected protocol "
            f"{version}; run the same SuperTag release on the Gateway and this client"
        )
    # A Gateway from a release before minors existed omits its minor, which reads as 0.
    return Negotiation(
        major=version,
        minor=min(_PROTOCOL_MINOR, answer.protocol_minor),
        gateway_minor=answer.protocol_minor,
        gateway_build=_printable(answer.build_version),
        endpoint=endpoint.rstrip("/"),
    )


class _CallDetails(NamedTuple):
    method: str
    timeout: float | None
    metadata: Any
    credentials: Any
    wait_for_ready: Any
    compression: Any


class _SyncNegotiation(
    grpc.UnaryUnaryClientInterceptor,
    grpc.UnaryStreamClientInterceptor,
    grpc.StreamUnaryClientInterceptor,
    grpc.StreamStreamClientInterceptor,
):
    """Negotiates before the first call, over a channel without call credentials."""

    def __init__(self, url: str, target: str, transport: grpc.ChannelCredentials, options) -> None:
        self._url, self._target, self._transport, self._options = url, target, transport, options
        self._lock = threading.Lock()
        self._version: Negotiation | None = None

    def negotiated(self) -> Negotiation:
        with self._lock:
            if self._version is None:
                with grpc.secure_channel(self._target, self._transport, self._options) as channel:
                    stub = negotiation_pb2_grpc.ProtocolNegotiationStub(channel)
                    try:
                        answer = stub.Negotiate(
                            _negotiation_request(), timeout=_NEGOTIATION_TIMEOUT
                        )
                    except grpc.RpcError as error:
                        raise _refusal(error) from None
                self._version = _selected(answer, self._url)
            return self._version

    def _details(self, details):
        metadata = [*(details.metadata or ()), (_PROTOCOL_HEADER, str(self.negotiated().major))]
        return _CallDetails(
            details.method,
            details.timeout,
            metadata,
            details.credentials,
            getattr(details, "wait_for_ready", None),
            getattr(details, "compression", None),
        )

    def _forget(self, call) -> None:
        if _protocol_refusal(call.code(), call.details()):
            with self._lock:
                self._version = None

    def _watched(self, call):
        # The next call negotiates again after a protocol refusal.
        call.add_done_callback(self._forget)
        return call

    def intercept_unary_unary(self, continuation, details, request):
        return self._watched(continuation(self._details(details), request))

    def intercept_unary_stream(self, continuation, details, request):
        return self._watched(continuation(self._details(details), request))

    def intercept_stream_unary(self, continuation, details, requests):
        return self._watched(continuation(self._details(details), requests))

    def intercept_stream_stream(self, continuation, details, requests):
        return self._watched(continuation(self._details(details), requests))


class _AsyncNegotiation:
    """The async counterpart of _SyncNegotiation, for grpc.aio channels."""

    def __init__(self, url: str, target: str, transport: grpc.ChannelCredentials, options) -> None:
        self._url, self._target, self._transport, self._options = url, target, transport, options
        self._lock: asyncio.Lock | None = None
        self._version: Negotiation | None = None

    async def negotiated(self) -> Negotiation:
        if self._lock is None:
            self._lock = asyncio.Lock()
        async with self._lock:
            if self._version is None:
                async with grpc.aio.secure_channel(
                    self._target, self._transport, self._options
                ) as channel:
                    stub = negotiation_pb2_grpc.ProtocolNegotiationStub(channel)
                    try:
                        answer = await stub.Negotiate(
                            _negotiation_request(), timeout=_NEGOTIATION_TIMEOUT
                        )
                    except grpc.RpcError as error:
                        raise _refusal(error) from None
                self._version = _selected(answer, self._url)
            return self._version

    def forget(self) -> None:
        self._version = None

    async def settled(self, call):
        """Awaits a unary response so a protocol refusal is seen before the caller retries."""
        try:
            await call
        except grpc.aio.AioRpcError as error:
            if _protocol_refusal(error.code(), error.details()):
                self.forget()
        return call

    def watched(self, call):
        """Forgets the held version once a streaming call ends in a protocol refusal."""

        def done(finished) -> None:
            async def check() -> None:
                if _protocol_refusal(await finished.code(), await finished.details()):
                    self.forget()

            if not finished.cancelled():
                asyncio.ensure_future(check())

        call.add_done_callback(done)
        return call

    async def details(self, details):
        metadata = grpc.aio.Metadata(*(details.metadata or ()))
        metadata.add(_PROTOCOL_HEADER, str((await self.negotiated()).major))
        return grpc.aio.ClientCallDetails(
            details.method,
            details.timeout,
            metadata,
            details.credentials,
            details.wait_for_ready,
        )


class _AsyncUnaryUnary(grpc.aio.UnaryUnaryClientInterceptor):
    def __init__(self, negotiation: _AsyncNegotiation) -> None:
        self._negotiation = negotiation

    async def intercept_unary_unary(self, continuation, details, request):
        call = await continuation(await self._negotiation.details(details), request)
        return await self._negotiation.settled(call)


class _AsyncUnaryStream(grpc.aio.UnaryStreamClientInterceptor):
    def __init__(self, negotiation: _AsyncNegotiation) -> None:
        self._negotiation = negotiation

    async def intercept_unary_stream(self, continuation, details, request):
        call = await continuation(await self._negotiation.details(details), request)
        return self._negotiation.watched(call)


class _AsyncStreamUnary(grpc.aio.StreamUnaryClientInterceptor):
    def __init__(self, negotiation: _AsyncNegotiation) -> None:
        self._negotiation = negotiation

    async def intercept_stream_unary(self, continuation, details, requests):
        call = await continuation(await self._negotiation.details(details), requests)
        return self._negotiation.watched(call)


class _AsyncStreamStream(grpc.aio.StreamStreamClientInterceptor):
    def __init__(self, negotiation: _AsyncNegotiation) -> None:
        self._negotiation = negotiation

    async def intercept_stream_stream(self, continuation, details, requests):
        call = await continuation(await self._negotiation.details(details), requests)
        return self._negotiation.watched(call)


class _Services:
    def __init__(self, channel: grpc.Channel | grpc.aio.Channel) -> None:
        self.operator = runtime_pb2_grpc.OperatorStub(channel)
        self.conversations = runtime_pb2_grpc.ConversationsStub(channel)
        self.events = runtime_pb2_grpc.OperatorEventsStub(channel)
        self.objectives = runtime_pb2_grpc.ObjectivesStub(channel)
        self.inbox = runtime_pb2_grpc.InboxStub(channel)
        self.work_sessions = runtime_pb2_grpc.WorkSessionsStub(channel)
        self.teams = runtime_pb2_grpc.TeamsStub(channel)
        self.mailbox = runtime_pb2_grpc.MailboxStub(channel)
        self.live_inputs = runtime_pb2_grpc.LiveInputsStub(channel)
        self.policy = policy_pb2_grpc.PolicyCatalogStub(channel)
        self.manifest_relationships = runtime_pb2_grpc.ManifestRelationshipsStub(channel)
        self.surfaces = policy_pb2_grpc.SurfacePolicyCatalogStub(channel)
        self.workspaces = workspaces_pb2_grpc.WorkspacesStub(channel)
        self.workspace_credentials = workspaces_pb2_grpc.WorkspaceCredentialsStub(channel)
        self.workspace_landings = workspace_landings_pb2_grpc.WorkspaceLandingsStub(channel)
        self.artifacts = artifact_pb2_grpc.ArtifactCatalogStub(channel)
        self.volumes = artifact_pb2_grpc.ArtifactVolumesStub(channel)


class GatewayClient(_Services):
    """Async Gateway client. Create it in the event loop that will use it.

    ``url`` is the Gateway's ``https://`` URL, or an ``http://`` URL on a loopback IP address,
    with an optional path. Creating the client sends one WebSocket upgrade to it: when the
    Gateway answers with a tunnel, calls go through it, carried by a thread on a loopback port;
    otherwise they go to the URL as native gRPC. Pass a PEM CA for private TLS, which also
    refuses a tunnel without the Gateway's own TLS inside, and a (PEM certificate chain, PEM
    key) tuple for mutual TLS. The first call negotiates the SuperTag protocol version and
    raises GatewayProtocolError for a Gateway from another release.
    """

    def __init__(
        self,
        url: str,
        token: str,
        *,
        ca: bytes | None = None,
        identity: tuple[bytes, bytes] | None = None,
    ) -> None:
        connection = _connection(url, token, ca=ca, identity=identity)
        self._bridge = connection.bridge
        negotiation = _AsyncNegotiation(
            url, connection.target, connection.transport, connection.options
        )
        self._negotiation = negotiation
        self._channel = grpc.aio.secure_channel(
            connection.target,
            connection.credentials,
            connection.options,
            interceptors=[
                _AsyncUnaryUnary(negotiation),
                _AsyncUnaryStream(negotiation),
                _AsyncStreamUnary(negotiation),
                _AsyncStreamStream(negotiation),
            ],
        )
        super().__init__(self._channel)

    async def negotiation(self) -> Negotiation:
        """Negotiates now, without credentials, and returns what this client and the Gateway
        agreed. Calls negotiate on their own."""
        return await self._negotiation.negotiated()

    async def close(self) -> None:
        await self._channel.close()
        if self._bridge is not None:
            await asyncio.to_thread(self._bridge.close)

    async def __aenter__(self) -> GatewayClient:
        return self

    async def __aexit__(self, exc_type, exc, traceback) -> None:
        await self.close()


class GatewayClientSync(_Services):
    """Blocking Gateway client with the same services, TLS options, and protocol
    negotiation as GatewayClient."""

    def __init__(
        self,
        url: str,
        token: str,
        *,
        ca: bytes | None = None,
        identity: tuple[bytes, bytes] | None = None,
    ) -> None:
        connection = _connection(url, token, ca=ca, identity=identity)
        self._bridge = connection.bridge
        self._channel = grpc.secure_channel(
            connection.target, connection.credentials, connection.options
        )
        self._negotiation = _SyncNegotiation(
            url, connection.target, connection.transport, connection.options
        )
        super().__init__(grpc.intercept_channel(self._channel, self._negotiation))

    def negotiation(self) -> Negotiation:
        """Negotiates now, without credentials, and returns what this client and the Gateway
        agreed. Calls negotiate on their own."""
        return self._negotiation.negotiated()

    def close(self) -> None:
        self._channel.close()
        if self._bridge is not None:
            self._bridge.close()

    def __enter__(self) -> GatewayClientSync:
        return self

    def __exit__(self, exc_type, exc, traceback) -> None:
        self.close()
