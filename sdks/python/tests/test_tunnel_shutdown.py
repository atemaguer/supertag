import importlib.util
import threading
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

source = Path(__file__).resolve().parents[1] / "src/supertag/_tunnel.py"
spec = importlib.util.spec_from_file_location("_tunnel", source)
_tunnel = importlib.util.module_from_spec(spec)
spec.loader.exec_module(_tunnel)


class TunnelShutdownTests(unittest.TestCase):
    def setUp(self):
        self.listener = Mock()
        self.listener.getsockname.return_value = ("127.0.0.1", 1234)
        self.listener.accept.side_effect = OSError
        with patch.object(_tunnel.socket, "socket", return_value=self.listener):
            self.bridge = _tunnel.Bridge(Mock(), "grpc")
        self.bridge._acceptor.join(2)
        self.local = Mock()
        self.listener.accept.side_effect = [(self.local, None), OSError()]

    def check_closed(self):
        self.bridge.close()
        self.listener.close.assert_called_once_with()
        self.local.close.assert_called_once_with()
        self.assertFalse(self.bridge._open)
        self.assertFalse(self.bridge._threads)

    def test_start_failure(self):
        with patch.object(threading.Thread, "start", side_effect=RuntimeError("no thread")):
            self.bridge._accept()
        self.bridge.close()
        self.check_closed()

    def test_close_during_start(self):
        starting = threading.Event()
        resume = threading.Event()
        closing = threading.Event()
        shutdown = threading.Event()
        self.local.shutdown.side_effect = lambda how: shutdown.set()
        start = threading.Thread.start
        workers = []
        errors = []

        def paused_start(thread):
            if thread.name == "supertag-tunnel":
                workers.append(thread)
                starting.set()
                resume.wait(5)
            start(thread)

        def close():
            closing.set()
            try:
                self.bridge.close()
            except Exception as exc:
                errors.append(exc)

        def open_tunnel(endpoint):
            shutdown.wait(5)
            return None

        acceptor = threading.Thread(target=self.bridge._accept)
        self.bridge._acceptor = acceptor
        closer = threading.Thread(target=close)
        # Simulate the acceptor join timing out while start is paused.
        with patch.object(threading.Thread, "start", paused_start), patch.object(
            _tunnel, "open_tunnel", open_tunnel
        ), patch.object(acceptor, "join", return_value=None):
            acceptor.start()
            try:
                self.assertTrue(starting.wait(2))
                closer.start()
                self.assertTrue(closing.wait(2))
                closer.join(0.2)
            finally:
                resume.set()
            closer.join(2)
            threading.Thread.join(acceptor, 2)
            workers[0].join(2)
        self.assertFalse(errors)
        self.assertFalse(closer.is_alive())
        self.assertFalse(acceptor.is_alive())
        self.assertFalse(workers[0].is_alive())
        self.assertTrue(shutdown.is_set())
        self.check_closed()

    def test_running_worker_ends_on_close(self):
        running = threading.Event()
        shutdown = threading.Event()
        self.local.shutdown.side_effect = lambda how: shutdown.set()
        tunnel = Mock(subprotocol="grpc")

        def pipe(local, remote):
            running.set()
            shutdown.wait(5)

        with patch.object(_tunnel, "open_tunnel", return_value=tunnel), patch.object(
            self.bridge, "_pipe", pipe
        ):
            self.bridge._accept()
            self.assertTrue(running.wait(2))
            worker, = self.bridge._threads
            self.bridge.close()
            self.assertFalse(worker.is_alive())
        tunnel.close.assert_called_once_with()
        self.assertTrue(shutdown.is_set())
        self.check_closed()
