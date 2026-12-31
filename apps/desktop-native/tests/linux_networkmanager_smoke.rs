//! Real kernel/network-manager acceptance; only invoked in the isolated
//! disposable CI container. No real provider, Internet, or host routes.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the isolated NetworkManager + local WireGuard peer fixture"]
fn private_peer_actual_connection_and_disconnect() {
    use routerune_desktop_native::nm_tunnel::{self, State};
    use std::process::Command;
    assert_eq!(std::env::var("ROUTERUNE_ISOLATED_TEST").as_deref(), Ok("1"));
    let uuid = std::env::var("ROUTERUNE_TEST_UUID").expect("fixture UUID");
    assert!(nm_tunnel::list()
        .unwrap()
        .iter()
        .any(|p| p.uuid == uuid && p.name == "rrtest0"));
    let discovery = nm_tunnel::discover().expect("read-only fixture discovery");
    assert!(discovery.can_select(&uuid));
    assert_eq!(discovery.excluded_profiles, 0);
    let result = nm_tunnel::connect(&uuid, false);
    assert_eq!(
        result.state,
        State::Active("rrtest0".into()),
        "{}",
        result.message
    );
    struct Cleanup<'a>(&'a str);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = nm_tunnel::disconnect(self.0);
        }
    }
    let cleanup = Cleanup(&uuid);
    let discovery = nm_tunnel::discover().expect("active fixture discovery");
    assert!(discovery.conflicting_tunnel);
    assert!(!discovery.can_select(&uuid));
    let ping = Command::new("/usr/bin/ping")
        .args(["-I", "rrtest0", "-c", "2", "-W", "3", "10.251.254.2"])
        .output()
        .unwrap();
    assert!(
        ping.status.success(),
        "Private peer failed to respond through tunnel"
    );
    let wg = Command::new("/usr/bin/wg")
        .args(["show", "rrtest0", "latest-handshakes"])
        .output()
        .unwrap();
    assert!(wg.status.success());
    let text = String::from_utf8(wg.stdout).unwrap();
    let timestamps: Vec<_> = text
        .lines()
        .map(|line| {
            line.split_whitespace()
                .last()
                .unwrap()
                .parse::<u64>()
                .unwrap()
        })
        .collect();
    assert_eq!(timestamps.len(), 1);
    assert!(timestamps[0] > 0, "No WireGuard handshake");
    assert_eq!(nm_tunnel::disconnect(&uuid).state, State::Disconnected);
    assert_eq!(nm_tunnel::status(&uuid).state, State::Disconnected);
    assert!(nm_tunnel::discover().unwrap().can_select(&uuid));
    let route = Command::new("/usr/sbin/ip")
        .args(["route", "get", "10.251.254.2"])
        .output()
        .unwrap();
    assert!(
        !String::from_utf8_lossy(&route.stdout).contains("rrtest0"),
        "Route survived disconnect"
    );
    std::mem::forget(cleanup);
}
