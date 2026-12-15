# /// script
# requires-python = ">=3.13"
# dependencies = ["PyYAML==6.0.3"]
# ///
"""Assemble and test a complete Linux release in disposable Debian 12 containers.

Accepts a clean exact source HEAD. Nothing is uploaded, installed on the host, or
published. Docker may emulate the selected architecture; the binaries and all
runtime helpers are executed under that architecture before output is accepted.
With --cargo-cache, that host directory is also mounted writable as the build's Cargo
registry and target directory (see native_release.py --cargo-cache). With --builder-cache, the
builder image's layers come from, and with --save-builder-cache go back to, the GitHub Actions
cache, so a release run rebuilds the image only when its Dockerfile or entrypoint changes.
The mascc tarball that mascc.lock pins is fetched and verified on the host (from --mascc-dir, or
downloaded from mascc's public GitHub Release) and mounted read-only into the build.
"""
import argparse
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import uuid

from native_archive import ArchiveError, REPO, digest, fetch_mascc, mascc_lock, require
from release_archive import validate_release


def verify_source(repo, commit):
    require(re.fullmatch(r"[a-f0-9]{40}", commit), "provide the full expected source commit")
    require(subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=repo, text=True).strip() == commit,
            "source HEAD differs from the expected commit")
    require(not subprocess.check_output(["git", "status", "--porcelain", "--untracked-files=no"], cwd=repo),
            "source has tracked changes")


def build_command(target, image, context, builder_cache=None, save_builder_cache=False):
    """The command that builds the builder image. Without a cache scope it is a plain local
    `docker build`. With one, buildx reads the image's layers from the GitHub Actions cache under
    that scope, writes them back only when asked, and loads the image into Docker."""
    if builder_cache is None:
        require(not save_builder_cache, "saving the builder cache needs a cache scope")
        return ["docker", "build", "--platform", target, "--tag", image, str(context)]
    require(re.fullmatch(r"[A-Za-z0-9._-]{1,100}", builder_cache), "invalid builder cache scope")
    command = ["docker", "buildx", "build", "--platform", target, "--tag", image, "--load",
               "--cache-from", f"type=gha,scope={builder_cache}"]
    if save_builder_cache:
        command += ["--cache-to", f"type=gha,scope={builder_cache},mode=max"]
    return command + [str(context)]


def build_builder(root, platform, builder_cache=None, save_builder_cache=False):
    """Builds the platform's builder image from a context under `root`. Returns the image's tag,
    its ID, and the context directory."""
    context = root / "context"
    context.mkdir()
    for source, name in ((REPO / "deploy/docker/rust-release.Dockerfile", "Dockerfile"),
                         (REPO / "scripts/native_release_container.sh", "native_release_container.sh")):
        shutil.copyfile(source, context / name)
    target = "linux/" + platform.removeprefix("linux-")
    image = "supertag-native-release-builder:" + platform + "-" + digest(context / "Dockerfile")[:12]
    subprocess.run(build_command(target, image, context, builder_cache, save_builder_cache), check=True)
    image_id = subprocess.check_output(["docker", "image", "inspect", "--format", "{{.Id}}", image], text=True).strip()
    return image, image_id, context


