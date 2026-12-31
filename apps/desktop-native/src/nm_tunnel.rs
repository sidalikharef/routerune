//! Linux-only activation of a user-owned, pre-imported NetworkManager WireGuard
//! profile. No private key access, shell commands, sudo, or profile modification.
use std::{
    io::Read,
    net::IpAddr,
    process::{Command, Stdio},
    time::Duration,
};
use wait_timeout::ChildExt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub uuid: String,
    pub name: String,
}
/// Read-only inventory. A blocked inventory is not permission to take over
/// someone else's VPN; connect also revalidates the live OS state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovery {
    pub profiles: Vec<Profile>,
    pub conflicting_tunnel: bool,
    pub excluded_profiles: usize,
}

impl Discovery {
    pub fn can_select(&self, id: &str) -> bool {
        !self.conflicting_tunnel && self.profiles.iter().any(|p| p.uuid == id)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Disconnected,
    Active(String),
    TrafficVerified(String),
    HandshakeVerified(String),
    Unknown,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub state: State,
    pub message: String,
}

fn valid_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}
fn valid_iface(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 15
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        && s != "."
        && s != ".."
        && s != "lo"
}
/// Parse nmcli terse fields with its documented colon/backslash escaping.
fn fields(line: &str) -> Option<Vec<String>> {
    let mut result = vec![String::new()];
    let mut esc = false;
    for c in line.chars() {
        if esc {
            if !matches!(c, ':' | '\\') {
                return None;
            }
            result.last_mut()?.push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == ':' {
            result.push(String::new());
        } else {
            result.last_mut()?.push(c);
        }
    }
    if esc {
        None
    } else {
        Some(result)
    }
}
trait Runner {
    fn nm(&self, args: &[&str]) -> Result<String, String>;
    fn probe(&self, iface: &str) -> Result<(), String>;
}
struct System;
// Bound output and runtime; never surface command stdout/stderr on failure, as
// they can contain local connection identifiers. No command is run via a shell.
fn run(path: &str, args: &[&str], timeout: Duration) -> Result<String, String> {
    let mut child = Command::new(path)
        .args(args)
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Required system command unavailable.".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or("Could not read system command.")?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout.take(65537).read_to_end(&mut bytes).map(|_| bytes);
        let _ = tx.send(result);
    });
    let status = match child.wait_timeout(timeout) {
        Ok(Some(s)) => s,
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("System command timed out; check NetworkManager.".into());
        }
    };
    if !status.success() {
        return Err("System command failed; check NetworkManager and system permissions.".into());
    }
    let bytes = rx
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| "System command output timed out.")?
        .map_err(|_| "Could not read system output.")?;
    if bytes.len() > 65536 {
        return Err("System output exceeded limit.".into());
    }
    String::from_utf8(bytes).map_err(|_| "Invalid system output.".into())
}
impl Runner for System {
    fn nm(&self, args: &[&str]) -> Result<String, String> {
        run("/usr/bin/nmcli", args, Duration::from_secs(25))
    }
    fn probe(&self, iface: &str) -> Result<(), String> {
        if !valid_iface(iface) {
            return Err("Invalid WireGuard interface.".into());
        }
        // Explicit user opt-in only. if! forces curl to bind to an interface
        // (not a DNS name or an address). No user curlrc, proxy, redirect, or
        // arbitrary URL; response must be an IP. IPv4 traffic only.
        let interface = format!("if!{iface}");
        let output = run(
            "/usr/bin/curl",
            &[
                "--disable",
                "--silent",
                "--fail",
                "--noproxy",
                "*",
                "--proto",
                "=https",
                "--ipv4",
                "--interface",
                &interface,
                "--connect-timeout",
                "5",
                "--max-time",
                "10",
                "--max-filesize",
                "128",
                "https://ip.me/",
            ],
            Duration::from_secs(13),
        )?;
        match output.trim().parse::<IpAddr>() {
            Ok(IpAddr::V4(_)) => Ok(()),
            _ => Err("Proton IP check returned an unexpected response.".into()),
        }
    }
}
fn list_with(r: &impl Runner) -> Result<Vec<Profile>, String> {
    let raw = r.nm(&[
        "-t",
        "--escape",
        "yes",
        "-f",
        "UUID,TYPE,NAME",
        "connection",
        "show",
    ])?;
    let mut profiles = Vec::new();
    for line in raw.lines() {
        let f = fields(line).ok_or("Malformed profile listing.")?;
        if f.len() != 3 || !valid_uuid(&f[0]) {
            return Err("Malformed profile listing.".into());
        }
        if f[1] == "wireguard" {
            profiles.push(Profile {
                uuid: f[0].clone(),
                name: f[2].clone(),
            });
        }
    }
    Ok(profiles)
}
fn active_with(r: &impl Runner) -> Result<Vec<(String, String, String)>, String> {
    let raw = r.nm(&[
        "-t",
        "--escape",
        "yes",
        "-f",
        "UUID,TYPE,DEVICE",
        "connection",
        "show",
        "--active",
    ])?;
    let mut active = Vec::new();
    for line in raw.lines() {
        let f = fields(line).ok_or("Malformed active profile listing.")?;
        if f.len() != 3 || !valid_uuid(&f[0]) {
            return Err("Malformed active profile listing.".into());
        }
        active.push((f[0].clone(), f[1].clone(), f[2].clone()));
    }
    Ok(active)
}
fn discovery_profiles(r: &impl Runner) -> Result<(Vec<Profile>, usize), String> {
    // The summary's AUTOCONNECT field is read-only metadata; do not look
    // into WireGuard settings (which may contain private keys). LC_ALL=C is
    // enforced by System::nm. One bounded command covers every profile.
    let raw = r.nm(&[
        "-t",
        "--escape",
        "yes",
        "-f",
        "UUID,TYPE,NAME,AUTOCONNECT",
        "connection",
        "show",
    ])?;
    let mut profiles = Vec::new();
    let mut excluded = 0;
    let mut seen = std::collections::HashSet::new();
    for line in raw.lines() {
        let f = fields(line).ok_or("Malformed profile readiness listing.")?;
        if f.len() != 4 || !valid_uuid(&f[0]) || !seen.insert(f[0].clone()) {
            return Err("Malformed or duplicate profile readiness listing.".into());
        }
        if f[1] != "wireguard" {
            continue;
        }
        if f[3] == "no" {
            profiles.push(Profile {
                uuid: f[0].clone(),
                name: f[2].clone(),
            });
        } else {
            // Unknown or enabled autoconnect is not safe to present as ready.
            // Do not mutate the profile or silently fall back to another one.
            excluded += 1;
        }
    }
    Ok((profiles, excluded))
}
fn discover_with(r: &impl Runner) -> Result<Discovery, String> {
    let (profiles, excluded_profiles) = discovery_profiles(r)?;
    let active = active_with(r)?;
    Ok(Discovery {
        profiles,
        excluded_profiles,
        conflicting_tunnel: active
            .iter()
            .any(|(_, ty, _)| ty == "vpn" || ty == "wireguard"),
    })
}
fn observe(r: &impl Runner, uuid: &str) -> Result<State, String> {
    if !valid_uuid(uuid) {
        return Err("Invalid profile UUID.".into());
    }
    let active = active_with(r)?;
    match active.iter().find(|x| x.0 == uuid) {
        None => Ok(State::Disconnected),
        Some((_, ty, dev)) if ty == "wireguard" && valid_iface(dev) => {
            Ok(State::Active(dev.clone()))
        }
        _ => Err("The selected active profile is not a verified WireGuard interface.".into()),
    }
}
fn outcome(state: State, message: impl Into<String>) -> Outcome {
    Outcome {
        state,
        message: message.into(),
    }
}
fn disconnect_with(r: &impl Runner, uuid: &str) -> Outcome {
    if !valid_uuid(uuid) {
        return outcome(
            State::Unknown,
            "Invalid profile identifier; use system network settings.",
        );
    }
    // Revalidate identity and type BEFORE taking down anything. A UUID that
    // was reused or a failed observation must not cause another connection to
    // be deactivated.
    match observe(r, uuid) {
        Ok(State::Disconnected) => {
            return outcome(State::Disconnected, "Profile is already inactive.");
        }
        Ok(State::Active(_)) => {}
        _ => return outcome(State::Unknown, "Cannot verify the selected WireGuard profile. Use NetworkManager to inspect it before retrying."),
    }
    // Never modify or delete a profile; only deactivate the exact UUID.
    let result = r.nm(&["--wait", "12", "connection", "down", "uuid", uuid]);
    match observe(r,uuid){
        Ok(State::Disconnected) if result.is_ok()=>outcome(State::Disconnected,"Disconnected. NetworkManager reports the profile inactive."),
        Ok(State::Disconnected)=>outcome(State::Disconnected,"Profile is inactive. No successful deactivation command was reported."),
        _=>outcome(State::Unknown,"Disconnect not confirmed. Use NetworkManager to deactivate the selected profile; retry here afterwards."),
    }
}
fn verify_with(r: &impl Runner, uuid: &str) -> Outcome {
    let before = match observe(r, uuid) {
        Ok(State::Active(dev)) => dev,
        Ok(State::Disconnected) => {
            return outcome(State::Disconnected, "Profile is no longer active.")
        }
        _ => return outcome(State::Unknown, "Unable to observe the selected profile."),
    };
    let proof = r.probe(&before);
    match observe(r,uuid){
        Ok(State::Active(after)) if after==before&&proof.is_ok()=>outcome(State::TrafficVerified(after),"IPv4 HTTPS traffic through the selected interface succeeded. Not a game RTT or IPv6/DNS privacy check."),
        Ok(State::Active(after)) if after==before=>outcome(State::Active(after),"NetworkManager reports active, but the opt-in IP test failed. Traffic is not verified."),
        Ok(State::Disconnected)=>outcome(State::Disconnected,"Profile became inactive during the test."),
        _=>outcome(State::Unknown,"Profile changed or could not be rechecked during verification."),
    }
}
fn connect_with(r: &impl Runner, uuid: &str, verify: bool) -> Outcome {
    let fail = |msg| outcome(State::Disconnected, msg);
    if !valid_uuid(uuid) {
        return fail("Invalid profile UUID.");
    }
    match list_with(r) {
        Ok(p) if p.iter().any(|p| p.uuid == uuid) => {}
        _ => return fail("Select an existing WireGuard-only NetworkManager profile."),
    }
    // Refuse auto-reactivation and profiles already in use; user may need to
    // disable autoconnect and disconnect first using the OS network settings.
    match r.nm(&[
        "-g",
        "connection.autoconnect",
        "connection",
        "show",
        "uuid",
        uuid,
    ]) {
        Ok(s) if s.trim() == "no" => {}
        _ => return fail("Disable autoconnect for this dedicated test profile before connecting."),
    }
    match active_with(r) {
        Ok(a)
            if !a
                .iter()
                .any(|x| x.0 == uuid || x.1 == "wireguard" || x.1 == "vpn") => {}
        Ok(_) => return fail(
            "An existing VPN/WireGuard profile is active. Disconnect it in system settings first.",
        ),
        Err(_) => return fail("Could not check active network profiles; no change attempted."),
    }
    let started = r.nm(&["--wait", "15", "connection", "up", "uuid", uuid]);
    if started.is_err() {
        let cleanup = disconnect_with(r, uuid);
        return if cleanup.state == State::Disconnected {
            outcome(State::Unknown,"Activation failed. Profile appeared inactive after cleanup; check system settings before retrying.")
        } else {
            cleanup
        };
    }
    match observe(r, uuid) {
        Ok(State::Active(dev)) => {
            if verify {
                verify_with(r, uuid)
            } else {
                outcome(
                    State::Active(dev),
                    "WireGuard profile activated. Traffic and game latency have not been verified.",
                )
            }
        }
        _ => {
            let cleanup = disconnect_with(r, uuid);
            outcome(
                State::Unknown,
                format!("Activation could not be verified. {}", cleanup.message),
            )
        }
    }
}
pub fn discover() -> Result<Discovery, String> {
    if cfg!(target_os = "linux") {
        discover_with(&System)
    } else {
        Err("Linux NetworkManager only.".into())
    }
}
pub fn list() -> Result<Vec<Profile>, String> {
    if cfg!(target_os = "linux") {
        list_with(&System)
    } else {
        Err("Linux NetworkManager only.".into())
    }
}
pub fn connect(uuid: &str, verify: bool) -> Outcome {
    if cfg!(target_os = "linux") {
        connect_with(&System, uuid, verify)
    } else {
        outcome(State::Disconnected, "Linux NetworkManager only.")
    }
}
pub fn disconnect(uuid: &str) -> Outcome {
    if cfg!(target_os = "linux") {
        disconnect_with(&System, uuid)
    } else {
        outcome(State::Unknown, "Linux NetworkManager only.")
    }
}
pub fn verify(uuid: &str) -> Outcome {
    if cfg!(target_os = "linux") {
        verify_with(&System, uuid)
    } else {
        outcome(State::Unknown, "Linux NetworkManager only.")
    }
}
pub fn status(uuid: &str) -> Outcome {
    match if cfg!(target_os = "linux") {
        observe(&System, uuid)
    } else {
        Err("Unsupported OS".into())
    } {
        Ok(State::Active(dev)) => outcome(
            State::Active(dev),
            "Profile active. No recent traffic check in this status query.",
        ),
        Ok(State::Disconnected) => outcome(State::Disconnected, "Profile inactive."),
        _ => outcome(
            State::Unknown,
            "Could not read current NetworkManager state.",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::VecDeque};
    const ID: &str = "12345678-abcd-1234-abcd-123456789abc";
    type Step = (Vec<String>, Result<String, String>);
    struct Mock {
        steps: RefCell<VecDeque<Step>>,
        probe: bool,
    }
    impl Runner for Mock {
        fn nm(&self, args: &[&str]) -> Result<String, String> {
            let (expected, result) = self
                .steps
                .borrow_mut()
                .pop_front()
                .expect("unexpected command");
            assert_eq!(expected, args);
            result
        }
        fn probe(&self, iface: &str) -> Result<(), String> {
            assert_eq!(iface, "wgtest");
            if self.probe {
                Ok(())
            } else {
                Err("failed".into())
            }
        }
    }
    fn step(args: &[&str], out: &str) -> Step {
        (args.iter().map(|s| s.to_string()).collect(), Ok(out.into()))
    }
    fn active(dev: bool) -> Step {
        step(
            &[
                "-t",
                "--escape",
                "yes",
                "-f",
                "UUID,TYPE,DEVICE",
                "connection",
                "show",
                "--active",
            ],
            &if dev {
                format!("{ID}:wireguard:wgtest\n")
            } else {
                String::new()
            },
        )
    }
    fn setup() -> Vec<Step> {
        vec![
            step(
                &[
                    "-t",
                    "--escape",
                    "yes",
                    "-f",
                    "UUID,TYPE,NAME",
                    "connection",
                    "show",
                ],
                &format!("{ID}:wireguard:Proton\\: Test\n"),
            ),
            step(
                &[
                    "-g",
                    "connection.autoconnect",
                    "connection",
                    "show",
                    "uuid",
                    ID,
                ],
                "no\n",
            ),
            active(false),
        ]
    }
    fn mock(steps: Vec<Step>, probe: bool) -> Mock {
        Mock {
            steps: RefCell::new(steps.into()),
            probe,
        }
    }
    #[test]
    fn exact_connection_and_bound_proof() {
        let mut s = setup();
        s.extend([
            step(&["--wait", "15", "connection", "up", "uuid", ID], "ok"),
            active(true),
            active(true),
            active(true),
        ]);
        let m = mock(s, true);
        assert_eq!(
            connect_with(&m, ID, true).state,
            State::TrafficVerified("wgtest".into())
        );
        assert!(m.steps.borrow().is_empty());
    }
    #[test]
    fn failed_test_never_claims_verified() {
        let m = mock(vec![active(true), active(true)], false);
        assert_eq!(verify_with(&m, ID).state, State::Active("wgtest".into()));
    }
    #[test]
    fn changed_state_not_verified() {
        let m = mock(vec![active(true), active(false)], true);
        assert_eq!(verify_with(&m, ID).state, State::Disconnected);
    }
    #[test]
    fn already_active_refuses_to_take_ownership() {
        let mut s = setup();
        s.pop();
        s.push(active(true));
        let m = mock(s, false);
        assert_eq!(connect_with(&m, ID, false).state, State::Disconnected);
        assert!(m.steps.borrow().is_empty());
    }
    #[test]
    fn down_uses_exact_uuid_and_checks_inactive() {
        let m = mock(
            vec![
                active(true),
                step(&["--wait", "12", "connection", "down", "uuid", ID], "ok"),
                active(false),
            ],
            false,
        );
        assert_eq!(disconnect_with(&m, ID).state, State::Disconnected);
    }
    #[test]
    fn failed_activation_rolls_back_and_never_claims_connected() {
        let mut s = setup();
        let mut up = step(&["--wait", "15", "connection", "up", "uuid", ID], "");
        up.1 = Err("fail".into());
        s.extend([
            up,
            active(true),
            step(&["--wait", "12", "connection", "down", "uuid", ID], "ok"),
            active(false),
        ]);
        let m = mock(s, true);
        assert_eq!(connect_with(&m, ID, true).state, State::Unknown);
        assert!(m.steps.borrow().is_empty());
    }
    fn readiness_listing(raw: &str) -> Step {
        step(
            &[
                "-t",
                "--escape",
                "yes",
                "-f",
                "UUID,TYPE,NAME,AUTOCONNECT",
                "connection",
                "show",
            ],
            raw,
        )
    }
    fn manual_listing() -> Step {
        readiness_listing(&format!("{ID}:wireguard:Proton\\: Test:no\n"))
    }
    #[test]
    fn discovery_is_read_only_and_blocks_an_active_vpn() {
        let listing = manual_listing();
        let m = mock(vec![listing, active(true)], false);
        let d = discover_with(&m).unwrap();
        assert_eq!(d.profiles.len(), 1);
        assert!(d.conflicting_tunnel);
        assert!(!d.can_select(ID));
        assert!(m.steps.borrow().is_empty());
    }
    #[test]
    fn discovery_cannot_select_missing_profile_or_unknown_state() {
        let listing = manual_listing();
        let m = mock(vec![listing.clone(), active(false)], false);
        let d = discover_with(&m).unwrap();
        assert!(d.can_select(ID));
        assert!(!d.can_select("not-listed"));
        let mut failure = active(false);
        failure.1 = Err("failed".into());
        assert!(discover_with(&mock(vec![listing, failure], false)).is_err());
    }
    #[test]
    fn discovery_excludes_auto_or_unknown_profiles_and_ignores_non_wireguard() {
        let automatic = "12345678-abcd-1234-abcd-123456789abd";
        let unknown = "12345678-abcd-1234-abcd-123456789abe";
        let ethernet = "12345678-abcd-1234-abcd-123456789abf";
        let listing = readiness_listing(&format!(
            "{ID}:wireguard:Manual:no\n{automatic}:wireguard:Auto:yes\n{unknown}:wireguard:Unknown:--\n{ethernet}:ethernet:Eth:yes"
        ));
        let m = mock(vec![listing, active(false)], false);
        let d = discover_with(&m).unwrap();
        assert_eq!(d.profiles.len(), 1);
        assert_eq!(d.excluded_profiles, 2);
        assert!(d.can_select(ID));
        assert!(!d.can_select(automatic));
        assert!(!d.can_select(unknown));
        assert!(!d.can_select(ethernet));
        assert!(m.steps.borrow().is_empty());
    }
    #[test]
    fn discovery_rejects_malformed_or_duplicate_summary_without_any_action() {
        for raw in [
            format!("{ID}:wireguard:Wrong"),
            format!("{ID}:wireguard:A:no\n{ID}:wireguard:B:yes"),
        ] {
            let m = mock(vec![readiness_listing(&raw)], false);
            assert!(discover_with(&m).is_err());
            assert!(m.steps.borrow().is_empty());
        }
    }
    #[test]
    fn disconnect_never_deactivates_a_changed_non_wireguard_connection() {
        let changed = step(
            &[
                "-t",
                "--escape",
                "yes",
                "-f",
                "UUID,TYPE,DEVICE",
                "connection",
                "show",
                "--active",
            ],
            &format!("{ID}:ethernet:eth0"),
        );
        let m = mock(vec![changed], false);
        assert_eq!(disconnect_with(&m, ID).state, State::Unknown);
        assert!(m.steps.borrow().is_empty());
        let m = mock(vec![active(false)], false);
        assert_eq!(disconnect_with(&m, ID).state, State::Disconnected);
        assert!(m.steps.borrow().is_empty());
    }
    #[test]
    fn invalid_profile_no_commands() {
        let m = mock(vec![], false);
        assert_eq!(connect_with(&m, "--help", true).state, State::Disconnected);
        assert_eq!(disconnect_with(&m, "--help").state, State::Unknown);
    }
    #[test]
    fn parse_escaped_name() {
        assert_eq!(
            fields("one:wireguard:Proton\\: EU\\\\test").unwrap(),
            vec!["one", "wireguard", "Proton: EU\\test"]
        );
        assert!(fields("bad\\q").is_none());
    }
}
