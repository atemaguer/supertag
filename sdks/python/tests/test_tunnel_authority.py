import importlib.util
import unittest
from pathlib import Path
from unittest.mock import patch
from urllib.parse import urlsplit

# Load the transport alone so the offline tests need no SDK dependencies.
source = Path(__file__).resolve().parents[1] / "src/supertag/_tunnel.py"
spec = importlib.util.spec_from_file_location("_tunnel", source)
_tunnel = importlib.util.module_from_spec(spec)
spec.loader.exec_module(_tunnel)


class TunnelAuthorityTests(unittest.TestCase):
    def check_request(self, url, authority, path="/"):
        parts = urlsplit(url)
        secure = parts.scheme == "https"
        port = parts.port or (443 if secure else 80)
        endpoint = _tunnel.Endpoint(parts.hostname, port, parts.path, secure, None)
        with patch.object(_tunnel, "_connect") as connect, patch.object(
            endpoint, "outer_tls"
        ) as tls:
            sock = tls.return_value.wrap_socket.return_value if secure else connect.return_value
            sock.recv.return_value = b"HTTP/1.1 404 Not Found\r\n\r\n"
            self.assertIsNone(_tunnel.probe(endpoint))
            sock.sendall.assert_called_once()
            lines = sock.sendall.call_args.args[0].decode("ascii").split("\r\n")
            self.assertEqual(lines[0], f"GET {path} HTTP/1.1")
            self.assertIn(f"Host: {authority}", lines)

    def test_international_hostname(self):
        self.check_request("https://bücher.example/", "xn--bcher-kva.example")

    def test_international_hostname_with_port(self):
        self.check_request("https://bücher.example:8443/ws", "xn--bcher-kva.example:8443", "/ws")

    def test_ascii_default_ports(self):
        self.check_request("https://gateway.example:443", "gateway.example")
        self.check_request("http://gateway.example:80/a/b", "gateway.example", "/a/b")

    def test_ipv6(self):
        self.check_request("https://[::1]/", "[::1]")
        self.check_request("https://[2001:db8::1]:8443/", "[2001:db8::1]:8443")

    def test_unicode_path(self):
        self.check_request("https://gateway.example/café", "gateway.example", "/caf%C3%A9")

    def test_multibyte_path(self):
        self.check_request("http://[::1]:80/雪/🌍", "[::1]", "/%E9%9B%AA/%F0%9F%8C%8D")

    def test_unicode_with_existing_escapes(self):
        self.check_request(
            "https://bücher.example:443/a%2fb/café%20!$&'()*+,;=:@-._~",
            "xn--bcher-kva.example",
            "/a%2fb/caf%C3%A9%20!$&'()*+,;=:@-._~",
        )
