"""End-to-end journeys: a person sends a Run, a harness runs it, and the Worker Host keeps the
changes where the Workspace says.

Each run brings up a disposable `supertag up` (its own state directory and port, and its own
Gateway) with one host service, a local repository, and a `file://` bare repository as the git
server. The journeys:

- local: `land: local` writes the Session's branch into the repository and leaves its checkout
  alone;
- continuation: a second turn of that Session commits on top of the first;
- remote: a remote Workspace with `land` omitted pushes the Session's branch to the server;
- merge: `land: merge` merges a Work Session into its target only once it is closed;
- conflict: two Work Sessions change the same line; closing the second gives it a follow-up Run,
  which resolves the conflict, and the Session merges again with both changes;
- HTTPS token: a remote behind `git http-backend` that requires basic auth, with a Workspace
  Credential the Control Plane grants for each read and push;
- SSH key: a remote served by sshd in a disposable Docker container (skipped without Docker).
- local-vm: a remote Workspace whose Run runs commands in a local-vm container, on a Worker Host
  enrolled with a host Auth Key, and whose Session branch lands (`LocalVmJourney`; skipped without
  Docker or the built Claude Code adapter and local-vm provider).

The credentialed journeys also check that the secret never reaches the harness's environment or
the host's disk (its state directory, which holds every checkout).

`land: review` is not covered: it opens pull requests through the GitHub API only. A live run
needs a GitHub repository, a GitHub App installed on it with Contents and Pull requests read and
write (or an HTTPS token), `supertag workspace credential add --github-app`, and
`supertag workspace put --land review --base main`; no fake forge stands in for it here.

By default the host runs the fixture adapter, so no model is called. It needs a CLI built with
the fixture adapter beside it:

    cargo build -p supertag-cli --features test-fixtures --bin supertag --bin supertag-fixture-adapter
    SUPERTAG_E2E_BINARY=core/target/debug/supertag python3 -m unittest scripts/test_e2e_journeys.py

With `--harness codex`, `claude-code`, `cursor`, or `opencode` (or SUPERTAG_E2E_HARNESS), the host
runs that harness instead, which spends about a dozen small turns. Codex and Claude Code use this
machine's own CLI sign-in; Cursor needs CURSOR_API_KEY; OpenCode runs SUPERTAG_E2E_OPENCODE_MODEL
(default openai/gpt-5.5: smaller models announce a Work Session's edit and end the turn without
making it) with its provider's API-key variable, such as OPENAI_API_KEY. A harness without its
credential skips. Claude Code, Cursor, and OpenCode need their bridges staged beside the CLI
(scripts/node_bridges.py). Without SUPERTAG_E2E_BINARY only the standalone multi-host provider
can run. CI runs the fixture journeys in the `journeys` job of `.github/workflows/e2e.yml`; the
`release-tooling` job of `ci.yml` also discovers this file, without a CLI, and skips them.

`--provider modal` runs only ModalJourney instead: one Claude Code turn in a Modal sandbox on the
signed-in Modal CLI's profile (see its docstring for what it needs). `--provider codex-local-vm`
runs only CodexLocalVmJourney: one Codex turn whose commands and edits run in a local-vm
container through Codex's exec-server. `--provider multi-host` runs only MultiHostJourney: mascc
across two Worker Hosts in Docker containers, with Linux binaries it builds in Docker (see its
docstring).
"""
from __future__ import annotations

import base64
import gzip
import http.server
import json
import os
import shutil
import socket
import threading
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import Mock, patch

BINARY = os.environ.get("SUPERTAG_E2E_BINARY", "")
HARNESS = os.environ.get("SUPERTAG_E2E_HARNESS", "")
PROVIDER = os.environ.get("SUPERTAG_E2E_PROVIDER", "")
REPOSITORY = Path(__file__).resolve().parents[1]
TERMINAL = {"RUN_STATE_SUCCEEDED", "RUN_STATE_FAILED", "RUN_STATE_CANCELLED", "RUN_STATE_UNCERTAIN"}
BASE = "base\n"


def git(directory: Path, *args: str) -> str:
    environment = {**os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
    return subprocess.run(
        ["git", "-C", str(directory), "-c", "user.name=Operator", "-c", "user.email=operator@example.com", *args],
        check=True, capture_output=True, text=True, env=environment,
    ).stdout


TOKEN = "e2e-" + os.urandom(16).hex()


class GitHttp(http.server.BaseHTTPRequestHandler):
    """`git http-backend` over HTTP that requires basic auth with the user `supertag` and TOKEN.
    `Stack.serve_git_http` makes a subclass with its own `root`."""

    root = ""
    expected = "Basic " + base64.b64encode(f"supertag:{TOKEN}".encode()).decode()
    # When set, a file that gets one JSON line per push: the repository and the refs it updates.
    push_log = ""

    def log_message(self, *args):
        pass

    def serve(self):
        if self.headers.get("Authorization") != self.expected:
            self.send_response(401)
            self.send_header("WWW-Authenticate", 'Basic realm="e2e"')
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        path, _, query = self.path.partition("?")
        length = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(length) if length else b""
        if self.push_log and self.command == "POST" and path.endswith("/git-receive-pack"):
            commands = body
            if self.headers.get("Content-Encoding") == "gzip":
                commands = gzip.decompress(body)
            with open(self.push_log, "a") as log:
                log.write(json.dumps({"repository": path.removesuffix("/git-receive-pack"),
                                      "refs": pushed_refs(commands)}) + "\n")
        environment = {
            "PATH": os.environ["PATH"], "GIT_PROJECT_ROOT": self.root, "GIT_HTTP_EXPORT_ALL": "1",
            "REQUEST_METHOD": self.command, "PATH_INFO": path, "QUERY_STRING": query,
            "CONTENT_TYPE": self.headers.get("Content-Type", ""), "CONTENT_LENGTH": str(len(body)),
            "REMOTE_USER": "supertag", "REMOTE_ADDR": "127.0.0.1",
            "HTTP_CONTENT_ENCODING": self.headers.get("Content-Encoding", ""),
            "GIT_PROTOCOL": self.headers.get("Git-Protocol", ""),
        }
        done = subprocess.run(["git", "http-backend"], input=body, env=environment, capture_output=True)
        head, _, payload = done.stdout.partition(b"\r\n\r\n")
        status = 200
        headers = []
        for line in head.decode().split("\r\n"):
            name, _, value = line.partition(": ")
            if name.lower() == "status":
                status = int(value.split()[0])
            elif name:
                headers.append((name, value))
        self.send_response(status)
        for name, value in headers:
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)

    do_GET = serve
    do_POST = serve


def pushed_refs(body: bytes) -> list[dict[str, str]]:
    """The ref updates a `git-receive-pack` request asks for: its pkt-lines `OLD NEW REF`, the
    first with capabilities after a NUL, up to the flush packet before the pack."""
    updates = []
    offset = 0
    while offset + 4 <= len(body):
        size = int(body[offset:offset + 4], 16)
        if size == 0:
            break
        line = body[offset + 4:offset + size].split(b"\0", 1)[0].decode().rstrip("\n")
        offset += size
        old, new, ref = line.split(" ", 2)
        updates.append({"old": old, "new": new, "ref": ref})
    return updates


def serve_git_https(root: str, port: int, certificate: str, key: str, push_log: str):
    """Serves the bare repositories under `root` over HTTPS with basic auth, as `GitHttp` does,
    with the token in SUPERTAG_E2E_GIT_TOKEN. MultiHostJourney runs it in its Control Plane's
    container."""
    import ssl
    token = os.environ["SUPERTAG_E2E_GIT_TOKEN"]
    handler = type("Handler", (GitHttp,), {
        "root": root, "push_log": push_log,
        "expected": "Basic " + base64.b64encode(f"supertag:{token}".encode()).decode(),
    })
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), handler)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(certificate, key)
    server.socket = context.wrap_socket(server.socket, server_side=True)
    server.serve_forever()


OPENCODE_MODEL = os.environ.get("SUPERTAG_E2E_OPENCODE_MODEL", "openai/gpt-5.5")
# The provider API-key variable OpenCode reads for each provider a model may name.
OPENCODE_KEYS = {"openai": "OPENAI_API_KEY", "anthropic": "ANTHROPIC_API_KEY"}


def harness_credentials_missing(harness: str) -> str:
    """Why `harness` can't run here, or "" when its credential is present. Codex and Claude Code
    use this machine's own CLI sign-in; Cursor's SDK needs CURSOR_API_KEY (a Cursor app or
    cursor-agent sign-in isn't enough), and OpenCode the API-key variable of its model's provider."""
    if harness == "cursor" and not os.environ.get("CURSOR_API_KEY"):
        return "the Cursor journeys need CURSOR_API_KEY"
    if harness == "opencode":
        provider = OPENCODE_MODEL.split("/", 1)[0]
        variable = OPENCODE_KEYS.get(provider)
        if variable is None:
            return f"set SUPERTAG_E2E_OPENCODE_MODEL to an openai/ or anthropic/ model, not {OPENCODE_MODEL}"
        if not os.environ.get(variable):
            return f"the OpenCode journeys with {OPENCODE_MODEL} need {variable}"
    return ""


def free_port() -> int:
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def edit_text(line: str) -> str:
    """A model's turn that appends `line` to workspace.txt."""
    return f"Append the line '{line}' at the end of workspace.txt, creating the file if it is missing. Change nothing else."


def edit(line: str) -> str:
    """A turn that appends `line` to workspace.txt."""
    return edit_text(line) if HARNESS else f"edit: {line}"


def start(title: str, line: str) -> str:
    """A turn that starts one Work Session whose turn appends `line` to workspace.txt."""
    if HARNESS:
        return (f"Start one work Session with start_session, titled '{title}', whose instruction is: "
                f"{edit(line)} Don't edit files yourself in this turn; just start it and reply briefly.")
    return f"start: {title} | {edit(line)}"


