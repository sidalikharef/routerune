import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import stat
import struct
import sys
import tempfile
import unittest
import warnings
import zipfile
import zlib
from unittest import mock

import package_preview as packager
from test_packaging import fixture, REVISION
import verify_preview as verifier


class PreviewVerificationTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def stage(self, platform="linux"):
        binary = self.root / f"{platform}.fixture"
        binary.write_bytes(fixture(platform))
        bundle = self.root / f"bundle-{platform}"
        packager.stage(binary, platform, REVISION, bundle)
        return bundle

    def rehash(self, bundle, name):
        manifest = bundle / "SHA256SUMS"
        digest = hashlib.sha256((bundle / name).read_bytes()).hexdigest()
        lines = manifest.read_bytes().splitlines()
        manifest.write_bytes(b"".join(
            (f"{digest}  {name}".encode() if line.endswith(b"  " + name.encode()) else line) + b"\n"
            for line in lines))

    def test_same_native_identity_for_path_and_open_descriptor_and_replacement(self):
        # Real files on each host, including Windows paths with and without an
        # executable extension. Native path and descriptor snapshots must agree.
        for filename in ("synthetic.exe", "synthetic.txt"):
            path = self.root / filename
            path.write_bytes(b"same-size-payload")
            before = verifier.safe_stat(path)
            stream, observed = verifier.open_regular(path, 1024)
            with stream:
                self.assertEqual(before, observed)
                self.assertEqual(verifier.fd_snapshot(stream.fileno()), before)
                self.assertEqual(stream.read(), b"same-size-payload")
                verifier.unchanged(path, stream, before)
            replacement = self.root / ("replacement-" + filename)
            replacement.write_bytes(b"same-size-payload")
            self.assertNotEqual(verifier.safe_stat(replacement), before)
            os.replace(replacement, path)
            self.assertNotEqual(verifier.safe_stat(path), before)

    def test_exact_both_platforms_read_only_without_execution(self):
        for platform in ("linux", "windows"):
            with self.subTest(platform=platform):
                bundle = self.stage(platform)
                snapshot = {p.name: p.read_bytes() for p in bundle.iterdir()}
                with mock.patch("subprocess.run", side_effect=AssertionError("Never execute binary")):
                    verifier.verify(bundle, REVISION, platform)
                self.assertEqual(snapshot, {p.name: p.read_bytes() for p in bundle.iterdir()})

    def test_expected_revision_platform_and_exact_file_inventory(self):
        bundle = self.stage()
        for revision, platform in (("a"*39, "linux"), ("b"*40, "linux"), (REVISION, "windows")):
            with self.subTest(revision=revision, platform=platform), self.assertRaises(ValueError):
                verifier.verify(bundle, revision, platform)
        extra = bundle / "unknown"
        extra.mkdir()
        with self.assertRaises(ValueError):
            verifier.verify(bundle, REVISION, "linux")
        extra.rmdir()
        (bundle / "logo.svg").unlink()
        with self.assertRaises(ValueError):
            verifier.verify(bundle, REVISION, "linux")

    def test_tamper_and_rehashed_wrong_architecture(self):
        bundle = self.stage()
        binary = bundle / "routerune-desktop"
        binary.write_bytes(fixture("linux") + b"tampered")
        with self.assertRaises(ValueError):
            verifier.verify(bundle, REVISION, "linux")
        binary.write_bytes(fixture("windows"))
        self.rehash(bundle, binary.name)
        with self.assertRaises(ValueError):
            verifier.verify(bundle, REVISION, "linux")

    def test_metadata_is_exact_even_if_rehashed(self):
        bundle = self.stage()
        sidecar = bundle / "build-info.json"
        original = sidecar.read_bytes()
        for field, value in (("revision", "b"*40), ("architecture", "arm64"), ("version", "99"), ("distribution", "signed")):
            with self.subTest(field=field):
                decoded = json.loads(original)
                decoded[field] = value
                sidecar.write_text(json.dumps(decoded), encoding="utf-8")
                self.rehash(bundle, sidecar.name)
                with self.assertRaises(ValueError):
                    verifier.verify(bundle, REVISION, "linux")
        for data in (original.replace(b"{", b'{"version":"0.1.0",', 1),
                     b"{}", b"\xff", original + b" " * verifier.MAX_SIDECAR):
            sidecar.write_bytes(data)
            self.rehash(bundle, sidecar.name)
            with self.assertRaises(ValueError):
                verifier.verify(bundle, REVISION, "linux")

    def test_malformed_manifest_duplicate_paths_and_bounds(self):
        bundle = self.stage()
        manifest = bundle / "SHA256SUMS"
        original = manifest.read_bytes()
        for data in (original.rstrip(b"\n"), original + original.splitlines()[0] + b"\n",
                     original + b"0"*64 + b"  ../../outside\n",
                     original.replace(b"  logo.svg", b"  LOGO.svg"),
                     original.replace(b"\n", b"\r\n"),
                     original + b" " * verifier.MAX_MANIFEST):
            manifest.write_bytes(data)
            with self.subTest(data=data[:64]), self.assertRaises(ValueError):
                verifier.verify(bundle, REVISION, "linux")
        manifest.write_bytes(original)
        with mock.patch.object(verifier, "MAX_BINARY", 64):
            with self.assertRaises(ValueError):
                verifier.verify(bundle, REVISION, "linux")

    def test_link_and_directory_replacement_refused_without_reading_target(self):
        bundle = self.stage()
        target = bundle / "logo.svg"
        original = target.read_bytes()
        outside = self.root / "outside"
        outside.write_bytes(original)
        target.unlink()
        try:
            target.symlink_to(outside)
        except OSError:
            pass  # Windows symlink privilege may be unavailable.
        else:
            with self.assertRaises(ValueError):
                verifier.verify(bundle, REVISION, "linux")
            target.unlink()
        try:
            os.link(outside, target)
        except OSError:
            pass
        else:
            with self.assertRaises(ValueError):
                verifier.verify(bundle, REVISION, "linux")
            target.unlink()
        target.mkdir()
        with self.assertRaises(ValueError):
            verifier.verify(bundle, REVISION, "linux")
        self.assertEqual(outside.read_bytes(), original)

    def test_cli_redacts_paths_and_never_claims_authenticity(self):
        bundle = self.stage("windows")
        cmd = [sys.executable, str(Path(verifier.__file__)), "--bundle", str(bundle),
               "--revision", REVISION, "--platform", "windows"]
        ok = subprocess.run(cmd, capture_output=True, text=True)
        self.assertEqual(ok.returncode, 0, ok.stderr)
        self.assertIn("integrity only", ok.stdout)
        self.assertIn("not authenticity", ok.stdout)
        self.assertNotIn(str(bundle), ok.stdout)
        (bundle / "README.md").write_bytes(b"private synthetic sentinel")
        bad = subprocess.run(cmd, capture_output=True, text=True)
        self.assertEqual(bad.returncode, 2)
        self.assertNotIn(str(bundle), bad.stderr)
        self.assertNotIn("private synthetic sentinel", bad.stderr)
        self.assertEqual(bad.stdout, "")


class ArchiveVerificationTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def stage(self, platform="linux", binary_data=None):
        binary = self.root / f"fixture-{platform}"
        binary.write_bytes(fixture(platform) if binary_data is None else binary_data)
        bundle = self.root / f"bundle-{platform}"
        packager.stage(binary, platform, REVISION, bundle)
        return {entry.name: entry.read_bytes() for entry in bundle.iterdir()}

    def archive(self, payload, *, compression=zipfile.ZIP_DEFLATED, descriptor=False):
        path = self.root / "preview.zip"
        options = {"compression": compression}
        if descriptor:
            class NonSeekable(io.BytesIO):
                def seekable(self):
                    return False

                def seek(self, *args):
                    raise io.UnsupportedOperation("streamed archive")
            destination = NonSeekable()
        else:
            destination = path
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", UserWarning)  # duplicate name fixture
            with zipfile.ZipFile(destination, "w", **options) as archive:
                for name, data in payload:
                    archive.writestr(name, data)
        if descriptor:
            path.write_bytes(destination.getvalue())
        return path

    def test_both_actual_bundle_layouts_stored_deflated_and_streamed(self):
        for platform in ("linux", "windows"):
            payload = self.stage(platform)
            for compression, descriptor in ((zipfile.ZIP_STORED, False),
                                            (zipfile.ZIP_DEFLATED, False),
                                            (zipfile.ZIP_DEFLATED, True),
                                            (zipfile.ZIP_STORED, True)):
                with self.subTest(platform=platform, compression=compression, descriptor=descriptor):
                    path = self.archive(payload.items(), compression=compression, descriptor=descriptor)
                    data = path.read_bytes()
                    before = set(self.root.iterdir())
                    with mock.patch("zipfile.ZipFile.extract", side_effect=AssertionError("Never extract")), \
                            mock.patch("zipfile.ZipFile.extractall", side_effect=AssertionError("Never extract")), \
                            mock.patch("subprocess.run", side_effect=AssertionError("Never execute")):
                        verifier.verify_archive(path, REVISION, platform)
                    self.assertEqual(data, path.read_bytes())
                    self.assertEqual(before, set(self.root.iterdir()))

    def test_wrong_revision_platform_member_name_inventory_and_duplicate(self):
        payload = self.stage()
        entries = list(payload.items())
        path = self.archive(entries)
        for revision, platform in (("b"*40, "linux"), (REVISION, "windows")):
            with self.assertRaises(ValueError):
                verifier.verify_archive(path, revision, platform)
        for name in ("../logo.svg", "dir/logo.svg", "dir\\logo.svg", "/logo.svg",
                     "C:logo.svg", "LOGO.svg", "logo.svg.", "logo.svg:stream", "dir/"):
            changed = [(name if key == "logo.svg" else key, value) for key, value in entries]
            with self.subTest(name=name), self.assertRaises(ValueError):
                verifier.verify_archive(self.archive(changed), REVISION, "linux")
        for changed in [entries + [("logo.svg", b"duplicate")],
                        entries + [("LOGO.svg", b"collision")],
                        entries + [("unknown", b"extra")],
                        [(k, v) for k, v in entries if k != "logo.svg"]]:
            with self.assertRaises(ValueError):
                verifier.verify_archive(self.archive(changed), REVISION, "linux")

    def test_special_encrypted_or_unsupported_entries(self):
        entries = self.stage()
        for kind in (stat.S_IFLNK, stat.S_IFIFO, stat.S_IFCHR, stat.S_IFDIR, stat.S_IFREG | stat.S_ISUID):
            info = zipfile.ZipInfo("logo.svg")
            info.create_system = 3
            info.external_attr = (kind | 0o755) << 16
            modified = [(info if name == "logo.svg" else name, data)
                        for name, data in entries.items()]
            with self.subTest(kind=kind), self.assertRaises(ValueError):
                verifier.verify_archive(self.archive(modified), REVISION, "linux")
        info = zipfile.ZipInfo("logo.svg")
        unicode_extra = struct.pack("<BI", 1, zlib.crc32(b"logo.svg")) + b"../outside.svg"
        info.extra = struct.pack("<HH", 0x7075, len(unicode_extra)) + unicode_extra
        with self.assertRaises(ValueError):
            verifier.verify_archive(self.archive([
                (info if name == "logo.svg" else name, data) for name, data in entries.items()
            ]), REVISION, "linux")
        with self.assertRaises(ValueError):
            verifier.verify_archive(self.archive(entries.items(), compression=zipfile.ZIP_BZIP2),
                                    REVISION, "linux")
        path = self.archive(entries.items())
        data = bytearray(path.read_bytes())
        with zipfile.ZipFile(path) as archive:
            central = archive.start_dir
        flags = struct.unpack_from("<H", data, central + 8)[0]
        struct.pack_into("<H", data, central + 8, flags | 1)  # encrypted directory member
        path.write_bytes(data)
        with self.assertRaises(ValueError):
            verifier.verify_archive(path, REVISION, "linux")

    def test_local_and_directory_records_cannot_disagree(self):
        entries = self.stage()
        for mode in ("local_name", "local_encrypted", "trailing", "prefixed", "count",
                     "central_bound", "descriptor", "nul_name", "zip64_locator"):
            path = self.archive(entries.items(), descriptor=(mode == "descriptor"))
            data = bytearray(path.read_bytes())
            with zipfile.ZipFile(path) as archive:
                item = archive.infolist()[0]
                central = archive.start_dir
            if mode == "local_name":
                data[item.header_offset + 30] = ord("x")
            elif mode == "local_encrypted":
                flags = struct.unpack_from("<H", data, item.header_offset + 6)[0]
                struct.pack_into("<H", data, item.header_offset + 6, flags | 1)
            elif mode == "trailing":
                data += b"private trailing bytes"
            elif mode == "prefixed":
                data = bytearray(b"prefix") + data
            elif mode == "count":
                struct.pack_into("<H", data, len(data) - 22 + 10, 65535)
            elif mode == "central_bound":
                struct.pack_into("<I", data, len(data) - 22 + 12, verifier.MAX_DIRECTORY + 1)
            elif mode == "descriptor":
                name_len, extra_len = struct.unpack_from("<HH", data, item.header_offset + 26)
                descriptor = item.header_offset + 30 + name_len + extra_len + item.compress_size
                data[descriptor + 4] ^= 1
            elif mode == "nul_name":
                data[central + 46] = 0
            elif mode == "zip64_locator":
                data[-42:-38] = b"PK\x06\x07"
            path.write_bytes(data)
            with self.subTest(mode=mode), self.assertRaises((ValueError, zipfile.BadZipFile)):
                verifier.verify_archive(path, REVISION, "linux")

    def test_payload_digest_architecture_metadata_and_decompression_bound(self):
        payload = self.stage()
        for name, data in (("README.md", b"tampered"), ("routerune-desktop", fixture("windows")),
                           ("build-info.json", b"{}")):
            modified = dict(payload)
            modified[name] = data
            if name != "README.md":  # even consistent rehash must fail
                manifest = modified["SHA256SUMS"]
                modified["SHA256SUMS"] = b"".join(
                    (f"{hashlib.sha256(data).hexdigest()}  {name}".encode()
                     if line.endswith(b"  " + name.encode()) else line) + b"\n"
                    for line in manifest.splitlines())
            with self.subTest(name=name), self.assertRaises(ValueError):
                verifier.verify_archive(self.archive(modified.items()), REVISION, "linux")
        path = self.archive(payload.items())
        with mock.patch.object(verifier, "MAX_BINARY", 64), self.assertRaises(ValueError):
            verifier.verify_archive(path, REVISION, "linux")
        # Malicious deflate data that produces more bytes than its declared
        # uncompressed length and claims CRC of only that allowed prefix.
        data = bytearray(path.read_bytes())
        with zipfile.ZipFile(path) as archive:
            item = archive.infolist()[0]
            central = archive.start_dir
        prefix = payload[item.filename][:1]
        crc = zlib.crc32(prefix)
        struct.pack_into("<I", data, item.header_offset + 14, crc)
        struct.pack_into("<I", data, item.header_offset + 22, 1)
        struct.pack_into("<I", data, central + 16, crc)
        struct.pack_into("<I", data, central + 24, 1)
        path.write_bytes(data)
        with self.assertRaises(ValueError):
            verifier.verify_archive(path, REVISION, "linux")

    def test_streamed_pe_header_crosses_chunk_boundary(self):
        binary = bytearray(fixture("windows"))
        original = struct.unpack_from("<I", binary, 60)[0]
        pe = binary[original:original + 26]
        offset = verifier.ZIP_OUTPUT_CHUNK - 10
        binary.extend(b"0" * (offset + 26 - len(binary)))
        binary[offset:offset + 26] = pe
        struct.pack_into("<I", binary, 60, offset)
        payload = self.stage("windows", bytes(binary))
        path = self.archive(payload.items())
        verifier.verify_archive(path, REVISION, "windows")

    def test_archive_path_identity_and_read_only_cli_failure(self):
        payload = self.stage()
        path = self.archive(payload.items())
        link = self.root / "alias.zip"
        try:
            os.link(path, link)
        except OSError:
            pass
        else:
            with self.assertRaises(ValueError):
                verifier.verify_archive(path, REVISION, "linux")
            link.unlink()
        try:
            link.symlink_to(path)
        except OSError:
            pass
        else:
            with self.assertRaises(ValueError):
                verifier.verify_archive(link, REVISION, "linux")
            link.unlink()
        original_archive = path.read_bytes()
        replacement = self.root / "replacement.zip"
        replacement.write_bytes(original_archive)
        displaced = self.root / "displaced.zip"
        original = verifier.hash_zip_payload
        mutation = None

        def swap(stream, member, platform=None):
            nonlocal mutation
            result = original(stream, member, platform)
            if mutation is None:
                # MoveFileEx replacement of an existing open destination is
                # denied on some Windows filesystems even with delete sharing.
                # Prefer a two-step rename of the opened old file, then put the
                # fresh file at its old name. The verifier must reject either
                # identity change without ever reading another member path.
                try:
                    os.rename(path, displaced)
                except PermissionError:
                    if os.name != "nt":
                        raise
                    # Windows may disallow even the first rename while the
                    # checked handle remains open. Prove the path is unchanged;
                    # the independent writable same-file fixture below still
                    # exercises final mutation rejection on this platform.
                    self.assertTrue(path.is_file())
                    self.assertFalse(displaced.exists())
                    self.assertEqual(path.read_bytes(), original_archive)
                    mutation = "rename-denied"
                else:
                    os.rename(replacement, path)
                    mutation = "replacement"
            return result
        error = None
        with mock.patch.object(verifier, "hash_zip_payload", side_effect=swap):
            try:
                verifier.verify_archive(path, REVISION, "linux")
            except ValueError as exc:
                error = exc
        if mutation == "replacement":
            self.assertIsNotNone(error, "an actual replacement must fail verification")
            self.assertEqual(displaced.read_bytes(), original_archive)
            self.assertEqual(path.read_bytes(), original_archive)
        else:
            self.assertEqual(mutation, "rename-denied")
            self.assertEqual(os.name, "nt")
            self.assertIsNone(error, "a denied rename did not mutate the verified archive")
        self.assertIn(mutation, ("replacement", "rename-denied"))
        cmd = [sys.executable, str(Path(verifier.__file__)), "--archive", str(path),
               "--revision", REVISION, "--platform", "linux"]
        ok = subprocess.run(cmd, capture_output=True, text=True)
        self.assertEqual(ok.returncode, 0, ok.stderr)
        self.assertIn("integrity only", ok.stdout)
        self.assertNotIn(str(path), ok.stdout)
        path.write_bytes(b"private synthetic sentinel")
        bad = subprocess.run(cmd, capture_output=True, text=True)
        self.assertEqual(bad.returncode, 2)
        self.assertEqual(bad.stdout, "")
        self.assertNotIn(str(path), bad.stderr)
        self.assertNotIn("private synthetic sentinel", bad.stderr)


    def test_writable_same_archive_mutation_after_member_validation_is_rejected(self):
        payload = self.stage()
        path = self.archive(payload.items())
        before = path.stat()
        original = verifier.hash_zip_payload
        mutated = False

        def mutate(stream, member, platform=None):
            nonlocal mutated
            result = original(stream, member, platform)
            if not mutated:
                # Local headers were already reviewed. Alter only the first
                # one, not any payload bytes or the recorded checksums, via a
                # separately opened writer sharing the reviewed read handle.
                with path.open("r+b") as writer:
                    writer.seek(0)
                    writer.write(b"X")
                    writer.flush()
                    os.fsync(writer.fileno())
                # Ensure visibility even on coarse-timestamp filesystems.
                os.utime(path, ns=(before.st_atime_ns, before.st_mtime_ns + 2_000_000_000))
                mutated = True
            return result

        with mock.patch.object(verifier, "hash_zip_payload", side_effect=mutate):
            with self.assertRaisesRegex(ValueError, "File changed during verification"):
                verifier.verify_archive(path, REVISION, "linux")
        self.assertTrue(mutated)
        self.assertEqual(path.read_bytes()[:1], b"X")


if __name__ == "__main__":
    unittest.main()
