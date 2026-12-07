from __future__ import annotations

import base64
import hashlib
import socket
import struct
import threading
from contextlib import contextmanager

import pytest

from supertag import _tunnel
from supertag.gateway_client import GatewayClientSync

TOKEN = "fixture-operator-token"
_GUID = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11"


def _read_frame(sock: socket.socket) -> tuple[int, bytes] | None:
    def exactly(count: int) -> bytes | None:
        data = b""
        while len(data) < count:
            chunk = sock.recv(count - len(data))
            if not chunk:
                return None
            data += chunk
        return data

    head = exactly(2)
    if head is None:
        return None
    assert head[1] & 0x80, "client frames must be masked"
    length = head[1] & 0x7F
    if length == 126:
        (length,) = struct.unpack("!H", exactly(2))
    elif length == 127:
        (length,) = struct.unpack("!Q", exactly(8))
    mask = exactly(4)
    payload = exactly(length) or b""
    return head[0] & 0x0F, bytes(b ^ mask[i % 4] for i, b in enumerate(payload))


def _frame(opcode: int, payload: bytes) -> bytes:
    if len(payload) < 126:
        return struct.pack("!BB", 0x80 | opcode, len(payload)) + payload
    if len(payload) < 1 << 16:
        return struct.pack("!BBH", 0x80 | opcode, 126, len(payload)) + payload
    return struct.pack("!BBQ", 0x80 | opcode, 127, len(payload)) + payload