class Stack(unittest.TestCase):
    """A disposable `supertag up` in a temporary directory, and helpers to drive it. A subclass's
    setUpClass sets `binary`, `temporary`, `root`, and `state`, then writes supertag.yaml and
    runs `up`."""

    timeout = 120

    @classmethod
    def serve_git_http(cls, root: Path) -> str:
        """Serves the bare repositories under `root` over HTTP with basic auth; returns the URL."""
        handler = type("Handler", (GitHttp,), {"root": str(root)})
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        cls.addClassCleanup(server.server_close)
        cls.addClassCleanup(server.shutdown)
        return f"http://127.0.0.1:{server.server_address[1]}"

    @classmethod
    def down(cls):
        subprocess.run([str(cls.binary), "down", "--force"], env=cls.environment(), capture_output=True)
        cls.temporary.cleanup()

    @classmethod
    def environment(cls) -> dict[str, str]:
        environment = {key: value for key, value in os.environ.items() if not key.startswith("SUPERTAG_")}
        environment["SUPERTAG_STATE_DIR"] = str(cls.state)
        return environment

    @classmethod
    def cli(cls, *args: str, extra: dict[str, str] | None = None):
        done = subprocess.run([str(cls.binary), *args], env={**cls.environment(), **(extra or {})},
                              capture_output=True, text=True, timeout=300)
        if done.returncode != 0:
            raise AssertionError(f"supertag {' '.join(args)} failed:\n{done.stdout}\n{done.stderr}")
        try:
            return json.loads(done.stdout)
        except json.JSONDecodeError:
            return done.stdout

    def submit(self, tag: str, session: str, prompt: str, harness: str | None = None) -> str:
        harness = HARNESS if harness is None else harness
        limits = []
        if harness == "codex":
            limits = ["--max-reported-tokens", "400000"]
        elif harness == "claude-code":
            limits = ["--max-reported-cost-minor", "100", "--reported-cost-currency", "USD"]
        return self.cli("run", "submit", "--tag", tag, "--session", session, *limits, prompt)["run_id"]

    def until(self, what: str, read, ready):
        deadline = time.monotonic() + self.timeout
        while True:
            value = read()
            if ready(value):
                return value
            if time.monotonic() > deadline:
                landings = self.cli("get", "landings")
                self.fail(f"timed out waiting for {what}: {value}\nlandings: {json.dumps(landings)}")
            time.sleep(1)

    def finished(self, run: str) -> dict:
        value = self.until(f"Run {run}", lambda: self.cli("get", "run", run),
                           lambda value: value["state"] in TERMINAL)
        self.assertEqual(value["state"], "RUN_STATE_SUCCEEDED", value)
        return value

    def landing(self, session: str, mode: str, after: str | None = None) -> dict:
        """The Session's first `mode` landing, or the first one after the landing `after`, once
        it has finished."""
        def read():
            landings = sorted(self.cli("get", "landings", "--session-id", session)["landings"],
                              key=lambda landing: landing["created_order"])
            if after is not None:
                ids = [landing["landing_id"] for landing in landings]
                landings = landings[ids.index(after) + 1:] if after in ids else []
            for landing in landings:
                if landing["mode"] == mode:
                    return landing
            return None
        return self.until(f"a {mode} landing of {session}", read,
                          lambda value: value is not None and value["state"] not in ("queued", "claimed"))

    def work_session(self, tag: str, parent: str) -> dict:
        listed = self.until(f"the Work Session of {parent}",
                            lambda: self.cli("get", "sessions", "--parent-tag", tag, "--parent-session", parent),
                            lambda value: value["work_sessions"])
        work = listed["work_sessions"][0]
        self.finished(work["latest_run_id"])
        reported = self.until(f"the report of {work['work_session_id']}",
                              lambda: self.cli("get", "session", work["work_session_id"]),
                              lambda value: value.get("report_run_state") in TERMINAL)
        return reported

    @staticmethod
    def read(repository: Path, ref: str) -> str:
        return git(repository, "show", f"{ref}:workspace.txt")

    def session_branches(self, repository: Path) -> set[str]:
        return set(git(repository, "for-each-ref", "--format=%(refname:short)", "refs/heads/supertag/session").split())

    def assert_no_secret_on_disk(self, directory: Path, secrets: list[str]):
        """No regular file under `directory` holds any of `secrets`."""
        self.assertTrue(directory.is_dir(), directory)
        for path in directory.rglob("*"):
            if path.is_file() and not path.is_symlink():
                data = path.read_bytes()
                for secret in secrets:
                    self.assertNotIn(secret.encode(), data, f"{secret[:12]}... found in {path}")


