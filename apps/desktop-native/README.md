# RouteRune native desktop (development)

Compact cross-platform Rust UI using egui/eframe's native OpenGL glow renderer, no embedded browser, Tauri, Electron, or webview. Original logo copied from repository assets/logo.svg and rendered locally. Three tabs (Connect, Subscribe, Contact us), navy/mint color scheme, no UI animation, local status polling only during a managed connection, event-driven repaint. The window starts at 390×560 logical pixels, supports scaling and standard keyboard navigation. Native tray menu offers Open, a prompt to open the live status window, and Quit. On Windows double-click opens the window.

The **Aa** menu offers 100%, 115% and 130% display presets; keyboard Ctrl+/−/0 works for this session. Optionally expand **Remember size on device** and explicitly choose **Remember current size**. Only the selected preset is stored in the tiny versioned display-preference-v1.json under the RouteRune user-data directory. Starting without a remembered size creates no file; malformed, oversized, symlinked or locked preferences fail safely without overwriting. Session changes are not saved automatically. **Forget remembered size** removes only the exact observed preference; the current session is unchanged. Reset display size is session-only unless you explicitly remember it. No other app settings, profiles, paths or benchmark data are stored by this preference.

## One local controller at a time

Before creating the normal window, tray or local profile discovery, RouteRune
takes an exclusive OS lifetime lock on an empty private per-account marker.
A second launch opens only a close-only guidance window; use the original
window or its visible tray icon. If exclusive access cannot be verified,
no controller starts. On Linux the marker is under
`$HOME/.local/state/cc.sidalikharef.RouteRune-controller`, and on Windows
under `%LOCALAPPDATA%\cc.sidalikharef.RouteRune-controller`. It contains no
PID, identifiers, credentials or connection state. The controller explicitly releases its lock on normal shutdown after its
event loop ends, even if a local child is briefly inheriting the handle. The
OS still releases the lock on abrupt exit when its handles close. The
unchanged empty marker is reusable.
Do not delete that marker while a controller may be running (the app never
unlinks it). No process is terminated or taken over automatically. This is an
ordinary same-account launch guard, not a boundary against deliberate
same-user file manipulation or different user accounts. `--build-info` exits
before acquiring it, loading graphics or performing any local checks.

## Safety and scope

The Linux Connect tab now requests activation/deactivation of a **dedicated, user-imported NetworkManager WireGuard profile** using the operating system's existing permissions (no elevated desktop process, no shell, no private-key reads). This is a **personal full-device VPN test**, not game-only routing, and may affect all Internet traffic and DNS. The game-route workspace and experimental isolated helper are still dry-run only; Windows has a separate dedicated-service personal tunnel path, described below. Game-only routes remain disabled.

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
3. Launch RouteRune. The app scans local profiles read-only on launch and lists only eligible manual-start WireGuard profiles. Profiles with enabled or unknown autoconnect are counted separately with setup guidance; use **Refresh** after changing system profiles. Connect still rechecks the profile and active OS state before activation. When local profiles share a name, the selector, chosen profile and managed card show the same shortest distinct ID prefix (at least eight characters, expanded only as needed); unique names stay uncluttered. This identifier is local UI only and is never included in redacted diagnostics. Choose your dedicated profile, confirm the routing scope, and click **Connect**. NetworkManager may require authorization through the normal OS permissions. The app never calls sudo or asks for passwords.
4. Optionally tick the explicit Proton `ip.me` IPv4 HTTPS verification box (or click the verification button later). `curl` is required for this optional check; it binds the request to the exact interface, disables proxies and redirects, and checks a valid IP response. The IP is not stored or displayed. Proton sees the request; no automatic telemetry. A successful result is traffic evidence, not a numeric handshake timestamp, game RTT, IPv6/DNS leak or kill-switch guarantee. A failed check leaves active/unverified status rather than pretending the tunnel works.
5. Click **Disconnect**. The app checks NetworkManager for inactivity and prevents normal quit during a managed or uncertain connection. If the app is killed, use system network settings or `nmcli connection down uuid YOUR_PROFILE_UUID` to disconnect. The app shows an explicit conflict when another VPN is active and refuses already-active profiles and autoconnect. It does not delete or edit profiles. It revalidates the selected UUID as WireGuard before deactivation and never takes over an externally active profile. Past traffic checks are timestamped and expire in the UI; an uncertain state requires explicit disconnect/recovery. Use only the single ordinary same-account controller for this dedicated profile; do not run competing external controllers.

### Connection diagnostics

