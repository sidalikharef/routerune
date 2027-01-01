"""Offline integrity check for an extracted unsigned RouteRune preview.

Run this from a trusted source checkout, never from the downloaded bundle.
No binary execution, installation, network access, or filesystem writes.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat
import struct
import tomllib

from package_preview import NATIVE, APP_ID

MAX_MANIFEST = 2048
MAX_SIDECAR = 4096
MAX_BINARY = 512 * 1024 * 1024
MAX_TEXT = 2 * 1024 * 1024
REPARSE_POINT = getattr(stat, "FILE_ATTRIBUTE_REPARSE_POINT", 0x400)


def safe_stat(path: Path, *, directory=False):
    info = path.lstat()
    expected = stat.S_ISDIR if directory else stat.S_ISREG
    if (not expected(info.st_mode)
            or getattr(info, "st_file_attributes", 0) & REPARSE_POINT
            or (not directory and info.st_nlink != 1)):
        raise ValueError("Unexpected file type.")
    return info


def identity(info):
    return (info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns,
            info.st_ctime_ns, info.st_mode, info.st_nlink)


def open_regular(path, maximum):
    before = safe_stat(path)
    if not 0 < before.st_size <= maximum:
        raise ValueError("File size outside expected bounds.")
    flags = os.O_RDONLY | getattr(os, "O_BINARY", 0) | getattr(os, "O_NOFOLLOW", 0)
    # O_NONBLOCK prevents a replaced FIFO from blocking on POSIX.
    flags |= getattr(os, "O_NONBLOCK", 0)
    fd = os.open(path, flags)
    stream = os.fdopen(fd, "rb")
    try:
        if identity(os.fstat(stream.fileno())) != identity(before):
            raise ValueError("File changed while opening.")
        return stream, before
    except Exception:
        stream.close()
        raise


def unchanged(path, stream, before):
    if identity(os.fstat(stream.fileno())) != identity(before) or identity(safe_stat(path)) != identity(before):
        raise ValueError("File changed during verification.")


def bounded_read(path, maximum):
    stream, before = open_regular(path, maximum)
    with stream:
        data = stream.read(maximum + 1)
        if len(data) != before.st_size or len(data) > maximum:
            raise ValueError("File size changed.")
        unchanged(path, stream, before)
    return data, identity(before)


def check_header(stream, size, platform):
    header = stream.read(64)
    if len(header) != 64:
        raise ValueError("Invalid binary header.")
    if platform == "linux":
        if header[:6] != b"\x7fELF\x02\x01" or struct.unpack_from("<H", header, 18)[0] != 62:
            raise ValueError("Wrong Linux binary architecture.")
    else:
        offset = struct.unpack_from("<I", header, 60)[0]
        if header[:2] != b"MZ" or offset < 64 or offset > size - 26:
            raise ValueError("Invalid Windows binary header.")
        stream.seek(offset)
        pe = stream.read(26)
        if pe[:6] != b"PE\x00\x00\x64\x86" or pe[24:26] != b"\x0b\x02":
            raise ValueError("Wrong Windows binary architecture.")
    stream.seek(0)


def hash_payload(path, maximum, platform=None):
    stream, before = open_regular(path, maximum)
    with stream:
        if platform:
            check_header(stream, before.st_size, platform)
        digest = hashlib.sha256()
        count = 0
        while chunk := stream.read(1024 * 1024):
            count += len(chunk)
            if count > before.st_size:
                raise ValueError("File grew during verification.")
            digest.update(chunk)
        if count != before.st_size:
            raise ValueError("File size changed.")
        unchanged(path, stream, before)
    return digest.hexdigest(), identity(before)


def unique_object(pairs):
    obj = {}
    for key, value in pairs:
        if key in obj:
            raise ValueError("Duplicate metadata key.")
        obj[key] = value
    return obj


def exact_inventory(bundle, expected):
    observed = set()
    with os.scandir(bundle) as entries:
        for entry in entries:
            if entry.name not in expected or entry.name in observed:
                raise ValueError("Unexpected bundle file inventory.")
            observed.add(entry.name)
    if observed != expected:
        raise ValueError("Incomplete bundle file inventory.")


def verify(bundle: Path, revision: str, platform: str):
    if not re.fullmatch(r"[0-9a-f]{40}", revision) or platform not in ("linux", "windows"):
        raise ValueError("Invalid expected revision or platform.")
    initial_dir = identity(safe_stat(bundle, directory=True))
    binary = "routerune-desktop.exe" if platform == "windows" else "routerune-desktop"
    names = {binary, "logo.svg", "LICENSE", "README.md", "build-info.json"}
    if platform == "linux":
        names.add("install-linux.py")
    all_names = names | {"SHA256SUMS"}
    exact_inventory(bundle, all_names)
    manifest, manifest_identity = bounded_read(bundle / "SHA256SUMS", MAX_MANIFEST)
    hashes = {}
    for line in manifest.decode("ascii").split("\n")[:-1]:
        match = re.fullmatch(r"([0-9a-f]{64})  ([A-Za-z0-9._-]+)", line)
        if not match or match[2] not in names or match[2] in hashes:
            raise ValueError("Invalid checksum manifest.")
        hashes[match[2]] = match[1]
    if not manifest.endswith(b"\n") or set(hashes) != names:
        raise ValueError("Incomplete checksum manifest.")
    sidecar_bytes, sidecar_identity = bounded_read(bundle / "build-info.json", MAX_SIDECAR)
    # Decode exactly as UTF-8, reject duplicate fields and require precise identity.
    info = json.loads(sidecar_bytes.decode("utf-8"), object_pairs_hook=unique_object)
    with (NATIVE / "Cargo.toml").open("rb") as stream:
        version = tomllib.load(stream)["package"]["version"]
    expected = {"app_id": APP_ID, "version": version, "revision": revision,
                "platform": platform, "architecture": "x86_64",
                "distribution": "unsigned-development-preview"}
    if info != expected or hashlib.sha256(sidecar_bytes).hexdigest() != hashes["build-info.json"]:
        raise ValueError("Metadata or checksum mismatch.")
    snapshots = {"SHA256SUMS": manifest_identity, "build-info.json": sidecar_identity}
    for name in sorted(names - {"build-info.json"}):
        digest, snapshot = hash_payload(bundle / name, MAX_BINARY if name == binary else MAX_TEXT,
                                        platform if name == binary else None)
        if digest != hashes[name]:
            raise ValueError("Payload checksum mismatch.")
        snapshots[name] = snapshot
    # Recheck the whole observed inventory and metadata, without reading anything
    # outside the allowlist. This is a snapshot check, not a filesystem lock.
    exact_inventory(bundle, all_names)
    if (identity(safe_stat(bundle, directory=True)) != initial_dir
            or any(identity(safe_stat(bundle / name)) != snapshot for name, snapshot in snapshots.items())):
        raise ValueError("Bundle changed during verification.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bundle", required=True, type=Path)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--platform", required=True, choices=("linux", "windows"))
    args = parser.parse_args()
    try:
        verify(args.bundle, args.revision, args.platform)
    except (OSError, ValueError, RecursionError, OverflowError):
        parser.exit(2, "Preview integrity check failed: unexpected inventory, metadata, platform or checksum.\n")
    print("Preview inventory, declared revision, platform header and SHA256 checksums match.")
    print("Unsigned bundle: integrity only, not authenticity, signature or safe-to-run assurance.")


if __name__ == "__main__":
    main()
