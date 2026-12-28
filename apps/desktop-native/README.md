# RouteRune native desktop preview

Compact cross-platform Rust UI using egui/eframe's native OpenGL glow renderer, no embedded browser, Tauri, Electron, or webview. Original logo copied from repository assets/logo.svg and rendered locally. Three tabs (Connect, Subscribe, Contact us), navy/mint color scheme, no UI animation, no continuous status polling, event-driven repaint. The window starts at 360×440 logical pixels, supports scaling and standard keyboard navigation. Native tray menu offers Open, current preview status, disabled Connect/Disconnect, and Quit. On Windows double-click opens the window.

## Safety and scope

This is a planning UI, not a functioning tunnel. The Linux helper currently supports dry-run JSON plans only. Enter an operator-provided relay identifier and existing config file path. No relay directory/server is assumed. The app invokes only `routerune connect --id ID --config PATH --dry-run --json` or `routerune disconnect --id ID --dry-run --json`. It checks plan version, action, status, connected=false and changes_applied=false, never invokes privileged operations, never reads or logs private keys, and never shows a connected badge. It displays only plan metadata, not raw config or commands. Set ROUTERUNE_HELPER to the absolute path of your trusted local helper if not already on PATH. Windows connection functionality is explicitly unavailable pending a separately validated Windows WireGuard adapter.

Release signup is entirely optional. Set ROUTERUNE_RELEASE_URL to the trusted HTTPS origin of the Go release-mail service. Until configured, submission is disabled. An explicit opt-in posts only email and consent to /subscribe. Accepted 202 means request accepted, not email delivery or confirmed enrollment. Email is not persisted by this client. The backend is not deployed or delivery-verified. No mandatory accounts, tracking, billing, telemetry, or credentials.

## Build and test

Use Rust stable and Cargo. From this directory:

    cargo test --no-default-features
    cargo check --no-default-features --features gui
    cargo build --release

The core-only tests exercise relay ID validation, dry-run contract rejection, and consent/HTTPS guards. Default builds include the UI and native tray. To build without tray, use `cargo build --release --no-default-features --features gui`. Dependencies are pinned and Cargo.lock is committed. Use --locked for repeatable builds.

Fedora/Linux: install a C compiler, pkg-config, OpenGL/X11/Wayland development dependencies as required by eframe, GTK 3 development headers and compatible AppIndicator/Ayatana AppIndicator libraries for tray-icon. GNOME may need an AppIndicator/KStatusNotifierItem extension. The GTK event loop lives in its own thread on Linux; Windows uses the existing native event loop. The Hide to tray button requires an explicit checkbox confirmation that the icon is visible; window-manager Close and Quit exit normally, and tray failure does not automatically hide the window. Actual GNOME/Wayland tray availability and hidden-window restore require desktop hardware/session verification.

Windows: use the stable MSVC Rust toolchain and Visual Studio C++ build tools, then the same build command on Windows. The UI's network helper remains disabled on Windows. No installer, signing, auto-update, or native Windows WireGuard connection is claimed.

## Verification status

Draft preview. Rust stable 1.101.0 recovered locally: Cargo.lock generated, cargo fmt --all --check passed, core tests passed 4/4 on Linux (including a synthetic helper asserting the exact dry-run CLI arguments and rejecting mismatched route identities), Linux cargo check --locked --no-default-features --features gui passed, and cargo build --locked --release --no-default-features --features gui produced a 14 MB optimized Linux executable (tray disabled). No display server was available for a visual launch. Default tray cargo check was blocked by missing glib-2.0.pc (GTK3 system development headers), not by a verified Rust source failure. Hosted run 52263615207 passed native tray compilation on Linux and Windows, produced the Windows release-preview artifact, and was building Linux release preview. These results concern the prior revision; the hardened follow-up triggers a new matrix. Physical desktop tray/rendering and live tunnel behavior remain unverified. The app does not change the network or make requests without explicit user action. Build and visual acceptance are required before release.


## Preview artifacts and Fedora packaging

