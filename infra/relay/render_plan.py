#!/usr/bin/env python3
"""Render a private IPv4 WireGuard relay plan; never executes network commands."""
import argparse
import base64
import ipaddress
import json
import os
import re
import stat
import sys

TABLE = "routerune_relay"
IFACE = "rr0"
NETWORK = ipaddress.IPv4Network("10.77.77.0/24")
RELAY = ipaddress.IPv4Address("10.77.77.1")
PROBE_PORT = 19090
MAX_PEERS = 16
MAX_ENDPOINTS = 64
MAX_PLAN_BYTES = 64 * 1024
MAX_JSON_DEPTH = 16
SPECIAL = [ipaddress.IPv4Network(x) for x in (
    "0.0.0.0/8", "10.0.0.0/8", "100.64.0.0/10", "127.0.0.0/8",
    "169.254.0.0/16", "172.16.0.0/12", "192.0.0.0/24", "192.0.2.0/24",
    "192.88.99.0/24", "192.168.0.0/16", "198.18.0.0/15",
    "198.51.100.0/24", "203.0.113.0/24", "224.0.0.0/3",
    "168.63.129.16/32",  # Azure platform virtual address (not a game endpoint)
)]

class PlanError(ValueError):
    """Controlled diagnostics: messages must never contain plan values or paths."""

class RedactedParser(argparse.ArgumentParser):
    def error(self, _message):
        self.print_usage(sys.stderr)
        self.exit(2, "Invalid arguments: select a local plan and --format wg, nft, routes or check.\n")

def reject_duplicate_fields(pairs):
    result = {}
    for name, value in pairs:
        if name in result:
            raise PlanError("Duplicate JSON configuration field")
        result[name] = value
    return result

def reject_nonfinite(_value):
    raise PlanError("Non-finite JSON numbers are forbidden")

def load_plan(path):
    """Bound the local file and reject ambiguous/non-standard JSON."""
    try:
        info = os.stat(path)
        if not stat.S_ISREG(info.st_mode):
            raise PlanError("Choose a regular local JSON plan file")
        if info.st_size > MAX_PLAN_BYTES:
            raise PlanError("Plan exceeds 64 KiB")
        flags = os.O_RDONLY | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_BINARY", 0)
        with os.fdopen(os.open(path, flags), "rb") as file:
            info = os.fstat(file.fileno())
            if not stat.S_ISREG(info.st_mode):
                raise PlanError("Choose a regular local JSON plan file")
            if info.st_size > MAX_PLAN_BYTES:
                raise PlanError("Plan exceeds 64 KiB")
            data = file.read(MAX_PLAN_BYTES + 1)
        if len(data) > MAX_PLAN_BYTES:
            raise PlanError("Plan exceeds 64 KiB")
    except OSError:
        raise PlanError("Could not read the selected local plan") from None
    try:
        text = data.decode("utf-8")
    except UnicodeError:
        raise PlanError("Plan must be UTF-8 text") from None
    try:
        plan = json.loads(text, object_pairs_hook=reject_duplicate_fields, parse_constant=reject_nonfinite)
        pending = [(plan, 1)]
        while pending:
            value, depth = pending.pop()
            if depth > MAX_JSON_DEPTH:
                raise PlanError("Invalid or excessively nested JSON plan")
            if isinstance(value, dict):
                pending.extend((item, depth + 1) for item in value.values())
            elif isinstance(value, list):
                pending.extend((item, depth + 1) for item in value)
        return plan
    except PlanError:
        raise
    except (ValueError, RecursionError):
        raise PlanError("Invalid or excessively nested JSON plan") from None

def ipv4_address(value, error_message):
    if not isinstance(value, str):
        raise PlanError(error_message)
    try:
        return ipaddress.IPv4Address(value)
    except ValueError:
        # ipaddress's default exception includes the supplied address.
        raise PlanError(error_message) from None

def exact_keys(record, allowed):
    if not isinstance(record, dict) or set(record) != allowed:
        raise PlanError("Unexpected or missing configuration field")

