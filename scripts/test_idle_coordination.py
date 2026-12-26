"""Private Git, two real Worklets and the shipped mascc. No agent turns during observation."""

import base64
import json
import os
import sys
import time
import unittest
from pathlib import Path

import test_e2e_journeys as st


class IdleCoordination(st.MultiHostJourney):
    test_1_a_session_on_another_host_is_warned_about_the_same_lines = None
    test_2_metadata_only_puts_no_work_in_progress_on_the_remote = None

    def watches(self):
        return self.docker(
            "exec",
            self.hosts["a"],
            "find",
            st.MULTI_HOST_STATE,
            "-name",
            "watch-*.json",
        ).splitlines()

    def feed(self, task):
        h = self.hosts["a"]
        conf = json.loads(self.docker("exec", h, "cat", self.store + "/store.json"))
        return json.loads(
            self.docker(
                "exec",
                "-e",
                "MASCC_STORE=" + self.store,
                "-e",
                "MASCC_MACHINE=" + conf["host"],
                "-e",
                "MASCC_REMOTE_ID=" + conf["remoteId"],
                h,
                "/opt/mascc-local" if st.MASCC_BINARY else "/cache/bin/mascc",
                "findings",
                "--task",
                task,
                "--repo",
                self.store.removesuffix("/store") + "/exchange.git",
                "--json",
            )
        )["warnings"]

    def wait(self, label, condition, limit=63):
        start = time.monotonic()
        while time.monotonic() - start < limit:
            if condition():
                print(label, round(time.monotonic() - start, 2), flush=True)
                return
            time.sleep(1)
        self.fail(
            f"{label} timed out, watches {self.watches()}, host {self.host_output('a')[-1500:]}"
        )

    def prepare(self, count=1):
        self.tasks = []
        if count == 2:
            self.write(
                self.control_plane,
                "/tmp/epsilon.yaml",
                """apiVersion: supertag/v1
kind: Tag
metadata: { name: epsilon }
spec:
  instructions: "Make the requested change."
  roles: [builder]
  workspace: { id: app }
""",
            )
            self.cli("apply", "-f", "/tmp/epsilon.yaml")
            self.cli("host", "bind", "host-a", "--tag", "epsilon")
        for i in range(count):
            tag = ("alpha", "epsilon")[i]
            self.turn(
                tag,
                f"reader-{i}",
                f"mascc-edit: src/x.txt {10 + 3 * i}-{11 + 3 * i} reader{i}",
            )
            self.tasks.append(f"{tag}/reader-{i}")
        self.wait("registered", lambda: len(self.watches()) == count, 8)
        self.store = self.watches()[0].rsplit("/", 1)[0]
        for task in self.tasks:
            self.assertFalse(self.peer(task))

    def peer(self, task):
        return any(w["other"]["task"] == "beta/writer" for w in self.feed(task))

    def publish(self):
        turn = self.turn("beta", "writer", "mascc-edit: src/x.txt 23-25 peer")
        self.assertFalse(turn["answer"]["messaged"])
        # Branch delivery is asynchronous. Take the baseline once those pushes finish.
        self.wait(
            "Session branches published",
            lambda: (
                sum(
                    k.startswith("refs/heads/supertag/session/")
                    for k in self.remote_refs("app")
                )
                == len(self.tasks) + 1
            ),
            20,
        )
        self.refs = self.remote_refs("app")
        self.docker("stop", "-t", "1", self.hosts["b"])
        self.assertEqual(len(self.host_logs("app")), 2)
        self.push_count = len(self.pushes("app"))

    def observe(self):
        self.wait("idle warnings", lambda: all(self.peer(t) for t in self.tasks))
        self.assertEqual(self.refs, self.remote_refs("app"))
        self.assertEqual(len(self.pushes("app")), self.push_count)
        self.assert_only_own_refs("app", set(self.host_logs("app")))
        for task in self.tasks:
            resumed = self.turn(*task.split("/"), "mascc-probe")
            self.assertTrue(resumed["answer"]["context"])


class Shared(IdleCoordination):
    def test_shared(self):
        self.prepare(2)
        self.publish()
        self.observe()


class Restart(IdleCoordination):
    @classmethod
    def docker(cls, *args, **kwargs):
        if (
            args[:2] == ("exec", "-d")
            and len(args) > 4
            and args[3] == "SUPERTAG_STATE_DIR=" + st.MULTI_HOST_STATE
            and not cls.hosts
        ):
            cls.launch = args
        return super().docker(*args, **kwargs)

    def test_restart(self):
        self.prepare()
        self.docker("restart", "-t", "1", self.hosts["a"])
        self.publish()
        self.assertFalse(self.peer(self.tasks[0]))
        self.docker(*self.launch)
        self.observe()


class Revoked(IdleCoordination):
    def test_unbind(self):
        self.prepare()
        self.cli("host", "unbind", "host-a", "--tag", "alpha")
        self.publish()
        self.wait("unbound watch removed", lambda: not self.watches())
        self.assertFalse(self.peer(self.tasks[0]))
        self.assertEqual(self.refs, self.remote_refs("app"))


class Expired(IdleCoordination):
    @classmethod
    def docker(cls, *args, **kwargs):
        if args[0] == "exec" and "--serve-git " in args[-1]:
            args = (
                *args[:-1],
                "exec python3 -B /scripts/test_idle_coordination.py --rotating-git >/srv/git-server.log 2>&1",
            )
        return super().docker(*args, **kwargs)

    def test_expiry(self):
        self.prepare()
        self.publish()
        new = "e2e-" + os.urandom(16).hex()
        self.write(self.control_plane, "/tmp/rotated", new)
        # Keep the old credential invalid for an entire polling interval. Other
        # Control Plane readers can also reach the fixture before the Worklet.
        time.sleep(50)
        self.wait(
            "expired credential refused",
            lambda: bool(
                self.docker(
                    "exec", self.control_plane, "cat", "/tmp/denied", check=False
                )
            ),
        )
        self.assertFalse(self.peer(self.tasks[0]))
        self.assertEqual(self.refs, self.remote_refs("app"))
        self.assertTrue(self.watches())
        self.cli(
            "workspace",
            "credential",
            "add",
            "git-token",
            "--https-token",
            "--username",
            "supertag",
            extra={"SUPERTAG_WORKSPACE_TOKEN": new},
        )
        self.observe()


if __name__ == "__main__":
    if "--rotating-git" in sys.argv:

        class Rotating(st.GitHttp):
            def serve(self):
                path = Path("/tmp/rotated")
                if path.exists():
                    token = path.read_text().strip()
                    self.expected = (
                        "Basic "
                        + base64.b64encode(f"supertag:{token}".encode()).decode()
                    )
                    if (
                        self.headers.get("Authorization") != self.expected
                        and "git-upload-pack" in self.path
                    ):
                        Path("/tmp/denied").write_text("refused")
                super().serve()

            do_GET = serve
            do_POST = serve

        st.GitHttp = Rotating
        st.serve_git_https(
            "/srv/git", 8443, "/tls/git.crt", "/tls/git.key", "/srv/git-pushes.log"
        )
    else:
        unittest.main()