@unittest.skipUnless(BINARY, "set SUPERTAG_E2E_BINARY to a supertag built with --features test-fixtures")
class Journeys(Stack):
    """One stack for every journey, in order: later journeys reuse the earlier Sessions' state."""

    timeout = 600 if HARNESS else 120

    @classmethod
    def setUpClass(cls):
        missing = harness_credentials_missing(HARNESS)
        if missing:
            raise unittest.SkipTest(missing)
        cls.binary = Path(BINARY).resolve()
        cls.temporary = tempfile.TemporaryDirectory(prefix="st-e2e-")
        cls.root = Path(cls.temporary.name)
        cls.state = cls.root / "state"
        cls.state.mkdir(mode=0o700)
        cls.repository = cls.root / "app"
        cls.server = cls.root / "server.git"

        cls.repository.mkdir()
        git(cls.repository, "init", "-q", "-b", "main")
        (cls.repository / "workspace.txt").write_text(BASE)
        git(cls.repository, "add", "-A")
        git(cls.repository, "commit", "-qm", "Initial")
        git(cls.root, "init", "-q", "--bare", "-b", "main", str(cls.server))
        git(cls.repository, "push", "-q", str(cls.server), "main")
        for target in ("drafts", "conflicts"):
            git(cls.server, "branch", target, "main")

        # HTTPS token: the same repository behind basic auth on a loopback HTTP server.
        cls.http_root = cls.root / "http"
        cls.http_root.mkdir()
        git(cls.root, "clone", "-q", "--bare", str(cls.server), str(cls.http_root / "handbook.git"))
        cls.http_remote = cls.serve_git_http(cls.http_root) + "/handbook.git"

        # SSH key: sshd in a disposable container, when Docker runs here.
        cls.ssh_remote = cls.start_sshd()

        cls.environment_dumps = cls.root / "environment"
        cls.environment_dumps.mkdir()

        if HARNESS:
            runner = f"    harnesses: [{HARNESS}]\n"
            if HARNESS in ("claude-code", "cursor", "opencode"):
                runner += f"    allow-unsandboxed-commands: [{HARNESS}]\n"
            if HARNESS == "opencode":
                runner += f"    models: {{ opencode: {OPENCODE_MODEL} }}\n"
        else:
            adapter = cls.binary.with_name("supertag-fixture-adapter")
            if not adapter.exists():
                raise unittest.SkipTest(f"{adapter} is missing: build it with --features test-fixtures")
            runner = (f"    adapter: {adapter}\n"
                      f"    adapter-args: [--journey, --journey-environment={cls.environment_dumps}]\n")
        cls.port = free_port()
        (cls.state / "supertag.yaml").write_text(f"""version: 1
name: st-e2e
services:
  control-plane:
    type: control-plane
    ports: ["127.0.0.1:{cls.port}"]
    provision:
      - apiVersion: supertag/v1
        kind: PermissionSet
        metadata: {{ name: edit }}
        spec:
          permissions:
            - {{ target: runtime, action: files:write }}
            - {{ target: runtime, action: commands:execute }}
            - {{ target: runtime, action: web:fetch }}
      - apiVersion: supertag/v1
        kind: Role
        metadata: {{ name: builder }}
        spec:
          purpose: "Make small, bounded repository changes and report what changed."
          permissionSets: [edit]
  e2e:
    type: host
{runner}    concurrency: 2
    depends_on: [control-plane]
    workspaces:
      app: {{ path: {cls.repository}, land: local }}
      handbook: {{ remote: true }}
      handbook-m: {{ remote: true }}
      handbook-c: {{ remote: true }}
      handbook-https: {{ remote: true }}
      handbook-ssh: {{ remote: true }}
""")
        cls.cli("up")
        cls.addClassCleanup(cls.down)
        remote = f"file://{cls.server}"
        cls.cli("workspace", "put", "handbook", "--remote", remote, "--ref", "main")
        cls.cli("workspace", "put", "handbook-m", "--remote", remote, "--ref", "main",
                "--land", "merge", "--target", "drafts")
        cls.cli("workspace", "put", "handbook-c", "--remote", remote, "--ref", "main",
                "--land", "merge", "--target", "conflicts")
        cls.cli("workspace", "credential", "add", "https-token", "--https-token", "--username", "supertag",
                extra={"SUPERTAG_WORKSPACE_TOKEN": TOKEN})
        cls.cli("workspace", "put", "handbook-https", "--remote", cls.http_remote, "--ref", "main",
                "--credential", "https-token")
        bound = [("local", "{ id: app, ref: main }"), ("remote", "{ id: handbook }"),
                 ("merge", "{ id: handbook-m }"), ("conflict", "{ id: handbook-c }"),
                 ("https", "{ id: handbook-https }")]
        if cls.ssh_remote:
            cls.cli("workspace", "credential", "add", "ssh-key", "--ssh-key", str(cls.ssh_key),
                    "--known-hosts", str(cls.known_hosts))
            cls.cli("workspace", "put", "handbook-ssh", "--remote", cls.ssh_remote, "--ref", "main",
                    "--credential", "ssh-key")
            bound.append(("ssh", "{ id: handbook-ssh }"))
        execution = f"  execution: {{ harness: {HARNESS} }}\n" if HARNESS else ""
        tags = []
        for name, workspace in bound:
            tags.append(f"""apiVersion: supertag/v1
kind: Tag
metadata: {{ name: {name} }}
spec:
  instructions: "Make the smallest change that does what is asked. Commit nothing yourself. Be brief."
  roles: [builder]
{execution}  workspace: {workspace}
""")
        manifest = cls.root / "tags.yaml"
        manifest.write_text("---\n".join(tags))
        cls.cli("apply", "-f", str(manifest))

    @classmethod
    def start_sshd(cls) -> str | None:
        """A bare repository served over SSH by a disposable container, or None without Docker."""
        if shutil.which("docker") is None or subprocess.run(["docker", "info"], capture_output=True).returncode:
            return None
        ssh = cls.root / "ssh"
        ssh.mkdir(mode=0o700)
        cls.ssh_key = ssh / "id_ed25519"
        subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-f", str(cls.ssh_key)], check=True)
        public = (ssh / "id_ed25519.pub").read_text().strip()
        script = (
            "set -e; apk add --no-cache openssh-server git >/dev/null; ssh-keygen -A >/dev/null; "
            "adduser -D -s /usr/bin/git-shell git; sed -i 's/^git:!/git:*/' /etc/shadow; "
            "mkdir -p /home/git/.ssh; echo \"$KEY\" > /home/git/.ssh/authorized_keys; "
            "git init -q --bare -b main /srv/handbook.git; chown -R git:git /home/git /srv/handbook.git; "
            "chmod 700 /home/git/.ssh; chmod 600 /home/git/.ssh/authorized_keys; touch /ready; "
            "exec /usr/sbin/sshd -D -e")
        container = subprocess.run(
            ["docker", "run", "-d", "--rm", "-e", f"KEY={public}", "-p", "127.0.0.1::22", "alpine:3.20",
             "sh", "-c", script], check=True, capture_output=True, text=True).stdout.strip()
        cls.addClassCleanup(subprocess.run, ["docker", "rm", "-f", container], capture_output=True)
        port = subprocess.run(["docker", "port", container, "22/tcp"], check=True, capture_output=True,
                              text=True).stdout.split(":")[-1].strip()
        deadline = time.monotonic() + 120
        while subprocess.run(["docker", "exec", container, "test", "-f", "/ready"]).returncode:
            if time.monotonic() > deadline:
                raise AssertionError("sshd did not start")
            time.sleep(1)
        cls.known_hosts = ssh / "known_hosts"
        while True:
            scanned = subprocess.run(["ssh-keyscan", "-p", port, "-t", "ed25519", "127.0.0.1"],
                                     capture_output=True, text=True).stdout
            if scanned.strip():
                cls.known_hosts.write_text(scanned)
                break
            if time.monotonic() > deadline:
                raise AssertionError("sshd does not answer")
            time.sleep(1)
        remote = f"ssh://git@127.0.0.1:{port}/srv/handbook.git"
        ssh_command = (f"ssh -i {cls.ssh_key} -o IdentitiesOnly=yes -o UserKnownHostsFile={cls.known_hosts} "
                       "-o StrictHostKeyChecking=yes")
        subprocess.run(["git", "-C", str(cls.repository), "push", "-q", remote, "main"], check=True,
                       env={**os.environ, "GIT_SSH_COMMAND": ssh_command}, capture_output=True)
        cls.ssh_command = ssh_command
        return remote

    def test_1_local_land_writes_the_session_branch_and_continuation_builds_on_it(self):
        run = self.finished(self.submit("local", "journey-local", edit("alpha")))
        branches = self.until("the local Session branch", lambda: self.session_branches(self.repository), bool)
        self.assertEqual(len(branches), 1, branches)
        branch = branches.pop()
        first = git(self.repository, "rev-parse", branch).strip()
        self.assertEqual(first, run["workspace_delivery"]["head_commit"])
        self.assertIn("alpha", self.read(self.repository, branch))
        # The operator's checkout stays on its branch, untouched.
        self.assertEqual(git(self.repository, "branch", "--show-current").strip(), "main")
        self.assertEqual(git(self.repository, "status", "--porcelain"), "")
        self.assertEqual((self.repository / "workspace.txt").read_text(), BASE)
        author = git(self.repository, "log", "-1", "--format=%ae", branch).strip()
        self.assertEqual(author, "local@noreply.supertag.invalid")

        # Continuation: the Session's second turn starts from its first commit.
        second = self.finished(self.submit("local", "journey-local", edit("beta")))
        self.assertEqual(second["workspace_delivery"]["start_commit"], first)
        self.until("the continued Session branch",
                   lambda: git(self.repository, "rev-parse", branch).strip(),
                   lambda head: head == second["workspace_delivery"]["head_commit"])
        text = self.read(self.repository, branch)
        self.assertLess(text.index("alpha"), text.index("beta"), text)
        self.assertEqual(git(self.repository, "rev-parse", f"{branch}^").strip(), first)

    def test_2_remote_workspace_pushes_the_session_branch(self):
        run = self.finished(self.submit("remote", "journey-remote", edit("gamma")))
        landing = self.landing("journey-remote", "branch")
        self.assertEqual(landing["state"], "landed", landing)
        head = run["workspace_delivery"]["head_commit"]
        self.assertEqual(landing["landed_commit"], head)
        self.assertEqual(git(self.server, "rev-parse", landing["branch"]).strip(), head)
        self.assertIn("gamma", self.read(self.server, landing["branch"]))
        self.assertEqual(self.read(self.server, "main"), BASE)

    def test_3_merge_lands_a_work_session_only_once_it_is_closed(self):
        self.finished(self.submit("merge", "journey-merge", start("Glossary", "delta")))
        work = self.work_session("merge", "journey-merge")
        session = work["work_session_id"]
        self.assertEqual(self.read(self.server, "drafts"), BASE)
        self.cli("session", "close", session)
        landing = self.landing(session, "merge")
        self.assertEqual(landing["state"], "landed", landing)
        self.assertEqual(git(self.server, "rev-parse", "drafts").strip(), landing["landed_commit"])
        self.assertIn("delta", self.read(self.server, "drafts"))
        message = git(self.server, "log", "-1", "--format=%B", "drafts")
        self.assertIn(f"SuperTag-Session: {session}", message)
        self.assertIn("Co-authored-by: local <local@noreply.supertag.invalid>", message)
        self.assertEqual(self.read(self.server, "main"), BASE)

    def test_4_a_conflicting_merge_is_resolved_by_a_follow_up_and_lands_again(self):
        self.finished(self.submit("conflict", "journey-conflict-one", start("One", "epsilon")))
        self.finished(self.submit("conflict", "journey-conflict-two", start("Two", "zeta")))
        one = self.work_session("conflict", "journey-conflict-one")["work_session_id"]
        two = self.work_session("conflict", "journey-conflict-two")["work_session_id"]
        self.cli("session", "close", one)
        landed = self.landing(one, "merge")
        self.assertEqual(landed["state"], "landed", landed)
        self.cli("session", "close", two)
        conflict = self.landing(two, "merge")
        self.assertEqual(conflict["state"], "conflict", conflict)
        self.assertIn("workspace.txt", conflict["conflicts"])
        self.assertEqual(conflict["target_commit"], landed["landed_commit"])
        follow_up = self.cli("get", "run", conflict["follow_up_run_id"])
        self.assertEqual(follow_up["session_id"], two)
        self.assertEqual(follow_up["workspace"]["merge_commit"], landed["landed_commit"])

        # The follow-up resolves the conflict, keeping both sides, and the Session merges again.
        self.finished(follow_up["run_id"])
        relanded = self.landing(two, "merge", after=conflict["landing_id"])
        self.assertEqual(relanded["state"], "landed", relanded)
        head = git(self.server, "rev-parse", "conflicts").strip()
        self.assertEqual(head, relanded["landed_commit"])
        git(self.server, "merge-base", "--is-ancestor", landed["landed_commit"], head)
        text = self.read(self.server, "conflicts")
        self.assertIn("epsilon", text)
        self.assertIn("zeta", text)
        for marker in ("<<<<<<<", "=======", ">>>>>>>"):
            self.assertNotIn(marker, text)
        self.assertEqual(self.read(self.server, "main"), BASE)

    def credentialed_journey(self, tag: str, session: str, line: str, secrets: list[str]) -> dict:
        """A turn on a credentialed remote: the Session's branch lands, and no secret reaches the
        harness's environment or the host's disk."""
        run = self.finished(self.submit(tag, session, edit(line)))
        landing = self.landing(session, "branch")
        self.assertEqual(landing["state"], "landed", landing)
        self.assertEqual(landing["landed_commit"], run["workspace_delivery"]["head_commit"])
        if not HARNESS:
            received = (self.environment_dumps / f"{run['run_id']}.env").read_text()
            for secret in secrets:
                self.assertNotIn(secret, received)
        self.assert_no_secret_on_disk(self.state / "hosts", secrets)
        return landing

    def test_5_https_token_remote_lands_without_the_token_reaching_the_host(self):
        # The server refuses anyone without the token.
        anonymous = subprocess.run(["git", "ls-remote", self.http_remote], capture_output=True, text=True,
                                   env={**os.environ, "GIT_TERMINAL_PROMPT": "0", "GIT_ASKPASS": "true"})
        self.assertNotEqual(anonymous.returncode, 0, anonymous.stdout)
        steps = {step["step"]: step["status"] for step in self.cli("workspace", "check", "handbook-https")["steps"]}
        self.assertEqual((steps["read"], steps["push"]), ("ok", "ok"), steps)
        landing = self.credentialed_journey("https", "journey-https", "eta", [TOKEN])
        self.assertIn("eta", self.read(self.http_root / "handbook.git", landing["branch"]))

    def test_6_ssh_key_remote_lands_without_the_key_reaching_the_host(self):
        if not self.ssh_remote:
            self.skipTest("Docker is not running")
        steps = {step["step"]: step["status"] for step in self.cli("workspace", "check", "handbook-ssh")["steps"]}
        self.assertEqual((steps["read"], steps["push"]), ("ok", "ok"), steps)
        key = self.ssh_key.read_text().splitlines()
        body = [line for line in key if line and not line.startswith("-----")]
        landing = self.credentialed_journey("ssh", "journey-ssh", "theta", body)
        shown = subprocess.run(["git", "ls-remote", self.ssh_remote, landing["branch"]], check=True,
                               capture_output=True, text=True,
                               env={**os.environ, "GIT_SSH_COMMAND": self.ssh_command}).stdout
        self.assertTrue(shown.startswith(landing["landed_commit"]), shown)


LOCAL_VM_ADAPTER = REPOSITORY / "harnesses/claude-code/dist/rust-adapter/entry.js"
LOCAL_VM_PROVIDER = REPOSITORY / "harnesses/environments/local-vm/dist/rust-provider/main.js"
LOCAL_VM_CLAUDE = REPOSITORY / "harnesses/claude-code/fixtures/rust-native-claude.mjs"


def docker_runs() -> bool:
    return shutil.which("docker") is not None and subprocess.run(
        ["docker", "info"], capture_output=True).returncode == 0


@unittest.skipUnless(BINARY, "set SUPERTAG_E2E_BINARY to a supertag built with --features test-fixtures")
@unittest.skipUnless(docker_runs(), "the local-vm journey needs Docker")
@unittest.skipUnless(shutil.which("node") and LOCAL_VM_ADAPTER.exists() and LOCAL_VM_PROVIDER.exists(),
                     "build the Claude Code adapter and the local-vm provider: pnpm -r build")
