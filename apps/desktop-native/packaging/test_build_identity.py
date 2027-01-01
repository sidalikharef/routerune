"""Verify identity validation independently of OS/window or network."""
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from verify_build_info import APP_ID, verify_bundle, verify_payload

REVISION = "0123456789abcdef0123456789abcdef01234567"


def fixture(platform):
    binary = {
        "app_id": APP_ID,
        "version": "0.1.0",
        "revision": REVISION,
        "platform": platform,
        "architecture": "x86_64",
        "build_mode": "release",
    }
    sidecar = {k: v for k, v in binary.items() if k != "build_mode"}
    sidecar["distribution"] = "unsigned-development-preview"
    return binary, sidecar


class BuildIdentityTests(unittest.TestCase):
    def test_exact_metadata_on_both_preview_platforms(self):
        for platform in ("linux", "windows"):
            binary, sidecar = fixture(platform)
            verify_payload(binary, sidecar, REVISION, platform)
            for field, value in (
                ("version", "wrong"),
                ("revision", None),
                ("platform", "other"),
                ("architecture", "aarch64"),
                ("build_mode", "debug"),
                ("private_path", "unexpected"),
            ):
                with self.subTest(platform=platform, field=field):
                    bad = dict(binary)
                    bad[field] = value
                    with self.assertRaises(ValueError):
                        verify_payload(bad, sidecar, REVISION, platform)
            for field, value in (("revision", "f" * 40), ("version", "wrong"), ("hostname", "unexpected")):
                bad = dict(sidecar)
                bad[field] = value
                with self.assertRaises(ValueError):
                    verify_payload(binary, bad, REVISION, platform)

    def test_subprocess_only_requests_build_info_and_rejects_failed_output(self):
        for platform in ("linux", "windows"):
            binary, sidecar = fixture(platform)
            with tempfile.TemporaryDirectory() as root:
                bundle = Path(root)
                (bundle / "build-info.json").write_text(json.dumps(sidecar), encoding="utf-8")
                name = "routerune-desktop.exe" if platform == "windows" else "routerune-desktop"
                (bundle / name).write_bytes(b"fixture-not-executable")
                good = subprocess.CompletedProcess([], 0, json.dumps(binary).encode(), b"")
                with patch("verify_build_info.subprocess.run", return_value=good) as run:
                    verify_bundle(bundle, REVISION, platform)
                    run.assert_called_once_with(
                        [str((bundle / name).resolve()), "--build-info"],
                        capture_output=True, timeout=15, check=False,
                    )
                for result in (
                    subprocess.CompletedProcess([], 1, b"", b""),
                    subprocess.CompletedProcess([], 0, b"invalid", b""),
                    subprocess.CompletedProcess([], 0, b"x" * 4097, b""),
                    subprocess.CompletedProcess([], 0, good.stdout, b"unexpected stderr"),
                ):
                    with patch("verify_build_info.subprocess.run", return_value=result):
                        with self.assertRaises(ValueError):
                            verify_bundle(bundle, REVISION, platform)
