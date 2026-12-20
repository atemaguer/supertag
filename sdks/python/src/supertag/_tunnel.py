"""The WebSocket tunnel to a SuperTag Gateway, for grpcio, which cannot dial a custom socket.

A client first sends one HTTP/1.1 WebSocket upgrade to the Gateway URL, offering the
subprotocols ``supertag.tls`` and ``supertag.plain``. A ``101 Switching Protocols`` answer makes
the connection a tunnel: with ``supertag.tls`` the Gateway's own TLS runs inside it, and with
``supertag.plain`` gRPC runs directly inside it, protected by the platform's public TLS in front
of the Gateway. Any other answer means the URL serves gRPC itself.

grpcio reaches a tunnel through a :class:`Bridge`: a thread listening on an ephemeral
``127.0.0.1`` port that opens a new tunnel for each connection grpcio makes and copies bytes
both ways. The Rust transport (``core/crates/transport``) is the reference for these rules.
"""

from __future__ import annotations

import base64
import hashlib
import os
import selectors
import socket
import ssl
import struct
import threading
from ipaddress import ip_address
from urllib.parse import quote

TLS = "supertag.tls"
PLAIN = "supertag.plain"

# How long opening the TCP connection may take, as in the Rust transport.
CONNECT_TIMEOUT = 5.0
# How long the WebSocket upgrade may take: a platform may hold it while it starts a container.
UPGRADE_TIMEOUT = 30.0
_GUID = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
_MAX_HEADER_BYTES = 16 * 1024
_MAX_FRAME_BYTES = 16 * 1024 * 1024
_CHUNK = 64 * 1024


class TunnelRefused(ConnectionError):
    """The Gateway answered the upgrade with a tunnel this client must not use."""


class Endpoint:
    """Where a tunnel goes: the URL's host, port, and path, and the TLS a platform edge ends."""

    def __init__(self, host: str, port: int, path: str, secure: bool, ca: bytes | None) -> None:
        self.host, self.port, self.path, self.secure = host, port, path or "/", secure
        self.ca = ca

    def outer_tls(self) -> ssl.SSLContext:
        """The system roots plus any server CA, offering only HTTP/1.1, as the Rust client."""
        context = ssl.create_default_context()
        if self.ca is not None:
            context.load_verify_locations(cadata=self.ca.decode("ascii"))
        context.set_alpn_protocols(["http/1.1"])
        return context

    def plain_allowed(self) -> bool:
        """A client with its own server CA requires the Gateway's TLS inside the tunnel, and
        cleartext carries ``supertag.plain`` only on loopback."""
        return self.ca is None and (self.secure or _loopback(self.host))


def _loopback(host: str) -> bool:
    try:
        return ip_address(host).is_loopback
    except ValueError:
        return False


class Tunnel:
    """One open tunnel: a WebSocket on ``sock`` whose binary messages carry one byte stream."""

    def __init__(self, sock: socket.socket, subprotocol: str, buffered: bytes) -> None:
        self.sock, self.subprotocol, self._buffer = sock, subprotocol, bytearray(buffered)
        self.closed = False

    # Reading: returns stream bytes, b"" for control frames, or None at the end.

    def _fill(self) -> bool:
        data = self.sock.recv(_CHUNK)
        if not data:
            return False
        self._buffer += data
        return True

    def pending(self) -> bool:
        """Whether a read need not wait on the socket: a whole frame is buffered, or TLS
        holds decrypted bytes the socket no longer signals."""
        return self._frame_size() is not None or (
            isinstance(self.sock, ssl.SSLSocket) and self.sock.pending() > 0
        )

    def read(self) -> bytes | None:
        """Reads at most once from the socket; returns a frame's stream bytes, ``b""`` for a
        control frame or a frame not yet whole, or ``None`` once the Gateway closed the tunnel."""
        frame = self._frame()
        if frame is None:
            if not self._fill():
                return None
            frame = self._frame()
            if frame is None:
                return b""
        opcode, payload = frame
        if opcode in (0x0, 0x2):
            return payload
        if opcode == 0x9:
            self.send(payload, opcode=0xA)
            return b""
        if opcode == 0xA:
            return b""
        if opcode == 0x8:
            if not self.closed:
                self.close()
            return None
        raise ConnectionError("the Gateway sent a WebSocket message that does not carry gRPC")

    def _frame_size(self) -> tuple[int, int] | None:
        """The header and payload length of the first buffered frame, once it is whole."""
        buffer = self._buffer
        if len(buffer) < 2:
            return None
        length, offset = buffer[1] & 0x7F, 2
        if buffer[1] & 0x80:
            raise ConnectionError("the Gateway sent a masked WebSocket frame")
        if length == 126:
            if len(buffer) < 4:
                return None
            (length,), offset = struct.unpack_from("!H", buffer, 2), 4
        elif length == 127:
            if len(buffer) < 10:
                return None
            (length,), offset = struct.unpack_from("!Q", buffer, 2), 10
        if length > _MAX_FRAME_BYTES:
            raise ConnectionError("the Gateway sent an oversized WebSocket frame")
        if len(buffer) < offset + length:
            return None
        return offset, length

    def _frame(self) -> tuple[int, bytes] | None:
        size = self._frame_size()
        if size is None:
            return None
        buffer = self._buffer
        offset, length = size
        opcode = buffer[0] & 0x0F
        payload = bytes(buffer[offset : offset + length])
        del buffer[: offset + length]
        return opcode, payload

    def send(self, payload: bytes, opcode: int = 0x2) -> None:
        """Writes one masked frame, as every client frame must be."""
        length = len(payload)
        if length < 126:
            header = struct.pack("!BB", 0x80 | opcode, 0x80 | length)
        elif length < 1 << 16:
            header = struct.pack("!BBH", 0x80 | opcode, 0x80 | 126, length)
        else:
            header = struct.pack("!BBQ", 0x80 | opcode, 0x80 | 127, length)
        mask = os.urandom(4)
        self.sock.sendall(header + mask + _mask(payload, mask))

    def close(self) -> None:
        """Sends a normal close frame, once, and closes the socket."""
        if self.closed:
            return
        self.closed = True
        try:
            self.send(struct.pack("!H", 1000), opcode=0x8)
        except OSError:
            pass
        _close(self.sock)