class LocalVmJourney(Stack):
    """A remote Workspace whose Run runs commands in a local-vm container, on a Worker Host
    enrolled with a host Auth Key, and whose Session branch lands on the git server. The host runs
    the fixture Claude Code, so no model is called; the first run builds the container image."""

    timeout = 1_200

    @classmethod
    def setUpClass(cls):
        cls.binary = Path(BINARY).resolve()
        cls.temporary = tempfile.TemporaryDirectory(prefix="st-e2e-vm-")
        cls.root = Path(cls.temporary.name)
        cls.state = cls.root / "state"
        cls.state.mkdir(mode=0o700)
        repository = cls.root / "app"
        cls.server = cls.root / "server.git"
        repository.mkdir()
        git(repository, "init", "-q", "-b", "main")
        (repository / "workspace.txt").write_text(BASE)
        git(repository, "add", "-A")
        git(repository, "commit", "-qm", "Initial")
        git(cls.root, "init", "-q", "--bare", "-b", "main", str(cls.server))
        git(repository, "push", "-q", str(cls.server), "main")
        cls.port = free_port()
        (cls.state / "supertag.yaml").write_text(f"""version: 1
name: st-e2e-vm
services:
  control-plane:
    type: control-plane
    ports: ["127.0.0.1:{cls.port}"]
    provision:
      - apiVersion: supertag/v1
        kind: PermissionSet
        metadata: {{ name: run }}
        spec:
          permissions:
            - {{ target: runtime, action: files:write }}
            - {{ target: runtime, action: commands:execute }}
      - apiVersion: supertag/v1
        kind: Role
        metadata: {{ name: builder }}
        spec:
          purpose: "Run the requested command in the Workspace."
          permissionSets: [run]
""")
        cls.cli("up")
        cls.addClassCleanup(cls.down)
        cls.cli("workspace", "put", "handbook-vm", "--remote", f"file://{cls.server}", "--ref", "main")
        manifest = cls.root / "tag.yaml"
        manifest.write_text("""apiVersion: supertag/v1
kind: Tag
metadata: { name: vm }
spec:
  instructions: "Run the requested command."
  roles: [builder]
  execution: { harness: claude-code }
  workspace: { id: handbook-vm }
""")
        cls.cli("apply", "-f", str(manifest))
        # A Worker Host of its own: the Claude Code adapter with the fixture CLI, its remote
        # Workspace in a local-vm container on this machine's Docker.
        key = cls.cli("auth-key", "create", "vm-host", "--role", "host", "--tag", "vm")
        key = key["auth_key"] if isinstance(key, dict) else key.strip().split()[-1]
        host_state = cls.root / "host"
        control_plane = f"http://127.0.0.1:{cls.port}"
        cls.cli("host", "enroll", "vm-host", "--control-plane", control_plane,
                "--state-directory", str(host_state), "--auth-key", key)
        claude = cls.root / "claude-fixture.mjs"
        shutil.copy(LOCAL_VM_CLAUDE, claude)
        claude.chmod(0o700)
        node = shutil.which("node")
        docker = Path(shutil.which("docker")).parent
        environment = {**cls.environment(), "ANTHROPIC_API_KEY": "fixture-provider-key",
                       "PATH": f"{Path(node).parent}:{docker}:/usr/bin:/bin"}
        cls.host_log = open(cls.root / "host.log", "w")
        cls.host = subprocess.Popen(
            [str(cls.binary), "worklet", "--control-plane", control_plane,
             "--state-directory", str(host_state), "--harness", "claude-code",
             "--harness-model", "fixture-model", "--harness-entrypoint", str(LOCAL_VM_ADAPTER),
             "--harness-runtime", node, "--claude-path", str(claude),
             "--remote-workspace", "handbook-vm",
             "--local-vm-workspace-provider", node,
             "--local-vm-workspace-provider-arg", str(LOCAL_VM_PROVIDER)],
            env=environment, stdout=cls.host_log, stderr=subprocess.STDOUT)
        cls.addClassCleanup(cls.stop_host)

    @classmethod
    def stop_host(cls):
        cls.host.terminate()
        try:
            cls.host.wait(30)
        except subprocess.TimeoutExpired:
            cls.host.kill()
        cls.host_log.close()

    def test_a_local_vm_run_runs_commands_in_its_container_and_lands_its_session_branch(self):
        run_id = self.cli("run", "submit", "--tag", "vm", "--session", "journey-vm",
                           "local-vm-command")["run_id"]
        try:
            run = self.finished(run_id)
        except AssertionError:
            raise AssertionError((self.root / "host.log").read_text()[-4000:])
        # The command ran in the container: as its unprivileged user, on Linux, with no network.
        output = json.loads(run["result"])
        self.assertFalse(output["isError"], output)
        self.assertEqual(output["text"].splitlines()[:3], ["1000", "Linux", "lo"], output)
        # Its file returns with the Workspace, and the Session branch lands on the server.
        landing = self.landing("journey-vm", "branch")
        self.assertEqual(landing["state"], "landed", landing)
        self.assertEqual(git(self.server, "rev-parse", landing["branch"]).strip(),
                         run["workspace_delivery"]["head_commit"])
        landed = git(self.server, "show", f"{landing['branch']}:command-output.txt")
        self.assertEqual(landed.splitlines()[:3], ["1000", "Linux", "lo"])
        self.assertEqual(git(self.server, "show", "main:workspace.txt"), BASE)
        # The Run's container is gone.
        left = subprocess.run(["docker", "ps", "-aq", "--filter", f"label=supertag.runId={run_id}"],
                              capture_output=True, text=True).stdout
        self.assertEqual(left.strip(), "")


class CodexLocalVmJourney(Stack):
    """One live Codex turn on a remote Workspace whose sandbox is a local-vm container: Codex stays
    on the Worker Host with this machine's Codex sign-in, and its commands and file edits run in
    the container through Codex's exec-server. The delivery holds an apply_patch change and a
    command's output that only the container could produce (Linux, uid 1000), and the Session
    branch lands on the git server.

    Run with `--provider codex-local-vm`; it spends one small Codex turn. It needs Docker, the
    local-vm provider built, and Codex signed in with a file-backed login. The provider installs
    this machine's Codex version in its own image; SUPERTAG_E2E_CODEX_LINUX instead names a Linux
    `codex` binary of that version for an image of the journey's own
    (`SUPERTAG_LOCAL_VM_IMAGE`).
    """

    timeout = 900

    @classmethod
    def setUpClass(cls):
        if not (BINARY and PROVIDER == "codex-local-vm"):
            raise unittest.SkipTest("run with --provider codex-local-vm; it spends a Codex turn")
        linux_codex = os.environ.get("SUPERTAG_E2E_CODEX_LINUX")
        node = shutil.which("node")
        if not (docker_runs() and LOCAL_VM_PROVIDER.exists() and node):
            raise unittest.SkipTest("needs Docker, the local-vm provider, and Node")
        cls.binary = Path(BINARY).resolve()
        cls.temporary = tempfile.TemporaryDirectory(prefix="st-e2e-codex-")
        cls.root = Path(cls.temporary.name)
        cls.image = None
        if linux_codex:
            # The sandbox image: the local-vm base's essentials, plus this host's Codex version.
            version = subprocess.run(["codex", "--version"], capture_output=True, text=True,
                                     check=True).stdout.strip().removeprefix("codex-cli ")
            context = cls.root / "image"
            context.mkdir()
            shutil.copy(Path(linux_codex), context / "codex")
            (context / "Dockerfile").write_text("""FROM debian:bookworm-slim
RUN apt-get update \\
 && apt-get install -y --no-install-recommends ca-certificates git procps python3 \\
 && rm -rf /var/lib/apt/lists/* \\
 && useradd --create-home --shell /bin/bash --uid 1000 user \\
 && find / -xdev -type f -perm /6000 -exec chmod u-s,g-s {} +
COPY --chmod=755 codex /usr/local/bin/codex
USER user
WORKDIR /home/user
""")
            cls.image = f"supertag-e2e-codex:{version}"
            # The machine's own platform, as the local-vm provider runs its containers.
            native = "linux/arm64" if os.uname().machine in ("arm64", "aarch64") else "linux/amd64"
            subprocess.run(["docker", "build", "-q", "--platform", native, "-t", cls.image, str(context)],
                           check=True, capture_output=True)
            found = subprocess.run(["docker", "run", "--rm", "--platform", native, cls.image, "codex", "--version"],
                                   capture_output=True, text=True).stdout.strip()
            if found != f"codex-cli {version}":
                raise unittest.SkipTest(f"SUPERTAG_E2E_CODEX_LINUX is {found or 'not runnable'}, not codex-cli {version}")
        cls.state = cls.root / "state"
        cls.state.mkdir(mode=0o700)
        repository = cls.root / "app"
        cls.server = cls.root / "server.git"
        repository.mkdir()
        git(repository, "init", "-q", "-b", "main")
        (repository / "workspace.txt").write_text(BASE)
        git(repository, "add", "-A")
        git(repository, "commit", "-qm", "Initial")
        git(cls.root, "init", "-q", "--bare", "-b", "main", str(cls.server))
        git(repository, "push", "-q", str(cls.server), "main")
        cls.port = free_port()
        (cls.state / "supertag.yaml").write_text(f"""version: 1
name: st-e2e-codex
services:
  control-plane:
    type: control-plane
    ports: ["127.0.0.1:{cls.port}"]
    provision:
      - apiVersion: supertag/v1
        kind: PermissionSet
        metadata: {{ name: run }}
        spec:
          permissions:
            - {{ target: runtime, action: files:write }}
            - {{ target: runtime, action: commands:execute }}
      - apiVersion: supertag/v1
        kind: Role
        metadata: {{ name: builder }}
        spec:
          purpose: "Edit and run commands in the Workspace."
          permissionSets: [run]
""")
        cls.cli("up")
        cls.addClassCleanup(cls.down)
        cls.cli("workspace", "put", "handbook-codex", "--remote", f"file://{cls.server}", "--ref", "main")
        manifest = cls.root / "tag.yaml"
        manifest.write_text("""apiVersion: supertag/v1
kind: Tag
metadata: { name: codex-vm }
spec:
  instructions: "Do exactly what the request asks, then reply DONE."
  roles: [builder]
  execution: { harness: codex, models: [gpt-6-sol], efforts: [low] }
  workspace: { id: handbook-codex }
""")
        cls.cli("apply", "-f", str(manifest))
        key = cls.cli("auth-key", "create", "codex-vm-host", "--role", "host", "--tag", "codex-vm")
        key = key["auth_key"] if isinstance(key, dict) else key.strip().split()[-1]
        cls.host_state = cls.root / "host"
        control_plane = f"http://127.0.0.1:{cls.port}"
        cls.cli("host", "enroll", "codex-vm-host", "--control-plane", control_plane,
                "--state-directory", str(cls.host_state), "--auth-key", key)
        docker = Path(shutil.which("docker")).parent
        codex = Path(shutil.which("codex")).parent
        environment = {**cls.environment(),
                       "PATH": f"{codex}:{Path(node).parent}:{docker}:/usr/bin:/bin"}
        if cls.image:
            environment["SUPERTAG_LOCAL_VM_IMAGE"] = cls.image
        cls.host_log = open(cls.root / "host.log", "w")
        cls.host = subprocess.Popen(
            [str(cls.binary), "worklet", "--control-plane", control_plane,
             "--state-directory", str(cls.host_state), "--harness", "codex",
             "--harness-model", "gpt-6-sol",
             "--remote-workspace", "handbook-codex",
             "--local-vm-workspace-provider", node,
             "--local-vm-workspace-provider-arg", str(LOCAL_VM_PROVIDER)],
            env=environment, stdout=cls.host_log, stderr=subprocess.STDOUT)
        cls.addClassCleanup(cls.stop_host)
        if cls.image:
            cls.addClassCleanup(lambda: subprocess.run(["docker", "image", "rm", "-f", cls.image],
                                                       capture_output=True))

    @classmethod
    def stop_host(cls):
        cls.host.terminate()
        try:
            cls.host.wait(30)
        except subprocess.TimeoutExpired:
            cls.host.kill()
        cls.host_log.close()

    def test_a_codex_turn_edits_and_runs_commands_only_in_its_container(self):
        run_id = self.submit(
            "codex-vm", "journey-codex",
            "1. Use apply_patch to append the line `codex-remote` to workspace.txt. "
            "2. Run the shell command `uname -s > where.txt && id -u >> where.txt` in the "
            "working directory. Reply DONE.",
            harness="codex")
        def read():
            if self.host.poll() is not None:
                self.fail("the Worker Host exited:\n" + (self.root / "host.log").read_text()[-6000:])
            return self.cli("get", "run", run_id)
        run = self.until(f"Run {run_id}", read, lambda value: value["state"] in TERMINAL)
        self.assertEqual(run["state"], "RUN_STATE_SUCCEEDED",
                         (json.dumps(run), (self.root / "host.log").read_text()[-6000:]))
        landing = self.landing("journey-codex", "branch")
        self.assertEqual(landing["state"], "landed", landing)
        self.assertEqual(git(self.server, "rev-parse", landing["branch"]).strip(),
                         run["workspace_delivery"]["head_commit"])
        # The apply_patch change, made through the exec-server's file operations.
        self.assertEqual(git(self.server, "show", f"{landing['branch']}:workspace.txt"),
                         BASE + "codex-remote\n")
        # The command ran in the container: Linux, as its unprivileged user, never this host.
        self.assertEqual(git(self.server, "show", f"{landing['branch']}:where.txt").split(),
                         ["Linux", "1000"])
        self.assertNotEqual(os.uname().sysname, "Linux", "the proof needs a non-Linux host")
        self.assertEqual(git(self.server, "show", "main:workspace.txt"), BASE)
        left = subprocess.run(["docker", "ps", "-aq", "--filter", f"label=supertag.runId={run_id}"],
                              capture_output=True, text=True).stdout
        self.assertEqual(left.strip(), "")


