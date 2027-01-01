import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import dependency_inventory as inventory

REVISION = "a" * 40
ROOT = "path+file:///private/host/root#routerune-desktop-native@0.1.0"
DEP = "registry+https://github.com/rust-lang/crates.io-index#fixture@1.2.3"
UNUSED = "path+file:///private/host/other#extra@0.1.0"
CHECKSUM = "b" * 64
LOCK = f"""
version = 4
[[package]]
name = "routerune-desktop-native"
version = "0.1.0"

[[package]]
name = "fixture"
version = "1.2.3"
source = "{inventory.CRATES_IO}"
checksum = "{CHECKSUM}"

[[package]]
name = "extra"
version = "0.1.0"
""".encode()


def metadata():
    return {
        "version": 1,
        "workspace_root": "/private/host/root",
        "target_directory": "/private/host/target",
        "packages": [
            {"id": ROOT, "name": "routerune-desktop-native", "version": "0.1.0",
             "source": None, "license": "Apache-2.0", "manifest_path": "/private/host/Cargo.toml"},
            {"id": DEP, "name": "fixture", "version": "1.2.3",
             "source": inventory.CRATES_IO, "license": "MIT OR Apache-2.0",
             "license_file": "/private/host/license.txt"},
            {"id": UNUSED, "name": "extra", "version": "0.1.0", "source": None}
        ],
        "resolve": {
            "root": ROOT,
            "nodes": [
                {"id": ROOT, "features": ["default", "gui", "tray"], "dependencies": [DEP]},
                {"id": DEP, "features": [], "dependencies": []},
                {"id": UNUSED, "features": [], "dependencies": []}
            ],
        },
    }


def report(meta, lock=LOCK, target=inventory.TARGETS[0], revision=REVISION, **kwargs):
    return inventory.inventory(json.dumps(meta).encode(), lock, revision, target, **kwargs)


class DependencyInventoryTests(unittest.TestCase):
    def test_exact_reachable_graph_both_targets_with_redacted_deterministic_output(self):
        for target in inventory.TARGETS:
            with self.subTest(target=target):
                meta = metadata()
                output = report(meta, target=target)
                self.assertEqual(output["package_count"], 2)
                self.assertEqual(output["revision"], REVISION)
                self.assertEqual(output["requested_target"], target)
                self.assertEqual(output["cargo_lock_sha256"], hashlib.sha256(LOCK).hexdigest())
                package = output["packages"][0]
                self.assertEqual(package["name"], "fixture")
                self.assertEqual(package["lock_checksum_sha256"], CHECKSUM)
                self.assertEqual(package["declared_license"], "MIT OR Apache-2.0")
                self.assertTrue(package["license_file_declared"])
                self.assertEqual(output["packages"][1]["source"], "local-workspace")
                self.assertIsNone(output["packages"][1]["lock_checksum_sha256"])
                rendered = json.dumps(output)
                self.assertNotIn("/private/", rendered)
                self.assertNotIn("registry+", rendered)
                self.assertNotIn("extra", rendered)
                self.assertIn("not binary linkage or an SBOM", rendered)
                meta["packages"].reverse()
                meta["resolve"]["nodes"].reverse()
                self.assertEqual(report(meta, target=target), output)

    def test_cargo_license_metadata_unknown_is_not_a_compliance_claim(self):
        for value, expected, status in [
            (None, None, "not-declared"),
            ("MIT/Apache-2.0", "MIT/Apache-2.0", "declared"),
            ("/private/credentials", None, "unrecognized"),
            ("\u0000", None, "unrecognized"),
            ("MIT" * 300, None, "unrecognized"),
        ]:
            meta = metadata()
            meta["packages"][1]["license"] = value
            package = report(meta)["packages"][0]
            self.assertEqual(package["declared_license"], expected)
            self.assertEqual(package["declaration_status"], status)

    def test_graph_and_lock_mismatches_fail_closed(self):
        cases = []
        for path, value in [
            (("resolve", "root"), "missing"),
            (("resolve", "nodes", 0, "dependencies"), ["missing"]),
            (("resolve", "nodes", 0, "features"), ["gui"]),
            (("packages", 1, "source"), "git+https://secret.invalid/token"),
            (("packages", 1, "version"), "2.0.0"),
            (("packages", 1, "name"), "private/path"),
            (("packages", 1, "id"), ROOT),
        ]:
            meta = metadata()
            parent = meta
            for part in path[:-1]:
                parent = parent[part]
            parent[path[-1]] = value
            cases.append(meta)
        for meta in cases:
            with self.assertRaises(ValueError):
                report(meta)
        for lock in (b"", LOCK.replace(CHECKSUM.encode(), b"invalid"), LOCK + LOCK):
            with self.assertRaises(ValueError):
                report(metadata(), lock)
        with self.assertRaises(ValueError):
            report(metadata(), revision="short")
        meta = metadata()
        meta["resolve"]["nodes"][0]["features"] = ["gui"]
        self.assertEqual(report(meta, require_default=False)["root_features"], ["gui"])

    def test_duplicate_json_and_bounds(self):
        raw = json.dumps(metadata()).encode()
        for invalid in (b'{"version":1,"version":1}', raw + b" " * inventory.MAX_METADATA):
            with self.assertRaises(ValueError):
                inventory.inventory(invalid, LOCK, REVISION, inventory.TARGETS[0])

    def test_cli_output_is_exclusive_and_errors_are_redacted(self):
        script = Path(inventory.__file__)
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            meta = base / "metadata-private.json"
            lock = base / "Cargo.lock"
            out = base / "inventory.json"
            meta.write_text(json.dumps(metadata()), encoding="utf-8")
            lock.write_bytes(LOCK)
            command = [sys.executable, str(script), "--metadata", str(meta), "--lockfile", str(lock),
                       "--revision", REVISION, "--target", inventory.TARGETS[0], "--output", str(out)]
            run = subprocess.run(command, capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            self.assertNotIn(str(base), run.stdout)
            expected = out.read_bytes()
            self.assertNotIn(b"/private/", expected)
            second = subprocess.run(command, capture_output=True, text=True)
            self.assertEqual(second.returncode, 2)
            self.assertNotIn(str(base), second.stderr)
            self.assertEqual(out.read_bytes(), expected)


if __name__ == "__main__":
    unittest.main()
