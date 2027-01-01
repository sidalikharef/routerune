pub mod build_identity;
pub mod comparison_csv;
pub mod connection_diagnostics;
pub mod display_preference;
mod dry_run_plan;
pub mod helper_review;
pub mod instance_guard;
pub use dry_run_plan::{parse_plan, Plan, PlanStep};
pub mod latency_journal;
pub mod manual_capture;
pub mod nm_tunnel;
pub mod ping_compare;
pub mod relay_workspace;
pub mod route_report;
pub mod support_snapshot;
pub mod tunnel_status;
pub mod win_tunnel;
use std::{
    io::Read,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};
use wait_timeout::ChildExt;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Connect,
    Disconnect,
}
impl Action {
    pub fn name(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::Disconnect => "disconnect",
        }
    }
}
pub fn valid_relay_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 10
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}
pub fn preview(
    helper: &Path,
    action: Action,
    id: &str,
    config: Option<&Path>,
) -> Result<Plan, String> {
    if !cfg!(target_os = "linux") {
        return Err("Connection helper is not available on this OS.".into());
    }
    if !valid_relay_id(id) {
        return Err("Relay ID: 1–10 lowercase ASCII letters or numbers.".into());
    }
    let mut cmd = Command::new(helper);
    cmd.arg(action.name())
        .args(["--id", id, "--dry-run", "--json"]);
    if action == Action::Connect {
        let config = config
            .filter(|p| p.is_file())
            .ok_or("Select an existing operator configuration file.")?;
        cmd.arg("--config").arg(config);
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "Local RouteRune helper could not be started.".to_string())?;
    let mut stdout = child.stdout.take().ok_or("Could not read helper output.")?;
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout
            .by_ref()
            .take((dry_run_plan::MAX_PLAN_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map(|_| bytes);
        let _ = tx.send(result);
    });
    let status = match child.wait_timeout(Duration::from_secs(10)) {
        Ok(Some(status)) => status,
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Helper preview timed out or failed.".into());
        }
    };
    if !status.success() {
        return Err("Helper rejected the dry-run request.".into());
    }
    let bytes = rx
        .recv_timeout(Duration::from_secs(2))
        .map_err(|_| "Helper output stream did not finish.")?
        .map_err(|_| "Could not read plan.")?;
    let plan = parse_plan(&bytes, action)?;
    if !plan.matches_id(id) {
        return Err("Helper plan does not match the selected relay identity.".into());
    }
    Ok(plan)
}
pub fn subscription_url(raw: &str) -> Result<String, String> {
    let url = url::Url::parse(raw).map_err(|_| "Release service is not configured.")?;
    if url.scheme() != "https"
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() != "/"
    {
        return Err("Configure a trusted HTTPS release-service origin.".into());
    }
    url.join("subscribe")
        .map(|u| u.to_string())
        .map_err(|_| "Invalid release service.".into())
}
pub fn valid_email(email: &str) -> bool {
    let email = email.trim();
    email.len() <= 254
        && !email.is_empty()
        && email.bytes().all(|b| b.is_ascii_graphic())
        && email.split_once('@').is_some_and(|(a, b)| {
            !a.is_empty()
                && a.len() <= 64
                && !b.contains('@')
                && b.contains('.')
                && !b.ends_with('.')
        })
}
pub fn subscribe(origin: &str, email: &str, consent: bool) -> Result<(), String> {
    if !consent || !valid_email(email) {
        return Err("Enter a valid email and opt in explicitly.".into());
    }
    let target = subscription_url(origin)?;
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(15))
        .build();
    match agent
        .post(&target)
        .send_json(serde_json::json!({"email":email.trim(),"consent":true}))
    {
        Ok(response) if response.status() == 202 => Ok(()),
        _ => Err("Release service did not accept the request. No enrollment confirmed.".into()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn id_validation() {
        for x in ["r1", "relay12345"] {
            assert!(valid_relay_id(x));
        }
        for x in ["", "A", "../x", "a_b", "abcdefghijk", "é"] {
            assert!(!valid_relay_id(x));
        }
    }
    #[test]
    fn never_accept_false_connected_state() {
        let json = dry_run_plan::fixture_json(Action::Connect, "r1", false);
        assert!(parse_plan(json.as_bytes(), Action::Connect).is_ok());
        assert!(parse_plan(json.as_bytes(), Action::Disconnect).is_err());
        let changed = json.replace("\"connected\":false", "\"connected\":true");
        assert!(parse_plan(changed.as_bytes(), Action::Connect).is_err());
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn helper_preview_uses_only_dry_run_and_checks_relay_identity() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!(
            "routerune-preview-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&dir).unwrap();
        let cfg = dir.join("fixture.conf");
        std::fs::write(&cfg, "synthetic config only").unwrap();
        let helper = dir.join("fake-helper");
        let script = format!(
            r#"#!/bin/sh
[ "$1" = connect ] && [ "$2" = --id ] && [ "$3" = r1 ] && [ "$4" = --dry-run ] && [ "$5" = --json ] && [ "$6" = --config ] && [ "$#" = 7 ] || exit 1
printf '%s\n' '{}'
"#,
            dry_run_plan::fixture_json(Action::Connect, "r1", false)
        );
        std::fs::write(&helper, &script).unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(preview(&helper, Action::Connect, "r1", Some(&cfg)).is_ok());
        std::fs::write(
            &helper,
            script
                .replace("rr-r1", "rr-other")
                .replace("rrwgr1", "rrwgother"),
        )
        .unwrap();
        assert!(preview(&helper, Action::Connect, "r1", Some(&cfg))
            .unwrap_err()
            .contains("identity"));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn subscription_requires_consent_and_https() {
        assert!(subscribe("https://example.org", "a@example.org", false).is_err());
        assert_eq!(
            subscription_url("https://example.org").unwrap(),
            "https://example.org/subscribe"
        );
        for bad in [
            "http://example.org",
            "https://x:y@example.org",
            "https://example.org/foo",
            "https://example.org?q=1",
        ] {
            assert!(subscription_url(bad).is_err());
        }
    }
}