Download the appropriate artifact from the successful [Native desktop build workflow](https://github.com/sidalikharef/routerune/actions/workflows/native-desktop.yml), unzip it, and run as an ordinary user. On Fedora install the distribution's normal GTK and indicator runtime libraries; for building the tray version, these official Fedora packages are relevant: [gtk3-devel](https://packages.fedoraproject.org/pkgs/gtk3/gtk3-devel/), [libappindicator-gtk3-devel](https://packages.fedoraproject.org/pkgs/libappindicator/libappindicator-gtk3-devel/), or [libayatana-appindicator-gtk3-devel](https://packages.fedoraproject.org/pkgs/libayatana-appindicator/libayatana-appindicator-gtk3-devel/). GNOME may require an AppIndicator extension. Other normal OpenGL/Wayland/X11 compile dependencies may be needed. Build locally with `cargo build --locked --release` from this directory for your distro's ABI. The no-tray fallback is `cargo build --locked --release --no-default-features --features gui`. Set executable permissions on an extracted Linux binary (`chmod +x routerune-desktop`).

For Windows use the unsigned portable preview executable from the Windows artifact. No MSI installer, Authenticode signature, auto-updater, or verified Windows WireGuard connection exists. Do not install it as an administrator.

The application creates no system configuration, services or autostart entries. User-level desktop launching and packaging are separate from actual networking.

## Future authenticated helper boundary

The current UI accepts only selected relay identity plus validated version-1 planning output; it invokes no apply action and has no privileged/network write path. Before enabling actual Connect, a separate OS-specific adapter must authenticate the privileged local helper/peer (e.g. root-owned Unix socket with peer credential validation, Windows restricted named pipe with SID validation), use a versioned request/response schema, verify the exact selected relay and operation, expose observed connection state, and prove recovery/rollback before UI activation. An exit code or unvalidated helper string must never produce a connected badge. Windows remains unavailable for connection and Linux only previews dry-run plans until that separate boundary is verified.
## Game and region workspace

Connect starts with CS2 and a Direct / no route applied selection. Choose a custom lowercase game identifier (letters, digits, hyphens or underscores) or a preferred region. There is no bundled relay directory. A region filters manual relay choices, and is only a tie-break preference for the offline measured-route policy. It cannot override evidence.

1. Use **Import local relay list** and type the path to an operator-provided UTF-8 TSV (max 64 KiB / 64 rows). Each non-comment line contains five TAB-separated fields: relay ID, provider slug, region (paris, marseille, amsterdam, frankfurt, london, madrid or other), private WireGuard probe socket (IP:port), local profile slug. No private keys or public/documentation/unapproved probe addresses belong in this list. Invalid metadata fails closed. Nothing is approved automatically.
2. Review the exact staged metadata and explicitly check the relays you have provider permission to use and whose matching local WireGuard profile you have independently verified. Click **Import reviewed relays** for the selected game. The directory library validates exact approval, uniqueness, identifiers and private addresses. Unchecked rows are excluded. Switching games requires separate authorization; approved metadata remains only in this process, not on disk.
3. Choose a manual local profile (unmeasured) or an imported relay. Use the matching local configuration path; its private key stays in the user's own file, not the list, app repository, or logs. The separate local helper instance ID must be 1–10 lowercase ASCII letters/numbers, because directory slugs are not necessarily valid namespace names. Changing the selected game/region/relay clears the previous config association.
4. Optional: import authorized actual target RTT measurement data through **Local measurement evidence**. The preview performs no probe itself. See JSON structure below. Compare only the same exact game, IP/port, protocol and method against direct baseline in the same fresh round. Relay TCP handshakes never count as authorized target RTT. The displayed policy score includes median, jitter and packet-loss penalty, and is not a ping measurement. No comparable evidence means direct/default or no measured route; there are no simulated speeds or ping figures. Re-evaluation and use of a recommendation require explicit clicks.
5. **Pin planned session** freezes game, region, selected relay/manual profile and local config path until **End pinned session**. This is a local preview state, not confirmation of a connected tunnel. It never automatically changes routes mid-match or after receiving other measurements. Actual Linux Apply and all Windows tunnel operations remain disabled.

### Local measurement JSON structure (no data bundled)

Supply version 1, target, baseline and candidates. Target fields: game (same selected ID), endpoint (authorized common SocketAddr), protocol ("udp" or "tcp"), method_id (stable non-secret identifier). Baseline and each candidate have their own full target object, path object {"type":"direct"} or {"type":"relay","id":"your-approved-id"}, kind ("authorized_target_rtt" or "relay_tcp_handshake"), sampled_at_unix_s, sent, received, median_us and jitter_us. All measurements must come from the operator's actual authorized evidence, not invented values. Directory policy rejects stale/mismatched/handshake-only comparisons, duplicate samples and ineligible loss; its freshness limit is five minutes, and no improvement under 5 ms-equivalent score is recommended. Imported files and approvals are memory-only. No network requests are made by this workspace.

### Optional provider guidance

- [Proton VPN Free WireGuard configuration instructions](https://protonvpn.com/support/wireguard-configurations): personal testing only using your own authorized exported file. No Proton endpoints or credentials are shipped. Proton's separate provider requirements are not RouteRune account requirements.
- [RouteRune relay deployment documentation](https://github.com/sidalikharef/routerune/tree/integration/routerune-preview/docs/relay-deployment): later self-host on infrastructure you control. No RouteRune account needed. Private directory approval and authorized common-target evidence still apply.

Do not paste private keys, credentials, local relay files or private addresses into issue trackers or public repositories. No provider connection is pre-approved.
