# RouteRune private relay deployment (Linux VPS)

This is an **opt-in operator-managed kit**, not a hosted RouteRune network. It
does not change the desktop application's route plans, install WireGuard, start
a service, open firewall ports or enable forwarding automatically. The initial
probe compares TCP handshakes to private relay listeners, not gameplay UDP RTT.
Only operate on systems and destination endpoints that you own or have
authorization to use.

## Architecture and limitations

- One dedicated Linux VPS with WireGuard interface **rr0**, fixed IPv4 tunnel
  network 10.77.77.0/24, relay 10.77.77.1. Confirm this does not overlap any
  client/host network before proceeding. Do not reuse an existing interface.
- Invitation only: each client generates its own key pair, gives the operator
  its public key, and gets a unique tunnel IP. No public registration, DNS
  proxy, HTTP proxy, arbitrary Internet relay, exit-anywhere or inbound
  forwarding from the tunnel. The WireGuard UDP listener is reachable only
  where the operator permits it; successful handshake requires an invited key.
- Shared explicit allowlist of exact **global IPv4 address + TCP/UDP port**
  tuples approved by the operator; empty allowlist is probe-only. Private,
  special-use, multicast, common cloud metadata and Azure platform addresses
  are blocked by validation. IPv6 forwarding from rr0 is dropped. The
  generated relay-only nftables rules also drop all unrelated tunnel input,
  peer-to-peer forwarding, and unapproved destinations/ports.
- The TCP probe at 10.77.77.1:19090 accepts connections and immediately closes,
  never reads a request or sends a payload. Authentication is the WireGuard
  peer key and tunnel-source ACL, not an application password. A connection
  to this port is not a network or game traffic authorization to other hosts.
- A fixed packet and bandwidth ceiling per peer per direction is included.
  These are coarse drop-based guardrails (1,000 packets/s and 5 MB/s each,
  bursts allowed), not latency guarantees, billing quotas or DDoS defense.
  Probe connection rate is capped globally at 30/s. Actual capacity, host and
  provider firewalls, and traffic budget remain operator responsibility.
- **No default route.** Client routing is IP-based: the OS's AllowedIPs cannot
  select ports or game processes. Other traffic to an approved IP could enter
  the tunnel and be dropped by the relay allowlist. Do not adopt this as a
  general-purpose VPN; the separate per-game route planner is still required
  for tighter isolation. IPv6 game endpoints are not supported.
- Rendered configs contain no real keys. Keep credentials private; do not put
  them in GitHub issues or logs. Review game rules and permitted relay usage.
  A relay is not a way to bypass anti-cheat, region controls or game policies.

## 1. Inspect and back up

Use a disposable VPS first. Do not run these commands on a production home
server with other important services without isolating the relay in a separate
VM. A local administrator with out-of-band console access must approve changes.
The examples assume a recent Linux distribution with WireGuard, nftables,
Python 3 and systemd already installed. Use the distribution's official
packages and update the host through your existing maintenance workflow.

Inspect the existing interface, routes, forwarding and firewall configuration:

    ip -brief address
    ip route
    sysctl net.ipv4.ip_forward
    sudo nft list ruleset
    sudo wg show

Confirm that rr0, the fixed tunnel network, and nftables table
inet routerune_relay do not already exist. If any do, stop and choose a fresh
isolated VM. Record the existing forwarding value and save a private,
root-readable backup of the existing firewall, WireGuard configuration and
provider firewall settings using your normal backup procedure. Do not publish
that backup. This kit never rewrites the default host input policy, your SSH
rules, or the entire nftables ruleset. An existing host firewall may still
drop relay packets, and must not be disabled to make the relay work.

## 2. Render a reviewed plan

Copy infra/relay/plan.example.json to a local private configuration outside
the checkout. Replace the WAN interface, invited peer public key and
appropriate address/port tuples. The template deliberately fails validation
until you supply a real invited public key; no endpoints are present by default.

