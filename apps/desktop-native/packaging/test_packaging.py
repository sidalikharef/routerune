import json
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import install_linux as installer
import package_preview as packager

REVISION = "a" * 40


def fixture(platform: str) -> bytes:
    """Header-only disposable fixture. Never executed or distributed."""
    data = bytearray(128)
    if platform == "linux":
        data[:6] = b"\x7fELF\x02\x01"
        struct.pack_into("<H", data, 18, 62)
    else:
        data[:2] = b"MZ"
        struct.pack_into("<I", data, 60, 64)
        data[64:70] = b"PE\x00\x00\x64\x86"
        data[88:90] = b"\x0b\x02"
    return bytes(data)


class PackagingTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name)

    def staged(self, platform="linux"):
        binary = self.root / f"{platform}.fixture"
        binary.write_bytes(fixture(platform))
        output = self.root / f"bundle-{platform}"
        packager.stage(binary, platform, REVISION, output)
        return output

    def staged_update(self):
        binary=self.root/"new-linux.fixture"
        # A distinct header-only synthetic binary, never executed.
        binary.write_bytes(fixture("linux")+b"new preview fixture")
        output=self.root/"bundle-update"
        packager.stage(binary,"linux","b"*40,output)
        return output

    def test_both_platforms_exact_checksummed_payload_and_revision(self):
        for platform, binary_name in (("linux", "routerune-desktop"), ("windows", "routerune-desktop.exe")):
            with self.subTest(platform=platform):
                output = self.staged(platform)
                meta = json.loads((output / "build-info.json").read_text())
                self.assertEqual(meta["revision"], REVISION)
                self.assertEqual(meta["platform"], platform)
                self.assertEqual(meta["distribution"], "unsigned-development-preview")
                self.assertEqual((output / binary_name).read_bytes(), fixture(platform))
                self.assertEqual((output / "install-linux.py").exists(), platform == "linux")
                names = []
                for line in (output / "SHA256SUMS").read_text().splitlines():
                    sha, name = line.split("  ")
                    names.append(name)
                    self.assertEqual(sha, packager.digest(output / name))
                self.assertEqual(set(names), {p.name for p in output.iterdir()} - {"SHA256SUMS"})

    def test_rejects_wrong_binary_invalid_revision_and_existing_output(self):
        binary = self.root / "fixture"
        binary.write_bytes(fixture("linux"))
        target = self.root / "new"
        with self.assertRaises(ValueError):
            packager.stage(binary, "windows", REVISION, target)
        self.assertFalse(target.exists())
        with self.assertRaises(ValueError):
            packager.stage(binary, "linux", "untrusted", target)
        self.assertFalse(target.exists())
        target.mkdir()
        sentinel = target / "existing"
        sentinel.write_text("keep")
        with self.assertRaises(FileExistsError):
            packager.stage(binary, "linux", REVISION, target)
        self.assertEqual(sentinel.read_text(), "keep")

    @unittest.skipUnless(sys.platform == "linux", "Linux user launcher test")
    def test_temp_xdg_install_launcher_and_uninstall(self):
        source = self.staged()
        data = self.root / "XDG data with spaces"
        launcher = installer.install(source, data)
        dest, expected_launcher = installer.locations(data)
        self.assertEqual(launcher, expected_launcher)
        text = launcher.read_text()
        self.assertIn(f'Exec="{dest / "routerune-desktop"}"', text)
        self.assertIn(f"Icon={dest / 'logo.svg'}", text)
        self.assertTrue(os.access(dest / "routerune-desktop", os.X_OK))
        self.assertEqual(installer.verify_bundle(dest), REVISION)
        if shutil.which("desktop-file-validate"):
            subprocess.run(["desktop-file-validate", str(launcher)], check=True)
        old = launcher.read_bytes()
        with self.assertRaises(ValueError):
            installer.install(source, data)
        self.assertEqual(launcher.read_bytes(), old)
        installer.uninstall(data)
        self.assertFalse(dest.exists())
        self.assertFalse(launcher.exists())
        self.assertTrue(source.exists())

    @unittest.skipUnless(sys.platform == "linux", "Linux user launcher test")
    def test_tamper_and_unknown_manifest_do_not_create_installation(self):
        source = self.staged()
        data = self.root / "data"
        (source / "routerune-desktop").write_bytes(b"tamper")
        with self.assertRaises(ValueError):
            installer.install(source, data)
        self.assertFalse(data.exists())
        (source / "routerune-desktop").write_bytes(fixture("linux"))
        with (source / "SHA256SUMS").open("a", encoding="ascii") as manifest:
            manifest.write("0" * 64 + "  ../../outside\n")
        with self.assertRaises(ValueError):
            installer.install(source, data)
        self.assertFalse(data.exists())

    @unittest.skipUnless(sys.platform == "linux", "Linux user launcher test")
    def test_uninstall_refuses_user_edits_and_unknown_files(self):
        source = self.staged()
        root = self.root / "data"
        launcher = installer.install(source, root)
        dest, _ = installer.locations(root)
        original = launcher.read_text()
        launcher.write_text("user modified")
        with self.assertRaises(ValueError):
            installer.uninstall(root)
        self.assertEqual(launcher.read_text(), "user modified")
        self.assertTrue(dest.exists())
        launcher.write_text(original)
        extra = dest / "user-note.txt"
        extra.write_text("keep")
        with self.assertRaises(ValueError):
            installer.uninstall(root)
        self.assertEqual(extra.read_text(), "keep")
        self.assertTrue(launcher.exists())
        extra.unlink()
        installer.uninstall(root)

    @unittest.skipUnless(sys.platform == "linux", "Linux user launcher test")
    def test_symlink_and_reserved_path_refused(self):
        source = self.staged()
        data = self.root / "data"
        (data / "applications").mkdir(parents=True)
        dest, launcher = installer.locations(data)
        unknown = self.root / "unknown"
        unknown.write_text("keep")
        launcher.symlink_to(unknown)
        with self.assertRaises(ValueError):
            installer.install(source, data)
        self.assertEqual(unknown.read_text(), "keep")
        self.assertFalse(dest.exists())
        with self.assertRaises(ValueError):
            installer.install(source, self.root / "reserved%path")

    @unittest.skipUnless(sys.platform == "linux", "Linux user updater fixture")
    def test_update_exact_owned_payload_keeps_launcher_and_journal_unchanged(self):
        source=self.staged()
        new=self.staged_update()
        data=self.root/"data"
        launcher=installer.install(source,data)
        dest,_=installer.locations(data)
        launcher_before=launcher.read_bytes()
        launcher_mtime=launcher.stat().st_mtime_ns
        journal=data/"cc.sidalikharef.RouteRune"/"latency-journal-v1.json"
        journal.parent.mkdir()
        journal.write_bytes(b"disposable journal fixture")
        with self.assertRaisesRegex(ValueError,"quit RouteRune"):
            installer.update(new,data)
        self.assertEqual(installer.verify_bundle(dest),REVISION)
        result=installer.update(new,data,confirmed=True)
        self.assertEqual(result.previous_revision,REVISION)
        self.assertEqual(result.revision,"b"*40)
        self.assertIsNone(result.retained_backup)
        self.assertEqual(installer.verify_bundle(dest),"b"*40)
        self.assertEqual((dest/"routerune-desktop").read_bytes(),(new/"routerune-desktop").read_bytes())
        self.assertEqual(launcher.read_bytes(),launcher_before)
        self.assertEqual(launcher.stat().st_mtime_ns,launcher_mtime)
        self.assertEqual(journal.read_bytes(),b"disposable journal fixture")
        self.assertEqual(set(dest.iterdir()),{dest/name for name in installer.INSTALLED})
        self.assertFalse(list(data.glob(".routerune-preview-*")))
        repeat=installer.update(new,data,confirmed=True)
        self.assertEqual(repeat.previous_revision,repeat.revision)
        self.assertEqual(launcher.read_bytes(),launcher_before)
        installer.uninstall(data)
        self.assertTrue(journal.exists(),"uninstall still leaves journal alone")

    @unittest.skipUnless(sys.platform == "linux", "Linux user updater fixture")
    def test_update_refuses_tampered_new_old_launcher_and_lock(self):
        source=self.staged()
        new=self.staged_update()
        data=self.root/"data"
        launcher=installer.install(source,data)
        dest,_=installer.locations(data)
        previous_launcher=launcher.read_bytes()
        previous_binary=(dest/"routerune-desktop").read_bytes()
        original_new=(new/"routerune-desktop").read_bytes()
        (new/"routerune-desktop").write_bytes(b"tampered")
        with self.assertRaises(ValueError):
            installer.update(new,data,confirmed=True)
        (new/"routerune-desktop").write_bytes(original_new)
        launcher.write_text("user changed")
        with self.assertRaises(ValueError):
            installer.update(new,data,confirmed=True)
        self.assertEqual(launcher.read_text(),"user changed")
        launcher.write_bytes(previous_launcher)
        (dest/"routerune-desktop").write_bytes(b"old modified")
        with self.assertRaises(ValueError):
            installer.update(new,data,confirmed=True)
        self.assertEqual((dest/"routerune-desktop").read_bytes(),b"old modified")
        (dest/"routerune-desktop").write_bytes(previous_binary)
        marker=dest/installer.MARKER
        marker_before=marker.read_bytes()
        marker.write_text("not owned")
        with self.assertRaises(ValueError):
            installer.update(new,data,confirmed=True)
        self.assertEqual(marker.read_text(),"not owned")
        marker.write_bytes(marker_before)
        unknown=dest/"user note"
        unknown.write_text("preserve")
        with self.assertRaises(ValueError):
            installer.update(new,data,confirmed=True)
        self.assertEqual(unknown.read_text(),"preserve")
        unknown.unlink()
        lock=data/installer.LOCK
        lock.write_text("fixture lock")
        with self.assertRaisesRegex(ValueError,"lock"):
            installer.update(new,data,confirmed=True)
        with self.assertRaisesRegex(ValueError,"lock"):
            installer.uninstall(data)
        self.assertEqual(lock.read_text(),"fixture lock")
        lock.unlink()
        self.assertEqual(installer.verify_installation(dest,launcher),REVISION)
        self.assertEqual(launcher.read_bytes(),previous_launcher)
        self.assertFalse(list(data.glob(".routerune-preview-*")))

    @unittest.skipUnless(sys.platform == "linux", "Linux user updater fixture")
    def test_failed_swap_and_final_verification_restore_exact_previous_preview(self):
        source=self.staged()
        new=self.staged_update()
        data=self.root/"data"
        launcher=installer.install(source,data)
        dest,_=installer.locations(data)
        before={p.name:p.read_bytes() for p in dest.iterdir()}
        launcher_before=launcher.read_bytes()
        real_rename=os.rename
        calls=[]
        def fail_second(src,dst):
            calls.append((src,dst))
            if len(calls)==2:
                raise OSError("injected same-directory swap failure")
            return real_rename(src,dst)
        with mock.patch.object(installer.os,"rename",side_effect=fail_second):
            with self.assertRaisesRegex(ValueError,"previous preview restored"):
                installer.update(new,data,confirmed=True)
        self.assertEqual(len(calls),3)
        self.assertEqual({p.name:p.read_bytes() for p in dest.iterdir()},before)
        self.assertEqual(launcher.read_bytes(),launcher_before)
        self.assertFalse(list(data.glob(".routerune-preview-*")))
        real_verify=installer.verify_installation
        verifications=[]
        def fail_readback(directory,entry):
            verifications.append((directory,entry))
            if len(verifications)==3:
                raise ValueError("injected final verification failure")
            return real_verify(directory,entry)
        with mock.patch.object(installer,"verify_installation",side_effect=fail_readback):
            with self.assertRaisesRegex(ValueError,"previous preview restored"):
                installer.update(new,data,confirmed=True)
        self.assertEqual({p.name:p.read_bytes() for p in dest.iterdir()},before)
        self.assertEqual(launcher.read_bytes(),launcher_before)
        self.assertFalse(list(data.glob(".routerune-preview-*")))

    @unittest.skipUnless(sys.platform == "linux", "Linux user updater fixture")
    def test_failed_rollback_retains_verified_previous_backup_instead_of_deleting(self):
        source=self.staged()
        new=self.staged_update()
        data=self.root/"data"
        launcher=installer.install(source,data)
        dest,_=installer.locations(data)
        launcher_before=launcher.read_bytes()
        real_rename=os.rename
        calls=[]
        def fail_swap_and_restore(src,dst):
            calls.append((src,dst))
            if len(calls)>1:
                raise OSError("injected failure")
            return real_rename(src,dst)
        with mock.patch.object(installer.os,"rename",side_effect=fail_swap_and_restore):
            with self.assertRaisesRegex(ValueError,"backup retained"):
                installer.update(new,data,confirmed=True)
        backups=list(data.glob(".routerune-preview-backup-*"))
        self.assertEqual(len(backups),1)
        self.assertEqual(installer.verify_owned_payload(backups[0]),REVISION)
        self.assertFalse(dest.exists())
        self.assertEqual(launcher.read_bytes(),launcher_before)
        self.assertFalse((data/installer.LOCK).exists())


if __name__ == "__main__":
    unittest.main()
