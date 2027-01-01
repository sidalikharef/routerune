#!/usr/bin/env python3
"""Optional Linux user-menu installer for the unsigned RouteRune CI preview.

No elevated permissions, network calls, service/profile changes or auto-start.
Disconnect any managed tunnel and quit RouteRune before updating or uninstalling.
"""

import argparse
from contextlib import contextmanager
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sys
import tempfile

APP_ID = "cc.sidalikharef.RouteRune"
APP_DIR = "routerune-preview"
MARKER = ".routerune-preview-install"
LOCK = ".routerune-preview-operation.lock"
PAYLOAD = {
    "routerune-desktop", "logo.svg", "LICENSE", "README.md",
    "build-info.json", "install-linux.py",
}
INSTALLED = PAYLOAD | {"SHA256SUMS", MARKER}


def regular(path: Path) -> bool:
    return path.is_file() and not path.is_symlink()


def checksum(path: Path) -> str:
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_bundle(source: Path) -> str:
    """Verify only an exact, fixed list of regular files; reject path traversal."""
    manifest = source / "SHA256SUMS"
    if not regular(manifest) or manifest.stat().st_size > 2048:
        raise ValueError("Missing or invalid preview checksum manifest.")
    expected = {}
    for line in manifest.read_text(encoding="ascii").splitlines():
        match = re.fullmatch(r"([0-9a-f]{64})  ([A-Za-z0-9._-]+)", line)
        if not match or match[2] not in PAYLOAD or match[2] in expected:
            raise ValueError("Unexpected filename or duplicate checksum entry.")
        expected[match[2]] = match[1]
    if set(expected) != PAYLOAD:
        raise ValueError("Preview bundle is missing required checksums.")
    for name, digest in expected.items():
        path = source / name
        if not regular(path) or checksum(path) != digest:
            raise ValueError(f"Checksum mismatch or invalid file: {name}")
    info = json.loads((source / "build-info.json").read_text(encoding="utf-8"))
    if not isinstance(info, dict):
        raise ValueError("Invalid preview build metadata.")
    revision = info.get("revision", "")
    if (
        info.get("app_id") != APP_ID or info.get("platform") != "linux"
        or info.get("architecture") != "x86_64"
        or info.get("distribution") != "unsigned-development-preview"
        or not isinstance(revision, str) or not re.fullmatch(r"[0-9a-f]{40}", revision)
    ):
        raise ValueError("Bundle is not a RouteRune Linux x86-64 preview.")
    return revision


def locations(root: Path) -> tuple[Path, Path]:
    if not root.is_absolute() or any(
        char in str(root) for char in ('"', "'", "\\", "%", "$", "`", "\n", "\r", "\t")
    ):
        raise ValueError("Use an absolute XDG data path without desktop-entry reserved characters.")
    return root / APP_DIR, root / "applications" / f"{APP_ID}.desktop"


def launcher_text(destination: Path) -> str:
    # Absolute paths survive desktop environments that do not include
    # ~/.local/bin in their graphical-session PATH. Spaces are quoted in Exec.
    return (
        "[Desktop Entry]\n"
        "Type=Application\n"
        "Name=RouteRune\n"
        "Comment=Local-first route measurement (development preview)\n"
        f'Exec="{destination / "routerune-desktop"}"\n'
        f"Icon={destination / 'logo.svg'}\n"
        "Terminal=false\n"
        "Categories=Network;\n"
    )


def remove_own_files(destination: Path, filenames: set[str]) -> None:
    for name in filenames:
        (destination / name).unlink(missing_ok=True)
    destination.rmdir()


@contextmanager
def operation_lock(root: Path):
    """Serialize cooperating preview operations without following a lock symlink."""
    path = root / LOCK
    try:
        fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    except FileExistsError:
        raise ValueError("Another preview operation or stale lock exists; nothing changed.") from None
    identity = os.fstat(fd)
    try:
        yield
    finally:
        os.close(fd)
        try:
            current = path.lstat()
            if (current.st_dev, current.st_ino) == (identity.st_dev, identity.st_ino):
                path.unlink()
        except FileNotFoundError:
            pass


