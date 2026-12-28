# Linux connection planner (dry-run only)

The `connect` and `disconnect` CLI commands validate an operator-selected WireGuard config and provide a typed plan. No root, namespace, device, firewall, route, DNS, game or process operation is executed. This is not a VPN connection. A working privileged runner remains deliberately unavailable pending isolation and interruption/rollback validation.

```sh
routerune connect --id mygame --config ./operator.conf --dry-run --json
routerune disconnect --id mygame --dry-run --json
```

The dry-run is default; `--apply` exits 1 and does nothing. No key, endpoint or config path is emitted. A config must have one Interface and one Peer, numeric endpoint, explicit addresses/routes and valid key-shaped fields. Hooks, DNS, Table, SaveConfig, unknown/duplicate fields, multiple peers and nonnumeric endpoints are rejected. This is structural validation, not cryptographic peer verification. The file is read locally; no configuration is copied or sent.

## Native GUI contract

On success, JSON stdout contains exactly a version-1 object with action `connect`/ `disconnect`, status `planned`, connected=false, changes_applied=false, namespace, interface, and ordered steps array. Example:
```json
{"version":1,"action":"disconnect","status":"planned","connected":false,"namespace":"rr-mygame","interface":"rrwgmygame","steps":["AssertOwnedIdentity","StopOwnedProcesses","DeleteOwnedLink","DeleteOwnedNamespace","ReleaseOwnership"],"changes_applied":false}
```
Exit 0 = valid plan only, exit 1 = invalid options/config or live execution unavailable; stderr explanatory static error. Never use exit 0 or MarkReady in a dry-run plan as evidence of connection. GUI must show Planned/Unavailable and disable actual Connect until a privileged helper exists and reports verified Connected.

## Future privileged helper (not implemented)

Use narrow authenticated local IPC and typed intents; no shell, arbitrary hooks, config string interpolation, path arguments with keys, or elevated app. Open config securely using O_NOFOLLOW/metadata checks, enforce owner/mode, sanitize and pass allowed scalar WG fields through an inherited anonymous descriptor (no argv/env keys). Do not execute wg-quick provided hooks. Reserve generated names atomically with a root-owned marker recording boot ID, inode/namespace identity, random object tokens and durable per-step journal; confirm no foreign interface/namespace exists. In Linux, create a WireGuard interface in the existing namespace for its UDP socket, then move it into the newly isolated namespace; install only that namespace's routes, no host defaults/firewall/DNS. Verify all relevant IPv4/IPv6 routes, egress, handshake and actual packet behavior before reporting ready. No game launch or injection in this planner.

Teardown must verify recorded ownership and identities, stop only helper-owned processes, and remove only helper-owned objects. Journal before operations, reconcile partial operations on interruption or crash, and surface rollback failures without deleting foreign resources. Mock lifecycle tests exercise failure and interruption ordering only, not real signals, permission boundaries or namespace behavior. Refuse live apply until a disposable VM validates rollback after every step, name collision, kill/restart, egress isolation and zero host route/firewall changes.