class ModalJourney(Stack):
    """A remote Workspace on a Worker Host whose Workspaces run in Modal sandboxes: one Claude Code
    turn (a Modal host takes Claude Code, Cursor, or OpenCode, not Codex or an adapter) whose
    Session branch lands on an HTTPS-token server.

    The git server stays on loopback: the Worker Host reads the source and pushes the Session's
    branch itself, and only the checkout's files travel to the sandbox, so Modal never reaches it.
    It needs the Modal CLI signed in (`~/.modal.toml`; MODAL_PROFILE picks a profile other than
    the active one), an existing Modal app (SUPERTAG_E2E_MODAL_APP, default supertag-conformance),
    the Modal provider built (`pnpm --filter @supertag/worker-environment-modal build`), Node on
    PATH, the Claude Code bridge staged beside the CLI, and a Claude Code sign-in. One sandbox,
    for one turn of a few seconds; the provider takes no filesystem snapshot without a setup.
    """

    timeout = 900

    @classmethod
    def setUpClass(cls):
        if not (BINARY and PROVIDER == "modal"):
            raise unittest.SkipTest("run with --provider modal; it spends Modal and Claude Code credit")
        provider = REPOSITORY / "harnesses/environments/modal/dist/rust-provider/main.js"
        node = shutil.which("node")
        if not provider.exists() or node is None:
            raise unittest.SkipTest(f"build {provider} and put node on PATH")
        token_id, token_secret = cls.modal_token()
        cls.binary = Path(BINARY).resolve()
        cls.temporary = tempfile.TemporaryDirectory(prefix="st-e2e-modal-")
        cls.root = Path(cls.temporary.name)
        cls.state = cls.root / "state"
        cls.state.mkdir(mode=0o700)
        seed = cls.root / "seed"
        seed.mkdir()
        git(seed, "init", "-q", "-b", "main")
        (seed / "workspace.txt").write_text(BASE)
        git(seed, "add", "-A")
        git(seed, "commit", "-qm", "Initial")
        cls.http_root = cls.root / "http"
        cls.http_root.mkdir()
        git(cls.root, "init", "-q", "--bare", "-b", "main", str(cls.http_root / "handbook.git"))
        git(seed, "push", "-q", str(cls.http_root / "handbook.git"), "main")
        cls.http_remote = cls.serve_git_http(cls.http_root) + "/handbook.git"

        port = free_port()
        (cls.state / "supertag.yaml").write_text(f"""version: 1
name: st-e2e-modal
services:
  control-plane:
    type: control-plane
    ports: ["127.0.0.1:{port}"]
    provision:
      - apiVersion: supertag/v1
        kind: PermissionSet
        metadata: {{ name: edit }}
        spec:
          permissions:
            - {{ target: runtime, action: files:read }}
            - {{ target: runtime, action: files:write }}
            - {{ target: runtime, action: commands:execute }}
      - apiVersion: supertag/v1
        kind: Role
        metadata: {{ name: builder }}
        spec:
          purpose: "Make small, bounded repository changes and report what changed."
          permissionSets: [edit]
""")
        cls.cli("up")
        cls.addClassCleanup(cls.down)
        cls.cli("workspace", "credential", "add", "https-token", "--https-token", "--username", "supertag",
                extra={"SUPERTAG_WORKSPACE_TOKEN": TOKEN})
        cls.cli("workspace", "put", "handbook-modal", "--remote", cls.http_remote, "--ref", "main",
                "--credential", "https-token")
        manifest = cls.root / "tag.yaml"
        manifest.write_text("""apiVersion: supertag/v1
kind: Tag
metadata: { name: modal }
spec:
  instructions: "Make the smallest change that does what is asked. Commit nothing yourself. Be brief."
  roles: [builder]
  execution: { harness: claude-code }
  workspace: { id: handbook-modal }
""")
        cls.cli("apply", "-f", str(manifest))

        key = cls.cli("auth-key", "create", "modal-host", "--role", "host", "--all-tags")["auth_key"]
        cls.host_state = cls.root / "modal-host"
        cls.host_state.mkdir(mode=0o700)
        control_plane = f"http://127.0.0.1:{port}"
        cls.cli("host", "enroll", "modal-host", "--control-plane", control_plane,
                "--state-directory", str(cls.host_state), extra={"SUPERTAG_AUTH_KEY": key})
        environment = {key: value for key, value in os.environ.items() if not key.startswith(("SUPERTAG_", "MODAL_"))}
        environment.update({
            "MODAL_TOKEN_ID": token_id, "MODAL_TOKEN_SECRET": token_secret,
            "SUPERTAG_MODAL_WORKSPACE_APP": os.environ.get("SUPERTAG_E2E_MODAL_APP", "supertag-conformance"),
        })
        cls.host_log = (cls.root / "modal-host.log").open("w")
        host = subprocess.Popen(
            [str(cls.binary), "worklet", "--control-plane", control_plane,
             "--state-directory", str(cls.host_state), "--harness", "claude-code",
             "--remote-workspace", "handbook-modal",
             "--modal-workspace-provider", node, "--modal-workspace-provider-arg", str(provider)],
            env=environment, stdout=cls.host_log, stderr=subprocess.STDOUT)
        cls.addClassCleanup(cls.host_log.close)
        cls.addClassCleanup(host.wait, 60)
        cls.addClassCleanup(host.terminate)
        cls.modal_secrets = [token_secret]

    @staticmethod
    def modal_token() -> tuple[str, str]:
        """The Modal CLI's token for MODAL_PROFILE or its active profile, never printed."""
        import tomllib
        path = Path.home() / ".modal.toml"
        if not path.exists():
            raise unittest.SkipTest("sign in with the Modal CLI first (~/.modal.toml)")
        profiles = tomllib.loads(path.read_text())
        name = os.environ.get("MODAL_PROFILE") or next(
            (name for name, profile in profiles.items() if profile.get("active")), None)
        profile = profiles.get(name or "", {})
        if not profile.get("token_id") or not profile.get("token_secret"):
            raise unittest.SkipTest("no Modal token in the selected profile")
        return profile["token_id"], profile["token_secret"]

    def test_a_modal_sandbox_turn_lands_its_session_branch(self):
        run = self.finished(self.submit("modal", "journey-modal", edit_text("kappa"), harness="claude-code"))
        self.assertTrue(run["workspace_delivery"]["committed"], run["result"])
        landing = self.landing("journey-modal", "branch")
        self.assertEqual(landing["state"], "landed", landing)
        self.assertEqual(landing["landed_commit"], run["workspace_delivery"]["head_commit"])
        self.assertIn("kappa", self.read(self.http_root / "handbook.git", landing["branch"]))
        # Neither the git token nor the Modal token reaches the host's state (every checkout).
        self.assert_no_secret_on_disk(self.host_state, [TOKEN, *self.modal_secrets])