def package(repo, commit, output, platform, profile="release", cargo_cache=None,
            builder_cache=None, save_builder_cache=False, mascc_dir=None):
    require(platform in ("linux-amd64", "linux-arm64"), "Docker release platform must be Linux amd64 or arm64")
    require(profile in ("dev", "release"), "unknown release profile")
    verify_source(repo, commit)
    output = output.resolve()
    require(not output.exists(), "release output directory already exists")
    output.mkdir(mode=0o700, parents=True)
    cache_mount = []
    if cargo_cache is not None:
        cargo_cache = cargo_cache.resolve()
        cargo_cache.mkdir(mode=0o700, parents=True, exist_ok=True)
        cache_mount = ["--mount", f"type=bind,src={cargo_cache},dst=/cargo-cache",
                       "--env", "SUPERTAG_BUILD_CARGO_CACHE=/cargo-cache"]
    identifier = "supertag-release-" + uuid.uuid4().hex[:12]
    target = "linux/" + platform.removeprefix("linux-")
    with tempfile.TemporaryDirectory(prefix=identifier + "-") as temporary:
        root = Path(temporary)
        bundle = root / "source.bundle"
        mascc = fetch_mascc(mascc_lock(repo), platform, root / "mascc", mascc_dir).parent
        subprocess.run(["git", "bundle", "create", bundle, "HEAD"], cwd=repo, check=True)
        image, image_id, context = build_builder(root, platform, builder_cache, save_builder_cache)
        try:
            subprocess.run(["docker", "run", "--rm", "--init", "--name", identifier,
                "--platform", target, "--cpus", "2", "--memory", "6g",
                "--label", f"org.supertag.release-rehearsal={identifier}",
                "--user", f"{os.getuid()}:{os.getgid()}",
                "--mount", f"type=bind,src={bundle},dst=/input/source.bundle,readonly",
                "--mount", f"type=bind,src={mascc},dst=/input/mascc,readonly",
                "--mount", f"type=bind,src={output},dst=/output", *cache_mount,
                "--env", f"SUPERTAG_BUILD_COMMIT={commit}", "--env", f"SUPERTAG_BUILD_PLATFORM={platform}",
                "--env", f"SUPERTAG_BUILD_PROFILE={profile}", image_id], check=True)
        finally:
            owned = subprocess.check_output(["docker", "ps", "--all", "--quiet", "--filter",
                f"label=org.supertag.release-rehearsal={identifier}"], text=True, timeout=30).split()
            if owned:
                subprocess.run(["docker", "rm", "--force", *owned], stdout=subprocess.DEVNULL,
                               stderr=subprocess.DEVNULL, timeout=30, check=True)
        archives = list(output.glob("*.tar.gz"))
        require(len(archives) == 1, "builder did not return exactly one complete archive")
        archive = archives[0]
        manifest = validate_release(archive)
        require(manifest["source"]["commit"] == commit and manifest["platform"] == platform
                and manifest["profile"] == profile, "builder output source/platform/profile differs")
        for suffix in (".build.json", ".smoke.json", ".install-smoke.json"):
            receipt = json.loads(Path(str(archive) + suffix).read_text())
            require(receipt["archive_sha256"] == digest(archive), "builder receipt archive digest differs")
        Path(str(archive) + ".builder.json").write_text(json.dumps({
            "format": "supertag-native-container-build-v1", "source_commit": commit,
            "source_bundle_sha256": digest(bundle), "archive_sha256": digest(archive), "platform": platform,
            "builder_image": image, "builder_image_id": image_id,
            "dockerfile_sha256": digest(context / "Dockerfile"),
            "entrypoint_sha256": digest(context / "native_release_container.sh"),
            "published": False}, indent=2, sort_keys=True) + "\n")
    return archive


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", type=Path, default=REPO)
    parser.add_argument("--commit")
    parser.add_argument("--platform", choices=("linux-amd64", "linux-arm64"), required=True)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--profile", choices=("dev", "release"), default="release")
    parser.add_argument("--cargo-cache", type=Path, help="host directory mounted as the build's Cargo registry and target directory")
    parser.add_argument("--mascc-dir", type=Path, metavar="DIR",
                        help="take the mascc tarball mascc.lock pins from DIR instead of downloading it")
    parser.add_argument("--builder-cache", metavar="SCOPE",
                        help="read the builder image's layers from the GitHub Actions cache under SCOPE (needs buildx and the Actions runtime variables)")
    parser.add_argument("--save-builder-cache", action="store_true",
                        help="also write the builder image's layers back under --builder-cache's scope")
    parser.add_argument("--builder-only", action="store_true",
                        help="build the builder image and stop, such as to fill the builder cache")
    args = parser.parse_args()
    if not args.builder_only and (args.commit is None or args.output is None):
        parser.error("--commit and --output are required unless --builder-only")
    try:
        if args.builder_only:
            with tempfile.TemporaryDirectory(prefix="supertag-release-builder-") as temporary:
                print(build_builder(Path(temporary), args.platform, args.builder_cache, args.save_builder_cache)[0])
            return
        print(package(args.repo.resolve(), args.commit, args.output, args.platform, args.profile, args.cargo_cache,
                      args.builder_cache, args.save_builder_cache, args.mascc_dir))
    except (ArchiveError, OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f"container release: {error}\n")


if __name__ == "__main__":
    main()
