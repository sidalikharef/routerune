//! Windows personal WireGuard service control, separate from game-route planner.
//! Only a dedicated pre-installed manual-start official service is eligible.
//! No private config reads, service creation, registry writes or ACL changes.
use crate::nm_tunnel::{Discovery, Outcome, Profile, State};
use serde::Deserialize;
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use wait_timeout::ChildExt;
const WG: &str = r"C:\Program Files\WireGuard\wg.exe";
const EXE: &str = r"C:\Program Files\WireGuard\wireguard.exe";
const PS: &str = r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe";
const SC: &str = r"C:\Windows\System32\sc.exe";
const PREFIX: &str = "WireGuardTunnel$";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Service {
    name: String,
    state: String,
    start_mode: String,
    path_name: String,
}
#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Snapshot {
    signature_valid: bool,
    scripts_enabled: bool,
    services: Vec<Service>,
}

fn valid_name(name: &str) -> bool {
    name.strip_prefix("rr-").is_some_and(|s| {
        !s.is_empty()
            && s.len() <= 12
            && s.bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}
fn service_name(name: &str) -> String {
    format!("{PREFIX}{name}")
}
fn trusted_service(s: &Service, name: &str) -> bool {
    if !valid_name(name) || s.name != service_name(name) || s.start_mode != "Manual" {
        return false;
    }
    let conf = format!(r"C:\ProgramData\RouteRune\WireGuard\{name}.conf");
    // The fixed service executable and exact dedicated configuration path are
    // established by the OS administrator. Never accept alternate execution,
    // arbitrary arguments, an unquoted executable, or another tunnel.
    s.path_name
        .eq_ignore_ascii_case(&format!(r#""{EXE}" /tunnelservice "{conf}""#))
        || s.path_name
            .eq_ignore_ascii_case(&format!(r#""{EXE}" /tunnelservice {conf}"#))
}
fn outcome(state: State, message: impl Into<String>) -> Outcome {
    Outcome {
        state,
        message: message.into(),
    }
}
trait Runner {
    fn snapshot(&self) -> Result<Snapshot, String>;
    fn change(&self, name: &str, start: bool) -> Result<(), String>;
    fn handshake(&self, name: &str) -> Result<String, String>;
    fn pause(&self);
}
struct System;

fn command(
    path: &str,
    args: &[&str],
    service: Option<&str>,
    timeout: Duration,
) -> Result<(Option<i32>, String), String> {
    let mut cmd = Command::new(path);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(service) = service {
        cmd.env("ROUTERUNE_SERVICE", service);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .spawn()
        .map_err(|_| "Required Windows component unavailable.".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or("Could not read system response.")?;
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
            return Err(
                "Windows operation timed out; check the official WireGuard or Services app.".into(),
            );
        }
    };
    let bytes = rx
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| "Windows response timed out.")?
        .map_err(|_| "Could not read Windows response.")?;
    if bytes.len() > 65536 {
        return Err("Windows response exceeded limit.".into());
    }
    Ok((
        status.code(),
        String::from_utf8(bytes).map_err(|_| "Invalid Windows response.")?,
    ))
}

const QUERY: &str = r#"
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new($false)
$signature = Get-AuthenticodeSignature -LiteralPath 'C:\Program Files\WireGuard\wireguard.exe'
$valid = ($signature.Status -eq 'Valid' -and $signature.SignerCertificate.Subject -match 'WireGuard')
$scripts = $false
if (Test-Path -LiteralPath 'HKLM:\SOFTWARE\WireGuard') {
  $properties = Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\WireGuard'
  $scripts = [bool]$properties.DangerousScriptExecution
}
$services = @(Get-CimInstance -ClassName Win32_Service -Filter 'Name LIKE ''WireGuardTunnel$%''' | Select-Object Name,State,StartMode,PathName)
@{SignatureValid=[bool]$valid;ScriptsEnabled=$scripts;Services=$services}|ConvertTo-Json -Compress -Depth 3
"#;
const ELEVATE_START: &str = r#"
$ErrorActionPreference='Stop'
$p=Start-Process -FilePath 'C:\Windows\System32\sc.exe' -ArgumentList @('start',$env:ROUTERUNE_SERVICE) -Verb RunAs -Wait -PassThru
exit $p.ExitCode
"#;
const ELEVATE_STOP: &str = r#"
$ErrorActionPreference='Stop'
$p=Start-Process -FilePath 'C:\Windows\System32\sc.exe' -ArgumentList @('stop',$env:ROUTERUNE_SERVICE) -Verb RunAs -Wait -PassThru
exit $p.ExitCode
"#;
impl Runner for System {
    fn snapshot(&self) -> Result<Snapshot, String> {
        let (code, raw) = command(
            PS,
            &[
                "-NoLogo",
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                QUERY,
            ],
            None,
            Duration::from_secs(20),
        )?;
        if code != Some(0) {
            return Err("Could not inspect official WireGuard services or signature.".into());
        }
        serde_json::from_str(&raw).map_err(|_| "Invalid Windows service response.".into())
    }
    fn change(&self, name: &str, start: bool) -> Result<(), String> {
        if !valid_name(name) {
            return Err("Invalid dedicated tunnel name.".into());
        }
        let service = service_name(name);
        let action = if start { "start" } else { "stop" };
        let (code, _) = command(SC, &[action, &service], None, Duration::from_secs(20))?;
        if code == Some(0) {
            return Ok(());
        }
        // Only the standard Windows permission error prompts UAC. The elevated
        // executable is sc.exe, not RouteRune, and accepts only the exact name.
        if code == Some(5) {
            let script = if start { ELEVATE_START } else { ELEVATE_STOP };
            let (code, _) = command(
                PS,
                &[
                    "-NoLogo",
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    script,
                ],
                Some(&service),
                Duration::from_secs(120),
            )?;
            if code == Some(0) {
                return Ok(());
            }
        }
        Err("Service action refused or Windows authorization cancelled.".into())
    }
    fn handshake(&self, name: &str) -> Result<String, String> {
        if !valid_name(name) {
            return Err("Invalid tunnel name.".into());
        }
        let (code, output) = command(
            WG,
            &["show", name, "latest-handshakes"],
            None,
            Duration::from_secs(10),
        )?;
        if code == Some(0) {
            Ok(output)
        } else {
            Err("Handshake access unavailable; check WireGuard's official app.".into())
        }
    }
    fn pause(&self) {
        std::thread::sleep(Duration::from_millis(700));
    }
}
fn checked(r: &impl Runner) -> Result<Snapshot, String> {
    let s = r.snapshot()?;
    if !s.signature_valid || s.scripts_enabled {
        return Err("Official WireGuard signature not verified or custom script execution enabled. No service action allowed.".into());
    }
    Ok(s)
}
fn selected<'a>(s: &'a Snapshot, name: &str) -> Result<&'a Service, String> {
    let mut matches = s.services.iter().filter(|p| p.name == service_name(name));
    let p = matches.next().ok_or("Dedicated profile is missing.")?;
    if matches.next().is_some() || !trusted_service(p, name) {
        return Err("Not a dedicated manual-start official WireGuard profile.".into());
    }
    Ok(p)
}
fn profiles(s: &Snapshot) -> Vec<Profile> {
    s.services
        .iter()
        .filter_map(|p| {
            let name = p.name.strip_prefix(PREFIX)?;
            trusted_service(p, name).then(|| Profile {
                uuid: name.into(),
                name: name.into(),
            })
        })
        .collect()
}
fn list_with(r: &impl Runner) -> Result<Vec<Profile>, String> {
    checked(r).map(|s| profiles(&s))
}
fn discover_with(r: &impl Runner) -> Result<Discovery, String> {
    let s = checked(r)?;
    let profiles = profiles(&s);
    Ok(Discovery {
        excluded_profiles: s.services.len().saturating_sub(profiles.len()),
        profiles,
        conflicting_tunnel: s.services.iter().any(|p| p.state != "Stopped"),
    })
}
fn observe(r: &impl Runner, name: &str) -> Result<State, String> {
    if !valid_name(name) {
        return Err("Invalid dedicated tunnel name.".into());
    }
    let s = checked(r)?;
    let p = selected(&s, name)?;
    match p.state.as_str() {
        "Running" => Ok(State::Active(name.into())),
        "Stopped" => Ok(State::Disconnected),
        _ => Ok(State::Unknown),
    }
}
fn wait_for(r: &impl Runner, name: &str, wanted: bool) -> Result<State, String> {
    for _ in 0..20 {
        let state = observe(r, name)?;
        if (wanted && matches!(state, State::Active(_)))
            || (!wanted && state == State::Disconnected)
        {
            return Ok(state);
        }
        r.pause();
    }
    Err("Service transition was not confirmed.".into())
}
fn connect_with(r: &impl Runner, name: &str, verify: bool) -> Outcome {
    if !valid_name(name) {
        return outcome(State::Disconnected, "Choose a dedicated rr- profile.");
    }
    let s = match checked(r) {
        Ok(s) => s,
        Err(e) => return outcome(State::Disconnected, e),
    };
    let p = match selected(&s, name) {
        Ok(p) => p,
        Err(e) => return outcome(State::Disconnected, e),
    };
    if p.state != "Stopped"
        || s.services
            .iter()
            .any(|x| x.name != p.name && x.state != "Stopped")
    {
        return outcome(State::Disconnected,"Disconnect other WireGuard profiles in the official app first. Already active profiles are not adopted.");
    }
    if let Err(e) = r.change(name, true) {
        return outcome(
            State::Unknown,
            format!("{e} Check Windows Services; a delayed activation is possible."),
        );
    }
    match wait_for(r, name, true) {
        Ok(State::Active(n)) => {
            if verify {
                verify_with(r, name)
            } else {
                outcome(State::Active(n),"Windows reports the selected tunnel service running. No handshake or traffic is verified.")
            }
        }
        _ => outcome(
            State::Unknown,
            "Activation not confirmed. Disconnect the selected service or check Windows Services.",
        ),
    }
}
fn disconnect_with(r: &impl Runner, name: &str) -> Outcome {
    match observe(r, name) {
        Ok(State::Disconnected) => {
            return outcome(State::Disconnected, "Selected service is stopped.")
        }
        Ok(State::Active(_)) | Ok(State::Unknown) => {}
        _ => {
            return outcome(
                State::Unknown,
                "Cannot validate the selected service; use the official WireGuard or Services app.",
            )
        }
    }
    if let Err(e) = r.change(name, false) {
        return outcome(State::Unknown, e);
    }
    match wait_for(r, name, false) {
        Ok(State::Disconnected) => outcome(
            State::Disconnected,
            "Windows reports the exact tunnel service stopped.",
        ),
        _ => outcome(
            State::Unknown,
            "Disconnect not confirmed; use Windows Services.",
        ),
    }
}
fn fresh_handshake(raw: &str, now: u64) -> bool {
    let mut lines = raw.lines();
    // Exactly one peer, since a single timestamp cannot attest all peers.
    let Some(line) = lines.next() else {
        return false;
    };
    if lines.next().is_some() {
        return false;
    }
    let mut fields = line.split_whitespace();
    if fields.next().is_none() {
        return false;
    }
    let Some(ts) = fields.next().and_then(|s| s.parse::<u64>().ok()) else {
        return false;
    };
    fields.next().is_none() && ts > 0 && ts <= now && now - ts <= 180
}
fn verify_with(r: &impl Runner, name: &str) -> Outcome {
    if !matches!(observe(r, name), Ok(State::Active(_))) {
        return outcome(
            State::Unknown,
            "The selected service is not verified running.",
        );
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let proof = r.handshake(name).is_ok_and(|v| fresh_handshake(&v, now));
    match observe(r,name){
        Ok(State::Active(n)) if proof=>outcome(State::HandshakeVerified(n),"Recent kernel WireGuard handshake observed. Not a game RTT, Internet egress or privacy check."),
        Ok(State::Active(n))=>outcome(State::Active(n),"Service running, but no fresh readable handshake. Generate authorized traffic or inspect official WireGuard UI."),
        Ok(State::Disconnected)=>outcome(State::Disconnected,"Service stopped during verification."),
        _=>outcome(State::Unknown,"Windows service changed while checking."),
    }
}
pub fn discover() -> Result<Discovery, String> {
    if cfg!(target_os = "windows") {
        discover_with(&System)
    } else {
        Err("Windows only.".into())
    }
}
pub fn list() -> Result<Vec<Profile>, String> {
    if cfg!(target_os = "windows") {
        list_with(&System)
    } else {
        Err("Windows only.".into())
    }
}
pub fn connect(name: &str, verify: bool) -> Outcome {
    if cfg!(target_os = "windows") {
        connect_with(&System, name, verify)
    } else {
        outcome(State::Disconnected, "Windows only.")
    }
}
pub fn disconnect(name: &str) -> Outcome {
    if cfg!(target_os = "windows") {
        disconnect_with(&System, name)
    } else {
        outcome(State::Unknown, "Windows only.")
    }
}
pub fn verify(name: &str) -> Outcome {
    if cfg!(target_os = "windows") {
        verify_with(&System, name)
    } else {
        outcome(State::Unknown, "Windows only.")
    }
}
pub fn status(name: &str) -> Outcome {
    match if cfg!(target_os = "windows") {
        observe(&System, name)
    } else {
        Err("Windows only.".into())
    } {
        Ok(State::Active(n)) => outcome(
            State::Active(n),
            "Selected service running; traffic not checked.",
        ),
        Ok(State::Disconnected) => outcome(State::Disconnected, "Selected service stopped."),
        _ => outcome(
            State::Unknown,
            "Could not confirm selected Windows service state.",
        ),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    fn service(state: &str) -> Service {
        Service {
            name: service_name("rr-test"),
            state: state.into(),
            start_mode: "Manual".into(),
            path_name: format!(
                r#""{EXE}" /tunnelservice "C:\ProgramData\RouteRune\WireGuard\rr-test.conf""#
            ),
        }
    }
    struct Mock {
        services: RefCell<Vec<Service>>,
        ops: RefCell<Vec<bool>>,
        sig: bool,
        scripts: bool,
    }
    impl Runner for Mock {
        fn snapshot(&self) -> Result<Snapshot, String> {
            Ok(Snapshot {
                signature_valid: self.sig,
                scripts_enabled: self.scripts,
                services: self.services.borrow().clone(),
            })
        }
        fn change(&self, name: &str, start: bool) -> Result<(), String> {
            assert_eq!(name, "rr-test");
            self.ops.borrow_mut().push(start);
            self.services.borrow_mut()[0].state = if start { "Running" } else { "Stopped" }.into();
            Ok(())
        }
        fn handshake(&self, _: &str) -> Result<String, String> {
            Ok("peer 0".into())
        }
        fn pause(&self) {}
    }
    fn mock(state: &str) -> Mock {
        Mock {
            services: RefCell::new(vec![service(state)]),
            ops: RefCell::new(vec![]),
            sig: true,
            scripts: false,
        }
    }
    #[test]
    fn exact_start_stop() {
        let m = mock("Stopped");
        assert_eq!(list_with(&m).unwrap()[0].uuid, "rr-test");
        assert_eq!(
            connect_with(&m, "rr-test", false).state,
            State::Active("rr-test".into())
        );
        assert_eq!(disconnect_with(&m, "rr-test").state, State::Disconnected);
        assert_eq!(*m.ops.borrow(), vec![true, false]);
    }
    #[test]
    fn discovery_is_read_only_and_blocks_active_or_transitioning_services() {
        for state in ["Running", "Start Pending", "Stop Pending"] {
            let m = mock(state);
            let d = discover_with(&m).unwrap();
            assert!(d.conflicting_tunnel);
            assert!(!d.can_select("rr-test"));
            assert!(m.ops.borrow().is_empty());
        }
        let m = mock("Stopped");
        assert!(discover_with(&m).unwrap().can_select("rr-test"));
        m.services.borrow_mut()[0].start_mode = "Auto".into();
        let d = discover_with(&m).unwrap();
        assert!(!d.can_select("rr-test"));
        assert_eq!(d.excluded_profiles, 1);
        assert!(m.ops.borrow().is_empty());
    }
    #[test]
    fn never_start_existing_active_or_auto() {
        let m = mock("Running");
        assert_eq!(
            connect_with(&m, "rr-test", false).state,
            State::Disconnected
        );
        assert!(m.ops.borrow().is_empty());
        let m = mock("Stopped");
        m.services.borrow_mut()[0].start_mode = "Auto".into();
        assert_eq!(
            connect_with(&m, "rr-test", false).state,
            State::Disconnected
        );
        assert!(m.ops.borrow().is_empty());
    }
    #[test]
    fn reject_scripts_signature_and_path() {
        let mut m = mock("Stopped");
        m.scripts = true;
        assert!(list_with(&m).is_err());
        m.scripts = false;
        m.sig = false;
        assert!(list_with(&m).is_err());
        m.sig = true;
        m.services.borrow_mut()[0].path_name = "cmd.exe /c anything".into();
        assert!(list_with(&m).unwrap().is_empty());
        assert_eq!(
            connect_with(&m, "rr-test", false).state,
            State::Disconnected
        );
        assert!(m.ops.borrow().is_empty());
    }
    #[test]
    fn no_untrusted_names() {
        for n in [
            "rr-",
            "rr-../x",
            "rr-a b",
            "rr-a&",
            "other",
            "rr-ABC",
            "rr-aaaaaaaaaaaaa",
        ] {
            assert!(!valid_name(n));
        }
        assert!(valid_name("rr-x"));
    }
    #[test]
    fn handshake_freshness() {
        assert!(fresh_handshake("peer 100\n", 110));
        assert!(!fresh_handshake("peer 0\n", 110));
        assert!(!fresh_handshake("peer 100\n", 281));
        assert!(!fresh_handshake("peer 120\n", 110));
        assert!(!fresh_handshake("peer 100\nother 0", 110));
    }
    #[test]
    fn inactive_or_old_handshake_no_claim() {
        let m = mock("Running");
        assert_eq!(
            verify_with(&m, "rr-test").state,
            State::Active("rr-test".into())
        );
    }
}
