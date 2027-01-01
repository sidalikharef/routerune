<p align="center"><img src="assets/logo.svg" width="180" alt="RouteRune logo"></p>
<h1 align="center">RouteRune</h1>
<p align="center"><strong>Free, open-source route measurement. Build your own gaming network.</strong></p>
<p align="center"><strong>In development · No released binaries or hosted relays yet</strong> · <a href="https://discord.gg/av6QbXYv9">Join the RouteRune Discord</a></p>

RouteRune is a Rust-first Linux and Windows project exploring responsive, user-owned gaming routes. It is an independent project, not an affiliate or clone of ExitLag. No paid subscription, account, login, ads, telemetry, or required cloud service. This development preview includes native desktop builds, route selection, a Linux NetworkManager personal WireGuard activation path and experimental game connection planning. It **does not** yet demonstrate game-traffic redirection, improved ping, a validated production VPN or hosted relay infrastructure.

## Current capabilities (development preview)

- A native Rust CLI measures bounded TCP connection latency to user-controlled, already configured private WireGuard peers.
- Reports median latency, median adjacent-sample jitter, and connection-failure percentage. These are TCP handshake indicators, **not** UDP packet loss or actual gameplay RTT.
- A numeric loopback control detects local measurement-service failure; an unhealthy control prevents recommendations. This is not a direct-to-game-server baseline.
- Only RFC1918 or IPv6 ULA relay IPs, no DNS/public endpoints. Linux routing and interface type are verified before and after probing; unsupported or unhealthy candidates are excluded.
- A transparent heuristic ranks eligible relay endpoints: median ms + 2 × jitter ms + 4 × failed connection percentage; more than 25% failures or insufficient jitter samples disqualify a route. Lower score is better for this measurement, not proof of game performance.
- The measurement CLI makes no changes to WireGuard, routes, firewall, namespaces, DNS, game process or egress. No privileges needed to run the CLI; configured tunnels and local probe listeners are the operator's responsibility.

## Native desktop preview (Linux and Windows)

The [desktop app](apps/desktop-native/) uses native Rust egui/eframe, not a WebView. The compact window and tray provide Connect, optional release updates, and Contact. Read-only local profile discovery, explicit connection readiness and conflict states, expiring traffic evidence, and a manual same-game comparison distinguish setup, activation, verification and actual observations. Build with Rust stable and the documented platform dependencies:

```sh
cd apps/desktop-native
cargo test --locked --no-default-features
cargo build --locked --release
cargo run --locked --release
```