MULTI_HOST_VOLUME = os.environ.get("SUPERTAG_E2E_MULTI_HOST_VOLUME", "supertag-multi-host-e2e")
# The hosts run the mascc SuperTag ships: the Linux build mascc.lock pins, from mascc's GitHub
# Release, or from SUPERTAG_E2E_MASCC_DIR when it holds that release's assets.
MASCC_DIR = os.environ.get("SUPERTAG_E2E_MASCC_DIR")
# A developer's Linux build is an explicit, unpinned override. Never install it in the cache.
MASCC_BINARY = os.environ.get("SUPERTAG_E2E_MASCC_BINARY")
# Builds and runs Linux binaries; its toolchain is core/rust-toolchain.toml's.
# Linux of this machine's architecture, never an emulated one: the hosts run what is built.
NATIVE_PLATFORM = "linux/arm64" if os.uname().machine in ("arm64", "aarch64") else "linux/amd64"
# The containers run everything but their setup as an unprivileged user, whose login, home, and
# the Worker Hosts' state directory are distinctive, so the journey can check that none of them
# reaches the remote.
MULTI_HOST_LOGIN = "stigzq7"
MULTI_HOST_HOME = f"/home/{MULTI_HOST_LOGIN}"
MULTI_HOST_STATE = "/var/lib/st-state-zq7"
MULTI_HOST_DOCKERFILE = f"""FROM rust:1.93.1-bookworm
RUN apt-get update && apt-get install -y --no-install-recommends \\
    ca-certificates git openssl pkg-config libsecret-1-dev python3 procps \\
    && rm -rf /var/lib/apt/lists/*
RUN useradd --create-home --home-dir {MULTI_HOST_HOME} --shell /bin/sh {MULTI_HOST_LOGIN}
"""
# Run the release's version and commit check in Linux, where the binary can execute.
MULTI_HOST_BUNDLE = r"""install -m 0755 /src/mascc/mascc /cache/bin/mascc
PYTHONPATH=/src/supertag/scripts python3 -B -c 'import native_archive as n; n.check_mascc("/cache/bin/mascc", n.mascc_lock())'
"""
MULTI_HOST_BUILD = r"""set -eu
export CARGO_HOME=/cache/cargo RUSTUP_TOOLCHAIN=1.93.1
export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
mkdir -p /cache/bin
CARGO_TARGET_DIR=/cache/target/supertag cargo build --locked --quiet \
  --manifest-path /src/supertag/core/Cargo.toml -p supertag-cli --features test-fixtures \
  --bin supertag --bin supertag-fixture-adapter
install -m 0755 /cache/target/supertag/debug/supertag /cache/target/supertag/debug/supertag-fixture-adapter /cache/bin/
"""
# The Control Plane's container: a CA and the git server's certificate, the remotes, and the
# Control Plane's supertag.yaml. The Worker Host containers share its network, so the Control
# Plane and the git server are on their loopback.
MULTI_HOST_CONTROL_PLANE = r"""set -eu
mkdir -p /tls /srv/git /seed/src /cp-state && chmod 700 /cp-state
cd /tls
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj /CN=supertag-e2e-ca \
  -keyout ca.key -out ca.crt 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj /CN=127.0.0.1 -keyout git.key -out git.csr 2>/dev/null
printf 'subjectAltName=IP:127.0.0.1\nbasicConstraints=CA:FALSE\n' > extensions
openssl x509 -req -in git.csr -CA ca.crt -CAkey ca.key -CAcreateserial -days 2 \
  -extfile extensions -out git.crt 2>/dev/null
cp ca.crt /usr/local/share/ca-certificates/supertag-e2e.crt && update-ca-certificates >/dev/null
cd /seed
git init -q -b main .
for i in $(seq 1 30); do echo "line $i"; done > src/x.txt
git add -A && git -c user.name=Operator -c user.email=operator@example.com commit -qm Initial
for name in app app-meta; do
  git init -q --bare -b main "/srv/git/$name.git"
  git push -q "/srv/git/$name.git" main
done
cat > /cp-state/supertag.yaml <<YAML
version: 1
name: st-multi-host
services:
  control-plane:
    type: control-plane
    ports: ["127.0.0.1:7801"]
    provision:
      - apiVersion: supertag/v1
        kind: PermissionSet
        metadata: { name: edit }
        spec:
          permissions:
            - { target: runtime, action: files:write }
      - apiVersion: supertag/v1
        kind: Role
        metadata: { name: builder }
        spec:
          purpose: "Make small, bounded repository changes and report what changed."
          permissionSets: [edit]
YAML
chmod 600 /cp-state/supertag.yaml
chown -R {login} /cp-state /srv /tls
""".replace("{login}", MULTI_HOST_LOGIN)
MULTI_HOST_CONTROL_PLANE_URL = "http://127.0.0.1:7801"
MULTI_HOST_GIT = "https://127.0.0.1:8443"


