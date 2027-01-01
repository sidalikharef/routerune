"""Offline integrity check for an unsigned RouteRune preview directory or ZIP.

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
import zipfile
import zlib

from package_preview import NATIVE, APP_ID

MAX_MANIFEST = 2048
MAX_SIDECAR = 4096
MAX_BINARY = 512 * 1024 * 1024
MAX_TEXT = 2 * 1024 * 1024
# Standard, flat preview ZIPs only; reject giant metadata before zipfile parses it.
MAX_ARCHIVE = MAX_BINARY + 8 * MAX_TEXT + 1024 * 1024
MAX_DIRECTORY = 64 * 1024
ZIP_CHUNK = 64 * 1024
ZIP_OUTPUT_CHUNK = 1024 * 1024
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


def binary_header_offset(header, size, platform):
    if len(header) != 64:
        raise ValueError("Invalid binary header.")
    if platform == "linux":
        if header[:6] != b"\x7fELF\x02\x01" or struct.unpack_from("<H", header, 18)[0] != 62:
            raise ValueError("Wrong Linux binary architecture.")
        return None
    offset = struct.unpack_from("<I", header, 60)[0]
    if header[:2] != b"MZ" or offset < 64 or offset > size - 26:
        raise ValueError("Invalid Windows binary header.")
    return offset


def check_pe(pe):
    if pe[:6] != b"PE\x00\x00\x64\x86" or pe[24:26] != b"\x0b\x02":
        raise ValueError("Wrong Windows binary architecture.")


def check_header(stream, size, platform):
    offset = binary_header_offset(stream.read(64), size, platform)
    if offset is not None:
        stream.seek(offset)
        check_pe(stream.read(26))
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


def inventory(revision, platform):
    if not re.fullmatch(r"[0-9a-f]{40}", revision) or platform not in ("linux", "windows"):
        raise ValueError("Invalid expected revision or platform.")
    binary = "routerune-desktop.exe" if platform == "windows" else "routerune-desktop"
    names = {binary, "logo.svg", "LICENSE", "README.md", "build-info.json"}
    if platform == "linux":
        names.add("install-linux.py")
    return binary, names, names | {"SHA256SUMS"}


def manifest_hashes(manifest, names):
    hashes = {}
    for line in manifest.decode("ascii").split("\n")[:-1]:
        match = re.fullmatch(r"([0-9a-f]{64})  ([A-Za-z0-9._-]+)", line)
        if not match or match[2] not in names or match[2] in hashes:
            raise ValueError("Invalid checksum manifest.")
        hashes[match[2]] = match[1]
    if not manifest.endswith(b"\n") or set(hashes) != names:
        raise ValueError("Incomplete checksum manifest.")
    return hashes


def check_sidecar(sidecar_bytes, revision, platform, expected_hash):
    # Decode exactly as UTF-8, reject duplicate fields and require precise identity.
    info = json.loads(sidecar_bytes.decode("utf-8"), object_pairs_hook=unique_object)
    with (NATIVE / "Cargo.toml").open("rb") as stream:
        version = tomllib.load(stream)["package"]["version"]
    expected = {"app_id": APP_ID, "version": version, "revision": revision,
                "platform": platform, "architecture": "x86_64",
                "distribution": "unsigned-development-preview"}
    if info != expected or hashlib.sha256(sidecar_bytes).hexdigest() != expected_hash:
        raise ValueError("Metadata or checksum mismatch.")


def verify(bundle: Path, revision: str, platform: str):
    binary, names, all_names = inventory(revision, platform)
    initial_dir = identity(safe_stat(bundle, directory=True))
    exact_inventory(bundle, all_names)
    manifest, manifest_identity = bounded_read(bundle / "SHA256SUMS", MAX_MANIFEST)
    hashes = manifest_hashes(manifest, names)
    sidecar_bytes, sidecar_identity = bounded_read(bundle / "build-info.json", MAX_SIDECAR)
    check_sidecar(sidecar_bytes, revision, platform, hashes["build-info.json"])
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


def read_exact(stream, size):
    data = stream.read(size)
    if len(data) != size:
        raise ValueError("Truncated ZIP archive.")
    return data


def zip_directory(stream, size, expected_count):
    # No ZIP64, split volumes, archive comments, prefixes or appended junk.
    # Exactly bounded central directory before ZipFile can allocate for it.
    if size < 22:
        raise ValueError("Invalid ZIP archive.")
    stream.seek(size - 22)
    signature, disk, start_disk, here, total, length, offset, comment = struct.unpack(
        "<4s4H2IH", read_exact(stream, 22))
    if (signature != b"PK\x05\x06" or disk or start_disk or comment
            or here != expected_count or total != expected_count
            or not 0 < length <= MAX_DIRECTORY or offset <= 0
            or offset + length != size - 22):
        raise ValueError("Unexpected ZIP directory.")
    # zipfile would otherwise honor a forged ZIP64 locator immediately
    # before the ordinary footer and could allocate an unbounded directory.
    if size >= 42:
        stream.seek(size - 42)
        if read_exact(stream, 4) == b"PK\x06\x07":
            raise ValueError("ZIP64 is not supported for preview artifacts.")
    return offset


def zip_extra(extra):
    # Only simple extended timestamps. No alternate path, ownership,
    # ZIP64, encryption or platform-specific extraction metadata.
    while extra:
        if len(extra) < 4:
            raise ValueError("Invalid ZIP extra field.")
        kind, length = struct.unpack_from("<HH", extra)
        if kind != 0x5455 or length not in (1, 5, 9, 13) or len(extra) < 4 + length:
            raise ValueError("Unexpected ZIP extra field.")
        if extra[4] & ~7:
            raise ValueError("Invalid ZIP timestamp.")
        extra = extra[4 + length:]


def zip_members(stream, directory_offset, limits):
    with zipfile.ZipFile(stream, "r") as archive:
        if archive.start_dir != directory_offset:
            raise ValueError("Unexpected ZIP directory offset.")
        members = archive.infolist()
    if len(members) != len(limits):
        raise ValueError("Unexpected ZIP inventory.")
    by_name = {}
    for item in members:
        name = item.orig_filename
        unix_mode = item.external_attr >> 16
        unix_kind = stat.S_IFMT(unix_mode)
        if (name not in limits or name != item.filename or name in by_name
                or item.is_dir() or item.volume != 0 or item.comment
                or item.create_system not in (0, 3)
                or unix_kind not in (0, stat.S_IFREG)
                or unix_mode & (stat.S_ISUID | stat.S_ISGID | stat.S_ISVTX)
                or item.external_attr & (0x10 | 0x40 | REPARSE_POINT)
                or item.flag_bits & ~0x080e
                or item.compress_type not in (zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED)
                or (item.compress_type == zipfile.ZIP_STORED and
                    (item.flag_bits & 6 or item.compress_size != item.file_size))
                or not 10 <= item.extract_version <= 20
                or not 0 < item.file_size <= limits[name]
                or not 0 < item.compress_size <= MAX_ARCHIVE):
            raise ValueError("Unexpected ZIP member.")
        zip_extra(item.extra)
        by_name[name] = item
    if set(by_name) != set(limits):
        raise ValueError("Incomplete ZIP inventory.")

    # Review each physical local record, not just directory names. Reject
    # mismatched local names, hidden records/gaps, overlaps and descriptors
    # that disagree with the directory before reading any member payload.
    ordered = sorted(members, key=lambda item: item.header_offset)
    if ordered[0].header_offset != 0:
        raise ValueError("ZIP prefix is not permitted.")
    locations = {}
    for index, item in enumerate(ordered):
        start = item.header_offset
        end = ordered[index + 1].header_offset if index + 1 < len(ordered) else directory_offset
        if not 0 <= start < end <= directory_offset or end - start < 30:
            raise ValueError("Invalid ZIP member bounds.")
        stream.seek(start)
        signature, version, flags, compression, _, _, crc, packed, size, name_len, extra_len = struct.unpack(
            "<4s5H3I2H", read_exact(stream, 30))
        expected_name = item.orig_filename.encode("ascii")
        if (signature != b"PK\x03\x04" or version != item.extract_version
                or flags != item.flag_bits or compression != item.compress_type
                or name_len != len(expected_name) or extra_len > 256
                or 30 + name_len + extra_len > end - start
                or read_exact(stream, name_len) != expected_name):
            raise ValueError("Inconsistent ZIP local header.")
        zip_extra(read_exact(stream, extra_len))
        data_offset = stream.tell()
        data_end = data_offset + item.compress_size
        if data_end > end:
            raise ValueError("Overlapping ZIP member.")
        expected = (item.CRC, item.compress_size, item.file_size)
        if flags & 8:
            if any(value not in (0, exact) for value, exact in zip((crc, packed, size), expected)):
                raise ValueError("Inconsistent streamed ZIP member.")
            length = end - data_end
            if length not in (12, 16):
                raise ValueError("Invalid ZIP descriptor.")
            stream.seek(data_end)
            descriptor = read_exact(stream, length)
            if length == 16:
                if descriptor[:4] != b"PK\x07\x08":
                    raise ValueError("Invalid ZIP descriptor.")
                descriptor = descriptor[4:]
            if struct.unpack("<3I", descriptor) != expected:
                raise ValueError("Inconsistent ZIP descriptor.")
        elif (crc, packed, size) != expected or data_end != end:
            raise ValueError("Inconsistent ZIP member size.")
        locations[item.orig_filename] = (item, data_offset)
    return locations


def member_chunks(stream, member):
    item, offset = member
    stream.seek(offset)
    remaining = item.compress_size
    total, crc = 0, 0
    decoder = (zlib.decompressobj(-15)
               if item.compress_type == zipfile.ZIP_DEFLATED else None)

    def checked(data):
        nonlocal total, crc
        total += len(data)
        if total > item.file_size:
            raise ValueError("ZIP member expanded beyond declared size.")
        crc = zlib.crc32(data, crc)
        return data

    while remaining:
        data = read_exact(stream, min(ZIP_CHUNK, remaining))
        remaining -= len(data)
        if decoder is None:
            yield checked(data)
            continue
        while data:
            if decoder.eof:
                raise ValueError("Trailing compressed ZIP data.")
            # Bound each decompressed allocation and enforce exact total.
            output = decoder.decompress(data, min(ZIP_OUTPUT_CHUNK, item.file_size - total + 1))
            tail = decoder.unconsumed_tail
            if decoder.unused_data or (not output and len(tail) == len(data)):
                raise ValueError("Invalid compressed ZIP member.")
            if output:
                yield checked(output)
            data = tail
    if decoder is not None:
        # The decoder can retain bounded output even with no more input.
        while not decoder.eof:
            output = decoder.decompress(b"", min(ZIP_OUTPUT_CHUNK, item.file_size - total + 1))
            if not output:
                break
            yield checked(output)
        if not decoder.eof or decoder.unused_data or decoder.unconsumed_tail:
            raise ValueError("Incomplete compressed ZIP member.")
    if total != item.file_size or crc != item.CRC:
        raise ValueError("ZIP member size or CRC mismatch.")


def hash_zip_payload(stream, member, platform=None):
    item, _ = member
    digest = hashlib.sha256()
    seen = 0
    header, pe = bytearray(), bytearray()
    pe_offset = None
    for chunk in member_chunks(stream, member):
        digest.update(chunk)
        if platform and len(header) < 64:
            header.extend(chunk[:64 - len(header)])
            if len(header) == 64:
                pe_offset = binary_header_offset(header, item.file_size, platform)
        if pe_offset is not None and len(pe) < 26:
            # Capture only the exact PE header window, even if it spans chunks.
            start = max(pe_offset, seen)
            end = min(pe_offset + 26, seen + len(chunk))
            if end > start:
                pe.extend(chunk[start - seen:end - seen])
        seen += len(chunk)
    if platform:
        if len(header) != 64:
            raise ValueError("Invalid binary header.")
        if pe_offset is not None:
            check_pe(pe)
    return digest.hexdigest()


def verify_archive(path: Path, revision: str, platform: str):
    binary, names, all_names = inventory(revision, platform)
    limits = {name: MAX_BINARY if name == binary else MAX_TEXT for name in all_names}
    limits.update({"SHA256SUMS": MAX_MANIFEST, "build-info.json": MAX_SIDECAR})
    stream, before = open_regular(path, MAX_ARCHIVE)
    with stream:
        directory_offset = zip_directory(stream, before.st_size, len(all_names))
        members = zip_members(stream, directory_offset, limits)
        manifest = b"".join(member_chunks(stream, members["SHA256SUMS"]))
        hashes = manifest_hashes(manifest, names)
        sidecar = b"".join(member_chunks(stream, members["build-info.json"]))
        check_sidecar(sidecar, revision, platform, hashes["build-info.json"])
        for name in sorted(names - {"build-info.json"}):
            if hash_zip_payload(stream, members[name], platform if name == binary else None) != hashes[name]:
                raise ValueError("Payload checksum mismatch.")
        unchanged(path, stream, before)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--bundle", type=Path)
    source.add_argument("--archive", type=Path)
    parser.add_argument("--revision", required=True)
    parser.add_argument("--platform", required=True, choices=("linux", "windows"))
    args = parser.parse_args()
    try:
        if args.archive is not None:
            verify_archive(args.archive, args.revision, args.platform)
        else:
            verify(args.bundle, args.revision, args.platform)
    except (OSError, ValueError, RecursionError, OverflowError, zipfile.BadZipFile, zlib.error, struct.error):
        parser.exit(2, "Preview integrity check failed: unexpected inventory, metadata, platform or checksum.\n")
    print("Preview inventory, declared revision, platform header and SHA256 checksums match.")
    print("Unsigned bundle: integrity only, not authenticity, signature or safe-to-run assurance.")


if __name__ == "__main__":
    main()
