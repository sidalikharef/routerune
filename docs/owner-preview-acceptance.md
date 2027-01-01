# Owner acceptance: native development preview

Use this checklist on your own local Fedora/Linux or Windows x86-64 desktop.
It is **not a public release, signed installer, hosted relay, or proof of lower
game ping**. Hosted CI uses disposable fixtures; it does not replace acceptance
on your physical device, desktop environment or authorized profile.

## 1. Select and verify the exact build

- Open [Native desktop build](https://github.com/sidalikharef/routerune/actions/workflows/native-desktop.yml).
  Select a successful **push to main** run for the commit you want to test,
  not a pull-request merge checkout. Record the run number and full checkout
  SHA; confirm both Linux and Windows build jobs passed and that the other
  required checks on that main revision are green.
- Download `routerune-linux-preview` or `routerune-windows-preview` from that
  run. Keep the downloaded ZIP intact until it passes the check below; never mix files from two builds.
  Download the matching separate dependency inventory artifact if reviewing
  declared license metadata. Neither artifact is a signed release.
- From a trusted project source checkout at the **same full checkout SHA**,
  run the offline verifier directly on the downloaded ZIP **before extracting it**, then again on the extracted folder before executing anything.
  Replace the placeholder paths and SHA below with your own values. Verify the
  trusted source using `git rev-parse HEAD`; do not take the expected SHA
  from the downloaded bundle itself.

Linux terminal, from the trusted checkout root:

```sh
git rev-parse HEAD
python3 apps/desktop-native/packaging/verify_preview.py \
  --archive "$HOME/Downloads/routerune-linux-preview.zip" \
  --revision FULL_40_CHARACTER_CI_CHECKOUT_SHA --platform linux
```

Windows PowerShell, from the trusted checkout root:

```powershell
git rev-parse HEAD
python apps/desktop-native/packaging/verify_preview.py --archive "$HOME\Downloads\routerune-windows-preview.zip" --revision FULL_40_CHARACTER_CI_CHECKOUT_SHA --platform windows
```

Stop if the check fails or the archive uses an unsupported layout. Only
after successful ZIP verification, extract the unchanged archive into a new
empty local folder; do not run the contents yet. Re-run the same command
with `--bundle` and the extracted folder path instead of `--archive`. This
checks the actual local files after extraction as well.
The verifier reads the exact flat inventory, metadata,
binary header and SHA-256 checksums without executing the download. It is
an integrity snapshot, not proof of binary provenance, signature, embedded
revision or safety; an attacker can replace an unsigned artifact and its
checksums together. Obtain the artifacts from the project you trust.

## 2. Launch without changing a tunnel

- **Fedora/Linux:** in the verified extracted preview directory,
  `chmod +x routerune-desktop`, then `./routerune-desktop` as your regular
  local user. If native GTK/indicator runtime prerequisites are missing,
  follow the [platform prerequisites](../apps/desktop-native/README.md#preview-artifacts-and-fedora-packaging).
  Do not run the desktop app with sudo.
- **Windows:** open the verified `routerune-desktop.exe` as a regular user.
  The portable preview is unsigned; do not disable Windows security
  protections or bypass an authenticity concern.
- Open **Contact us → Build details**. Confirm version/platform and full
  revision in **Copy build details** match the selected run. Copy is local,
  explicit and does not contact a service.

### Optional Linux application-menu install or update

Only use a verified extracted bundle; disconnect any managed tunnel and quit
RouteRune yourself before updating or uninstalling. From that extracted bundle:

```sh
python3 install-linux.py install
# Alternatively, for an existing unchanged owned preview:
python3 install-linux.py update --confirm-disconnected-and-quit
```

The second command is not an instruction to disconnect or quit: it is your
explicit confirmation that you already did both. Use exactly one appropriate
action. The updater refuses unknown or modified files and preserves the
existing launcher and journal. If rollback cannot be verified, stop and
inspect the retained backup/lock instead of deleting them. See the
[Linux packaging documentation](../apps/desktop-native/README.md#preview-artifacts-and-fedora-packaging)
for the verified uninstall command and recovery notes.

## 3. Offline interface acceptance

Check these before authorizing any profile; mark each pass, fail or not tested.

| Check | Expected observation |
| --- | --- |
| Launch/identity | Opens at compact size, correct revision, no mandatory account |
| Second ordinary launch | Static close-only guidance, no connection controls or discovery; original controller remains available |
| Main navigation | Connect/Subscribe/Contact, Ctrl+1/2/3, no tunnel activation |
| Secondary navigation | Alt+1/2/3, Compare Jump and Alt+4/5/6/7; drafts retained |
| Readability | 100%, 115%, 130% presets, reset; remember/forget only explicitly |
| Compact layout | 340×430 and 390×560 (or closest available); full controls reachable by scrolling |
| Local profile setup | No configured/eligible profile gives actionable read-only setup guidance, never a fake connected status |
| Compare | Manually entered three equal rounds; comparable-conditions consent; flagged/invalid rounds rejected; no fabricated readings |
| Journal | Explicit save, filter, paired inspection, copy, deletion confirmation; temporary work quit warning; no automatic sync/export |
| Relay plan | Direct by default, local review only, missing authorized data does not invent relays or claimed improvement; Linux dry-run requires separate explicitly reviewed trusted CLI helper; Apply unavailable |
| Subscribe | Optional; if service unavailable, clearly blocked; no email submission necessary for this checklist |
| Tray | Open/live-status/Quit only; hide is enabled only after you confirm tray icon is visible. Test return to window before hiding again |

For journal testing, use your own disposable manual observations or a separate
test user with no existing journal. Never delete real entries simply to satisfy
a checklist. If the tray icon isn't visible, leave the window open; actual
desktop indicator support is environment-dependent.

## 4. Optional owner-only authorized profile acceptance

Do this only on a local desktop, with your own authorized dedicated profile,
not over SSH/remote desktop, not during other important network work, and
with access to the OS recovery controls. A personal profile may affect
**all** Internet traffic and DNS. It is not tested game-only routing.

- Follow the existing [Fedora dedicated profile guide](../apps/desktop-native/README.md#fedora-first-connection-proton-or-your-own-relay)
  or [Windows official WireGuard service guide](../apps/desktop-native/README.md#windows-first-connection).
  Do not paste or share private keys. Keep other VPNs stopped; use a dedicated
  manually started profile/service.
- Verify fresh read-only discovery, selected profile and explicit system-wide
  routing consent. Connect only if you understand and approve the exact
  operation. Observe normal OS authorization; do not bypass it.
- A reported active profile/service is not a verified traffic path. Record
  separately whether the optional explicitly authorized check/handshake was
  possible. It may be unavailable or unverified; do not treat it as lower ping.
- With a managed/uncertain session, visit other tabs and verify **Connection
  controls** remains reachable. Request quit: it should return to recovery,
  not silently stop or abandon the profile. Choose Disconnect yourself and
  confirm the OS state is inactive/stopped before quitting. If recovery is
  uncertain or the app crashes, use the exact dedicated profile/service in the
  normal OS/official WireGuard controls. Stop testing until resolved.
- If you choose to collect actual manual same-game RTT observations, use the
  three-round comparison under matching conditions with a no-route fallback.
  A single reported sample difference is not evidence of future performance.

## 5. Record and report

Record app revision, CI run, operating system/desktop environment (ordinary
platform details only), whether you used portable or installed preview, and
pass/fail/not-tested for each check. Include the visible error category and
what you were doing, not credentials, addresses, interface names, config
paths, personal email or private game server data. **Copy support snapshot**
in Contact includes redacted typed diagnostics and build identity only;
optional anonymous route evidence is off by default and should be reviewed
before sharing.

Stop on unverified recovery, a mismatch or an unexpected network change.
Passing offline and disposable CI tests does not close physical acceptance,
signing, license notices, real route performance or release review gates.
