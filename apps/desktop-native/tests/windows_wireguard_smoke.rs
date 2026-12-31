//! Run only on the disposable hosted Windows fixture with two synthetic
//! WireGuard profiles and no external endpoint. Never run on a user workstation.
#[cfg(target_os = "windows")]
#[test]
#[ignore = "requires official WireGuard and disposable Windows runner"]
fn actual_windows_service_lifecycle_and_handshake() {
    use routerune_desktop_native::{nm_tunnel::State, win_tunnel as tunnel};
    use std::{process::Command, time::Duration};
    assert_eq!(
        std::env::var("ROUTERUNE_WINDOWS_ISOLATED_TEST").as_deref(),
        Ok("1")
    );
    assert!(tunnel::list()
        .unwrap()
        .iter()
        .any(|p| p.uuid == "rr-win-ci"));
    assert_eq!(tunnel::status("rr-win-ci").state, State::Disconnected);
    let result = tunnel::connect("rr-win-ci", false);
    assert_eq!(
        result.state,
        State::Active("rr-win-ci".into()),
        "{}",
        result.message
    );
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = Command::new(r"C:\Windows\System32\sc.exe")
                .args(["stop", "WireGuardTunnel$rr-win-peer"])
                .status();
            let _ = tunnel::disconnect("rr-win-ci");
        }
    }
    let cleanup = Cleanup;
    assert!(Command::new(r"C:\Windows\System32\sc.exe")
        .args(["start", "WireGuardTunnel$rr-win-peer"])
        .status()
        .unwrap()
        .success());
    // Keepalives are sent only to the other local test tunnel's loopback port.
    // No game, public provider or third-party endpoint is contacted.
    let mut proof = false;
    for _ in 0..12 {
        if tunnel::verify("rr-win-ci").state == State::HandshakeVerified("rr-win-ci".into()) {
            proof = true;
            break;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    assert!(proof, "No fresh local WireGuard handshake observed");
    assert_eq!(tunnel::disconnect("rr-win-ci").state, State::Disconnected);
    assert_eq!(tunnel::status("rr-win-ci").state, State::Disconnected);
    drop(cleanup);
}
