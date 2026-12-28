#!/usr/bin/env python3
"""Render a private IPv4 WireGuard relay plan; never executes network commands."""
import argparse
import base64
import ipaddress
import json
import re
import sys

TABLE = "routerune_relay"
IFACE = "rr0"
NETWORK = ipaddress.IPv4Network("10.77.77.0/24")
RELAY = ipaddress.IPv4Address("10.77.77.1")
PROBE_PORT = 19090
MAX_PEERS = 16
MAX_ENDPOINTS = 64
SPECIAL = [ipaddress.IPv4Network(x) for x in (
    "0.0.0.0/8", "10.0.0.0/8", "100.64.0.0/10", "127.0.0.0/8",
    "169.254.0.0/16", "172.16.0.0/12", "192.0.0.0/24", "192.0.2.0/24",
    "192.88.99.0/24", "192.168.0.0/16", "198.18.0.0/15",
    "198.51.100.0/24", "203.0.113.0/24", "224.0.0.0/3",
    "168.63.129.16/32",  # Azure platform virtual address (not a game endpoint)
)]

def exact_keys(record, allowed):
    if not isinstance(record, dict) or set(record) != allowed:
        raise ValueError("Unexpected or missing configuration field")

def key(value):
    if not isinstance(value, str) or not re.fullmatch(r"[A-Za-z0-9+/]{43}=", value):
        raise ValueError("Expected a WireGuard base64 public key")
    decoded = base64.b64decode(value, validate=True)
    if len(decoded) != 32 or not any(decoded) or base64.b64encode(decoded).decode() != value:
        raise ValueError("Invalid WireGuard public key")
    return value

def public_endpoint(value):
    if not isinstance(value, str):
        raise ValueError("Endpoint must be an exact IPv4 address")
    ip = ipaddress.IPv4Address(value)
    if not ip.is_global or ip.is_multicast or ip.is_reserved or any(ip in scope for scope in SPECIAL):
        raise ValueError("Private, special-use, metadata and multicast destinations are forbidden")
    return str(ip)

def validate(plan):
    exact_keys(plan, {"wan_interface", "listen_port", "peers", "endpoints"})
    wan = plan["wan_interface"]
    if not isinstance(wan, str) or not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]{0,14}", wan) or wan in ("lo", IFACE):
        raise ValueError("Invalid dedicated VPS egress interface")
    port = plan["listen_port"]
    if type(port) is not int or not 1024 <= port <= 65535:
        raise ValueError("Invalid WireGuard UDP listen port")
    peers = plan["peers"]
    if not isinstance(peers, list) or not 1 <= len(peers) <= MAX_PEERS:
        raise ValueError("Invite at least one and at most 16 peers")
    addresses, keys = set(), set()
    normalized = []
    for peer in peers:
        exact_keys(peer, {"public_key", "address"})
        public = key(peer["public_key"])
        if not isinstance(peer["address"], str):
            raise ValueError("Peer address must be a unique private host address")
        address = ipaddress.IPv4Address(peer["address"])
        if address not in NETWORK or address in (NETWORK.network_address, NETWORK.broadcast_address, RELAY) or address in addresses or public in keys:
            raise ValueError("Peer address or public key conflicts")
        addresses.add(address)
        keys.add(public)
        normalized.append((str(address), public))
    endpoints = plan["endpoints"]
    if not isinstance(endpoints, list) or len(endpoints) > MAX_ENDPOINTS:
        raise ValueError("At most 64 exact authorized destination/port tuples")
    destinations = set()
    for endpoint in endpoints:
        exact_keys(endpoint, {"address", "protocol", "port"})
        address = public_endpoint(endpoint["address"])
        protocol = endpoint["protocol"]
        destport = endpoint["port"]
        if protocol not in ("tcp", "udp") or type(destport) is not int or not 1 <= destport <= 65535:
            raise ValueError("Endpoint must specify TCP/UDP and a single valid port")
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

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("config", help="local operator-owned JSON plan")
    parser.add_argument("--format", choices=("wg", "nft", "routes"), required=True)
    args = parser.parse_args()
    try:
        with open(args.config, encoding="utf-8") as file:
            plan = json.load(file)
        output = {"wg": render_wg, "nft": render_nft, "routes": client_routes}[args.format](plan)
    except (OSError, ValueError, TypeError) as error:
        parser.exit(2, f"Plan rejected: {error}\n")
    print(output, end="\n" if not output.endswith("\n") else "")

if __name__ == "__main__":
    main()