On Linux, use `--no-default-features --features gui` to test the window without tray libraries if needed. Default builds include the native tray. Rustup users can add `+stable` after `cargo`; distro Cargo (e.g. Fedora) must omit it. The desktop never represents a dry-run as connected. Linux has a separate personal VPN Connect/Disconnect path through an existing, authorized NetworkManager WireGuard profile; see [first-time Fedora setup](apps/desktop-native/#fedora-first-connection-proton-or-your-own-relay). It may route all device traffic; game-only routing and game latency improvement remain unverified. Windows has a dedicated official WireGuard service test path ([first-time setup](apps/desktop-native/#windows-first-connection)); game-specific routing and measured Riot latency still require real-device evidence.

### Native UI gallery

**Actual native UI, offline synthetic fixtures.** These are unretouched
app-content captures rendered by the same egui/eframe OpenGL painter used
by the desktop application. No real profiles, connection, network activity
or gameplay measurements were used. The comparison explicitly demonstrates
a synthetic slower tunnel, not a performance claim.

<table>
<tr>
<td align="center"><img src="assets/screenshots/connection.png" width="290" alt="Connection workspace, synthetic unconnected profile and explicit authorization"><br><strong>Local profile · consent required</strong></td>
<td align="center"><img src="assets/screenshots/recovery.png" width="290" alt="Synthetic uncertain connection, recovery required and focused Disconnect control"><br><strong>Recovery control</strong></td>
</tr>
<tr>
<td align="center"><img src="assets/screenshots/comparison.png" width="290" alt="Manual comparison showing synthetic direct 80 ms, tunnel 110 ms and direct after 82 ms; no live measurements"><br><strong>Manual comparison</strong></td>
<td align="center"><img src="assets/screenshots/relay-plan.png" width="290" alt="Offline game route planner, direct route and no measured candidates"><br><strong>Offline relay planning</strong></td>
</tr>
</table>

Additional synthetic action-state captures: [authorized but not connected](assets/screenshots/ready.png)
and [operation pending with controls disabled](assets/screenshots/busy.png).
The mint primary action appears only when its authorization and readiness
gate is satisfied; pending or unavailable actions are neutral and inactive.

See [build details and capture reproduction](apps/desktop-native/#offline-native-fixture-gallery).
These captures do not substitute for physical Windows/Linux testing.

For exact CI artifact verification and owner-only physical desktop acceptance, see the [native preview checklist](docs/owner-preview-acceptance.md). This is an unsigned development preview, not a public release.

## Start (Rust CLI)

Install Rust 1.85.1 (see [toolchain](rust-toolchain.toml)), Linux iproute2 and GNU coreutils. Then:

```sh
cargo build --locked
cargo test --locked
cargo run --locked -- --help
```

For a local-only smoke check, start a TCP listener you own on loopback (a local HTTP server is sufficient):

```sh
python3 -m http.server 19090 --bind 127.0.0.1
```

In another terminal:

```sh
cargo run --locked -- measure --baseline 127.0.0.1:19090
```

A healthy baseline with no candidates deliberately exits 2 and says to keep existing routing. This is an expected safe result.

For an existing privately operated WireGuard link, use a private peer address hosting a TCP service **you operate and authorize probing**:

```sh
cargo run --locked -- measure \
  --baseline 127.0.0.1:19090 \
  --relay near@wg-near@10.10.0.2:19090 \
  --relay far@wg-far@10.20.0.2:19090 \
  --count 4 --timeout-ms 750
```

The addresses/interface names are examples, not discoverable RouteRune relays. Choose your own after configuring WireGuard separately. The CLI does not install WireGuard; an independent private relay kit is provided in [infra/relay](infra/relay/) with a deployment guide. Bound: at most eight candidates, eight attempts each, 1.5 second timeout each. Failed verification skips the relay; no fallback to an unverified public endpoint. Exit codes: 0 healthy baseline plus eligible route (or help/version), 1 invalid input/measurement error, 2 no eligible route or unhealthy baseline.

Do not use this tool with someone else's systems without authorization. For game optimization, identical real game destinations, verified path/egress and repeat measurement are needed; comparing separate relay endpoints cannot establish improvement.

The operator-only Linux `benchmark-owned` command compares TCP connection times to the **same separately authorized owned test destination**, with direct → relay → direct rounds and a conservative direct fallback. See the [matched benchmark guide](docs/relay-deployment/README.md#matched-owned-target-tcp-benchmark-linux-operator-preview). It is not a gameplay RTT measurement and makes no routing changes. Optional `--redacted-json` emits one identifier-free aggregate report to stdout only after all three rounds complete; interactive prompts and status remain on stderr.

## Connection planning (dry-run)

`routerune connect --id mygame --config ./operator.conf --json` and `routerune disconnect --id mygame --json` produce validated, machine-readable plans only. Default builds cannot establish a tunnel; `--apply` fails closed. An experimental, explicitly feature-gated x86-64 Linux root helper exists for isolated namespace provisioning, but remains unvalidated with real WireGuard and must not be treated as release-ready or a game connection. See [connection planner and UI contract](docs/connection-planner.md).

## Relay directory and hosting

- [Route directory and selection](docs/route-directory/): import locally authorized relay entries and comparable same-target measurements; keep direct as the safe fallback and pin a selected route until explicit disconnect. Bundled examples use documentation addresses only.
- For personal testing, [Proton VPN Free supports WireGuard config downloads](https://protonvpn.com/support/wireguard-configurations). Use your own account/config locally; never share or redistribute private keys. Provider-specific fields not supported by the isolated helper are rejected rather than silently ignored. Do not assume provider relay RTT equals gameplay RTT.
- [Self-host a private RouteRune relay](docs/relay-deployment/): invited peers, exact authorized destinations, scoped firewall/rollback. Your local server can host a private test fixture; to evaluate route optimization from Algeria, select a remote VPS or authorized community relay. No provider is required by the desktop app.
- [Windows adapter](crates/windows-adapter/): game-specific WireGuard planning and simulated lifecycle; the separate desktop module uses an existing dedicated official Windows service for personal VPN tests.
- [Optional Go release-mail backend](backend/release-mail/): one PostgreSQL subscriber table and explicit double opt-in. No account or billing required to use the application. Service not deployed.

See [architecture](docs/architecture.md), [roadmap](docs/roadmap.md), [security](SECURITY.md), [release process](docs/release.md). No claim of actual game improvement until comparable game-target and real-device measurements are verified.

## Contribute

This repository is early enough for foundational contributions. Start with [contributing](CONTRIBUTING.md), [code of conduct](CODE_OF_CONDUCT.md), open an issue, and submit an isolated PR with tests. Bug reports should be reproducible without production endpoints, private keys, account information, game traffic captures, or personal data. We welcome route-measurement improvements, Linux networking test fixtures, UI accessibility, packaging, docs and translations.
Early contributor issues: [routing helper #1](https://github.com/sidalikharef/routerune/issues/1), [benchmark #2](https://github.com/sidalikharef/routerune/issues/2), [native UI #3](https://github.com/sidalikharef/routerune/issues/3).

## Founder & contact

<table>
<tr>
<td width="150" align="center" valign="top">
<a href="https://github.com/sidalikharef"><img src="https://sidalikharef.cc/images/profile/sid-ali-kharef1.png" width="132" alt="Sid-Ali Kharef"></a>
</td>
<td valign="top">
<strong><a href="https://sidalikharef.cc">Sid-Ali Kharef</a></strong><br>
Founder, Project Lead &amp; Core Maintainer of RouteRune.<br><br>
<strong>Portfolio:</strong> <a href="https://sidalikharef.cc">sidalikharef.cc</a><br>
<strong>GitHub:</strong> <a href="https://github.com/sidalikharef">@sidalikharef</a><br>
<strong>LinkedIn:</strong> <a href="https://www.linkedin.com/in/sid-ali-kharef-b5195419b/">Sid-Ali Kharef</a><br>
<strong>Contact:</strong> <a href="mailto:sidalikharef@gmail.com">sidalikharef@gmail.com</a><br>
<strong>Community:</strong> <a href="https://discord.gg/av6QbXYv9">RouteRune Discord</a>
</td>
</tr>
</table>

RouteRune is an independent open-source project in active development. Join the community to share feedback, discuss development and contribute. A community invitation is not access to a hosted relay network. If the Discord invite expires, request a refreshed link through [GitHub Issues](https://github.com/sidalikharef/routerune/issues). The native Contact tab includes the same maintainer and community links.

Report vulnerabilities privately through [GitHub Security](https://github.com/sidalikharef/routerune/security) as described in [SECURITY.md](SECURITY.md). Do not share private keys, raw personal network details or credentials in Discord or public issues.

## Privacy and licensing

No login, account or personal data is collected by this CLI. Local address names and metrics are printed only to the terminal. No live release email collection exists. The optional [release-mail service](backend/release-mail/) uses one PostgreSQL table, explicit double opt-in and token-based unsubscribe. It is separate from the network app and never gates connections. SMTP delivery and live database integration are not yet verified.

Apache-2.0. See [LICENSE](LICENSE). WireGuard and ExitLag are independently owned names.