def copy_payload(source: Path, destination: Path, revision: str, copied: set[str]) -> None:
    for name in sorted(PAYLOAD | {"SHA256SUMS"}):
        with (destination / name).open("xb") as target:
            copied.add(name)
            with (source / name).open("rb") as stream:
                shutil.copyfileobj(stream, target)
        (destination / name).chmod(0o755 if name == "routerune-desktop" else 0o644)
    if verify_bundle(destination) != revision:
        raise ValueError("Staged files changed during operation.")
    with (destination / MARKER).open("x", encoding="ascii") as marker:
        copied.add(MARKER)
        marker.write(f"{APP_ID}\n{revision}\n")


def verify_owned_payload(destination: Path) -> str:
    if destination.is_symlink() or not destination.is_dir():
        raise ValueError("No regular RouteRune preview installation found.")
    if {item.name for item in destination.iterdir()} != INSTALLED:
        raise ValueError("Installed directory contains unexpected or missing files; nothing changed.")
    revision = verify_bundle(destination)
    marker = destination / MARKER
    if not regular(marker) or marker.read_text(encoding="ascii") != f"{APP_ID}\n{revision}\n":
        raise ValueError("Installation ownership marker is invalid; nothing changed.")
    return revision


def verify_installation(destination: Path, launcher: Path) -> str:
    revision = verify_owned_payload(destination)
    if launcher.parent.is_symlink() or not regular(launcher) or launcher.read_text(encoding="utf-8") != launcher_text(destination):
        raise ValueError("Launcher was modified or removed; nothing changed.")
    return revision


def install(source: Path, root: Path) -> Path:
    revision = verify_bundle(source)
    destination, launcher = locations(root)
    if destination.exists() or destination.is_symlink() or launcher.exists() or launcher.is_symlink():
        raise ValueError("An existing RouteRune preview or launcher was found; nothing overwritten.")
    if launcher.parent.is_symlink():
        raise ValueError("Refusing to install through a symlinked applications directory.")
    root.mkdir(parents=True, exist_ok=True)
    with operation_lock(root):
        if destination.exists() or destination.is_symlink() or launcher.exists() or launcher.is_symlink():
            raise ValueError("An existing RouteRune preview or launcher was found; nothing overwritten.")
        if launcher.parent.is_symlink():
            raise ValueError("Refusing to install through a symlinked applications directory.")
        launcher.parent.mkdir(parents=True, exist_ok=True)
        destination.mkdir(mode=0o700, exist_ok=False)
        copied: set[str] = set()
        launcher_created = False
        try:
            copy_payload(source, destination, revision, copied)
            with launcher.open("x", encoding="utf-8") as entry:
                launcher_created = True
                entry.write(launcher_text(destination))
        except Exception:
            if launcher_created:
                launcher.unlink()
            remove_own_files(destination, copied)
            raise
    return launcher


def uninstall(root: Path) -> None:
    destination, launcher = locations(root)
    if not root.is_dir():
        raise ValueError("No regular RouteRune preview installation found.")
    with operation_lock(root):
        verify_installation(destination, launcher)
        launcher.unlink()
        remove_own_files(destination, INSTALLED)


@dataclass(frozen=True)
class UpdateResult:
    launcher: Path
    previous_revision: str
    revision: str
    retained_backup: Path | None = None


def safe_cleanup(directory: Path, names: set[str]) -> bool:
    """Remove only an operation's known files, never unexpected content."""
    if not directory.exists() and not directory.is_symlink():
        return True
    try:
        if directory.is_symlink() or not directory.is_dir() or {p.name for p in directory.iterdir()} != names:
            return False
        remove_own_files(directory, names)
        return True
    except OSError:
        return False


