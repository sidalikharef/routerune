"""Offline integrity check for an extracted unsigned RouteRune preview.

Run this from a trusted source checkout, never from the downloaded bundle.
No binary execution, installation, network access, or filesystem writes.
"""
import argparse
import hashlib
from dataclasses import dataclass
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


@dataclass(frozen=True)
class Snapshot:
    key: tuple
    st_size: int


def posix_snapshot(info, *, directory=False):
    expected = stat.S_ISDIR if directory else stat.S_ISREG
    if (not expected(info.st_mode)
            or getattr(info, "st_file_attributes", 0) & REPARSE_POINT
            or (not directory and info.st_nlink != 1)):
        raise ValueError("Unexpected file type.")
    return Snapshot((info.st_dev, info.st_ino, info.st_size, info.st_mtime_ns,
                     info.st_ctime_ns, info.st_mode, info.st_nlink), info.st_size)


if os.name == "nt":
    import ctypes
    from ctypes import wintypes
    import msvcrt

    # Path stat and descriptor fstat on Windows can differ (including the
    # path-derived executable mode). Compare equivalent native handles instead,
    # retaining full identity, file type/link checks, times and size.
    # https://learn.microsoft.com/windows/win32/api/winbase/ns-winbase-file_id_info
    # https://learn.microsoft.com/windows/win32/api/winbase/ns-winbase-file_basic_info
    class FileBasicInfo(ctypes.Structure):
        _fields_ = [
            ("creation_time", ctypes.c_longlong), ("access_time", ctypes.c_longlong),
            ("write_time", ctypes.c_longlong), ("change_time", ctypes.c_longlong),
            ("attributes", wintypes.DWORD),
        ]

    class FileStandardInfo(ctypes.Structure):
        _fields_ = [
            ("allocation_size", ctypes.c_longlong), ("end_of_file", ctypes.c_longlong),
            ("links", wintypes.DWORD), ("delete_pending", ctypes.c_ubyte),
            ("directory", ctypes.c_ubyte),
        ]

    class FileIdInfo(ctypes.Structure):
        _fields_ = [("volume", ctypes.c_ulonglong), ("file_id", ctypes.c_ubyte * 16)]

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    create_file = kernel32.CreateFileW
    create_file.argtypes = [wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD,
                            wintypes.LPVOID, wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE]
    create_file.restype = wintypes.HANDLE
    close_handle = kernel32.CloseHandle
    close_handle.argtypes = [wintypes.HANDLE]
    close_handle.restype = wintypes.BOOL
    query_info = kernel32.GetFileInformationByHandleEx
    query_info.argtypes = [wintypes.HANDLE, ctypes.c_int, wintypes.LPVOID, wintypes.DWORD]
    query_info.restype = wintypes.BOOL
    get_file_type = kernel32.GetFileType
    get_file_type.argtypes = [wintypes.HANDLE]
    get_file_type.restype = wintypes.DWORD

    def windows_open(path, *, read=False):
        # OPEN_EXISTING, all standard sharing modes, do not follow final
        # reparse points and permit directory metadata handles. No write access.
        access = 0x80 | (0x80000000 if read else 0)  # FILE_READ_ATTRIBUTES, GENERIC_READ
        flags = 0x00200000 | 0x02000000  # OPEN_REPARSE_POINT, BACKUP_SEMANTICS
        handle = create_file(str(path), access, 0x7, None, 3, flags, None)
        if handle is None or handle == ctypes.c_void_p(-1).value:
            raise OSError("Cannot open a local preview file handle.")
        return handle

    def windows_snapshot(handle, *, directory=False):
        if get_file_type(handle) != 1:  # FILE_TYPE_DISK
            raise ValueError("Unexpected file type.")
        basic, standard, fileid = FileBasicInfo(), FileStandardInfo(), FileIdInfo()
        for info_class, info in ((0, basic), (1, standard), (18, fileid)):
            if not query_info(handle, info_class, ctypes.byref(info), ctypes.sizeof(info)):
                raise OSError("Cannot verify native file identity.")
        file_id = bytes(fileid.file_id)
        # FileIdInfo is a 128-bit ID together with volume identity; reject
        # unavailable IDs rather than silently comparing weaker metadata.
        if (not any(file_id) or standard.delete_pending
                or basic.attributes & REPARSE_POINT
                or bool(standard.directory) != directory
                or bool(basic.attributes & 0x10) != directory
                or (not directory and standard.links != 1)
                or standard.end_of_file < 0):
            raise ValueError("Unexpected file type or identity.")
        size = standard.end_of_file
        return Snapshot((fileid.volume, file_id, size, basic.write_time,
                         basic.change_time, basic.creation_time,
                         basic.attributes, standard.links), size)

    def safe_stat(path: Path, *, directory=False):
        handle = windows_open(path)
        try:
            return windows_snapshot(handle, directory=directory)
        finally:
            close_handle(handle)

    def fd_snapshot(fd):
        return windows_snapshot(msvcrt.get_osfhandle(fd))

    def open_read_fd(path):
        handle = windows_open(path, read=True)
        try:
            # Reject reparse points/links before transferring the handle to
            # Python's binary stream. No bytes from rejected files are read.
            windows_snapshot(handle)
            return msvcrt.open_osfhandle(handle, os.O_RDONLY | os.O_BINARY)
        except Exception:
            close_handle(handle)
            raise

else:
    def safe_stat(path: Path, *, directory=False):
        return posix_snapshot(path.lstat(), directory=directory)

    def fd_snapshot(fd):
        return posix_snapshot(os.fstat(fd))

    def open_read_fd(path):
        # O_NONBLOCK prevents a replaced FIFO from blocking on POSIX.
        flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
        return os.open(path, flags)


def identity(info):
    return info.key


def open_regular(path, maximum):
    before = safe_stat(path)
    if not 0 < before.st_size <= maximum:
        raise ValueError("File size outside expected bounds.")
    fd = open_read_fd(path)
    try:
        stream = os.fdopen(fd, "rb")
    except Exception:
        os.close(fd)
        raise
    try:
        if identity(fd_snapshot(stream.fileno())) != identity(before):
            raise ValueError("File changed while opening.")
        return stream, before
    except Exception:
        stream.close()
        raise


def unchanged(path, stream, before):
    if identity(fd_snapshot(stream.fileno())) != identity(before) or identity(safe_stat(path)) != identity(before):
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
