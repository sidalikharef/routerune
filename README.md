<p align="center"><img src="assets/logo.svg" width="180" alt="RouteRune logo"></p>
<h1 align="center">RouteRune</h1>
<p align="center"><strong>Free, open-source route measurement. Build your own gaming network.</strong></p>
<p align="center"><strong>In development · No released binaries or hosted relays yet</strong> · <a href="https://discord.gg/av6QbXYv9">Join the RouteRune Discord</a></p>

RouteRune is a Rust-first, Linux-first project exploring responsive, user-owned gaming routes. It is an independent project, not an affiliate or clone of ExitLag. No paid subscription, account, login, ads, telemetry, or required cloud service. The initial implementation measures routes; it **does not** yet redirect game traffic, reduce your game ping, create a VPN, or offer public relay infrastructure.

## Current capabilities on `main` (development preview)

- A native Rust CLI measures bounded TCP connection latency to user-controlled, already configured private WireGuard peers.
- Reports median latency, median adjacent-sample jitter, and connection-failure percentage. These are TCP handshake indicators, **not** UDP packet loss or actual gameplay RTT.
- A numeric loopback control detects local measurement-service failure; an unhealthy control prevents recommendations. This is not a direct-to-game-server baseline.
- Only RFC1918 or IPv6 ULA relay IPs, no DNS/public endpoints. Linux routing and interface type are verified before and after probing; unsupported or unhealthy candidates are excluded.
- A transparent heuristic ranks eligible relay endpoints: median ms + 2 × jitter ms + 4 × failed connection percentage; more than 25% failures or insufficient jitter samples disqualify a route. Lower score is better for this measurement, not proof of game performance.
- No changes to WireGuard, routes, firewall, namespaces, DNS, game process or egress. No privileges needed to run the CLI; configured tunnels and local probe listeners are the operator's responsibility.

## Start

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

The addresses/interface names are examples, not discoverable RouteRune relays. Choose your own after configuring WireGuard separately. The program does not install WireGuard or ship a relay service. Bound: at most eight candidates, eight attempts each, 1.5 second timeout each. Failed verification skips the relay; no fallback to an unverified public endpoint. Exit codes: 0 healthy baseline plus eligible route (or help/version), 1 invalid input/measurement error, 2 no eligible route or unhealthy baseline.

Do not use this tool with someone else's systems without authorization. For game optimization, identical real game destinations, verified path/egress and repeat measurement are needed; comparing separate relay endpoints cannot establish improvement.

## Active development

The default branch contains the original Linux route-measurement CLI and optional [Go release-mail service](backend/release-mail/). The mail service is implemented as a development preview; it is not deployed or required by the CLI.

The separate [`develop` branch](https://github.com/sidalikharef/routerune/tree/develop) includes experimental work on a native Rust desktop UI for Linux and Windows, private relay tooling, personal VPN controls with authorized existing WireGuard profiles/services and game-route planning. These are development snapshots, not features released on `main`; they do not demonstrate game-traffic redirection, a production VPN, hosted relays or improved gameplay RTT. See the [development README](https://github.com/sidalikharef/routerune/blob/develop/README.md) for scope, limitations and test instructions. No release date is promised.

See [architecture](docs/architecture.md), [development roadmap](https://github.com/sidalikharef/routerune/blob/develop/docs/roadmap.md), [security](SECURITY.md) and [release process](docs/release.md).

## Contribute

This repository is early enough for foundational contributions. Start with [contributing](CONTRIBUTING.md), [code of conduct](CODE_OF_CONDUCT.md), open an issue, and submit an isolated PR with tests. Bug reports should be reproducible without production endpoints, private keys, account information, game traffic captures, or personal data. We welcome route-measurement improvements, Linux networking test fixtures, UI accessibility, packaging, docs and translations.
Early contributor issues: [routing helper #1](https://github.com/sidalikharef/routerune/issues/1), [benchmark #2](https://github.com/sidalikharef/routerune/issues/2), [desktop UI #3](https://github.com/sidalikharef/routerune/issues/3).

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

RouteRune is an independent open-source project in active development. Join the community to share feedback, discuss development and contribute. A community invitation is not access to a hosted relay network. If the Discord invite expires, request a refreshed link through [GitHub Issues](https://github.com/sidalikharef/routerune/issues). An in-app Contact tab exists on the separate development branch.

Report vulnerabilities privately through [GitHub Security](https://github.com/sidalikharef/routerune/security) as described in [SECURITY.md](SECURITY.md). Do not share private keys, raw personal network details or credentials in Discord or public issues.

## Privacy and licensing

No login, account or personal data is collected by this CLI. Local address names and metrics are printed only to the terminal. No live release email collection exists. The optional [release-mail service](backend/release-mail/) uses one PostgreSQL table, explicit double opt-in and token-based unsubscribe. It is separate from the network app and never gates connections. SMTP delivery and live database integration are not yet verified.

Apache-2.0. See [LICENSE](LICENSE). WireGuard and ExitLag are independently owned names.
