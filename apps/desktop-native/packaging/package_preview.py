"""Stage an unsigned native CI preview folder; never install or publish anything."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import struct
import tomllib

NATIVE = Path(__file__).resolve().parents[1]
ROOT = NATIVE.parents[1]
APP_ID = "cc.sidalikharef.RouteRune"


def digest(path: Path) -> str:
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify_binary(path: Path, platform: str) -> None:
    """The current CI matrix ships x86-64 binaries; reject a mismatched input."""
    with path.open("rb") as stream:
        header = stream.read(64)
        if platform == "linux":
            if (
                len(header) < 64 or header[:6] != b"\x7fELF\x02\x01"
                or struct.unpack_from("<H", header, 18)[0] != 62
            ):
                raise ValueError("Expected a little-endian x86-64 ELF preview.")
        elif platform == "windows":
            if len(header) < 64 or header[:2] != b"MZ":
                raise ValueError("Expected a Windows PE preview.")
            offset = struct.unpack_from("<I", header, 60)[0]
            if offset < 64 or offset > path.stat().st_size - 26:
                raise ValueError("Invalid PE header offset.")
            stream.seek(offset)
            pe = stream.read(26)
            if pe[:6] != b"PE\x00\x00\x64\x86" or pe[24:26] != b"\x0b\x02":
                raise ValueError("Expected an x86-64 PE32+ preview.")
        else:
            raise ValueError("Unsupported preview platform.")


def stage(binary: Path, platform: str, revision: str, output: Path) -> None:
    if not re.fullmatch(r"[0-9a-f]{40}", revision):
        raise ValueError("Revision must be the exact full Git SHA.")
    if binary.is_symlink() or not binary.is_file():
        raise ValueError("Preview binary must be a regular file.")
    verify_binary(binary, platform)
    with (NATIVE / "Cargo.toml").open("rb") as manifest:
        version = tomllib.load(manifest)["package"]["version"]
    binary_name = "routerune-desktop.exe" if platform == "windows" else "routerune-desktop"
    files = {
        binary_name: binary,
        "logo.svg": NATIVE / "assets" / "logo.svg",
        "LICENSE": ROOT / "LICENSE",
        "README.md": NATIVE / "README.md",
    }
    if platform == "linux":
        files["install-linux.py"] = NATIVE / "packaging" / "install_linux.py"
    output.mkdir(parents=True, exist_ok=False)
    try:
        for name, source in files.items():
            target = output / name
            shutil.copyfile(source, target)
            target.chmod(0o755 if name == binary_name else 0o644)
        info = {
            "app_id": APP_ID,
            "version": version,
            "revision": revision,
            "platform": platform,
            "architecture": "x86_64",
            "distribution": "unsigned-development-preview",
        }
        (output / "build-info.json").write_text(
            json.dumps(info, indent=2, sort_keys=True) + "\n", encoding="utf-8"
        )
        names = sorted([*files, "build-info.json"])
        (output / "SHA256SUMS").write_bytes(
            "".join(f"{digest(output / name)}  {name}\n" for name in names).encode("ascii")
        )
    except Exception:
        # This call created this previously nonexistent destination. Remove
        # only files this staging operation owns; never recurse into it.
        for name in [*files, "build-info.json", "SHA256SUMS"]:
            (output / name).unlink(missing_ok=True)
        output.rmdir()
        raise


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--platform", choices=["linux", "windows"], required=True)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    stage(args.binary, args.platform, args.revision, args.output)
    print(f"Staged unsigned preview: {args.output}")


if __name__ == "__main__":
    main()
