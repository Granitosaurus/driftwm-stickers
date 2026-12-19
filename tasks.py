"""Release tasks.

    inv test                 # smoke test + window unit tests
    inv tarball              # build dist/driftwm-stickers-<version>-<arch>-linux.tar.gz
    inv release 0.3.0        # bump version, test, commit, tag, push, GitHub release + tarball
    inv release 0.3.0 --dry-run   # everything except commit/tag/push/upload

`release` pushes and publishes, so it refuses to run on a dirty tree or off `main`.
The tarball holds a static (musl) window built through nix, so it runs on any distro.
"""
import re
import shutil
import tarfile
from pathlib import Path

from invoke import Exit, task

ROOT = Path(__file__).parent
ARCH = "x86_64"
VERSION_FILES = [ROOT / "flake.nix", ROOT / "client/Cargo.toml"]


def current_version():
    return re.search(r'^version = "([^"]+)"', (ROOT / "client/Cargo.toml").read_text(), re.M)[1]


@task
def test(c):
    """Smoke test the script and unit-test the window."""
    c.run("bash tests/smoke.sh")
    # Through nix: buildRustPackage runs `cargo test` in its check phase, and a bare
    # `cargo` needs a rustup default that not every machine has.
    c.run("nix build .#sticker-window --no-link")


@task
def tarball(c):
    """Build dist/driftwm-stickers-<version>-x86_64-linux.tar.gz."""
    version = current_version()
    name = f"driftwm-stickers-{version}-{ARCH}-linux"
    out = c.run("nix build .#sticker-window-static --no-link --print-out-paths").stdout.strip()
    dist, stage = ROOT / "dist", ROOT / "dist" / name
    shutil.rmtree(dist, ignore_errors=True)
    (stage / "bin").mkdir(parents=True)
    shutil.copy(ROOT / "bin/driftwm-stickers", stage / "bin")
    shutil.copy(f"{out}/bin/driftwm-sticker-window", stage / "bin")
    shutil.copytree(ROOT / "presets", stage / "share/driftwm-stickers/presets")
    for f in ("README.md",):
        shutil.copy(ROOT / f, stage)
    (stage / "bin/driftwm-sticker-window").chmod(0o755)
    path = dist / f"{name}.tar.gz"
    with tarfile.open(path, "w:gz") as t:
        t.add(stage, arcname=name)
    shutil.rmtree(stage)
    print(path)
    return path


@task
def release(c, version, dry_run=False):
    """Cut a release: bump, test, commit, tag, push, publish with tarball."""
    version = version.lstrip("v")
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise Exit("version must look like 0.3.0")
    tag = f"v{version}"
    if c.run("git status --porcelain", hide=True).stdout.strip():
        raise Exit("working tree is dirty; commit or stash first")
    if c.run("git branch --show-current", hide=True).stdout.strip() != "main":
        raise Exit("release from main")
    if c.run(f"git tag -l {tag}", hide=True).stdout.strip():
        raise Exit(f"{tag} already exists")

    old = current_version()
    for f in VERSION_FILES:
        f.write_text(re.sub(rf'version = "{re.escape(old)}"', f'version = "{version}"', f.read_text()))
    # Cargo.lock records the crate version too; sed it rather than needing cargo.
    lock = ROOT / "client/Cargo.lock"
    lock.write_text(re.sub(
        rf'(name = "driftwm-sticker-window"\nversion = ")[^"]+', rf"\g<1>{version}", lock.read_text()))
    c.run("git add -A")  # flakes only see tracked files
    try:
        test(c)
        path = tarball(c)
    except BaseException:
        dry_run = True  # a failed build must not leave the bump behind
        raise
    finally:
        if dry_run:
            print("reverting version bump")
            c.run("git reset -q --hard")
    if dry_run:
        print(f"dry run: built {path}")
        return
    c.run(f'git commit -m "release {tag}"')
    c.run(f'git tag -a {tag} -m "{tag}"')
    c.run("git push origin main")
    c.run(f"git push origin {tag}")
    c.run(f'gh release create {tag} "{path}" --title {tag} --generate-notes')
