# Windows WireGuard adapter (preview only)

RouteRune's Windows path starts with the official, separately installed WireGuard for Windows client. This crate is dependency-free Rust and does **not** install WireGuard, install drivers, alter routes, start or stop services, request elevation, modify DNS, or access game processes. It is a read-only planner and a deterministic **in-memory** service-lifecycle simulator. The live path is deliberately disabled regardless of consent or platform until independent disposable Windows VM acceptance exists.

This standalone crate does not change the existing Linux planner or root workspace. Integrate it into the GUI only after its capability contract is reviewed; never display a preview or simulation as a real connection.

## Build and test

From the repository root:

    cargo test --manifest-path crates/windows-adapter/Cargo.toml --locked
    cargo clippy --manifest-path crates/windows-adapter/Cargo.toml --all-targets --locked -- -D warnings
    cargo run --manifest-path crates/windows-adapter/Cargo.toml --locked -- status

No network access is needed for the tests once Rust is installed. Status and operation results are JSON. Exit code 0 is a validated **preview** or capability report (not a connection), 1 means invalid input, and 2 means an explicitly blocked live operation. "changed:false" always means no host mutation occurred. The "simulation" module only changes its own in-memory map.

## Validate a preview

The current allowlist is deliberately small:

- One dedicated tunnel name, 'rr-' plus eight lowercase hexadecimal digits (choose a new random suffix; a name prefix does **not** prove ownership). The real backend must refuse any existing service.
- Standard operator-installed binary at 'C:\Program Files\WireGuard\wireguard.exe'. No PATH lookup, shell, service manager command strings, alternate executables, or bundled driver.
- Lexically exact configuration location 'C:\ProgramData\RouteRune\WireGuard\rr-XXXXXXXX.conf'; no UNC/device paths, relative segments, alternate streams, or '.conf.dpapi'. Only a future backend can positively verify ACLs, canonical path/reparse points, and file identity.
- A single interface and one peer, strict known fields, numeric transport endpoint, private interface address as a host prefix, and up to eight explicitly approved private RFC1918 IPv4 '/32' or IPv6 ULA '/128' destinations. The independently supplied '--allow' list must match AllowedIPs exactly.
- No DNS directives, scripts/hooks, table overrides, unknown options, extra peers, unrestricted/default routes or broad networks. The relay endpoint must not overlap the interface address or destination routes.
- Configuration source is an operator-supplied local file (read-only, maximum 16 KiB); do not put keys on the command line. Only the approved service identity, argument preview, destinations and numeric endpoint appear in JSON. Secret config fields are never returned or stored in the plan. Avoid committing any real configuration.

Example, using only a synthetic test configuration at a local fixture path and an explicitly authorized private destination. The planned Windows file path need not exist on the machine running the preview:

    routerune-windows-adapter plan --name rr-0123abcd \
      --wireguard-exe 'C:\Program Files\WireGuard\wireguard.exe' \
      --config-path 'C:\ProgramData\RouteRune\WireGuard\rr-0123abcd.conf' \
      --source /path/to/your-private-test-fixture.conf --allow 10.99.0.1

The preview is not a host check: it cannot establish that any executable/config exists, is signed, is safe to open with elevated privileges, or is associated with a service. The local input fixture and claimed target path are deliberately separate. Future apply must reopen the protected target path and validate the actual bytes under a reliable identity/locking policy; it cannot use a cached preview alone.

The actual Windows service operation contract is documented in the upstream [WireGuard enterprise documentation](https://github.com/WireGuard/wireguard-windows/blob/master/docs/enterprise.md) (official WireGuard project) and [upstream native docs](https://git.zx2c4.com/wireguard-windows/tree/docs/enterprise.md). The preview models an install invocation with the config path and a removal invocation with the tunnel name. Program and each argument are stored separately. The expected exact Windows service identity is WireGuardTunnel$ plus the tunnel name. These are only data; no executable dispatch exists.

## Future game-region selection

RouteRune can eventually import operator-approved relay endpoints and let the user select a region, but must never infer a real game endpoint from a label/region or claim a ping improvement from independent relay measurements. The Windows prototype validates private fixture host routes only. Adding public unicast game destinations is a separate reviewed capability: require an explicit allowlist of exact authorized '/32' or '/128' game targets for the selected region, exclude reserved/multicast/link-local/default/transport addresses, validate the corresponding peer configuration, prove routing with a same-destination direct/control benchmark, and require Windows VM acceptance. A numeric public WireGuard **transport endpoint** in a configuration does not broaden allowed destination routes and is never probed by this adapter.

Standard WireGuard AllowedIPs creates destination routes at system scope, not game-process isolation. Even exact host routes may affect other processes visiting the same endpoint. The preview reports system_wide_host_routes=true and per_game_isolation=false. Do not imply process-specific routing, anti-cheat compatibility, or stable egress until separately tested.

## Simulation and release gate

The model requires explicit consent and six capability facts. They are **mock fixtures**, not attestations and not a runtime switch. Case-insensitive service name lookup rejects every existing target, even a RouteRune-looking name. Simulated creation records an operation-specific identity; rollback and disconnect require the exact service/program/config/receipt identity. Failure after a verified owned creation rolls back that service only, and a successful rollback/disconnect is reported only after read-back confirms absence. Collisions, unknown identities, read-back errors, or unverified cleanup yield manual review; unrelated tunnels remain untouched.

Production 'apply' and 'disconnect' always return blocked (including '--consent'); all builds keep live_apply_enabled=false. Never copy a mock success label into production UI.

Before any real implementation is enabled:
1. Obtain one clean disposable Windows VM with the official separately installed WireGuard client and an authorized test peer. No unsigned drivers or automatic installation. Ensure baseline default routes, DNS, unrelated tunnels and connectivity are recorded.
2. Implement SCM read-only service queries with structured Windows APIs. Prove administrative/user consent bound to the exact confirmed plan, signed binary with expected publisher (not merely any signature), no reparse points, canonical path and restrictive ACL on the entire config path/protected ownership journal. Verify real config contents and identity against validation at application time. Do not execute a config writable by an unprivileged or different user.
3. Before installation, refuse any target-name collision. A dedicated protected receipt must bind the operation, service, exact executable/config identity and allowed routes. Name/prefix/image/path alone cannot prove creation by RouteRune. Use only the documented native invocation through the verified program and argument vector, never a shell; no hidden privilege escalation. Detect and refuse service races and config substitution.
4. After install, verify exact owned service and running state, verified WireGuard interface and routes limited to the approved scope, no DNS/default-route changes, and no unintended route overlap. Confirm other tunnels remain active; never install/start the manager service as part of this workflow, remove the driver, globally stop services, or mutate unrelated routes.
5. Inject failure before/after creation, foreign-service collision, ambiguous post-install ownership and read-back failure. Roll back only a positively owned service, verify absence and restored routes, surface any unresolved state. For disconnect, reverify identity and require explicit authorization, preserve unrelated tunnels. Restart/crash recovery must honor persisted protected ownership and reverify evidence. Fully test standard and denied administration cases, including user cancellation.
6. Only after reviewed VM evidence and documented operator consent/UI flow, add a real backend in a separate PR. This crate has no host backend, no feature flag to unlock it, and never installs or configures anything on the active system.

Apache-2.0; WireGuard is independently owned.

