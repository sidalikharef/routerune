use routerune_windows_adapter::{
    blocked_json, config_path, validate, Plan, PlanError, PlanInput, STANDARD_WIREGUARD_EXE,
};
use std::net::IpAddr;
const NAME: &str = "rr-0123abcd";
const KEY: &str = "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBA=";
fn fixture() -> String {
    // Syntactic placeholders; never used for a real connection.
    format!("[Interface]\nPrivateKey = {KEY}\nAddress = 10.99.0.2/32, fd00::2/128\nMTU = 1380\n[Peer]\nPublicKey = {KEY}\nAllowedIPs = 10.99.0.1/32, fd00::1/128\nEndpoint = 192.0.2.10:51820\nPersistentKeepalive = 25\n")
}
fn ips() -> Vec<IpAddr> {
    ["10.99.0.1", "fd00::1"]
        .iter()
        .map(|s| s.parse().unwrap())
        .collect()
}
fn plan(text: &str) -> Result<Plan, PlanError> {
    validate(PlanInput {
        tunnel_name: NAME,
        executable: STANDARD_WIREGUARD_EXE,
        config_path: &config_path(NAME),
        config_text: text,
        approved_destinations: &ips(),
    })
}
#[test]
fn stable_preview_no_private_key_and_explicit_host_routes() {
    let p = plan(&fixture()).unwrap();
    assert_eq!(p.service_name(), "WireGuardTunnel$rr-0123abcd");
    assert_eq!(
        p.install_arguments(),
        [
            "/installtunnelservice",
            r"C:\ProgramData\RouteRune\WireGuard\rr-0123abcd.conf"
        ]
    );
    assert_eq!(p.remove_arguments(), ["/uninstalltunnelservice", NAME]);
    let json = p.to_json();
    assert!(json.contains("\"status\":\"preview\""));
    assert!(json.contains("\"host_verified\":false"));
    assert!(json.contains("\"live_apply_enabled\":false"));
    assert!(json.contains("\"system_wide_host_routes\":true"));
    assert!(json.contains("\"per_game_isolation\":false"));
    assert!(json.contains("10.99.0.1/32"));
    assert!(json.contains("fd00::1/128"));
    assert!(!json.contains(KEY));
    assert!(!format!("{p:?}").contains(KEY));
    assert_eq!(
        p,
        plan(&fixture().replace("10.99.0.1/32, fd00::1/128", "fd00::1/128, 10.99.0.1/32")).unwrap()
    );
    assert_eq!(p, plan(&fixture().replace('\n', "\r\n")).unwrap());
}

#[test]
fn rejects_default_broad_public_and_unapproved_routes() {
    for bad in [
        "0.0.0.0/0",
        "::/0",
        "10.99.0.0/24",
        "fd00::/64",
        "8.8.8.8/32",
        "127.0.0.1/32",
        "10.99.0.1",
        "10.99.0.1/32,10.99.0.1/32",
    ] {
        assert_eq!(
            plan(&fixture().replace("10.99.0.1/32, fd00::1/128", bad)),
            Err(PlanError::InvalidAddress),
            "{bad}"
        );
    }
    assert_eq!(
        plan(&fixture().replace("10.99.0.1/32", "10.99.0.3/32")),
        Err(PlanError::DestinationMismatch)
    );
}
#[test]
fn rejects_hooks_dns_table_extension_keys_and_duplicate_fields() {
    for key in [
        "DNS = 8.8.8.8",
        "PreUp = something",
        "pOsTuP = something",
        "PreDown = exe",
        "PostDown = exe",
        "Table = off",
        "Unknown = x",
    ] {
        assert_eq!(
            plan(&fixture().replace("[Peer]", &format!("{key}\n[Peer]"))),
            Err(PlanError::UnsupportedDirective)
        );
    }
    assert_eq!(
        plan(&fixture().replace("MTU = 1380", "MTU = 1380\nMTU = 1400")),
        Err(PlanError::DuplicateDirective)
    );
    assert_eq!(
        plan(&format!("{}\n[Peer]\n", fixture())),
        Err(PlanError::ConfigFormat)
    );
}
#[test]
fn rejects_bad_paths_and_name() {
    for path in [
        r"C:\Other\wireguard.exe",
        r"\\server\share\wireguard.exe",
        r"wireguard.exe",
        r"C:\Program Files\WireGuard\wireguard.exe:stream",
    ] {
        assert_eq!(
            validate(PlanInput {
                tunnel_name: NAME,
                executable: path,
                config_path: &config_path(NAME),
                config_text: &fixture(),
                approved_destinations: &ips()
            }),
            Err(PlanError::Executable)
        );
    }
    for path in [
        r"C:\ProgramData\RouteRune\WireGuard\..\rr-0123abcd.conf",
        r"C:\ProgramData\RouteRune\WireGuard\rr-0123abcd.conf.dpapi",
        r"\\?\C:\ProgramData\RouteRune\WireGuard\rr-0123abcd.conf",
        r"rr-0123abcd.conf",
    ] {
        assert_eq!(
            validate(PlanInput {
                tunnel_name: NAME,
                executable: STANDARD_WIREGUARD_EXE,
                config_path: path,
                config_text: &fixture(),
                approved_destinations: &ips()
            }),
            Err(PlanError::ConfigPath)
        );
    }
    for name in [
        "../operator",
        "rr-0123ABCD",
        "foo",
        "rr-0123abc!",
        "rr-0123abcd$other",
    ] {
        assert_eq!(
            validate(PlanInput {
                tunnel_name: name,
                executable: STANDARD_WIREGUARD_EXE,
                config_path: &config_path(name),
                config_text: &fixture(),
                approved_destinations: &ips()
            }),
            Err(PlanError::Name)
        );
    }
}
#[test]
fn rejects_ambiguous_endpoints_and_keys() {
    for bad in [
        "host.example:51820",
        "0.0.0.0:51820",
        "127.0.0.1:51820",
        "192.0.2.10:0",
        "[fe80::1%2]:51820",
        "[::ffff:192.0.2.10]:51820",
        "224.0.0.1:51820",
    ] {
        assert_eq!(
            plan(&fixture().replace("192.0.2.10:51820", bad)),
            Err(PlanError::InvalidEndpoint)
        );
    }
    assert_eq!(
        plan(&fixture().replace("192.0.2.10:51820", "10.99.0.1:51820")),
        Err(PlanError::AddressConflict)
    );
    assert_eq!(
        plan(&fixture().replace("10.99.0.2/32", "10.99.0.1/32")),
        Err(PlanError::AddressConflict)
    );
    assert_eq!(
        plan(&fixture().replace(KEY, "bad-key")),
        Err(PlanError::InvalidKey)
    );
    assert_eq!(
        plan(&fixture().replace(KEY, "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=")),
        Err(PlanError::InvalidKey)
    );
}
#[test]
fn live_apply_and_remove_always_disabled_even_after_consent() {
    assert!(blocked_json(false).contains("explicit_consent_required"));
    assert!(blocked_json(true).contains("windows_vm_validation_required"));
    assert!(blocked_json(true).contains("\"changed\":false"));
}