class MultiHostJourney(Stack):
    """mascc across Worker Hosts: two Linux containers, each its own Worker Host with its own
    Worklet, mascc, and state directory, run Sessions of one remote Workspace. A third container
    runs the Control Plane and the Workspace's git server, over HTTPS with a token, so the hosts
    move mascc's refs with the coordination credential the Control Plane grants. The hosts run the
    fixture adapter, which reports its edits to mascc as an adapter does.

    A Session on host b that edits the lines a Session on host a edited gets a conflict naming
    host a's work within about two exchanges. The Control Plane records it, so host b's turn may
    message host a's Session, which takes the message as its next Run. Each host pushes only its
    own log and work in progress, and nothing under refs/mascc/ names a host's home, login, or
    state directory. Then the same in metadata mode: no work in progress reaches the remote.

    Run with `--provider multi-host`. It needs Docker. It builds Linux binaries of supertag (this
    checkout, with the fixture adapter) in Docker, for this machine's architecture, and runs the
    Linux mascc that mascc.lock pins, downloaded from mascc's GitHub Release (or taken from
    SUPERTAG_E2E_MASCC_DIR) and checked against the lock. It keeps the Cargo cache, the target
    directory, and the binaries in the one Docker volume
    SUPERTAG_E2E_MULTI_HOST_VOLUME (default supertag-multi-host-e2e). `docker volume rm` it to
    reclaim the space. Each host's state has its own disposable Docker volume. To test a local
    Linux build instead, set SUPERTAG_E2E_MASCC_BINARY to its executable. Only that path uses
    --workspace-mascc directly. SUPERTAG_E2E_BINARY is not used."""

    timeout = 600

    @classmethod
    def setUpClass(cls):
        if PROVIDER != "multi-host":
            raise unittest.SkipTest("run with --provider multi-host: it builds Linux binaries in Docker")
        if not docker_runs():
            raise unittest.SkipTest("the multi-host journey needs Docker")
        cls.run_id = "st-mh-" + os.urandom(4).hex()
        cls.token = "e2e-" + os.urandom(16).hex()
        cls.temporary = tempfile.TemporaryDirectory(prefix="st-e2e-mh-")
        cls.root = Path(cls.temporary.name)
        cls.addClassCleanup(cls.temporary.cleanup)
        cls.image = cls.build_image()
        cls.build_binaries()
        cls.addClassCleanup(cls.remove_containers)
        cls.control_plane = cls.container("cp", network=None, environment={"SUPERTAG_E2E_GIT_TOKEN": cls.token})
        cls.docker("exec", "--user", "root", cls.control_plane, "sh", "-c", MULTI_HOST_CONTROL_PLANE)
        cls.docker("exec", "-d", cls.control_plane, "sh", "-c",
                   "exec python3 /scripts/test_e2e_journeys.py --serve-git /srv/git 8443 /tls/git.crt "
                   "/tls/git.key /srv/git-pushes.log > /srv/git-server.log 2>&1")
        cls.docker("exec", "-d", "-e", "SUPERTAG_STATE_DIR=/cp-state", cls.control_plane, "sh", "-c",
                   "exec /cache/bin/supertag up --foreground > /tmp/cp.log 2>&1")
        deadline = time.monotonic() + 120
        while subprocess.run(cls.exec_cli("get", "workspaces"), capture_output=True).returncode:
            if time.monotonic() > deadline:
                raise AssertionError("the Control Plane did not start:\n" + cls.logs(cls.control_plane, "/tmp/cp.log"))
            time.sleep(1)
        cls.cli("workspace", "credential", "add", "git-token", "--https-token", "--username", "supertag",
                extra={"SUPERTAG_WORKSPACE_TOKEN": cls.token})
        for name, content in (("app", "full"), ("app-meta", "metadata")):
            cls.cli("workspace", "put", name, "--remote", f"{MULTI_HOST_GIT}/{name}.git", "--ref", "main",
                    "--credential", "git-token", "--mascc", content)
        tags = []
        for tag, workspace in (("alpha", "app"), ("beta", "app"), ("gamma", "app-meta"), ("delta", "app-meta")):
            tags.append(f"""apiVersion: supertag/v1
kind: Tag
metadata: {{ name: {tag} }}
spec:
  instructions: "Make the requested change."
  roles: [builder]
  workspace: {{ id: {workspace} }}
""")
        cls.write(cls.control_plane, "/tmp/tags.yaml", "---\n".join(tags))
        cls.cli("apply", "-f", "/tmp/tags.yaml")
        ca = cls.docker("exec", cls.control_plane, "cat", "/tls/ca.crt")
        # Host a runs alpha and gamma, host b beta and delta.
        cls.hosts = {}
        for host, tags in (("a", ("alpha", "gamma")), ("b", ("beta", "delta"))):
            cls.hosts[host] = cls.start_host(f"host-{host}", tags, ca)

    @classmethod
    def start_host(cls, name: str, tags: tuple[str, str], ca: str) -> str:
        key = cls.cli("auth-key", "create", name, "--role", "host",
                      *(argument for tag in tags for argument in ("--tag", tag)))
        key = key["auth_key"] if isinstance(key, dict) else key.strip().split()[-1]
        container = cls.container(name, network=cls.control_plane)
        cls.write(container, "/usr/local/share/ca-certificates/supertag-e2e.crt", ca, user="root")
        cls.docker("exec", "--user", "root", container, "sh", "-c",
                   f"update-ca-certificates && chmod 700 {MULTI_HOST_STATE} "
                   f"&& chown {MULTI_HOST_LOGIN} {MULTI_HOST_STATE}")
        # The supervisor reads this same restricted enrollment. No Auth Key goes in the YAML.
        state = f"{MULTI_HOST_STATE}/hosts/{name}"
        cls.docker("exec", container, "/cache/bin/supertag", "host", "enroll", name,
                   "--control-plane", MULTI_HOST_CONTROL_PLANE_URL, "--state-directory", state,
                   "--auth-key", key)
        if MASCC_BINARY:
            command = [
                "worklet", "--control-plane", MULTI_HOST_CONTROL_PLANE_URL, "--state-directory", state,
                "--adapter", "/cache/bin/supertag-fixture-adapter", "--adapter-arg", "--journey",
                "--remote-workspace", "app", "--remote-workspace", "app-meta",
                "--workspace-mascc", "app=/opt/mascc-local", "--workspace-mascc", "app-meta=/opt/mascc-local",
            ]
        else:
            cls.write(container, f"{MULTI_HOST_STATE}/supertag.yaml", f"""version: 1
services:
  {name}:
    type: host
    control-plane: {MULTI_HOST_CONTROL_PLANE_URL}
    adapter: /cache/bin/supertag-fixture-adapter
    adapter-args: [--journey]
    workspaces:
      app: {{ remote: true, mascc: true }}
      app-meta: {{ remote: true, mascc: true }}
""")
            command = ["up", "--foreground"]
        cls.docker("exec", "-d", "-e", f"SUPERTAG_STATE_DIR={MULTI_HOST_STATE}", container, "sh", "-c",
                   'exec /cache/bin/supertag "$@" > /tmp/host.log 2>&1', "sh", *command)
        return container

    # Docker.

    @classmethod
    def docker(cls, *args: str, input: str | None = None, check: bool = True) -> str:
        done = subprocess.run(["docker", *args], input=input, capture_output=True, text=True, timeout=1800)
        if check and done.returncode:
            raise AssertionError(f"docker {' '.join(args[:3])} failed:\n{done.stdout[-2000:]}\n{done.stderr[-4000:]}")
        return done.stdout

    @classmethod
    def build_image(cls) -> str:
        context = cls.root / "image"
        context.mkdir()
        (context / "Dockerfile").write_text(MULTI_HOST_DOCKERFILE)
        import hashlib
        image = "supertag-multi-host-e2e:" + hashlib.sha256((NATIVE_PLATFORM + MULTI_HOST_DOCKERFILE).encode()).hexdigest()[:12]
        if subprocess.run(["docker", "image", "inspect", image], capture_output=True).returncode:
            cls.docker("build", "--platform", NATIVE_PLATFORM, "--tag", image, str(context))
        return image

    @classmethod
    def build_binaries(cls):
        mounts = []
        build = MULTI_HOST_BUILD
        if MASCC_BINARY:
            if MASCC_DIR:
                raise ValueError("set only one of SUPERTAG_E2E_MASCC_BINARY and SUPERTAG_E2E_MASCC_DIR")
            binary = Path(MASCC_BINARY).resolve(strict=True)
            if not binary.is_file() or not os.access(binary, os.X_OK):
                raise ValueError("SUPERTAG_E2E_MASCC_BINARY must be an executable Linux binary")
        else:
            import native_archive
            platform = "linux-" + NATIVE_PLATFORM.removeprefix("linux/")
            lock = native_archive.mascc_lock(REPOSITORY)
            mascc = native_archive.unpack_mascc(
                native_archive.fetch_mascc(lock, platform, cls.root / "mascc-download", MASCC_DIR),
                cls.root / "mascc")
            mounts = ["--mount", f"type=bind,src={mascc},dst=/src/mascc,readonly"]
            build += MULTI_HOST_BUNDLE
        cls.docker("volume", "create", MULTI_HOST_VOLUME)
        cls.docker("run", "--rm", "--platform", NATIVE_PLATFORM, "--label", f"org.supertag.e2e={cls.run_id}",
                   "--mount", f"type=volume,src={MULTI_HOST_VOLUME},dst=/cache",
                   "--mount", f"type=bind,src={REPOSITORY},dst=/src/supertag,readonly",
                   *mounts, cls.image, "sh", "-c", build)

    @classmethod
    def container(cls, name: str, network: str | None, environment: dict[str, str] | None = None) -> str:
        """A long-running container of the image, with the cache volume read-only, whose
        processes run as MULTI_HOST_LOGIN; with `network`, in that container's network namespace."""
        arguments = ["run", "-d", "--init", "--platform", NATIVE_PLATFORM, "--name", f"{cls.run_id}-{name}", "--label", f"org.supertag.e2e={cls.run_id}",
                     "--user", MULTI_HOST_LOGIN, "--env", f"USER={MULTI_HOST_LOGIN}", "--env", f"LOGNAME={MULTI_HOST_LOGIN}",
                     "--mount", f"type=volume,src={MULTI_HOST_VOLUME},dst=/cache,readonly",
                     "--mount", f"type=bind,src={REPOSITORY / 'scripts'},dst=/scripts,readonly"]
        if network:
            # A fresh anonymous volume for each host. The mascc store must stay off overlayfs.
            arguments += ["--network", f"container:{network}", "--mount", f"type=volume,dst={MULTI_HOST_STATE}"]
            if MASCC_BINARY:
                arguments += ["--mount", f"type=bind,src={Path(MASCC_BINARY).resolve()},dst=/opt/mascc-local,readonly"]
        for key, value in (environment or {}).items():
            arguments += ["--env", f"{key}={value}"]
        return cls.docker(*arguments, cls.image, "sleep", "infinity").strip()

    @classmethod
    def remove_containers(cls):
        owned = cls.docker("ps", "-aq", "--filter", f"label=org.supertag.e2e={cls.run_id}").split()
        if owned:
            # -v removes the anonymous host volumes, leaving the named build cache intact.
            cls.docker("rm", "-f", "-v", *owned)

    @classmethod
    def write(cls, container: str, path: str, text: str, user: str = MULTI_HOST_LOGIN):
        cls.docker("exec", "-i", "--user", user, container, "sh", "-c", f"cat > '{path}'", input=text)

    @classmethod
    def logs(cls, container: str, path: str) -> str:
        return cls.docker("exec", container, "tail", "-c", "6000", path, check=False)

    @classmethod
    def exec_cli(cls, *args: str, extra: dict[str, str] | None = None) -> list[str]:
        environment = ["-e", "SUPERTAG_STATE_DIR=/cp-state"]
        for key, value in (extra or {}).items():
            environment += ["-e", f"{key}={value}"]
        return ["docker", "exec", *environment, cls.control_plane, "/cache/bin/supertag", *args]

    @classmethod
    def cli(cls, *args: str, extra: dict[str, str] | None = None):
        done = subprocess.run(cls.exec_cli(*args, extra=extra), capture_output=True, text=True, timeout=300)
        if done.returncode != 0:
            raise AssertionError(f"supertag {' '.join(args)} failed:\n{done.stdout}\n{done.stderr}")
        try:
            return json.loads(done.stdout)
        except json.JSONDecodeError:
            return done.stdout

    # The remote and the Sessions.

    def remote_refs(self, workspace: str) -> dict[str, str]:
        listed = self.docker("exec", self.control_plane, "git", "--git-dir", f"/srv/git/{workspace}.git",
                             "for-each-ref", "--format=%(refname) %(objectname)")
        return dict(line.split(" ", 1) for line in listed.splitlines() if line)

    def host_logs(self, workspace: str) -> dict[str, str]:
        """Each host's mascc log on the remote, by host."""
        return {ref.removeprefix("refs/mascc/hosts/").removesuffix("/log"): value
                for ref, value in self.remote_refs(workspace).items()
                if ref.startswith("refs/mascc/hosts/") and ref.endswith("/log")}

    def pushes(self, workspace: str) -> list[list[dict[str, str]]]:
        """The ref updates of each push to `workspace`'s remote, as the git server saw them."""
        log = self.docker("exec", self.control_plane, "cat", "/srv/git-pushes.log", check=False)
        return [push["refs"] for push in map(json.loads, log.splitlines())
                if push["repository"] == f"/{workspace}.git"]

    def host_output(self, host: str) -> str:
        container = self.hosts[host]
        output = self.logs(container, "/tmp/host.log")
        if not MASCC_BINARY:
            output += self.logs(container, f"{MULTI_HOST_STATE}/logs/hosts/host-{host}.log")
        return output

    def turn(self, tag: str, session: str, prompt: str) -> dict:
        run_id = self.cli("run", "submit", "--tag", tag, "--session", session, prompt)["run_id"]
        try:
            run = self.finished(run_id)
        except AssertionError as error:
            raise AssertionError(f"{error}\nhost a:\n{self.host_output('a')}\n"
                                 f"host b:\n{self.host_output('b')}") from None
        answer = json.loads(run["result"])
        self.assertTrue(answer["attached"], f"the checkout was not attached to mascc: {run['result']}\nhost logs:\n{self.host_output('a')}\n{self.host_output('b')}")
        return {**run, "answer": answer}

    def journey(self, workspace: str, first: str, second: str, label: str) -> list[dict]:
        """Tag `first` on host a edits lines 10-20; then Tag `second` on host b edits the same
        lines, and probes until mascc reports a conflict with the first's work. The Control Plane
        records it, so host b's turn messages host a's Session, which takes the message as its
        next Run. Returns host b's turns."""
        one = self.turn(first, f"mh-{label}-a", f"mascc-edit: src/x.txt 10-20 {first}")
        key = f"{first}/{one['session_id']}"
        # Its finish exchange pushed its log before the Run was reported.
        self.until(f"host a's mascc log on {workspace}", lambda: self.host_logs(workspace), lambda logs: len(logs) == 1)
        turns = [self.turn(second, f"mh-{label}-b", f"mascc-edit: src/x.txt 10-20 {second}")]
        # A conflict mascc reports names the other Session's task key; the Control Plane records
        # it, and the turn messages that Session.
        conflicted = lambda turn: key in turn["answer"]["conflicts"]
        # Each turn's checkout starts an exchange; between turns, the 45-second timer does.
        while not any(map(conflicted, turns)) and len(turns) < 4:
            time.sleep(25)
            turns.append(self.turn(second, f"mh-{label}-b", "mascc-probe"))
        heard = [turn["answer"] for turn in turns]
        print(f"\n[{label}] host b's Session heard: {json.dumps(heard, ensure_ascii=False)}", file=sys.stderr)
        self.assertTrue(any(map(conflicted, turns)),
                        f"mascc never reported a conflict with {key} to host b's Session: {heard}\n"
                        f"host b:\n{self.host_output('b')}")
        warned = next(turn["answer"] for turn in turns if conflicted(turn))
        self.assertEqual(warned["refused"], [], warned)
        self.assertIn(key, warned["recorded"], warned)
        sent = [message for message in warned["messaged"] if message["session"] == key]
        self.assertEqual(len(sent), 1, warned)
        self.assertTrue(sent[0]["run_id"], f"message_session to {key} started no Run: {warned}")
        # Host a's Session takes the message as its next Run, from host b's Session.
        message = self.finished(sent[0]["run_id"])
        self.assertEqual(message["session_id"], one["session_id"], message)
        self.assertIn(f"{second}/{turns[0]['session_id']}", message["result"], message)
        self.assertIn("<session-message ", message["result"], message)
        self.assertIn("Both of us changed src/x.txt", message["result"], message)
        logs = self.until(f"both hosts' mascc logs on {workspace}", lambda: self.host_logs(workspace),
                          lambda logs: len(logs) == 2)
        self.assert_only_own_refs(workspace, set(logs))
        self.assert_no_machine_local_ids(workspace)
        return turns

    def assert_no_machine_local_ids(self, workspace: str):
        """No object under refs/mascc/ on the remote names a host's home directory, its login, or
        the Worker Host's state directory (every checkout and mascc store is under it)."""
        # Every object reachable from refs/mascc/: the paths rev-list names them by, then each
        # commit and blob's content (a tree's entries are those paths).
        listed = subprocess.run(
            ["docker", "exec", self.control_plane, "sh", "-c",
             f"cd /srv/git/{workspace}.git && git for-each-ref --format='%(objectname)' refs/mascc/ "
             "| xargs git rev-list --objects > /tmp/objects && cat /tmp/objects && cut -d' ' -f1 /tmp/objects "
             "| git cat-file --batch-check='%(objectname) %(objecttype)' | awk '$2 != \"tree\" {print $1}' "
             "| git cat-file --batch"],
            capture_output=True, check=True, timeout=120).stdout.decode(errors="replace")
        self.assertIn("src/x.txt", listed, "the remote's refs/mascc/ objects were not read")
        for local in (MULTI_HOST_HOME, MULTI_HOST_LOGIN, MULTI_HOST_STATE):
            at = listed.find(local)
            self.assertEqual(at, -1, f"{local} reached refs/mascc/ on {workspace}: {listed[max(0, at - 300):at + 300]}")

    def assert_only_own_refs(self, workspace: str, hosts: set[str]):
        """Every push of mascc's refs moved one host's own log and work in progress, nothing else
        under refs/mascc/, and no branch but Session branches."""
        for ref in self.remote_refs(workspace):
            self.assertTrue(ref == "refs/heads/main" or ref.startswith("refs/heads/supertag/session/")
                            or ref.startswith("refs/mascc/wip/")
                            or (ref.startswith("refs/mascc/hosts/") and ref.endswith("/log")), ref)
        pushed = self.pushes(workspace)
        self.assertTrue(pushed, "the git server saw no push")
        for push in pushed:
            names = [update["ref"] for update in push]
            logs = {name.removeprefix("refs/mascc/hosts/").removesuffix("/log")
                    for name in names if name.startswith("refs/mascc/hosts/")}
            mascc = [name for name in names if name.startswith("refs/mascc/")]
            if mascc:
                # One host's own refs per push, never a branch with them.
                self.assertEqual(len(mascc), len(names), push)
                self.assertLessEqual(len(logs), 1, push)
                self.assertTrue(logs <= hosts, push)
                for name in mascc:
                    self.assertTrue(name.startswith("refs/mascc/wip/") or name.endswith("/log"), name)
            else:
                self.assertTrue(all(name.startswith("refs/heads/supertag/session/") for name in names), push)

    def test_1_a_session_on_another_host_is_warned_about_the_same_lines(self):
        self.journey("app", "alpha", "beta", "full")
        # Full content: each open work's state is on the remote.
        self.assertTrue(any(ref.startswith("refs/mascc/wip/") for ref in self.remote_refs("app")),
                        self.remote_refs("app"))

    def test_2_metadata_only_puts_no_work_in_progress_on_the_remote(self):
        self.journey("app-meta", "gamma", "delta", "metadata")
        self.assertFalse(any(ref.startswith("refs/mascc/wip/") for ref in self.remote_refs("app-meta")),
                         self.remote_refs("app-meta"))


