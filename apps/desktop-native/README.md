# RouteRune native desktop (development)

Compact cross-platform Rust UI using egui/eframe's native OpenGL glow renderer, no embedded browser, Tauri, Electron, or webview. Original logo copied from repository assets/logo.svg and rendered locally. Three tabs (Connect, Subscribe, Contact us), navy/mint color scheme, no UI animation, local status polling only during a managed connection, event-driven repaint. The window starts at 360×440 logical pixels, supports scaling and standard keyboard navigation. Native tray menu offers Open, a prompt to open the live status window, and Quit. On Windows double-click opens the window.

## Safety and scope

The Linux Connect tab now requests activation/deactivation of a **dedicated, user-imported NetworkManager WireGuard profile** using the operating system's existing permissions (no elevated desktop process, no shell, no private-key reads). This is a **personal full-device VPN test**, not game-only routing, and may affect all Internet traffic and DNS. The game-route workspace and experimental isolated helper are still dry-run only; Windows live connectivity is not implemented.

### Fedora first connection (Proton or your own relay)

1. Download your own authorized WireGuard `.conf` using [Proton's official configuration instructions](https://protonvpn.com/support/wireguard-configurations), or use your own relay configuration. Keep it private and local. No RouteRune account or paid service is required.
2. On your **local desktop**, import it in NetworkManager using the [official Linux setup guide](https://protonvpn.com/support/wireguard-linux). If using the terminal (replace the path and exact profile name):

   ```sh
   nmcli connection import type wireguard file "$HOME/Downloads/my-proton.conf"
   nmcli -f NAME,UUID,TYPE,DEVICE connection show
   nmcli connection modify uuid YOUR_PROFILE_UUID connection.autoconnect no
   # Only if the imported profile is already active:
   nmcli connection down uuid YOUR_PROFILE_UUID
   ```

   The import may activate a VPN. Do not do this over a remote/SSH connection; stop other active VPNs first. Use a dedicated profile exclusively in RouteRune. No change is made to existing profiles by the app.
3. Launch RouteRune. Click **Find WireGuard profiles**, choose your dedicated profile, confirm the routing scope, and click **Connect WireGuard**. NetworkManager may require authorization through the normal OS permissions. The app never calls sudo or asks for passwords.
4. Optionally tick the explicit Proton `ip.me` IPv4 HTTPS verification box (or click the verification button later). `curl` is required for this optional check; it binds the request to the exact interface, disables proxies and redirects, and checks a valid IP response. The IP is not stored or displayed. Proton sees the request; no automatic telemetry. A successful result is traffic evidence, not a numeric handshake timestamp, game RTT, IPv6/DNS leak or kill-switch guarantee. A failed check leaves active/unverified status rather than pretending the tunnel works.
5. Click **Disconnect**. The app checks NetworkManager for inactivity and prevents normal quit during a managed or uncertain connection. If the app is killed, use system network settings or `nmcli connection down uuid YOUR_PROFILE_UUID` to disconnect. The app refuses already-active profiles, refuses autoconnect, and does not delete or edit profiles. Do not run multiple controllers against the same profile.

The existing optional game-route planner invokes only `routerune connect --id ID --config PATH --dry-run --json` and `routerune disconnect --id ID --dry-run --json`. It validates the planning response; it never applies game routes. Set `ROUTERUNE_HELPER` to a trusted helper path for preview, independent of the NetworkManager connection mode.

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

Development status: core and GUI builds are tested in native CI. The isolated Linux acceptance workflow uses a disposable container, generated local WireGuard keys, private peer, actual NetworkManager activation, ping through the tunnel, kernel handshake timestamp and verified deactivation. It does not validate a real Proton account, public game RTT, GNOME tray hardware, or Windows live connectivity. Those require owner/device testing.


## Preview artifacts and Fedora packaging

Download the appropriate artifact from the successful [Native desktop build workflow](https://github.com/sidalikharef/routerune/actions/workflows/native-desktop.yml), unzip it, and run as an ordinary user. On Fedora install the distribution's normal GTK and indicator runtime libraries; for building the tray version, these official Fedora packages are relevant: [gtk3-devel](https://packages.fedoraproject.org/pkgs/gtk3/gtk3-devel/), [libappindicator-gtk3-devel](https://packages.fedoraproject.org/pkgs/libappindicator/libappindicator-gtk3-devel/), or [libayatana-appindicator-gtk3-devel](https://packages.fedoraproject.org/pkgs/libayatana-appindicator/libayatana-appindicator-gtk3-devel/). GNOME may require an AppIndicator extension. Other normal OpenGL/Wayland/X11 compile dependencies may be needed. Build locally with `cargo build --locked --release` from this directory for your distro's ABI. The no-tray fallback is `cargo build --locked --release --no-default-features --features gui`. Set executable permissions on an extracted Linux binary (`chmod +x routerune-desktop`).

For Windows use the unsigned portable preview executable from the Windows artifact. No MSI installer, Authenticode signature, auto-updater, or verified Windows WireGuard connection exists. Do not install it as an administrator.

The application creates no system configuration, services or autostart entries. User-level desktop launching and packaging are separate from actual networking.

## Future authenticated helper boundary

The optional game-route planner still accepts only validated dry-run output. The separate Linux personal test uses NetworkManager as the existing OS privilege boundary. A game-specific adapter still needs authenticated helper operations and real-device rollback acceptance. Windows remains unavailable for live connectivity.
## Game and region workspace

Connect starts with CS2 and a Direct / no route applied selection. Choose a custom lowercase game identifier (letters, digits, hyphens or underscores) or a preferred region. There is no bundled relay directory. A region filters manual relay choices, and is only a tie-break preference for the offline measured-route policy. It cannot override evidence.

1. Use **Import local relay list** and type the path to an operator-provided UTF-8 TSV (max 64 KiB / 64 rows). Each non-comment line contains five TAB-separated fields: relay ID, provider slug, region (paris, marseille, amsterdam, frankfurt, london, madrid or other), private WireGuard probe socket (IP:port), local profile slug. No private keys or public/documentation/unapproved probe addresses belong in this list. Invalid metadata fails closed. Nothing is approved automatically.
2. Review the exact staged metadata and explicitly check the relays you have provider permission to use and whose matching local WireGuard profile you have independently verified. Click **Import reviewed relays** for the selected game. The directory library validates exact approval, uniqueness, identifiers and private addresses. Unchecked rows are excluded. Switching games requires separate authorization; approved metadata remains only in this process, not on disk.
3. Choose a manual local profile (unmeasured) or an imported relay. Use the matching local configuration path; its private key stays in the user's own file, not the list, app repository, or logs. The separate local helper instance ID must be 1–10 lowercase ASCII letters/numbers, because directory slugs are not necessarily valid namespace names. Changing the selected game/region/relay clears the previous config association.
4. Optional: import authorized actual target RTT measurement data through **Local measurement evidence**. The preview performs no probe itself. See JSON structure below. Compare only the same exact game, IP/port, protocol and method against direct baseline in the same fresh round. Relay TCP handshakes never count as authorized target RTT. The displayed policy score includes median, jitter and packet-loss penalty, and is not a ping measurement. No comparable evidence means direct/default or no measured route; there are no simulated speeds or ping figures. Re-evaluation and use of a recommendation require explicit clicks.
5. **Pin planned session** freezes game, region, selected relay/manual profile and local config path until **End pinned session**. This is a local preview state, not confirmation of a connected tunnel. It never automatically changes routes mid-match or after receiving other measurements. Actual game-route Apply and all Windows tunnel operations remain disabled.

### Local measurement JSON structure (no data bundled)

Supply version 1, target, baseline and candidates. Target fields: game (same selected ID), endpoint (authorized common SocketAddr), protocol ("udp" or "tcp"), method_id (stable non-secret identifier). Baseline and each candidate have their own full target object, path object {"type":"direct"} or {"type":"relay","id":"your-approved-id"}, kind ("authorized_target_rtt" or "relay_tcp_handshake"), sampled_at_unix_s, sent, received, median_us and jitter_us. All measurements must come from the operator's actual authorized evidence, not invented values. Directory policy rejects stale/mismatched/handshake-only comparisons, duplicate samples and ineligible loss; its freshness limit is five minutes, and no improvement under 5 ms-equivalent score is recommended. Imported files and approvals are memory-only. No network requests are made by this workspace.

### Optional provider guidance

- [Proton VPN Free WireGuard configuration instructions](https://protonvpn.com/support/wireguard-configurations): personal testing only using your own authorized exported file. No Proton endpoints or credentials are shipped. Proton's separate provider requirements are not RouteRune account requirements.
- [RouteRune relay deployment documentation](https://github.com/sidalikharef/routerune/tree/integration/routerune-preview/docs/relay-deployment): later self-host on infrastructure you control. No RouteRune account needed. Private directory approval and authorized common-target evidence still apply.

Do not paste private keys, credentials, local relay files or private addresses into issue trackers or public repositories. No provider connection is pre-approved.

## League of Legends / CS2 ping comparison

The **Game ping comparison** panel compares manually recorded in-game latency (direct → tunnel → direct) with equal sample counts, median and p95. It labels drifting baselines and connection problems, and only flags a sampled gain if the tunnel median is at least 5 ms lower than both direct rounds with no worse p95. No packets are sent to game servers and no automated game/client access occurs. The measured game preset includes League of Legends; the relay region filter remains distinct from Riot account region.

Riot supports Windows/macOS only ([official requirements](https://support.riotgames.com/en-us/league-of-legends/performance/minimum-and-recommended-system-requirements-league-of-legends)), and [recommends avoiding VPNs](https://support.riotgames.com/en-us/league-of-legends/connectivity/basic-connections-troubleshooting-guide). Ctrl+F shows in-game ping ([Riot instructions](https://support.riotgames.com/en-us/league-of-legends/gameplay/smart-ping/)). The personal Linux tunnel test is not a LoL client or anti-cheat workaround. If a user independently chooses an authorized test with their own VPN on a supported computer, use non-ranked custom games, identical region/mode and similar conditions, and don't change routes during a match. If connectivity worsens, stop and keep direct. Real game instances can change; this is an observational comparison, not a guaranteed improvement, packet-loss measurement or proof of identical endpoints. Windows live tunnel control remains pending separate validation.