def key(value):
    if not isinstance(value, str) or not re.fullmatch(r"[A-Za-z0-9+/]{43}=", value):
        raise PlanError("Expected a WireGuard base64 public key")
    try:
        decoded = base64.b64decode(value, validate=True)
    except ValueError:
        raise PlanError("Invalid WireGuard public key") from None
    if len(decoded) != 32 or not any(decoded) or base64.b64encode(decoded).decode() != value:
        raise PlanError("Invalid WireGuard public key")
    return value

def public_endpoint(value):
    ip = ipv4_address(value, "Endpoint must be an exact IPv4 address")
    if not ip.is_global or ip.is_multicast or ip.is_reserved or any(ip in scope for scope in SPECIAL):
        raise PlanError("Private, special-use, metadata and multicast destinations are forbidden")
    return str(ip)

def validate(plan):
    exact_keys(plan, {"wan_interface", "listen_port", "peers", "endpoints"})
    wan = plan["wan_interface"]
    if not isinstance(wan, str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,14}", wan) or wan in ("lo", IFACE):
        raise PlanError("Invalid dedicated VPS egress interface")
    port = plan["listen_port"]
    if type(port) is not int or not 1024 <= port <= 65535:
        raise PlanError("Invalid WireGuard UDP listen port")
    peers = plan["peers"]
    if not isinstance(peers, list) or not 1 <= len(peers) <= MAX_PEERS:
        raise PlanError("Invite at least one and at most 16 peers")
    addresses, keys = set(), set()
    normalized = []
    for peer in peers:
        exact_keys(peer, {"public_key", "address"})
        public = key(peer["public_key"])
        address = ipv4_address(peer["address"], "Peer address must be a unique private host address")
        if address not in NETWORK or address in (NETWORK.network_address, NETWORK.broadcast_address, RELAY) or address in addresses or public in keys:
            raise PlanError("Peer address or public key conflicts")
        addresses.add(address)
        keys.add(public)
        normalized.append((str(address), public))
    endpoints = plan["endpoints"]
    if not isinstance(endpoints, list) or len(endpoints) > MAX_ENDPOINTS:
        raise PlanError("At most 64 exact authorized destination/port tuples")
    destinations = set()
    for endpoint in endpoints:
        exact_keys(endpoint, {"address", "protocol", "port"})
        address = public_endpoint(endpoint["address"])
        protocol = endpoint["protocol"]
        destport = endpoint["port"]
        if protocol not in ("tcp", "udp") or type(destport) is not int or not 1 <= destport <= 65535:
            raise PlanError("Endpoint must specify TCP/UDP and a single valid port")
        destinations.add((address, protocol, destport))
    return wan, port, sorted(normalized), sorted(destinations)

def render_wg(plan):
    _, port, peers, _ = validate(plan)
    lines = ["# TEMPLATE: replace placeholder locally; never commit private keys.",
             "[Interface]", f"Address = {RELAY}/24", f"ListenPort = {port}",
             "PrivateKey = REPLACE_WITH_LOCAL_SERVER_PRIVATE_KEY", "Table = off", ""]
    for address, public in peers:
        lines.extend(("[Peer]", f"PublicKey = {public}", f"AllowedIPs = {address}/32", ""))
    return "\n".join(lines)

