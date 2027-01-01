"""Offline plan-check tests. Synthetic values only; no sockets or host changes."""
import base64
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

import render_plan

CLI = Path(__file__).with_name("render_plan.py")
SECRET = "fixture-private-input-not-for-output"
# Exact prior rendering bytes of the repository's synthetic compatibility plan.
PREVIOUS_RENDER_HASHES = {
    "wg": "9829e67ee7154fc562ad468dfc80ce07690c495961f440db3327fc226f909642",
    "nft": "39eb83f5e699b047625353670a3b8ffb537bd206e00f47d5c57df76ba1ebbd33",
    "routes": "3b9fa6485368158b541de771b0ab97fe754bac6651213e1fa9074de3243cdf60",
}

def fixture():
    return {
        "wan_interface": "ens3",
        "listen_port": 51820,
        "peers": [{"address": "10.77.77.2", "public_key": base64.b64encode(bytes(range(1, 33))).decode()}],
        # Validation-only syntax fixtures; these addresses are never contacted.
        "endpoints": [
            {"address": "8.8.8.8", "protocol": "udp", "port": 27015},
            {"address": "8.8.8.8", "protocol": "tcp", "port": 27015},
        ],
    }

class PlanCheckTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory(prefix="routerune-synthetic-plan-")
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.path = self.root / f"{SECRET}.json"

    def run_cli(self, format_="check", path=None):
        return subprocess.run(
            [sys.executable, "-B", str(CLI), str(self.path if path is None else path), "--format", format_],
            capture_output=True, timeout=5, check=False, cwd=self.root,
        )

    def write_json(self, config):
        self.path.write_text(json.dumps(config), encoding="utf-8")

    def assert_rejected(self, result, category):
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertEqual(result.stdout, b"")
        error = result.stderr.decode("utf-8")
        self.assertIn(category, error)
        self.assertNotIn(SECRET, error)
        self.assertNotIn(str(self.root), error)
        self.assertNotIn("Traceback", error)

    def test_check_summary_redacted_counts_and_probe_only(self):
        config = fixture()
        config["endpoints"].append(dict(config["endpoints"][0]))
        self.write_json(config)
        loaded = self.run_cli()
        self.assertEqual(loaded.returncode, 0, loaded.stderr)
        self.assertEqual(loaded.stderr, b"")
        output = loaded.stdout.decode("utf-8")
        self.assertEqual(json.loads(output), json.loads(render_plan.check_summary(config)))
        for private in ("ens3", "51820", "10.77.77.2", "8.8.8.8", "27015", config["peers"][0]["public_key"], SECRET, str(self.root)):
            self.assertNotIn(private, output)
        report = json.loads(output)
        self.assertEqual(report["schema_version"], 1)
        self.assertEqual(report["status"], "validated_plan_only")
        self.assertEqual(report["mode"], "scoped_ipv4_forwarding")
        self.assertEqual(report["invited_peer_count"], 1)
        self.assertEqual(report["declared_endpoint_tuple_count"], 3)
        self.assertEqual(report["unique_endpoint_tuple_count"], 2)
        self.assertEqual(report["duplicate_endpoint_tuple_count"], 1)
        self.assertEqual(report["unique_destination_ipv4_count"], 1)
        self.assertEqual(report["client_total_exact_route_count"], 2)
        self.assertEqual(report["protocol_tuple_counts"], {"tcp": 1, "udp": 1})
        self.assertFalse(report["planned_scope"]["client_default_route"])
        self.assertIn("actual_latency_or_game_performance", report["not_verified"])
        self.assertEqual(list(self.root.iterdir()), [self.path], "check must not write other files")

        config["endpoints"] = []
        self.write_json(config)
        probe = json.loads(self.run_cli().stdout)
        self.assertEqual(probe["mode"], "probe_only")
        self.assertTrue(probe["planned_scope"]["private_probe_only"])
        self.assertEqual(probe["client_total_exact_route_count"], 1)
        self.assertEqual(probe["client_additional_exact_route_count"], 0)
        self.assertEqual(probe["protocol_tuple_counts"], {"tcp": 0, "udp": 0})

    def test_previous_valid_rendering_bytes_unchanged(self):
        self.write_json(fixture())
        for format_, expected in PREVIOUS_RENDER_HASHES.items():
            with self.subTest(format_=format_):
                result = self.run_cli(format_)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stderr, b"")
                self.assertEqual(hashlib.sha256(result.stdout).hexdigest(), expected)

    def test_duplicate_fields_rejected_at_any_json_level(self):
        valid = json.dumps(fixture())
        for text in (
            valid.replace('"wan_interface": "ens3"', f'"wan_interface": "{SECRET}", "wan_interface": "ens3"'),
            valid.replace('"address": "10.77.77.2"', f'"address": "{SECRET}", "address": "10.77.77.2"'),
            valid.replace('"port": 27015', f'"port": "{SECRET}", "port": 27015', 1),
        ):
            self.path.write_text(text, encoding="utf-8")
            with self.subTest(level=text.find(SECRET)):
                self.assert_rejected(self.run_cli(), "Duplicate JSON configuration field")

    def test_malformed_addresses_are_redacted_in_every_format(self):
        for field in ("peer", "endpoint"):
            config = fixture()
            if field == "peer":
                config["peers"][0]["address"] = SECRET
            else:
                config["endpoints"][0]["address"] = SECRET
            self.write_json(config)
            for mode in ("wg", "nft", "routes", "check"):
                with self.subTest(field=field, mode=mode):
                    self.assert_rejected(self.run_cli(mode), "address")

    def test_bounded_utf8_and_strict_json(self):
        valid = json.dumps(fixture()).encode()
        self.path.write_bytes(valid + b" " * (render_plan.MAX_PLAN_BYTES - len(valid)))
        self.assertEqual(self.run_cli().returncode, 0)
        for raw, category in (
            (b" " * (render_plan.MAX_PLAN_BYTES + 1), "Plan exceeds 64 KiB"),
            (b"\xff" + SECRET.encode(), "Plan must be UTF-8 text"),
            (b"{" + SECRET.encode(), "Invalid or excessively nested JSON"),
            (b"[" * 2000 + b"]" * 2000, "Invalid or excessively nested JSON"),
            (b'{"invalid": NaN}', "Non-finite JSON numbers"),
            (b'{"invalid": Infinity}', "Non-finite JSON numbers"),
        ):
            with self.subTest(category=category):
                self.path.write_bytes(raw)
                self.assert_rejected(self.run_cli(), category)

    def test_missing_nonregular_and_bad_cli_arguments_are_redacted(self):
        self.assert_rejected(self.run_cli(), "Could not read the selected local plan")
        self.assert_rejected(self.run_cli(path=self.root), "Choose a regular local JSON plan file")
        self.assert_rejected(self.run_cli(SECRET), "Invalid arguments")

    def test_unsafe_or_missing_authorization_metadata_remains_rejected(self):
        for edit in (
            lambda c: c.update(peers=[]),
            lambda c: c["peers"][0].update(public_key=SECRET),
            lambda c: c["endpoints"][0].update(address="169.254.169.254"),
            lambda c: c["endpoints"][0].update(protocol="icmp"),
            lambda c: c.update(unknown=SECRET),
        ):
            config = fixture()
            edit(config)
            self.write_json(config)
            self.assert_rejected(self.run_cli(), "Plan rejected:")
            with self.assertRaises(render_plan.PlanError) as exc:
                render_plan.check_summary(config)
            self.assertNotIn(SECRET, str(exc.exception))

if __name__ == "__main__":
    unittest.main()
