#!/usr/bin/env python3
"""Upgrades from every supported release to this build keep the local services' data.

For each published release from SUPPORTED_FROM on, older than this build, the script downloads
that release's archive for this platform, starts its local services in a throwaway state
directory, records a Tag and a Run, and stops them. Then this build's `supertag up` starts on
the same state directory, migrates its database, and must still list that Tag and Run.

    cargo build -p supertag-cli --bin supertag
    SUPERTAG_UPGRADE_BINARY=core/target/debug/supertag python3 scripts/test_upgrades.py

SUPERTAG_UPGRADE_FROM names releases to test instead, separated by commas. Without
SUPERTAG_UPGRADE_BINARY every case is skipped. The Worker Host's adapter is /usr/bin/true, so no
harness, model, or credential is used.
"""

import json
import os
import platform
import shutil
import subprocess
import tarfile
import tempfile
import unittest
import urllib.request
from pathlib import Path

REPOSITORY = "atemaguer/supertag"
# Releases from here on speak this build's protocol major; older ones cannot connect to it.
SUPPORTED_FROM = (0, 3, 17)
BINARY = os.environ.get("SUPERTAG_UPGRADE_BINARY", "")
TIMEOUT = 180


def version_tuple(text: str) -> tuple[int, ...]:
    return tuple(int(part) for part in text.lstrip("v").split("-")[0].split("."))


def this_platform() -> str:
    system = {"Darwin": "darwin", "Linux": "linux"}[platform.system()]
    machine = {"arm64": "arm64", "aarch64": "arm64", "x86_64": "amd64"}[platform.machine()]
    return f"{system}-{machine}"


def current_version(binary: str) -> tuple[int, ...]:
    output = subprocess.run(
        [binary, "--version"], check=True, capture_output=True, text=True
    ).stdout
    return version_tuple(output.split()[1])


def releases_to_test(current: tuple[int, ...]) -> list[str]:
    configured = os.environ.get("SUPERTAG_UPGRADE_FROM", "").strip()
    if configured:
        return [name.strip().lstrip("v") for name in configured.split(",") if name.strip()]
    request = urllib.request.Request(
        f"https://api.github.com/repos/{REPOSITORY}/releases?per_page=100",
        headers={"Accept": "application/vnd.github+json", "User-Agent": "supertag-upgrade-test"},
    )
    token = os.environ.get("GH_TOKEN") or os.environ.get("GITHUB_TOKEN")
    if token:
        request.add_header("Authorization", f"Bearer {token}")
    with urllib.request.urlopen(request, timeout=60) as response:
        releases = json.load(response)
    names = [
        release["tag_name"].lstrip("v")
        for release in releases
        if not release["draft"] and not release["prerelease"]
    ]
    return sorted(
        (name for name in names if SUPPORTED_FROM <= version_tuple(name) < current),
        key=version_tuple,
    )


def install(version: str, into: Path) -> Path:
    """Downloads and unpacks release `version`'s archive for this platform; returns its supertag."""
    root = f"supertag-{version}-{this_platform()}-complete"
    url = f"https://github.com/{REPOSITORY}/releases/download/v{version}/{root}.tar.gz"
    archive = into / f"{root}.tar.gz"
    with urllib.request.urlopen(url, timeout=300) as response, archive.open("wb") as file:
        shutil.copyfileobj(response, file)
    with tarfile.open(archive) as tar:
        tar.extractall(into, filter="data")
    return into / root / "supertag"


class Machine:
    """A throwaway home and state directory shared by two releases of `supertag`."""

    def __init__(self, root: Path):
        self.home = root / "home"
        self.home.mkdir()
        self.state = self.home / ".supertag"
        self.state.mkdir(mode=0o700)
        (self.state / "supertag.yaml").write_text(
            json.dumps(
                {
                    "services": {
                        "control-plane": {"type": "control-plane", "ports": ["127.0.0.1:0"]},
                        "laptop": {"type": "host", "adapter": "/usr/bin/true"},
                    }
                }
            )
        )
        os.chmod(self.state / "supertag.yaml", 0o600)

    def run(self, binary: Path | str, *args: str) -> str:
        environment = {
            "HOME": str(self.home),
            "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
            "TMPDIR": tempfile.gettempdir(),
        }
        result = subprocess.run(
            [str(binary), *args, "--state-directory", str(self.state)],
            env=environment,
            capture_output=True,
            text=True,
            timeout=TIMEOUT,
        )
        if result.returncode != 0:
            raise AssertionError(
                f"{binary} {' '.join(args)} failed ({result.returncode}):\n{result.stdout}\n{result.stderr}"
            )
        return result.stdout


def predates_run_rename(version: str) -> bool:
    """Whether `version` predates 0.3.40, which renamed Task to Run."""
    return tuple(int(part) for part in version.split(".")[:3]) < (0, 3, 40)


@unittest.skipUnless(BINARY, "set SUPERTAG_UPGRADE_BINARY to the supertag to upgrade to")
class Upgrades(unittest.TestCase):
    def test_every_supported_release_upgrades_with_its_data(self):
        releases = releases_to_test(current_version(BINARY))
        self.assertTrue(releases, "no supported release to upgrade from")
        for version in releases:
            with self.subTest(release=version), tempfile.TemporaryDirectory() as directory:
                root = Path(directory).resolve()
                old = install(version, root)
                machine = Machine(root)
                machine.run(old, "up")
                try:
                    machine.run(old, "tag", "put", "lead", "--instructions", "Lead the work.")
                    # Releases before 0.3.40 call a Run a Task.
                    noun = "task" if predates_run_rename(version) else "run"
                    run = json.loads(
                        machine.run(
                            old, noun, "submit", "--tag", "lead", "--session", "upgrade", "Hello."
                        )
                    )[f"{noun}_id"]
                finally:
                    machine.run(old, "down", "--force")
                # This build starts on the older release's state and migrates it.
                machine.run(BINARY, "up")
                try:
                    tags = json.loads(machine.run(BINARY, "get", "tags"))
                    self.assertIn("lead", [tag["tag_id"] for tag in tags["tags"]], tags)
                    found = json.loads(machine.run(BINARY, "get", "run", run))
                    self.assertEqual(found["run_id"], run)
                    self.assertEqual(found["tag_id"], "lead")
                finally:
                    machine.run(BINARY, "down", "--force")


if __name__ == "__main__":
    unittest.main()
