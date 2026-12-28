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

The core-only tests exercise relay ID validation, dry-run contract rejection, and consent/HTTPS guards. Default builds include the UI and native tray. To build without tray, use `cargo build --release --no-default-features --features gui`. Dependencies are declared with exact pins for native UI/tray libraries; the lockfile must be generated and committed after the first successful Cargo resolution.

Fedora/Linux: install a C compiler, pkg-config, OpenGL/X11/Wayland development dependencies as required by eframe, GTK 3 development headers and compatible AppIndicator/Ayatana AppIndicator libraries for tray-icon. GNOME may need an AppIndicator/KStatusNotifierItem extension. The GTK event loop lives in its own thread on Linux; Windows uses the existing native event loop. Only hide the window to tray after verifying its icon is visible; window-manager Close and Quit exit normally, and tray failure does not automatically hide the window. Actual GNOME/Wayland tray availability and hidden-window restore require desktop hardware/session verification.

Windows: use the stable MSVC Rust toolchain and Visual Studio C++ build tools, then the same build command on Windows. The UI's network helper remains disabled on Windows. No installer, signing, auto-update, or native Windows WireGuard connection is claimed.

## Verification status

Draft source only. The disposable cloud executor disconnected during toolchain recovery before compilation; no GUI/Windows build, tray behavior or physical rendering was verified. The app does not change the network or make requests without explicit user action. Build and visual acceptance are required before release.
