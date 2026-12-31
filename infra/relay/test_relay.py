import base64
import copy
import importlib.util
import socket
import threading
import time
import unittest
from pathlib import Path

def load_module(name):
    path = Path(__file__).with_name(name + ".py")
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

render = load_module("render_plan")
probe = load_module("probe")

def plan():
    return {
        "wan_interface": "ens3", "listen_port": 51820,
        "peers": [{"address": "10.77.77.2", "public_key": base64.b64encode(bytes(range(1, 33))).decode()}],
        # Syntax fixture only. Never contact this IP; not an authorized game endpoint.
        "endpoints": [{"address": "8.8.8.8", "protocol": "udp", "port": 27015},
                      {"address": "8.8.8.8", "protocol": "tcp", "port": 27015}],
    }

class RelayTests(unittest.TestCase):
    def test_render_default_deny_and_exact_routes(self):
        config = plan()
        nft = render.render_nft(config)
        self.assertIn('iifname "rr0" counter drop', nft)
        self.assertIn('oifname "rr0" counter drop', nft)
        self.assertIn('ip daddr 8.8.8.8 udp dport 27015', nft)
        self.assertIn('ip daddr 8.8.8.8 tcp dport 27015', nft)
        self.assertIn('limit rate over 1000/second', nft)
        self.assertNotIn("flush ruleset", nft)
        self.assertNotIn("0.0.0.0/0", nft)
        self.assertEqual(render.client_routes(config), "10.77.77.1/32,8.8.8.8/32")
        wg = render.render_wg(config)
        self.assertIn("AllowedIPs = 10.77.77.2/32", wg)
        self.assertIn("REPLACE_WITH_LOCAL_SERVER_PRIVATE_KEY", wg)
        self.assertNotIn("PostUp", wg)

    def test_probe_only_is_default_deny(self):
        config = plan()
        config["endpoints"] = []
        nft = render.render_nft(config)
        self.assertNotIn("masquerade", nft)
        self.assertNotIn("ct state { new, established } counter accept", nft)
        self.assertEqual(render.client_routes(config), "10.77.77.1/32")

    def test_unsafe_destinations(self):
        for address in ("10.0.0.1", "172.16.1.2", "192.168.1.1", "100.100.100.200",
                        "169.254.169.254", "168.63.129.16", "127.0.0.1", "0.0.0.0",
                        "224.0.0.1", "240.0.0.1", "192.0.2.1", "8.8.8.8/24", "::1",
                        "example.com", "8.8.8.8;flush ruleset"):
            config = plan()
            config["endpoints"][0]["address"] = address
            with self.subTest(address=address), self.assertRaises(ValueError):
                render.validate(config)

    def test_reject_invalid_and_duplicate_peers(self):
        for edit in (
            lambda c: c["peers"].append(copy.copy(c["peers"][0])),
            lambda c: c["peers"][0].update(address="10.77.77.1"),
            lambda c: c["peers"][0].update(public_key="invalid"),
            lambda c: c.update(wan_interface='ens3";flush ruleset'),
            lambda c: c["endpoints"][0].update(port=True),
            lambda c: c["endpoints"][0].update(protocol="icmp"),
            lambda c: c.update(peers=[]),
            lambda c: c.update(unknown="unexpected"),
        ):
            config = plan()
            edit(config)
            with self.assertRaises(ValueError):
                render.validate(config)

    def test_probe_rejects_public_bind_and_zero_payload(self):
        with self.assertRaises(ValueError):
            probe.serve("0.0.0.0", 1)
        thread = threading.Thread(target=probe.serve, args=("127.0.0.1", 1), daemon=True)
        thread.start()
        deadline = time.monotonic() + 2
        while True:
            try:
                with socket.create_connection(("127.0.0.1", 19090), timeout=0.5) as client:
                    self.assertEqual(client.recv(1024), b"")
                break
            except ConnectionRefusedError:
                if time.monotonic() >= deadline:
                    raise
                time.sleep(0.02)
        thread.join(timeout=2)
        self.assertFalse(thread.is_alive())

if __name__ == "__main__":
    unittest.main()