Generate a peer key **on the client**, never on a shared machine. With a
restrictive umask, use your platform's native WireGuard key-generation command.
For example, on Linux:

    umask 077
    wg genkey | tee peer-private.key | wg pubkey > peer-public.key

Share only peer-public.key with the relay operator. Each client gets a
different key/address. Generate the server key separately on the VPS with
the same restricted pattern; never reuse client keys.

Before rendering anything, run the offline redacted plan check:

    python3 -B infra/relay/render_plan.py /your/private/plan.json --format check

It validates the same metadata and limits as the existing renderers, rejects
duplicate JSON fields, excessively nested JSON, non-standard numeric values,
non-UTF-8 data and files over 64 KiB, and prints a versioned summary of counts (invited peers, declared
and unique exact IPv4 destination/port tuples, additional /32 routes and
TCP/UDP counts), probe-only versus scoped-forwarding intent, and checks still
outstanding. No configuration, addresses, keys, filenames or raw input are
printed by check mode or rejection diagnostics. This is syntax and policy
validation only: it does not prove permissions, host availability, key
ownership, firewall compatibility, connectivity or performance. It makes
no host, filesystem-write, firewall, routing or network changes. The
original wg/nft/routes outputs for valid plans remain unchanged; those
explicit render formats are private operator artifacts, not redacted reports.

From the repository:

    umask 077
    python3 -B infra/relay/render_plan.py /your/private/plan.json --format wg > rr0.conf.template
    python3 -B infra/relay/render_plan.py /your/private/plan.json --format nft > routerune-relay.nft
    python3 -B infra/relay/render_plan.py /your/private/plan.json --format routes

Review every line. The private key placeholder is **not a deployable
configuration**; replace it locally with the server private key using a
trusted editor and keep the file mode 0600. No secret travels in command
arguments or to GitHub. Reject endpoints that resolve via private links,
cloud service endpoints or ambiguous ownership, even if an IP is global.

## 3. Explicit operator activation (new dedicated VPS only)

Nothing here is run automatically. Check the firewall file before activating:

    sudo nft -c -f routerune-relay.nft

If syntax check fails (older nft version, missing kernel feature or unsupported
units), stop, do not bypass the guardrails. Apply the dedicated table
**before** bringing up WireGuard:

    sudo nft -f routerune-relay.nft
    sudo install -m 0600 rr0.conf.template /etc/wireguard/rr0.conf
    sudo wg-quick up rr0

The installed file must already contain the actual server key. Inspect
sudo wg show rr0 and ip address show rr0. A probe-only relay does not need
IPv4 forwarding. For an explicitly approved forwarding relay, enable the
runtime IPv4 forwarding sysctl only now, using the isolated VPS:

    sudo sysctl -w net.ipv4.ip_forward=1

This is a host-global setting, hence the requirement for a dedicated VPS.
Do not enable permanent boot activation until you configure and verify
order: installed firewall table first, WireGuard next, forwarding last.
A reboot without that order is not a safe relay deployment.

Use the provider firewall and existing host firewall to allow inbound
WireGuard UDP on the selected port from your client addresses where feasible.
Keep the host's existing SSH permissions unchanged. Never expose port 19090
on the public interface; the tunnel ACL and private-bind listener protect it.
If the existing firewall denies forwarding, consult the host firewall
administrator for a narrowly scoped rr0 allow rule; do not flush or replace it.

Optional private probe (non-root service; path must be root-owned, read-only):

    sudo install -d -m 0755 /opt/routerune-relay
    sudo install -m 0644 infra/relay/probe.py /opt/routerune-relay/probe.py
    sudo install -m 0644 infra/relay/routerune-probe.service /etc/systemd/system/routerune-probe.service
    sudo systemctl daemon-reload
    sudo systemctl start routerune-probe.service
    sudo systemctl status routerune-probe.service

The service is not enabled automatically. Check the service sandbox and
permissions on your distro. For local development without WireGuard, run:

    python3 -B infra/relay/probe.py --bind 127.0.0.1
    cargo run --locked -- measure --baseline 127.0.0.1:19090

