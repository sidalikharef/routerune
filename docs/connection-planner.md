# Linux connection planner and experimental helper

Dry-run is the default. It validates an operator-selected WireGuard config and provides a typed plan without creating routes, devices, namespaces or files, or sending network requests.

```sh
routerune connect --id mygame --config ./operator.conf --dry-run --json
routerune disconnect --id mygame --dry-run --json
```

Default build: `--apply` fails closed. Config requires one Interface/Peer, numeric endpoint, explicit addresses/routes and key-shaped fields. Hooks, DNS, Table, SaveConfig, unknown/duplicate fields and multiple peers are rejected. Structural validation does not verify ownership of the peer's key or its reachability.

## Experimental helper (development, isolated VM only)

Build explicitly with `cargo build --locked --features experimental-namespace-helper` on x86-64 Linux. The separate `--apply` CLI option is root-only, and must not be called automatically by the UI. **Do not run on a normal workstation or production host until the isolated validation matrix below has passed.** No real network or privilege operations have been tested in this PR.

The helper creates a WireGuard interface in the original namespace (so its UDP socket stays there), sets a random ownership alias and moves it into a generated isolated namespace. It uses fixed executable paths and argument vectors, never a shell or wg-quick hooks. It configures private addresses/routes and loopback only inside that namespace, using a local operator config snapshot. It does not install host default routes, firewall rules, DNS, privileged game processes, auto-elevation, or arbitrary command execution. No game is launched. WireGuard key data is transferred through a bounded stdin pipe, not argv, environment, journal or logs. The operator config must be a private regular file owned by root or the invoking sudo user; it is opened once using O_NOFOLLOW/O_NONBLOCK and validated before mutation. Keys exist in transient process memory; memory erasure is not claimed.

Root-owned `/run/routerune` (0700) keeps private 0600 per-identity lock files and an atomic, fsynced state journal. Kernel flock prevents concurrent helpers and releases on crash. Namespace identity is checked using device/inode and link ownership via an unpredictable alias. Existing names and `/etc/netns` config collisions are rejected. Cleanup refuses foreign namespace links/active processes/unverified namespace or host link identity; it never kills arbitrary processes. Connection errors and caught SIGINT/SIGTERM request rollback. On SIGKILL, kernel/tool crash, or a crash between resource creation and ownership recording, a journal may remain, and conservative recovery may require manual root inspection. Never infer ownership from a name alone. Other root administrators concurrently modifying resources are outside this helper's trust boundary. No process launch capability is provided.

## Native GUI contract

JSON version 1: action connect/disconnect, namespace/interface, status, connected, changes_applied, steps. Dry run status=planned, connected=false, changes_applied=false, ordered steps describe intentions only. The native consumer strictly validates the version, flags, matching identity, unknown fields and exact ordered operation allowlist (optional MTU only in its expected connect position). It renders generic ordered categories and user-triggered redacted copy, never raw arguments or configuration values. Exit 0 with a valid contract is a plan, not a connection. The feature-gated helper, when voluntarily run as root with explicit --apply, can report namespace_ready or namespace_removed and changes_applied=true, but connected remains false. This records namespace provisioning/cleanup only, not a proven handshake, game egress, or performance. Failure exits 1 with static sanitized stderr; retained journal means manual inspection may be needed. UI must not elevate itself, execute privileged commands or claim Connected based on plan/namespace_ready. A future separately reviewed helper/IPC and unprivileged app launcher will be required for one-click operation.

## Mandatory isolated VM acceptance

Before enabling the helper in any distributed build:
- Test authorized WireGuard peer and synthetic network service; verify actual handshake, expected egress, return traffic and IPv4/IPv6 route behavior; no external probes without authorization.
- Compare host route tables, rules, firewall, DNS and unrelated interfaces before/after; verify no changes other than transient managed WireGuard interface.
- Verify rollback from failure at every step, interruption, SIGKILL/stale state recovery, name collision, wrong inode/alias, foreign links/processes, and idempotent teardown. Validate config file permissions, symlink/FIFO denial and non-logged secrets.
- Confirm no game/admin escalation, sandbox boundary and safe non-root app launch; independently review key handling, command timeouts, state ownership, and rollback.
- Test native UI against the versioned contract; only report Connected after independently validated handshake and app egress.

Unit tests cover parse/filter/journal codecs and mock lifecycle; they do not prove actual networking or signal behavior.

## Third-party personal VPN profiles

An operator may supply their own authorized personal WireGuard configuration (for example, a provider-issued personal profile), subject to the provider's terms. RouteRune does not bundle credentials or relay endpoints, and personal VPN access is not public or redistributable relay infrastructure. Imported profiles that include unsupported fields such as DNS are rejected; review the exported profile deliberately rather than silently stripping fields. Namespace-local DNS remains unsupported until an isolated resolver design is validated.