def render_nft(plan):
    wan, _, peers, endpoints = validate(plan)
    qif, qwan = f'"{IFACE}"', f'"{wan}"'
    peer_set = "{ " + ", ".join(address for address, _ in peers) + " }"
    # This table affects only rr0 forwarding/input. Host SSH/input and all other interfaces are untouched.
    rules = [f"table inet {TABLE} {{",
             " chain input { type filter hook input priority -10; policy accept;",
             f"  iifname {qif} ip saddr {peer_set} ip daddr {RELAY} tcp dport {PROBE_PORT} ct state new limit rate 30/second burst 60 packets accept",
             f"  iifname {qif} ip saddr {peer_set} ip daddr {RELAY} tcp dport {PROBE_PORT} ct state established accept",
             f"  iifname {qif} counter drop", " }",
             " chain forward { type filter hook forward priority -10; policy accept;",
             f"  iifname {qif} ct state invalid counter drop",
             f"  oifname {qif} ct state invalid counter drop"]
    for address, _ in peers:
        # Global aggregate packet and bandwidth limit per invited peer, both directions.
        for match in (f"iifname {qif} ip saddr {address}", f"oifname {qif} ip daddr {address}"):
            rules += [f"  {match} limit rate over 1000/second burst 2000 packets counter drop",
                      f"  {match} limit rate over 5 mbytes/second burst 1 mbytes counter drop"]
    for address, protocol, port in endpoints:
        rules.append(f"  iifname {qif} oifname {qwan} ip saddr {peer_set} ip daddr {address} {protocol} dport {port} ct state {{ new, established }} counter accept")
    rules += [f"  iifname {qwan} oifname {qif} ip daddr {peer_set} ct state {{ established, related }} counter accept",
              f"  iifname {qif} counter drop", f"  oifname {qif} counter drop", " }",
              " chain postrouting { type nat hook postrouting priority srcnat; policy accept;"]
    for address, protocol, port in endpoints:
        rules.append(f"  iifname {qif} oifname {qwan} ip saddr {peer_set} ip daddr {address} {protocol} dport {port} masquerade")
    rules += [" }", "}"]
    return "\n".join(rules) + "\n"

def client_routes(plan):
    _, _, _, endpoints = validate(plan)
    return ",".join([f"{RELAY}/32"] + sorted({f"{a}/32" for a, _, _ in endpoints}))

def check_summary(plan):
    """Redacted plan metadata only; not a deployable config or host inspection."""
    _, _, peers, destinations = validate(plan)
    declared = len(plan["endpoints"])
    addresses = {address for address, _, _ in destinations}
    return json.dumps({
        "schema_version": 1,
        "status": "validated_plan_only",
        "mode": "scoped_ipv4_forwarding" if destinations else "probe_only",
        "invited_peer_count": len(peers),
        "declared_endpoint_tuple_count": declared,
        "unique_endpoint_tuple_count": len(destinations),
        "duplicate_endpoint_tuple_count": declared - len(destinations),
        "unique_destination_ipv4_count": len(addresses),
        "client_probe_route_count": 1,
        "client_additional_exact_route_count": len(addresses),
        "client_total_exact_route_count": 1 + len(addresses),
        "protocol_tuple_counts": {
            "tcp": sum(protocol == "tcp" for _, protocol, _ in destinations),
            "udp": sum(protocol == "udp" for _, protocol, _ in destinations),
        },
        "limits": {
            "maximum_invited_peers": MAX_PEERS,
            "maximum_declared_endpoint_tuples": MAX_ENDPOINTS,
            "maximum_plan_bytes": MAX_PLAN_BYTES,
            "maximum_json_depth": MAX_JSON_DEPTH,
        },
        "planned_scope": {
            "private_probe_only": not destinations,
            "exact_ipv4_destination_and_port_tuples": True,
            "client_default_route": False,
            "public_registration": False,
        },
        "not_verified": [
            "relay_or_destination_owner_permission",
            "peer_key_ownership_or_valid_handshake",
            "host_interface_or_address_overlap",
            "firewall_syntax_runtime_or_provider_rules",
            "installed_services_forwarding_or_connectivity",
            "actual_latency_or_game_performance",
        ],
        "notice": "Offline syntax and policy checks only; no host inspection, configuration rendering, install, route, firewall or network operation performed.",
    }, indent=2, sort_keys=True)

def main():
    parser = RedactedParser(description=__doc__)
    parser.add_argument("config", help="local operator-owned JSON plan")
    parser.add_argument("--format", choices=("wg", "nft", "routes", "check"), required=True)
    args = parser.parse_args()
    try:
        plan = load_plan(args.config)
        output = {"wg": render_wg, "nft": render_nft, "routes": client_routes, "check": check_summary}[args.format](plan)
    except PlanError as error:
        parser.exit(2, f"Plan rejected: {error}\n")
    except (OSError, ValueError, TypeError, RecursionError):
        # Unexpected malformed data must not echo raw values or filenames.
        parser.exit(2, "Plan rejected: Invalid local plan.\n")
    print(output, end="\n" if not output.endswith("\n") else "")

if __name__ == "__main__":
    main()
