#!/usr/bin/env python3
"""Optional Linux user-menu installer for the unsigned RouteRune CI preview.

No elevated permissions, network calls, service/profile changes or auto-start.
Quit RouteRune and disconnect any managed tunnel before uninstalling.
"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sys

APP_ID = "cc.sidalikharef.RouteRune"
APP_DIR = "routerune-preview"
MARKER = ".routerune-preview-install"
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


def install(source: Path, root: Path) -> Path:
    revision = verify_bundle(source)
    destination, launcher = locations(root)
    if destination.exists() or destination.is_symlink() or launcher.exists() or launcher.is_symlink():
        raise ValueError("An existing RouteRune preview or launcher was found; nothing overwritten.")
    if launcher.parent.is_symlink():
        raise ValueError("Refusing to install through a symlinked applications directory.")
    root.mkdir(parents=True, exist_ok=True)
    launcher.parent.mkdir(parents=True, exist_ok=True)
    destination.mkdir(mode=0o700, exist_ok=False)
    copied: set[str] = set()
    launcher_created = False
    try:
        for name in sorted(PAYLOAD | {"SHA256SUMS"}):
            # Open exclusively: no pre-existing file or symlink is overwritten.
            with (destination / name).open("xb") as target:
                copied.add(name)
                with (source / name).open("rb") as stream:
                    shutil.copyfileobj(stream, target)
            (destination / name).chmod(0o755 if name == "routerune-desktop" else 0o644)
        if verify_bundle(destination) != revision:
            raise ValueError("Staged files changed during install.")
        with (destination / MARKER).open("x", encoding="ascii") as marker:
            copied.add(MARKER)
            marker.write(f"{APP_ID}\n{revision}\n")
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
    if destination.is_symlink() or not destination.is_dir():
        raise ValueError("No regular RouteRune preview installation found.")
    # Do not recursively remove unknown files, user preferences or edited
    # launchers; fail closed and leave them for the owner to inspect.
    if {item.name for item in destination.iterdir()} != INSTALLED:
        raise ValueError("Installed directory contains unexpected or missing files; nothing removed.")
    revision = verify_bundle(destination)
    marker = destination / MARKER
    if not regular(marker) or marker.read_text(encoding="ascii") != f"{APP_ID}\n{revision}\n":
        raise ValueError("Installation ownership marker is invalid; nothing removed.")
    if launcher.parent.is_symlink() or not regular(launcher) or launcher.read_text(encoding="utf-8") != launcher_text(destination):
        raise ValueError("Launcher was modified or removed; nothing removed.")
    launcher.unlink()
    remove_own_files(destination, INSTALLED)


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["install", "uninstall"])
    args = parser.parse_args()
    if sys.platform != "linux" or os.geteuid() == 0:
        parser.exit(1, "Use this helper as your ordinary Linux desktop user, without sudo.\n")
    root = Path(os.environ.get("XDG_DATA_HOME") or (Path.home() / ".local/share"))
    try:
        if args.action == "install":
            launcher = install(Path(__file__).resolve().parent, root)
            print(f"Installed RouteRune preview launcher: {launcher}")
        else:
            uninstall(root)
            print("RouteRune preview launcher and unchanged bundled files removed.")
    except (OSError, ValueError, UnicodeError) as exc:
        parser.exit(1, f"RouteRune preview: {exc}\n")


if __name__ == "__main__":
    main()