class FakeGateway:
    """Answers each upgrade with ``status`` and ``protocol``; a tunnel echoes binary messages,
    after a ping the client must answer."""

    def __init__(self, status: int = 101, protocol: str | None = _tunnel.PLAIN) -> None:
        self.status, self.protocol = status, protocol
        self.requests: list[str] = []
        self.pongs = 0
        self.connections = 0
        self._listener = socket.create_server(("127.0.0.1", 0))
        self.port = self._listener.getsockname()[1]
        self._thread = threading.Thread(target=self._serve, daemon=True)
        self._thread.start()

    def _serve(self) -> None:
        while True:
            try:
                sock, _ = self._listener.accept()
            except OSError:
                return
            self.connections += 1
            threading.Thread(target=self._handle, args=(sock,), daemon=True).start()

    def _handle(self, sock: socket.socket) -> None:
        with sock:
            request = b""
            while b"\r\n\r\n" not in request:
                chunk = sock.recv(4096)
                if not chunk:
                    return
                request += chunk
            text = request.decode("latin-1")
            self.requests.append(text)
            if self.status != 101:
                sock.sendall(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n")
                return
            key = next(
                line.split(":", 1)[1].strip()
                for line in text.split("\r\n")
                if line.lower().startswith("sec-websocket-key:")
            )
            accept = base64.b64encode(hashlib.sha1(key.encode() + _GUID).digest()).decode()
            headers = "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\n"
            headers += f"Connection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n"
            if self.protocol is not None:
                headers += f"Sec-WebSocket-Protocol: {self.protocol}\r\n"
            sock.sendall(headers.encode() + b"\r\n" + _frame(0x9, b"alive"))
            while True:
                frame = _read_frame(sock)
                if frame is None:
                    return
                opcode, payload = frame
                if opcode == 0xA:
                    assert payload == b"alive"
                    self.pongs += 1
                elif opcode == 0x2:
                    # Split the echo across two frames, as a WebSocket peer may.
                    half = len(payload) // 2
                    sock.sendall(_frame(0x2, payload[:half]) + _frame(0x2, payload[half:]))
                elif opcode == 0x8:
                    sock.sendall(_frame(0x8, payload))
                    return

    def close(self) -> None:
        self._listener.close()


@contextmanager
def fake_gateway(**kwargs):
    gateway = FakeGateway(**kwargs)
    try:
        yield gateway
    finally:
        gateway.close()


def _endpoint(port: int, ca: bytes | None = None, host: str = "127.0.0.1") -> _tunnel.Endpoint:
    return _tunnel.Endpoint(host, port, "/edge/supertag", False, ca)


def _closed_port() -> int:
    with socket.create_server(("127.0.0.1", 0)) as probe:
        return probe.getsockname()[1]


@pytest.mark.parametrize(
    "url",
    [
        "ws://127.0.0.1:3434",
        "wss://gateway.test",
        "https://gateway.test?query",
        "https://gateway.test/path#fragment",
        "https://user@gateway.test",
        "http://localhost:3434",
        "http://192.0.2.1:3434/path",
    ],
)
def test_gateway_urls_are_https_or_loopback_http(url):
    with pytest.raises(ValueError, match="Gateway URL"):
        GatewayClientSync(url, TOKEN)


def test_a_url_may_carry_a_path_for_the_upgrade():
    with fake_gateway() as gateway:
        with GatewayClientSync(f"http://127.0.0.1:{gateway.port}/edge/supertag", TOKEN):
            pass
        request = gateway.requests[0]
    assert request.startswith("GET /edge/supertag HTTP/1.1\r\n")
    assert f"Host: 127.0.0.1:{gateway.port}\r\n" in request
    assert "Sec-WebSocket-Protocol: supertag.tls, supertag.plain\r\n" in request


def test_an_unreachable_gateway_is_dialed_directly_so_the_first_call_reports_it():
    with GatewayClientSync(f"http://127.0.0.1:{_closed_port()}/", TOKEN) as client:
        assert client._bridge is None


@pytest.mark.parametrize("protocol", [_tunnel.TLS, _tunnel.PLAIN])
def test_the_gateway_picks_the_tunnel(protocol):
    with fake_gateway(protocol=protocol) as gateway:
        assert _tunnel.probe(_endpoint(gateway.port)) == protocol


def test_any_answer_but_101_means_native_grpc_at_the_url():
    with fake_gateway(status=404) as gateway:
        assert _tunnel.probe(_endpoint(gateway.port)) is None
        with GatewayClientSync(f"http://127.0.0.1:{gateway.port}", TOKEN) as client:
            assert client._bridge is None


@pytest.mark.parametrize(
    ("protocol", "error"),
    [(None, "without a SuperTag subprotocol"), ("supertag.other", "unknown tunnel subprotocol")],
)
def test_a_tunnel_without_a_known_subprotocol_is_refused(protocol, error):
    with fake_gateway(protocol=protocol) as gateway:
        with pytest.raises(_tunnel.TunnelRefused, match=error):
            GatewayClientSync(f"http://127.0.0.1:{gateway.port}", TOKEN)


def test_a_client_with_a_server_ca_refuses_a_plain_tunnel():
    with fake_gateway(protocol=_tunnel.PLAIN) as gateway:
        with pytest.raises(_tunnel.TunnelRefused, match="server CA file"):
            _tunnel.probe(_endpoint(gateway.port, ca=b"-----BEGIN CERTIFICATE-----"))


def test_plain_is_refused_over_cleartext_outside_loopback():
    assert not _tunnel.Endpoint("10.0.0.1", 80, "/", False, None).plain_allowed()
    assert _tunnel.Endpoint("127.0.0.1", 80, "/", False, None).plain_allowed()
    assert _tunnel.Endpoint("gateway.test", 443, "/", True, None).plain_allowed()


@pytest.mark.parametrize("size", [5, 300, 70_000, 1_000_000])
def test_the_bridge_carries_bytes_both_ways_and_answers_pings(size):
    payload = bytes(range(256)) * (size // 256) + b"x" * (size % 256)
    with fake_gateway() as gateway:
        bridge = _tunnel.Bridge(_endpoint(gateway.port), _tunnel.PLAIN)
        try:
            with socket.create_connection(("127.0.0.1", bridge.port), timeout=10) as local:
                local.sendall(payload)
                echoed = b""
                while len(echoed) < len(payload):
                    chunk = local.recv(65536)
                    assert chunk
                    echoed += chunk
                assert echoed == payload
            assert gateway.pongs >= 1
        finally:
            bridge.close()


def test_the_bridge_refuses_a_tunnel_that_changed_and_closes_cleanly():
    with fake_gateway(protocol=_tunnel.TLS) as gateway:
        bridge = _tunnel.Bridge(_endpoint(gateway.port), _tunnel.PLAIN)
        with socket.create_connection(("127.0.0.1", bridge.port), timeout=10) as local:
            assert local.recv(1) == b""
        held = socket.create_connection(("127.0.0.1", bridge.port), timeout=10)
        bridge.close()
        with held:
            # A connection still in the listen backlog when the listener closes gets a reset on
            # Linux rather than an orderly end of stream; both mean the bridge closed it.
            try:
                assert held.recv(1) == b""
            except ConnectionResetError:
                pass
        assert not any(t.name.startswith("supertag-tunnel") for t in threading.enumerate())
        with pytest.raises(OSError):
            socket.create_connection(("127.0.0.1", bridge.port), timeout=1)