def _mask(payload: bytes, mask: bytes) -> bytes:
    length = len(payload)
    repeated = (mask * (length // 4 + 1))[:length]
    return (int.from_bytes(payload, "little") ^ int.from_bytes(repeated, "little")).to_bytes(
        length, "little"
    )


def _close(sock: socket.socket) -> None:
    try:
        sock.shutdown(socket.SHUT_RDWR)
    except OSError:
        pass
    sock.close()


def _connect(endpoint: Endpoint) -> socket.socket:
    sock = socket.create_connection((endpoint.host, endpoint.port), timeout=CONNECT_TIMEOUT)
    sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
    sock.settimeout(UPGRADE_TIMEOUT)
    return sock


def open_tunnel(endpoint: Endpoint) -> Tunnel | None:
    """Sends the upgrade. Returns the tunnel, or ``None`` when the URL serves gRPC itself.

    Raises :class:`TunnelRefused` for a tunnel this client must not use, and ``OSError`` when
    the Gateway cannot be reached at all.
    """
    sock = _connect(endpoint)
    try:
        if endpoint.secure:
            try:
                sock = endpoint.outer_tls().wrap_socket(sock, server_hostname=endpoint.host)
            except (ssl.SSLError, ssl.CertificateError):
                # A native gRPC server with its own TLS refuses an HTTP/1.1 handshake.
                _close(sock)
                return None
        key = base64.b64encode(os.urandom(16)).decode("ascii")
        authority = endpoint.host
        if ":" in authority:
            authority = f"[{authority}]"
        elif not authority.isascii():
            authority = authority.encode("idna").decode("ascii")
        default = 443 if endpoint.secure else 80
        if endpoint.port != default:
            authority += f":{endpoint.port}"
        path = quote(endpoint.path, safe="/%!$&'()*+,;=:@")
        sock.sendall(
            (
                f"GET {path} HTTP/1.1\r\nHost: {authority}\r\nUpgrade: websocket\r\n"
                f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\n"
                f"Sec-WebSocket-Version: 13\r\nSec-WebSocket-Protocol: {TLS}, {PLAIN}\r\n\r\n"
            ).encode("ascii")
        )
        head, buffered = _response(sock)
        tunnel = _accepted(head, key, endpoint)
        if tunnel is None:
            _close(sock)
            return None
        sock.settimeout(None)
        return Tunnel(sock, tunnel, buffered)
    except BaseException:
        _close(sock)
        raise


def _response(sock: socket.socket) -> tuple[bytes, bytes]:
    data = b""
    while b"\r\n\r\n" not in data:
        if len(data) > _MAX_HEADER_BYTES:
            return b"", b""
        chunk = sock.recv(4096)
        if not chunk:
            return b"", b""
        data += chunk
    head, _, rest = data.partition(b"\r\n\r\n")
    return head, rest


def _accepted(head: bytes, key: str, endpoint: Endpoint) -> str | None:
    """The subprotocol of a ``101`` answer, or ``None`` for any other answer."""
    lines = head.decode("latin-1").split("\r\n")
    status = lines[0].split(" ")
    if len(status) < 2 or status[1] != "101":
        return None
    headers: dict[str, str] = {}
    for line in lines[1:]:
        name, _, value = line.partition(":")
        headers[name.strip().lower()] = value.strip()
    accept = base64.b64encode(hashlib.sha1(key.encode("ascii") + _GUID).digest()).decode()
    if headers.get("sec-websocket-accept") != accept:
        return None
    picked = headers.get("sec-websocket-protocol")
    if picked is None:
        raise TunnelRefused(
            "the Gateway answered the tunnel upgrade without a SuperTag subprotocol"
        )
    if picked == TLS:
        return TLS
    if picked != PLAIN:
        raise TunnelRefused("the Gateway picked an unknown tunnel subprotocol")
    if not endpoint.plain_allowed():
        raise TunnelRefused(
            "the Gateway picked supertag.plain, but this client has a server CA file and "
            "requires SuperTag's TLS inside the tunnel"
        )
    return PLAIN


def probe(endpoint: Endpoint) -> str | None:
    """Which tunnel the Gateway picks: ``TLS``, ``PLAIN``, or ``None`` when the URL serves gRPC
    itself or cannot be reached (the first call then reports the failure)."""
    try:
        tunnel = open_tunnel(endpoint)
    except TunnelRefused:
        raise
    except OSError:
        return None
    if tunnel is None:
        return None
    tunnel.close()
    return tunnel.subprotocol


class Bridge:
    """Listens on an ephemeral ``127.0.0.1`` port and carries each connection made to it
    through a new tunnel that must use ``subprotocol``."""

    def __init__(self, endpoint: Endpoint, subprotocol: str) -> None:
        self._endpoint, self._subprotocol = endpoint, subprotocol
        self._listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self._listener.bind(("127.0.0.1", 0))
        self._listener.listen(16)
        self.port = self._listener.getsockname()[1]
        self._lock = threading.Lock()
        self._open: set[socket.socket] = set()
        self._closed = False
        self._threads: set[threading.Thread] = set()
        self._acceptor = threading.Thread(
            target=self._accept, name="supertag-tunnel-bridge", daemon=True
        )
        self._acceptor.start()

    def _accept(self) -> None:
        while True:
            try:
                local, _ = self._listener.accept()
            except OSError:
                return
            with self._lock:
                if self._closed:
                    _close(local)
                    return
                self._open.add(local)
                thread = threading.Thread(
                    target=self._carry, args=(local,), name="supertag-tunnel", daemon=True
                )
                self._threads.add(thread)
                # close() must only see workers that can be joined.
                try:
                    thread.start()
                except RuntimeError:
                    self._threads.remove(thread)
                    self._open.remove(local)
                    _close(local)

    def _carry(self, local: socket.socket) -> None:
        tunnel = None
        try:
            try:
                tunnel = open_tunnel(self._endpoint)
            except OSError:
                return
            if tunnel is None or tunnel.subprotocol != self._subprotocol:
                # The Gateway changed how it serves this URL since the client started.
                return
            with self._lock:
                if self._closed:
                    return
                self._open.add(tunnel.sock)
            self._pipe(local, tunnel)
        except (OSError, ConnectionError):
            pass
        finally:
            if tunnel is not None:
                tunnel.close()
                with self._lock:
                    self._open.discard(tunnel.sock)
            _close(local)
            with self._lock:
                self._open.discard(local)
                self._threads.discard(threading.current_thread())

    @staticmethod
    def _pipe(local: socket.socket, tunnel: Tunnel) -> None:
        # One thread reads and writes both sockets, so a TLS socket is never used concurrently.
        with selectors.DefaultSelector() as ready:
            ready.register(local, selectors.EVENT_READ, "local")
            ready.register(tunnel.sock, selectors.EVENT_READ, "tunnel")
            while True:
                events = [key.data for key, _ in ready.select()] if not tunnel.pending() else []
                if tunnel.pending() or "tunnel" in events:
                    data = tunnel.read()
                    if data is None:
                        return
                    if data:
                        local.sendall(data)
                if "local" in events:
                    data = local.recv(_CHUNK)
                    if not data:
                        return
                    tunnel.send(data)

    def close(self) -> None:
        """Stops listening and ends every connection; returns once every thread has ended."""
        with self._lock:
            if self._closed:
                return
            self._closed = True
            sockets, threads = list(self._open), list(self._threads)
        _close(self._listener)
        for sock in sockets:
            try:
                sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
        self._acceptor.join(5)
        for thread in threads:
            thread.join(5)