This loopback test demonstrates control only; the CLI will keep existing
routing when no eligible private relay is supplied.

## 4. Client opt-in

Use your OS's supported WireGuard client to import a local config. The
operator supplies the relay public key, authorized VPS public address/UDP
port, unique tunnel IP and rendered route list. The client's private key
stays local. Example structure (placeholders intentionally invalid):

    [Interface]
    Address = 10.77.77.2/32
    PrivateKey = CLIENT_LOCAL_PRIVATE_KEY
    [Peer]
    PublicKey = RELAY_PUBLIC_KEY
    Endpoint = AUTHORIZED_VPS_ADDRESS:51820
    AllowedIPs = 10.77.77.1/32
    PersistentKeepalive = 25

Begin with only the private probe route. Once authenticated probe acceptance
passes, explicitly opt in to the additional exact /32 addresses reported by
the plan renderer. Never use 0.0.0.0/0 or ::/0. The client is responsible
for reviewing route overlaps and restoring its preexisting routing. Do not
change default DNS. Verify that the relay is reachable on the expected WireGuard
interface; on supported Linux the existing CLI checks the route before and after
measurement.

## 5. Acceptance and traffic controls

Before enabling game destinations, prove: invited peer can handshake and
reach private probe; uninvited peer cannot handshake; another tunnel peer,
relay SSH, private LAN, metadata, unexpected TCP/UDP, IPv6 and default routes
remain unavailable. Test only local/owned synthetic endpoints in isolated
network namespaces or a disposable VM. Check packet counters:

    sudo nft list table inet routerune_relay
    sudo wg show rr0

These counters are aggregated local security/traffic evidence, not precise
per-game performance. Review them regularly; revoke unknown or idle peers.
To revoke immediately, remove the peer from the live WireGuard interface
using sudo wg set rr0 peer PUBLIC_KEY remove, then update the local plan and
persisted WireGuard config so the key is not restored on restart. To change
firewall allowlists, take rr0 down first, remove only the dedicated table,
render/validate the replacement, apply the table and restart the interface
after review. Old connections must not continue after revocation. Do not
enable automatic reloads. Maintain provider-side transfer limits or monitoring
and shut down the relay before incurring unexpected charges.

## 6. Rollback

Stop the optional probe, take down the WireGuard interface, then restore
the previous forwarding setting and remove only the dedicated table:

    sudo systemctl stop routerune-probe.service
    sudo wg-quick down rr0
    sudo sysctl -w net.ipv4.ip_forward=PREVIOUS_VALUE
    sudo nft delete table inet routerune_relay

Do not delete the table before the interface is down. If down fails, do
not remove the firewall; use the provider console and restore isolation first.
Remove the service/config or restore your private backups as appropriate.
Restore only provider firewall rules created for this relay. Never use
nft flush ruleset. Disconnect client profiles and verify normal routes/DNS.

## 7. Benchmark plan (home, Paris, Marseille)

Home-server testing is for operational smoke/QA only: an extra hop through
your own LAN is not expected to reduce game latency. Use a separate test VM
and loopback control; do not modify home-server production tunnels. Paris
and Marseille are plausible candidate locations to evaluate later, not a
recommendation to purchase or a verified performance claim.

When you have separately authorized isolated relay VPSs and an owned test
destination, test direct and relay paths to the *same* destination at the
same times, protocol and request size. Keep the loopback control healthy
and verify each WireGuard interface/path with the native tooling. Run
multiple short matched rounds (e.g. alternating direct/Paris/Marseille)
during different network conditions, report median/p95 handshake, adjacent
sample jitter and failures. Record game-server region, ISP, endpoint address,
MTU, routing, loss, download/upload and relay egress, avoiding real account
data. Do not infer UDP loss or gameplay RTT from TCP connect failures.
Prefer the direct route if there is no repeatable improvement, or if the
relay adds instability. Never probe arbitrary game provider addresses without
permission.