Connection actions use their existing readiness gate for both interaction
and visual styling. Mint Connect is actionable only when the preflight and
explicit authorization allow it; a disabled or pending action is visibly
neutral with a readable label and cannot initiate an operation. Disconnect
remains actionable for an uncertain managed profile unless another operation
is pending. See the [offline fixture gallery](../../README.md#native-ui-gallery).

A read-only local profile inspection stays eligible for Connect for at most five minutes. Idle expired or conflicting observations clear the previous authorization and optional verification choice; use Refresh, review the profile, then authorize again. Activation still performs its existing immediate OS checks. An active/uncertain managed session is untouched by idle preflight expiry, and the app never connects or probes automatically.

The Connect tab opens on **Connection**. Use the always-visible secondary
navigation to open **Compare** (manual latency and journal) or **Relay plan**
(optional dry-run workspace); keyboard shortcuts Alt+1/2/3 work within Connect.
The top Connect/Subscribe/Contact navigation remains; Ctrl+1/2/3 switches
directly to Connection controls, Subscribe and Contact respectively. These
shortcuts never activate or stop a tunnel, submit a form or discard drafts.
Open **Aa → Keyboard help** for the shortcuts, Tab/Shift+Tab focus navigation
and Escape to dismiss the menu. Switching workspaces
preserves in-memory drafts, local profile authorization and journal state.
A managed or uncertain personal profile always has a visible **Connection
controls** return action from other views; blocked Quit returns to recovery
without automatically stopping or changing a route. Entering a managed session or explicitly returning to Connection brings the actual Disconnect control into view once, with keyboard focus when enabled; normal scrolling is still available afterwards. Returning does not disconnect the profile.

The always-visible **Aa** display menu offers 100%, 115% and 130% whole-interface
size presets for this session, plus a reset. Use Ctrl + / − to step through
the presets, or Ctrl+0 to reset. The footer reserves its actual wrapped
height; compact windows use an independent scroll area for connection actions
and preserve the recovery return control when browsing a different workspace.
Display changes are local and do not persist a preference file, reset drafts,
change authorization or affect network state.

Expand **Connection diagnostics** on the Connect tab to inspect the last local profile discovery, current selection/consent and Connect control, last selected-profile state observation and verification evidence with ages. Discovery while managing a profile is labelled historical; OS permission and activation are not pre-tested. The panel does not trigger additional probes or routes. It records the last 24 observed lifecycle events in process memory, including explicit requests, real outcomes, verification expiry and state transitions (stable polling does not flood the list).

Choose **Copy redacted diagnostics** to copy fixed outcome categories, candidate counts and relative timestamps to your clipboard; it excludes profile/connection IDs, interface names, addresses, raw system error strings, credentials and network contents. **Clear activity** clears only the in-memory event list, not connection state or the separate saved latency journal. Diagnostics are never written to disk or sent anywhere automatically. A local profile being active or a check succeeding is not evidence of gameplay latency improvement.

The optional Linux game-route planner invokes only `routerune connect --id ID --config PATH --dry-run --json` and `routerune disconnect --id ID --dry-run --json`. It validates the planning response; it never applies game routes. The native desktop preview **does not bundle the separate CLI helper**. Personal NetworkManager/Windows VPN controls do not need it.

Expand **Trusted local dry-run helper** in Relay plan. Build the separate default
CLI from the trusted repository (root `cargo build --locked --release`, no
experimental Apply feature), then enter its absolute local executable path
(`target/release/routerune` under that trusted checkout).
`ROUTERUNE_HELPER` can prefill the draft but does not approve it. The explicit
**Find routerune on PATH** action checks up to 64 entries (absolute directories
only, file metadata; no executable reads/invocation) and offers a draft candidate.
**Review and trust helper path** requires a bounded regular executable without
setuid/setgid mode. This is local metadata review, not validation of code,
authenticity, signature or safety. It never installs or executes a helper.

An explicit dry-run request is bound to the reviewed resolved path and file
identity, and rechecks metadata at request start, before invocation and on
completion. Editing/clearing/re-reviewing the helper invalidates previous
results; a mismatch discards the result and requires review again. Explicit
Copy also rechecks the helper. No background monitoring or path export occurs;
do not substitute untrusted executables or assume the metadata snapshot
prevents deliberate same-user tampering.

Release signup is entirely optional. Set ROUTERUNE_RELEASE_URL to the trusted HTTPS origin of the Go release-mail service. Until configured, submission is disabled. An explicit opt-in posts only email and consent to /subscribe. The reviewed email and consent are locked while that request is pending; a request without confirmed acceptance preserves the draft for an explicit retry. Closing the application is not cancellation of a submitted request. A matching accepted response consumes only that submitted review; Accepted 202 means request accepted, not email delivery or confirmed enrollment. Email is not persisted by this client. The backend is not deployed or delivery-verified. No mandatory accounts, tracking, billing, telemetry, or credentials.

### Guided manual capture

Expand **Guided manual capture** in the Ping comparison area. Choose 10–60 readings per round and optionally a local interval cue, then manually type the observed RTT and press Enter or **Add reading**. The cue only displays elapsed local time; it never triggers sample collection, connects/disconnects a tunnel, inspects game traffic, or creates readings. Explicitly finish each direct-before, tunnel, and direct-after round only after reaching equal sample counts. Undo the last reading or discard the temporary draft without changing the existing comparison.

On review choose **Use captured readings**. Replacing existing pasted measurements requires explicit confirmation; the game/region label remains unchanged. The normal comparison still requires a separate confirmation of comparable conditions; check whether a connection problem occurred. Checking a connection problem immediately retains its truthful failure result where the original comparable-conditions consent is valid; clearing the problem requires a new confirmation before a chart, verdict or saving can return. The existing paste workflow stays available. Raw readings and guided state remain in memory, and saving the validated aggregate journal is still optional. **Clear current comparison** requires explicit confirmation of the exact current readings, label and flags; any edit invalidates the pending review. Clearing retains saved aggregate history and separate guided, spreadsheet and portable-journal drafts.

### Visual manual comparison history

Open **Saved local comparisons**, load the journal, and use game/region tag filters to find relevant past tests. **Three-round chart** shows the exact saved median, p95 and sample count for direct-before, tunnel and direct-after, on a shared zero-based scale up to that session's highest p95. The chart opens on the first visible session; additional sessions expand individually. Its values are manual observations, not proof of latency improvement or a comparable trend across sessions. Optional tags do not verify matching server/mode/network conditions.

For a shared-scale inspection of two saved records, expand **Review
two saved runs** and explicitly select run A and B. Only distinct nonduplicate
records with matching specified (not unspecified/Other) game and region tags
and equal reading counts are offered. They keep their exact individual
median/p95/sample counts and verdicts, with a common zero-based chart scale.
Matching tags never verify matching conditions, and no cross-run delta,
ranking, trend, recommendation or route change is produced. Selections are
temporary and cleared on local journal refresh, filter change or mutation;
the review never saves or exports any data.

Choose **Copy visible redacted reports** to copy the currently filtered set, or the existing **Copy all redacted reports** for the full journal. Resetting filters only resets the view; no additional storage, raw readings, external traffic or automatic exports are introduced.

### Portable local journal backup / restore

Under **Saved local comparisons**, open **Portable journal backup / restore**.
Choose **Copy portable journal JSON** to copy the validated saved aggregates
from the local journal. This versioned transport contains only median/p95 and
sample counts, connection-problem flags, optional coarse tags already chosen
by the user and UTC timestamps floored to a minute. No raw readings, host or
profile identifiers, addresses, arbitrary game labels or secrets are included.
The application does not write a backup file or upload anything automatically.

On another installation, paste the portable JSON and choose **Review portable
JSON**. Review is read-only and shows the append/skip/capacity counts and new
aggregate previews. Confirm these are your authorized manual observations
before choosing **Merge portable journal**. Existing records retain their order,
timestamp precision and contents; new records append as one atomic private
journal write using the existing lock. Exact aggregate/tag/connection-flag
duplicates in the same UTC minute are skipped (including duplicates in the
pasted set). Malformed, unknown-field, oversized, unsupported, locked, stale
or over-capacity imports fail closed; existing history remains unchanged.
The 30-record cap still applies, and no trend or comparable historical
conditions are inferred from imported records.

### Verify which build is running

Open **Contact us → Build details** for the package version, target OS/architecture,
build mode and embedded full checkout revision (short form displayed; **Copy
build details** gives the entire allowlisted JSON). A local build without an
explicit valid compile-time revision honestly reports unknown. It is not a
signature, connectivity check, or hostname/device identifier.

The binary also supports a metadata-only command before any GUI, tray or network
initialization:

    ./routerune-desktop --build-info

On Windows use the .exe binary with the same argument and capture stdout
from a parent process. The hosted preview workflow embeds its exact checked-out
Git SHA during compilation, invokes the staged binary with this argument and
compares its JSON to the package sidecar and exact checkout before uploading the
unsigned CI artifact. Still verify SHA256SUMS; the metadata does not establish
code signing or runtime authenticity by itself.

## Build and test

Use Rust stable and Cargo. From this directory:

    cargo test --no-default-features
    cargo test --no-default-features --features gui
    cargo check --no-default-features --features gui
    cargo build --release

The core-only tests exercise relay ID validation, dry-run contract rejection, consent/HTTPS guards, local provider discovery, safe recovery and evidence expiration. The GUI-feature tests render the native status card headlessly at several widths with isolated fixture states, without starting an actual connection. Default builds include the UI and native tray. To build without tray, use `cargo build --release --no-default-features --features gui`. Dependencies are pinned and Cargo.lock is committed. Use --locked for repeatable builds.

### Offline native fixture gallery

The [project gallery](../../README.md#native-ui-gallery) contains actual
egui app-content captures, not mockups, real profiles or measured results.
The build-details view below shows the real local debug build's identity
(unknown revision is expected for a local build without embedded revision).
The fixture capture is Linux-only, uses Mesa's surfaceless EGL and the
same native egui_glow painter, and never starts the application event loop,
tray, profile discovery, connection operations, server requests or probes.

<p align="center"><img src="../../assets/screenshots/contact.png" width="280" alt="Actual local debug fixture Contact and Build Details screen"><br><strong>Offline local build-details fixture</strong></p>

To reproduce the captures from this directory on Linux with Mesa EGL/OpenGL
available, use the existing Rust dependencies and an explicitly new empty
output directory. The ignored developer test is not executed by ordinary
tests and is not part of any release binary:

```sh
OUT="$(mktemp -d)"
LIBGL_ALWAYS_SOFTWARE=1 ROUTERUNE_GALLERY_OUT="$OUT" \
  cargo test --locked --no-default-features --features gui \
  capture_native_fixture_gallery -- --ignored
printf 'Fixture PNGs: %s\n' "$OUT"
```

The test reads back the real rendered framebuffer at 2x pixel density in
permitted window sizes, flips rows to PNG orientation, and writes new PNGs
only. It does not retouch pixels or measure gameplay. Fonts/Mesa versions
may change exact pixel output across systems. Visually review each image
before replacing the checked-in gallery; never portray a synthetic result
as a real connection or speed improvement.

Fedora/Linux: install a C compiler, pkg-config, OpenGL/X11/Wayland development dependencies as required by eframe, GTK 3 development headers and compatible AppIndicator/Ayatana AppIndicator libraries for tray-icon. GNOME may need an AppIndicator/KStatusNotifierItem extension. The GTK event loop lives in its own thread on Linux; Windows uses the existing native event loop. The Hide to tray button requires an explicit checkbox confirmation that the icon is visible; window-manager Close and Quit exit normally, and tray failure does not automatically hide the window. Actual GNOME/Wayland tray availability and hidden-window restore require desktop hardware/session verification.

Windows: use stable MSVC Rust and Visual Studio C++ build tools, then the same build command. Use a dedicated official WireGuard service as described below. The game route planner remains dry-run only. No installer, signing or auto-updater is provided.

## Verification status

Development status: core and GUI builds are tested in native CI. The isolated Linux acceptance workflow uses a disposable container, generated local WireGuard keys, private peer, actual NetworkManager activation, ping through the tunnel, kernel handshake timestamp and verified deactivation. It does not validate a real Proton account, public game RTT, or desktop hardware. The separate Windows acceptance checks an actual dedicated service lifecycle and attempted local handshake in a disposable runner. User-specific Proton/UAC behavior and real game traffic require owner/device testing.


## Preview artifacts and Fedora packaging

Download the appropriate **unsigned development preview artifact** from the successful [Native desktop build workflow](https://github.com/sidalikharef/routerune/actions/workflows/native-desktop.yml) and verify the ZIP before extracting it to a fresh folder using the instructions below. Each preview contains the exact x86-64 native executable, project logo, license, this documentation, `build-info.json` with the checked-out Git revision, and `SHA256SUMS`. This is not a signed release. Verify checksums against the CI artifact before use; a checksum by itself does not establish who produced a binary. On Linux run `sha256sum -c SHA256SUMS`; on Windows compare `Get-FileHash -Algorithm SHA256 .\routerune-desktop.exe` to its entry in `SHA256SUMS`. Never substitute a public relay or game config while testing. On Fedora install the distribution's normal GTK and indicator runtime libraries; for building the tray version, these official Fedora packages are relevant: [gtk3-devel](https://packages.fedoraproject.org/pkgs/gtk3/gtk3-devel/), [libappindicator-gtk3-devel](https://packages.fedoraproject.org/pkgs/libappindicator/libappindicator-gtk3-devel/), or [libayatana-appindicator-gtk3-devel](https://packages.fedoraproject.org/pkgs/libayatana-appindicator/libayatana-appindicator-gtk3-devel/). GNOME may require an AppIndicator extension. Other normal OpenGL/Wayland/X11 compile dependencies may be needed. Build locally with `cargo build --locked --release` from this directory for your distro's ABI. The no-tray fallback is `cargo build --locked --release --no-default-features --features gui`. Set executable permissions on an extracted Linux binary (`chmod +x routerune-desktop`) for portable use. For an optional normal application-menu launcher with the RouteRune logo, run these from the verified extracted Linux preview as your ordinary user (requires the system Python 3.11+; no extra Python dependencies):

```sh
python3 install-linux.py install
```

To update an installed preview, disconnect any managed profile and quit RouteRune yourself first. Download/extract the new verified CI preview bundle in a separate directory, then run its script (not the old installed script):

```sh
cd /path/to/new-extracted-preview
sha256sum -c SHA256SUMS
python3 install-linux.py update --confirm-disconnected-and-quit
```

The optional updater verifies the old ownership marker, its exact checksums and unchanged launcher, verifies the new unsigned bundle, stages in the same XDG data directory, and swaps only the known preview files. It leaves the existing launcher and separate saved journal untouched; no program is launched or stopped, network requested, or privilege elevated. A failed swap/readback restores the old verified payload when safe. If interrupted or an external filesystem change prevents verified rollback, a previous backup may remain with a stale operation lock; inspect locally before removing anything. Checksums and revision identity are not signatures or proof of authenticity.


The helper verifies the fixed bundle file list and copies it only to `${XDG_DATA_HOME:-$HOME/.local/share}/routerune-preview`, then adds `applications/cc.sidalikharef.RouteRune.desktop`. It never requests sudo, installs system prerequisites, edits VPN profiles, creates services, or enables autostart. The initial install never overwrites an existing installation or launcher. To uninstall without updating, first disconnect any managed tunnel and quit RouteRune, then run:

```sh
python3 "${XDG_DATA_HOME:-$HOME/.local/share}/routerune-preview/install-linux.py" uninstall
```

The uninstaller refuses modified/unknown files instead of deleting personal data. Use the explicit update action above for a newer preview. Wayland window app ID matches the desktop entry; actual GNOME app-menu and tray behavior still require a real desktop session.

The native CI run also attaches a separate
`routerune-linux-preview-dependency-inventory` or
`routerune-windows-preview-dependency-inventory` artifact. It records the actual
locked Cargo graph requested for that runner target, exact checkout revision,
lockfile digest and declared dependency license metadata; it is not bundled
into the executable preview, not license-compliance evidence, and not an SBOM.
See [release review](../../docs/release.md).

### Verify a preview before extraction or execution

From a trusted source checkout matching the CI checkout, use Python 3.11+
to check the downloaded preview ZIP before extracting it:

```sh
python3 apps/desktop-native/packaging/verify_preview.py --archive /path/to/downloaded-preview.zip --revision FULL_40_CHARACTER_CI_CHECKOUT_SHA --platform linux
```

On Windows use `python` and `--platform windows`, with the path to the
downloaded Windows ZIP. The ZIP verifier accepts ordinary flat preview
archives with stored or deflated files and bounded standard metadata; it
rejects links, nonregular entries, alternate paths, duplicates, encryption,
ZIP64 and unsupported layouts without extracting anything. Stop on failure.
After verifying, extract into a new empty folder and rerun the same command
with `--bundle /path/to/extracted-preview` in place of `--archive`. Use the
exact checkout SHA shown by the successful
Native desktop build run, not a value taken from untrusted bundle metadata.
The verifier checks the fixed file inventory, file types and bounds, exact
declared build revision/version/platform, x86-64 binary header and every
SHA256SUMS entry. It never executes the downloaded program or installer,
writes files, or connects to a service. This is an integrity snapshot only:
a malicious actor could replace both a bundle and its unsigned checksums.
It does not establish authenticity, verify a signature, prove the embedded
binary revision, or guarantee the binary is safe to run. CI separately checks
the freshly built executable's embedded identity. Obtain artifacts and source
from the trusted project and do not launch if verification fails.

For Windows use the unsigned portable preview executable from the Windows artifact. No RouteRune MSI installer, Authenticode signature or auto-updater exists. Keep RouteRune itself unprivileged.

The application creates no system configuration, services or autostart entries. The optional verified user-local launcher is separate from actual networking; no public binary release exists yet.

## Future authenticated helper boundary

The optional game-route planner still accepts only validated dry-run output. The separate Linux personal test uses NetworkManager as the existing OS privilege boundary. A game-specific adapter still needs authenticated helper operations and real-device rollback acceptance. The separate Windows service controller does not enable game-specific route Apply.
## First-time local profile guide

Connection shows a compact three-step manual guide when no eligible profile is observed; otherwise expand **First-time setup**. It explains platform-specific prerequisites (Linux NetworkManager/WireGuard or the official signed Windows WireGuard client with dedicated manual service), preparing your own authorized profile, and reviewing the already observed local inspection. Back/Next simply navigate text; they do not mark prerequisites completed, install software, modify profiles, refresh discovery or request a tunnel. The final step uses the current typed eligibility guidance and **Return to profile controls** only scrolls/focuses the existing controls. Managed or uncertain recovery always takes precedence. No hosted relays, credentials or latency guarantees are provided.

## Why Connect is unavailable

The **Next step** beneath Connect reports one prioritized observed prerequisite: pending local operation, unavailable or expired inspection, conflicting tunnel, no eligible profile, required setup, missing/invalid selection or explicit authorization. It uses the same eligibility evaluator as the button; no extra scan or network operation is run. A ready state only means the request can be made; OS authorization and activation must still succeed. Active or uncertain managed sessions keep their separate Disconnect/recovery controls. The redacted diagnostics and support snapshot include a fixed readiness category, not the profile identity, operating-system errors or credentials.

## Game and region workspace

Connect starts with CS2 and a Direct / no route applied selection. Choose a custom lowercase game identifier (letters, digits, hyphens or underscores) or a preferred region. There is no bundled relay directory. A region filters manual relay choices, and is only a tie-break preference for the offline measured-route policy. It cannot override evidence.

1. Use **Import local relay list** and type the path to an operator-provided UTF-8 TSV (max 64 KiB / 64 rows). Each non-comment line contains five TAB-separated fields: relay ID, provider slug, region (paris, marseille, amsterdam, frankfurt, london, madrid or other), private WireGuard probe socket (IP:port), local profile slug. No private keys or public/documentation/unapproved probe addresses belong in this list. Invalid metadata fails closed. Nothing is approved automatically.
2. Review the exact staged metadata and explicitly check the relays you have provider permission to use and whose matching local WireGuard profile you have independently verified. A bounded scrollable list supports local relay/provider/profile search and a separate staged region filter. Filtering does not alter approval; the import summary shows total approved and approvals outside the filter. If any approved rows are hidden, use **Show all staged rows** before importing. **Clear draft approvals** affects only this review, never existing imported authorization. There is no approve-all. Click **Import reviewed relays** for the selected game. The directory library validates exact approval, uniqueness, identifiers and private addresses. Unchecked rows are excluded. Switching games requires separate authorization; approved metadata remains only in this process, not on disk.
3. Choose a manual local profile (unmeasured) or an imported relay. Use the matching local configuration path; its private key stays in the user's own file, not the list, app repository, or logs. The separate local helper instance ID must be 1–10 lowercase ASCII letters/numbers, because directory slugs are not necessarily valid namespace names. Changing the selected game/region/relay clears the previous config association.
4. Optional: under **Local measurement evidence**, choose the local file
and explicitly attest that its observations are authorized actual target RTT.
**Review measurement file** parses a bounded in-memory snapshot and shows its
target, observation count and current-clock baseline/candidate eligibility,
without changing existing imported evidence. **Use reviewed evidence** requires
a still-eligible baseline and rechecks the exact path/game/region/authorization
review binding and current clock. Path, game, preference or authorization edits
invalidate draft consent; editing the file outside the app does not alter the
staged snapshot (review again to use changed contents). A malformed/rejected
draft retains earlier imported evidence, which still expires normally. Explicit
**Clear imported evidence and review** removes the current evidence and staged
review without changing any selected or pinned plan; pin/busy controls remain
locked. Only explicitly imported evidence affects recommendations/reports, never
a staged draft. The preview performs no probe itself. See JSON structure below. Compare only the same exact game, IP/port, protocol and method against direct baseline in the same fresh round. Relay TCP handshakes never count as authorized target RTT. The displayed policy score includes median, jitter and packet-loss penalty, and is not a ping measurement. No comparable evidence means direct/default or no measured route; there are no simulated speeds or ping figures. Expand **Evidence breakdown** to see each approved candidate and its eligibility reason, or median RTT, jitter penalty, loss and total heuristic score. The visible report refreshes on the local clock even with a pinned session; evidence older than five minutes becomes ineligible and the recommendation falls back to direct. Using a recommendation still requires an explicit click and revalidation. A changed recommendation never changes an existing plan, profile or pinned session automatically.
5. **Plan review** shows the selected game, preferred region, route type and
prioritized missing prerequisite. The same typed validation governs pinning
and helper previews: invalid game, unapproved relay or invalid helper IDs
cannot preview. Direct can pin without a configuration; connect preview and
non-direct pin need explicitly reviewed local configuration, while an offline
disconnect preview needs only a valid non-direct selection and helper ID.
On explicit pin the already selected file must still resolve to a regular file;
no contents or background checks are added. The visible pinned review reads
back its frozen game/region/selection and helper association, not a connection.
**Pin planned session** freezes game, region, selected relay/manual profile and local config path until **End pinned session**. This is a local preview state, not confirmation of a connected tunnel. It never automatically changes routes mid-match or after receiving other measurements. Actual game-route Apply remains disabled.

### Redacted helper dry-run review

On Linux, successful **Preview connect** or **Preview disconnect** must return the complete exact version-1 operation sequence from the local helper (11 connect intentions, optionally 12 with MTU, or 5 disconnect intentions). The parser rejects unexpected versions/actions/status, unknown fields, invalid identity, unknown or missing/reordered/duplicate operations, non-dry-run state and oversized output. Expand **Review planned operation categories** for ordered generic descriptions; copy the redacted JSON explicitly if needed. The preview and copy exclude local IDs, interface names, addresses, config paths or values. The preview belongs only to the exact current selection and request, expires locally after five minutes, and is discarded on edits, re-confirming configuration or a rejected/mismatched helper result. File changes made outside the app are not monitored; explicitly Preview again after changing configuration. No automatic rerun occurs. A valid plan is not evidence of executed operations, connected state, handshake, routing or performance; the UI invokes only the existing explicit dry-run and never applies the plan.

### Transactional offline relay review

Loading a local manifest runs the same strict parser as authorized import, including duplicate relay/profile identifiers, valid private numeric socket, size and region checks. The summary reports valid metadata row and region counts or an error category and line number; **Copy redacted validation summary** copies only those fields, never file paths, keys, endpoints or row identifiers. Syntax validity is not permission or reachability. Loading or rejecting a draft does not modify any existing game directory, selected configuration or measurement round. Explicitly approve each reviewed entry and import it; an unsuccessful import preserves the previous state, a successful one updates only the current game's authorization and resets its unpinned plan.

To remove a game's imported authorization, choose **Remove local authorization for this game**, then confirm. Replacement or revocation of existing authorization is blocked during a pinned/busy plan, a managed or uncertain personal tunnel, or absent/conflicting/older-than-60-second local inspection on supported platforms. Use the existing read-only connection refresh to update the last observation; it cannot guarantee OS state has not changed since inspection. Revocation only removes the in-memory directory and related local planning state; it never modifies system profiles or traffic, and other game directories are retained.

### Copy a redacted route evidence report

Choose **Copy redacted evidence report** after importing the optional authorized measurement round. The versioned JSON is evaluated again at the exact copy action: it includes the direct/approved-relay recommendation, fixed rejection categories, explicit score units and components, policy thresholds, and anonymous candidate slots. Fresh supplied measurements include only relative age in seconds; expired/future/unknown records omit exact age and timestamp. Anonymous slots are sorted by sanitized evaluation attributes, are not stable relay identifiers, and do not include game, region, method, endpoint, provider, profile, paths, keys or raw readings. No file or upload is generated automatically. Copying is permitted even while a plan is pinned; it neither changes that plan nor applies a route. An expired round reports direct fallback instead of the old recommendation.

### Local measurement JSON structure (no data bundled)

Supply version 1, target, baseline and candidates. Target fields: game (same selected ID), endpoint (authorized common SocketAddr), protocol ("udp" or "tcp"), method_id (stable non-secret identifier). Baseline and each candidate have their own full target object, path object {"type":"direct"} or {"type":"relay","id":"your-approved-id"}, kind ("authorized_target_rtt" or "relay_tcp_handshake"), sampled_at_unix_s, sent, received, median_us and jitter_us. All measurements must come from the operator's actual authorized evidence, not invented values. Directory policy rejects stale/mismatched/handshake-only comparisons, duplicate samples and ineligible loss; its freshness limit is five minutes, and no improvement under 5 ms-equivalent score is recommended. Imported files and approvals are memory-only. No network requests are made by this workspace.

### Optional provider guidance

- [Proton VPN Free WireGuard configuration instructions](https://protonvpn.com/support/wireguard-configurations): personal testing only using your own authorized exported file. No Proton endpoints or credentials are shipped. Proton's separate provider requirements are not RouteRune account requirements.
- [RouteRune relay deployment documentation](https://github.com/sidalikharef/routerune/tree/integration/routerune-preview/docs/relay-deployment): later self-host on infrastructure you control. No RouteRune account needed. Private directory approval and authorized common-target evidence still apply.

Do not paste private keys, credentials, local relay files or private addresses into issue trackers or public repositories. No provider connection is pre-approved.

## League of Legends / CS2 ping comparison

The **Latency comparison · manual** panel compares manually recorded in-game latency (direct → tunnel → direct) with equal sample counts, median and p95. It labels drifting baselines and connection problems, and only flags a sampled gain if the tunnel median is at least 5 ms lower than both direct rounds with no worse p95. No packets are sent to game servers and no automated game/client access occurs. The measured game preset includes League of Legends; the relay region filter remains distinct from Riot account region.

### Navigate a compact comparison

In Compare, the sticky **Jump** menu reaches the manual entry (Alt+4), review (Alt+5), saved comparison disclosure (Alt+6), or top (Alt+7), even when using larger text in the small window. Jumps focus and reveal the target heading without editing inputs, changing confirmation or opening/loading/saving the local journal. Connection recovery controls remain in their own workspace and are always available when a managed profile needs recovery.

### Round quality checklist

Before confirming comparable conditions, expand **Round quality checklist** and mark any direct-before, tunnel or direct-after round that was interrupted/incomplete or measured under changed conditions. An unmarked round is not evidence of quality; the normal explicit same-conditions confirmation is still required. Any flag pauses comparison, raw chart and save/copy until you recheck or replace the affected measurements and explicitly clear the flag. Changes, replacements and clearing flags reset previous comparability consent. Existing tunnel connection-problem caution remains separate and is never silently cleared by import. The flags are temporary and are not written into saved aggregates or reports; **Clear current comparison** resets them along with the current draft.

### Current observation sequence

After a complete, confirmed manual comparison, expand **Current observation sequence** to inspect all 10–60 actual readings per round in original entered order. Separate point plots share the same zero-based RTT (ms) scale and zero-based entry-index axis, so a high reading is not hidden by independent scaling. The first entry is index 0. Expand each round's **Exact readings** disclosure for readable index/value text and range. Points are not simultaneous and entry index is not elapsed time; the chart does not infer packet loss, jitter, or a guaranteed gain. Editing any round or resetting comparability immediately removes the current plot until confirmation is renewed. No raw observations are saved, exported or sent; existing journal charts remain aggregate-only.

### Spreadsheet comparison import

Expand **Spreadsheet comparison import** in Compare, then copy the blank three-column CSV template. Record your own direct-before, tunnel and direct-after RTTs at the same interval, and paste 10–60 complete rows as plain comma-separated CSV (exact header direct_before_ms,tunnel_ms,direct_after_ms; 2 KiB max; integer 1–10000 ms, no quoted values, formulae, blank rows or metadata). LF and CRLF are accepted. Review sample counts, median and p95, confirm authorized manual observations, and explicitly confirm replacement if a current draft exists. Applying never inherits previous comparability consent or clears the connection-problem caution; the saved journal and game/region label are unchanged. The raw paste remains memory-only, cleared on apply or explicit Clear CSV paste; only the blank template is copied, not raw readings. No spreadsheet file is opened or retained, and no network or game access occurs.

### Optional local latency journal

After confirming a complete, comparable three-round session, choose **Save locally** to keep its validated sample-count, median and p95 aggregates plus a UTC date. Optional game and broad region tags default to **Not specified**. The original free-form game/region text, individual readings, addresses, connection identifiers, provider details and credentials are never saved. The journal contains at most 30 comparisons; verdicts are recomputed from the aggregates, and unstable/failed comparisons never advertise a gain. Select **Load saved history** to resume later, **Copy redacted report** or **Copy all redacted reports** for explicit clipboard export. Use **Remove entry #…** and confirm to remove exactly one reviewed entry (number is its position in the current journal, not a persistent ID); the exact displayed journal must still match under the private lock, so stale/concurrent changes require a refresh and re-review. Every other entry and current readings remain unchanged. **Clear saved history** followed by confirmation deletes only the exact reviewed entire journal; an intervening change requires refreshing and reviewing again. Clear current comparison does not delete saved history.

An attempted titlebar, footer or tray Quit with unfinished manual comparison work (including guided readings and pending CSV or portable journal paste) offers **Keep working** or **Discard drafts and quit**. Discard removes only temporary memory, not saved history. Opening empty tools or having an already saved comparison summary alone does not block quitting; raw readings are never persisted. Active or uncertain profile recovery always takes priority and cannot be bypassed by the discard dialog.

Nothing is written until you choose Save locally. Data remains in your user data directory (`cc.sidalikharef.RouteRune/latency-journal-v1.json` under XDG data on Linux or LOCALAPPDATA on Windows); no cloud service, telemetry or automatic sharing. Journal writes are bounded and atomic, and refuse malformed data, symlinks or a concurrent lock rather than silently overwriting. If a crash leaves a stale lock, close all RouteRune windows and inspect `.latency-journal-v1.lock` beside the journal before manually removing that lock. The optional preview uninstaller leaves saved comparisons intact; clear them explicitly in-app if desired.

Riot supports Windows/macOS only ([official requirements](https://support.riotgames.com/en-us/league-of-legends/performance/minimum-and-recommended-system-requirements-league-of-legends)), and [recommends avoiding VPNs](https://support.riotgames.com/en-us/league-of-legends/connectivity/basic-connections-troubleshooting-guide). Ctrl+F shows in-game ping ([Riot instructions](https://support.riotgames.com/en-us/league-of-legends/gameplay/smart-ping/)). The personal Linux tunnel test is not a LoL client or anti-cheat workaround. If a user independently chooses an authorized test with their own VPN on a supported computer, use non-ranked custom games, identical region/mode and similar conditions, and don't change routes during a match. If connectivity worsens, stop and keep direct. Real game instances can change; this is an observational comparison, not a guaranteed improvement, packet-loss measurement or proof of identical endpoints. Windows personal tunnel control uses the dedicated service setup below; game-only routing remains unavailable.


## Windows first connection

This development mode connects an explicitly authorized, dedicated **existing** official WireGuard tunnel service. The operating system controls the service; RouteRune does not install drivers, create services, read private keys, modify ACLs or edit VPN/DNS/firewall settings. It refuses already-active/automatic-start or non-dedicated services and refuses custom script execution. It checks the installed WireGuard executable signature and exact service identity. Start/stop use the exact service name; a normal Windows UAC prompt may appear if service control needs administrative authorization. Keep RouteRune itself unprivileged.

**One-time setup by the owner or Windows administrator (local desktop only):**

1. Install the [official WireGuard for Windows client](https://www.wireguard.com/install/). Use your own authorized provider or private relay .conf. Review the config and never enable WireGuard's dangerous script-execution registry option.
2. Close games and stop other VPNs. Open Administrator PowerShell. The following uses a fresh dedicated folder; stop if it already exists so no existing configurations or permissions are overwritten. Replace the source path with your own private config. Keep an original backup and do not share the key.

   ```powershell
   $dir = 'C:\ProgramData\RouteRune\WireGuard'
   if (Test-Path -LiteralPath $dir) { throw 'Dedicated directory already exists; review its owner and permissions first.' }
   New-Item -ItemType Directory -Path $dir | Out-Null
   icacls.exe $dir /inheritance:r /grant:r '*S-1-5-18:(OI)(CI)F' '*S-1-5-32-544:(OI)(CI)F'
   if ($LASTEXITCODE -ne 0) { throw 'ACL setup failed' }
   $conf = Join-Path $dir 'rr-test.conf'
   Copy-Item -LiteralPath 'C:\path\to\your-own.conf' -Destination $conf
   $p = Start-Process -FilePath 'C:\Program Files\WireGuard\wireguard.exe' -ArgumentList @('/installtunnelservice',$conf) -Wait -PassThru
   if ($p.ExitCode -ne 0) { throw 'Tunnel service setup failed' }
   sc.exe config 'WireGuardTunnel$rr-test' start= demand
   if ($LASTEXITCODE -ne 0) { throw 'Manual startup setup failed' }
   sc.exe stop 'WireGuardTunnel$rr-test'
   ```

   The official installation can briefly activate the tunnel before being stopped. Do not do this via a remote session or with a game in progress. Keep the config folder accessible only to Administrators and SYSTEM; do not loosen permissions. Use the official client to check your route/DNS settings. These examples target a standard C: Windows installation.

3. Launch RouteRune as a normal user. Local official WireGuard services are scanned read-only on launch. Non-dedicated or non-manual services are excluded with setup guidance, and active services block new connections; refresh if setup changed. Select `rr-test`, acknowledge potential system-wide routing, then click Connect. If UAC appears, approve the Windows service action only if you recognize the exact operation. Click Check handshake after generating authorized traffic; if not accessible, review the timestamp in the official WireGuard UI. Service running alone is not a verified handshake, and a handshake is not proof of Internet/game traffic or lower ping.
4. Click Disconnect and verify stopped state. If the application is killed or cannot confirm the operation, inspect that exact service in Windows Services/official WireGuard controls before reusing it. Admin recovery (from local PowerShell): `sc.exe stop 'WireGuardTunnel$rr-test'`. To remove the dedicated service when no longer needed, use WireGuard's [documented enterprise uninstall command](https://git.zx2c4.com/wireguard-windows/about/docs/enterprise.md) with the exact tunnel name; this is not done automatically by RouteRune.

Windows service acceptance uses a signed official MSI, fresh test keys and two local loopback peers in a disposable GitHub-hosted runner. No game server, public relay, user credential or broad routing change is involved. A real Riot ping improvement requires repeated observations on the owner's actual connection and a supported game OS. Riot recommends avoiding VPNs; no anti-cheat workarounds, game injection, or default route-specific optimization are claimed.

## Local support snapshot

In **Contact us → Local support snapshot**, select build identity and/or observed connection readiness/activity (both selected initially), optionally include anonymous route evidence (off by default), then choose **Copy support snapshot**. The versioned JSON uses compile-time build identity and the existing redacted diagnostic projection. An optional evidence section is evaluated again at the exact click and explicitly reports unavailable evidence if none is loaded. It does not modify a pinned plan, make a connection, refresh discovery, inspect saved journals or send data. It contains no relay/profile identifiers, host information, raw OS errors, addresses, raw samples or credentials. Review before sharing; this is not a signature, performance assertion or new traffic test.

## Founder and community

[Sid-Ali Kharef](https://sidalikharef.cc) — Founder, Project Lead & Core Maintainer. The Contact tab links to the maintainer, [LinkedIn](https://www.linkedin.com/in/sid-ali-kharef-b5195419b/), GitHub and the [RouteRune Discord](https://discord.gg/av6QbXYv9). Community discussion is open, but it does not grant access to hosted relays or provide support commitments. If the link expires, request an updated one on [GitHub Issues](https://github.com/sidalikharef/routerune/issues). Security reports follow [SECURITY.md](../../SECURITY.md), not Discord.