def update(source: Path, root: Path, *, confirmed: bool = False) -> UpdateResult:
    """Explicit user-local preview update. No program launch, network or OS action."""
    if not confirmed:
        raise ValueError("Disconnect any managed tunnel and quit RouteRune, then explicitly confirm.")
    revision = verify_bundle(source)
    destination, launcher = locations(root)
    if not root.is_dir():
        raise ValueError("No regular RouteRune preview installation found.")
    with operation_lock(root):
        old_revision = verify_installation(destination, launcher)
        if old_revision == revision:
            # Identity is the same; leave both owned payload and launcher alone.
            return UpdateResult(launcher, old_revision, revision)
        stage = Path(tempfile.mkdtemp(prefix=".routerune-preview-stage-", dir=root))
        backup = None
        copied: set[str] = set()
        old_moved = False
        new_moved = False
        success = False
        try:
            copy_payload(source, stage, revision, copied)
            if verify_owned_payload(stage) != revision or verify_installation(destination, launcher) != old_revision:
                raise ValueError("Preview changed before update; nothing replaced.")
            backup = Path(tempfile.mkdtemp(prefix=".routerune-preview-backup-", dir=root))
            # Linux rename within the same directory is atomic. A reserved
            # empty backup directory cannot overwrite arbitrary file content.
            os.rename(destination, backup)
            old_moved = True
            try:
                os.rename(stage, destination)
                new_moved = True
                if verify_installation(destination, launcher) != revision:
                    raise ValueError("Updated preview metadata did not match.")
                success = True
            except Exception as failure:
                try:
                    if new_moved:
                        if verify_owned_payload(destination) != revision or stage.exists() or stage.is_symlink():
                            raise ValueError("New preview changed before rollback.")
                        os.rename(destination, stage)
                        new_moved = False
                    if destination.exists() or destination.is_symlink() or verify_owned_payload(backup) != old_revision:
                        raise ValueError("Cannot safely restore the verified previous preview.")
                    os.rename(backup, destination)
                    old_moved = False
                except (OSError, ValueError) as rollback_error:
                    # Preserve both owned payloads on ambiguous external edits.
                    raise ValueError("Update failed and automatic rollback could not be verified. Previous preview backup retained for manual inspection.") from rollback_error
                raise ValueError("Update failed; previous preview restored unchanged.") from failure
        finally:
            if not new_moved:
                safe_cleanup(stage, copied)
            if backup is not None and not old_moved:
                safe_cleanup(backup, set())
        retained = None
        if success and backup is not None and old_moved:
            try:
                verified = verify_owned_payload(backup) == old_revision
            except (OSError, ValueError):
                verified = False
            if not verified or not safe_cleanup(backup, INSTALLED):
                retained = backup
        return UpdateResult(launcher, old_revision, revision, retained)

def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["install", "update", "uninstall"])
    parser.add_argument("--confirm-disconnected-and-quit", action="store_true", help="Confirm you already disconnected any managed tunnel and quit RouteRune before updating.")
    args = parser.parse_args()
    if sys.platform != "linux" or os.geteuid() == 0:
        parser.exit(1, "Use this helper as your ordinary Linux desktop user, without sudo.\n")
    root = Path(os.environ.get("XDG_DATA_HOME") or (Path.home() / ".local/share"))
    try:
        if args.action == "install":
            launcher = install(Path(__file__).resolve().parent, root)
            print(f"Installed RouteRune preview launcher: {launcher}")
        elif args.action == "update":
            result = update(Path(__file__).resolve().parent, root, confirmed=args.confirm_disconnected_and_quit)
            if result.previous_revision == result.revision:
                print("This preview revision is already installed; nothing changed.")
            else:
                print(f"Updated RouteRune preview: {result.previous_revision[:12]} → {result.revision[:12]}")
                if result.retained_backup is not None:
                    print(f"Previous preview backup retained for manual inspection: {result.retained_backup}")
        else:
            uninstall(root)
            print("RouteRune preview launcher and unchanged bundled files removed.")
    except (OSError, ValueError, UnicodeError) as exc:
        parser.exit(1, f"RouteRune preview: {exc}\n")


if __name__ == "__main__":
    main()
