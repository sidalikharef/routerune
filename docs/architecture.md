# Architecture

## Design principles
- Local-first and no account required. Users own the relay hardware, credentials and egress.
- Never advertise measured relay endpoint latency as actual game path latency. A route plan is advisory until validated for the same ultimate destination.
- Default deny: refuse unsupported networks, unknown routes, malformed inputs, missing tools, unhealthy baseline and ambiguous candidate metrics.
- No packet interception, system mutations, automatic public relay discovery, anti-cheat bypass, analytics or session credentials in logs.

## Implemented today
The dependency-free Rust CLI validates numeric endpoints and bounded probe parameters. Linux read-only iproute2 checks the configured device is WireGuard and the private peer route uses it. TCP connect attempts collect timing and failures. Recheck the route after probing; a detected change invalidates the measurement. This is not atomic interface binding: an operating-system route change during probing may affect results. Do not use on an untrusted or concurrently reconfigured host. A local loopback health control is not a comparable public destination baseline. The score is a transparent heuristic; low confidence is unranked.

## Planned Linux route controller
Create a separate privileged helper with a minimal authenticated local IPC surface, audited allowlisted operations and no arbitrary shell commands. Game processes must launch in an isolated network namespace or designated cgroup; the user's ordinary browser, voice chat and other traffic stay on their existing routes. Default to direct/no mutation until explicit consent. Plan with read-only netlink, show a diff, use scoped policy tables and rollback on failure or disconnect. Persist only non-secret configuration; store tunnel keys in OS credential stores with restrictive permissions. Do not terminate unrelated processes or modify global network defaults. Verify game compatibility and anti-cheat terms; no interception/bypass.

## Relays and path measurements
Operator-provided, encrypted WireGuard overlay; no anonymous forwarding, arbitrary public proxies or service-managed credentials. Future authenticated probe protocol should use established TLS/Noise or WireGuard-based identity, bounded messages, rate limits, replay protection and explicit operator consent. Compare a single permitted game-like target across direct and configured tunnels, with comparable probes, path verification, independent repeated samples, and confidence information; measure UDP only with authorized fixtures. Real-world game traffic measurement requires publisher/anti-cheat compatibility checks.

## Multi-path (research, not implemented)
Maintain a stable egress IP for a game session. Multiple ingress paths must converge at the same trusted egress; never spray datagrams across independent NATs or change client identity mid-session. A future tunnel protocol should sequence packets, authenticate them, deduplicate repeats within a bounded window, enforce MTU/congestion/backpressure, avoid amplification and fail safely to one path. Compare single-path versus redundancy under controlled impairments before enabling automatically. No user traffic leaves its approved tunnel set.

## Desktop UI
Tauri/Rust, with a local settings model and clear onboarding. Display direct vs relay measurements, confidence, selected game, and an explicit one-click connect/disconnect only when a tested route controller exists. Accessible keyboard navigation, reduced motion, translated UI, no login screen.

## Optional release email service (not implemented)
A separate Go HTTP service may accept explicit release-update opt-ins, use confirmation and unsubscribe tokens, and keep only an email subscription table (email and minimal consent/delivery timestamps or token hashes). No profile, user account, device linking, payment or VPN access state. No mandatory use of service. Rate-limit opt-in, minimize retention, never expose mailbox list or raw tokens; document deployment and privacy before launching.