class MultiHostSetupTest(unittest.TestCase):
    """Exercise the real setup commands without Docker, downloads, or a running Control Plane."""

    def setUp(self):
        class Journey(MultiHostJourney):
            run_id = "test-run"
            image = "test-image"
            root = Path("/test")
            control_plane = "cp"
            docker = Mock(return_value="container")
            cli = Mock(return_value={"auth_key": "one-use"})

        self.journey = Journey
        self.archive = Mock()
        self.enterContext(patch.dict(sys.modules, native_archive=self.archive))
        self.enterContext(patch.dict(globals(), MASCC_BINARY=None, MASCC_DIR=None))

    def test_restricted_hosts_use_the_pinned_bundle_for_both_modes(self):
        journey = self.journey
        journey.build_binaries()
        self.archive.fetch_mascc.assert_called_once_with(
            self.archive.mascc_lock.return_value, "linux-" + NATIVE_PLATFORM.split("/")[1],
            journey.root / "mascc-download", None)
        self.assertIn('n.check_mascc("/cache/bin/mascc", n.mascc_lock())', journey.docker.call_args.args[-1])
        for name, tags in (("host-a", ("alpha", "gamma")), ("host-b", ("beta", "delta"))):
            journey.docker.reset_mock()
            journey.start_host(name, tags, "certificate")
            journey.cli.assert_called_with("auth-key", "create", name, "--role", "host",
                                           "--tag", tags[0], "--tag", tags[1])
            calls = journey.docker.call_args_list
            self.assertIn(f"type=volume,dst={MULTI_HOST_STATE}", calls[0].args)
            enrollment = next(call.args for call in calls if "enroll" in call.args)
            self.assertIn(f"{MULTI_HOST_STATE}/hosts/{name}", enrollment)
            self.assertEqual(enrollment[-2:], ("--auth-key", "one-use"))
            config = next(call.kwargs["input"] for call in calls if "supertag.yaml" in call.args[-1])
            self.assertIn(f"{name}:\n    type: host", config)
            self.assertNotIn("one-use", config)
            for workspace in ("app", "app-meta"):
                self.assertIn(workspace + ": { remote: true, mascc: true }", config)
            self.assertEqual(calls[-1].args[-2:], ("up", "--foreground"))
            self.assertIn(f"SUPERTAG_STATE_DIR={MULTI_HOST_STATE}", calls[-1].args)
            self.assertNotIn("--workspace-mascc", str(calls))

    def test_only_a_local_build_uses_explicit_worklet_flags(self):
        journey = self.journey
        with patch.dict(globals(), MASCC_BINARY=sys.executable):
            journey.build_binaries()
            self.archive.fetch_mascc.assert_not_called()
            self.assertNotIn("install -m 0755 /src/mascc", journey.docker.call_args.args[-1])
            journey.docker.reset_mock()
            journey.start_host("host-a", ("alpha", "gamma"), "certificate")
        calls = journey.docker.call_args_list
        self.assertIn(f"type=bind,src={Path(sys.executable).resolve()},dst=/opt/mascc-local,readonly", calls[0].args)
        self.assertIn("worklet", calls[-1].args)
        self.assertEqual(calls[-1].args[-4:], ("--workspace-mascc", "app=/opt/mascc-local",
                                              "--workspace-mascc", "app-meta=/opt/mascc-local"))

    def test_local_asset_directory_still_requires_a_verified_release(self):
        self.archive.fetch_mascc.side_effect = ValueError("archive digest mismatch")
        with patch.dict(globals(), MASCC_DIR="/assets"), self.assertRaisesRegex(ValueError, "digest mismatch"):
            self.journey.build_binaries()
        self.assertEqual(self.archive.fetch_mascc.call_args.args[-1], "/assets")
        self.journey.docker.assert_not_called()

    def test_cleanup_removes_only_this_runs_containers_and_anonymous_volumes(self):
        self.journey.docker.return_value = "one\ntwo\n"
        self.journey.remove_containers()
        listed, removed = self.journey.docker.call_args_list
        self.assertEqual(listed.args, ("ps", "-aq", "--filter", "label=org.supertag.e2e=test-run"))
        self.assertEqual(removed.args, ("rm", "-f", "-v", "one", "two"))


class PushedRefsTest(unittest.TestCase):
    """The git server's reading of a push, which MultiHostJourney's assertions rely on."""

    def test_the_updates_of_a_receive_pack_request_are_read_up_to_its_pack(self):
        def line(text: bytes) -> bytes:
            return f"{len(text) + 4:04x}".encode() + text
        zero, one = "0" * 40, "1" * 40
        body = (line(f"{zero} {one} refs/mascc/hosts/st-a.1/log\0report-status atomic\n".encode())
                + line(f"{one} {zero} refs/mascc/wip/ws-1\n".encode()) + b"0000PACK\x00\x00\x00\x02")
        self.assertEqual(pushed_refs(body), [
            {"old": zero, "new": one, "ref": "refs/mascc/hosts/st-a.1/log"},
            {"old": one, "new": zero, "ref": "refs/mascc/wip/ws-1"},
        ])
        self.assertEqual(pushed_refs(b"0000"), [])


if __name__ == "__main__":
    if "--serve-git" in sys.argv:
        index = sys.argv.index("--serve-git")
        root, port, certificate, key, push_log = sys.argv[index + 1:index + 6]
        serve_git_https(root, int(port), certificate, key, push_log)
        sys.exit(0)
    if "--provider" in sys.argv:
        index = sys.argv.index("--provider")
        os.environ["SUPERTAG_E2E_PROVIDER"] = sys.argv[index + 1]
        del sys.argv[index:index + 2]
        PROVIDER = os.environ["SUPERTAG_E2E_PROVIDER"]
        journeys = {"modal": "ModalJourney", "codex-local-vm": "CodexLocalVmJourney",
                    "multi-host": "MultiHostJourney"}
        if PROVIDER not in journeys:
            sys.exit("--provider takes modal, codex-local-vm, or multi-host")
        # The provider journey runs alone; the other journeys keep their own flags.
        if not any(arg.startswith(journeys[PROVIDER]) for arg in sys.argv[1:]):
            sys.argv.append(journeys[PROVIDER])
    if "--harness" in sys.argv:
        index = sys.argv.index("--harness")
        os.environ["SUPERTAG_E2E_HARNESS"] = sys.argv[index + 1]
        del sys.argv[index:index + 2]
        HARNESS = os.environ["SUPERTAG_E2E_HARNESS"]
        Journeys.timeout = 600
    unittest.main()