## Tests and status

    python3 -B infra/relay/test_relay.py -v

The included tests use local loopback only and inspect generated rule text,
not game traffic. They check exact addresses/ports, special-use/metadata
denial, key and peer uniqueness, injection rejection, probe-only default and
zero-payload response. They do not require root. A real nftables parser,
kernel namespace integration, WireGuard peer admission/revocation, provider
egress policies and Windows game-routing behavior must be validated on the
isolated test VPS before distributing a hosted relay. No relay is deployed
by this repository kit.

### Matched owned-target TCP benchmark (Linux operator preview)

The Rust CLI now supports a supervised direct → relay → direct comparison
against a single **separately authorized** public IPv4 TCP test endpoint. Set
up a TCP listener you own on a different Internet host from the relay, with
access restricted to the test client's direct and relay egress addresses.
Add only that exact destination IPv4 and TCP port to the relay operator's
allowlist and the test peer's AllowedIPs. Do not use a public game endpoint,
an arbitrary public server, or a relay's private probe as the test target.

After obtaining permission, review the exact direct interface and dedicated
WireGuard interface. From the repository root on Fedora, with the tunnel
initially disconnected:

    cargo run --locked --release -- benchmark-owned \
        --owned-target YOUR_OWN_PUBLIC_IPV4:YOUR_TEST_TCP_PORT \
        --direct-interface YOUR_DIRECT_ETHERNET_OR_WIFI_DEVICE \
        --relay-interface YOUR_DEDICATED_WIREGUARD_INTERFACE \
        --i-own-or-am-authorized

Replace placeholders with actual values; the command refuses invalid and
special-use addresses. Follow the three terminal prompts, toggling the test
relay manually in RouteRune/NetworkManager between rounds only. The CLI
checks the kernel's route and interface kind immediately before and after
each of ten TCP connect attempts. Any path mismatch aborts. It never
activates/deactivates a profile itself or opens a raw socket, and requires
no root. If interrupted or aborted, manually disconnect the dedicated
profile and confirm your original route.

The report uses TCP connection median, p95, adjacent successful-sample
jitter, and connection success counts. Direct is the conservative fallback:
loss/failure, drifting baseline, worse tail/jitter, or a gain below 5 ms
precludes recommendation. Even a positive sample calls only for repeating
the test. This cannot prove identical end-to-end hops, gameplay RTT,
game-specific routing, UDP loss, or the user's actual Riot server route.
Do not feed these synthetic TCP results into the game's target-RTT importer.

For a portable result, append `--redacted-json` after the authorization flag.
Optionally redirect stdout to a local report file while keeping stdin connected
to the interactive terminal. Prompts and progress appear on stderr; no target
address, interface, file path, or raw observations appear in the report.
The JSON is emitted once, only after all three rounds complete, and contains
`schema_version: 1`, `measurement: "tcp_connect_time"`, `direct_before`,
`relay`, `direct_after` (each with attempts, successes, median_ms, p95_ms and
adjacent_jitter_ms; unavailable metrics are null), and the conservative
verdict: keep_direct, inconclusive_keep_direct or repeat_promising_relay.
Exit codes remain 0 for a promising test requiring repetition, 2 for a
completed direct fallback, or 1 for invalid input/aborted measurement.
Review the report before sharing; it is not a proof of game latency or UDP loss,
nor eligible native game-route evidence. No report is emitted on a canceled
or aborted measurement.

The real Fedora owner test on a Norway free VPN displayed 80 ms direct vs
170 ms tunneled in a browser EU West check (owner also observed 110–145 ms
tunneled). That is a negative route result, not a measurement of the
authorized target above. A first-party relay near Marseille/Paris or
Frankfurt is a hypothesis to evaluate, not a promised gain. Start with one
small hourly billed, public IPv4 Linux VPS, UDP support and transfer limits;
test before buying multiple regions or making any production deployment.
