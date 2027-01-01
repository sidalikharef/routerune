import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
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


if __name__ == "__main__":
    unittest.main()
