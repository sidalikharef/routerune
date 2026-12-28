use serde::Deserialize;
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
#[derive(Debug, Clone, Deserialize)]
pub struct Plan {
    pub version: u32,
    pub action: String,
    pub status: String,
    pub connected: bool,
    pub changes_applied: bool,
    pub namespace: String,
    pub interface: String,
    pub steps: Vec<serde_json::Value>,
}
pub fn valid_relay_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 10
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}
pub fn parse_plan(bytes: &[u8], action: Action) -> Result<Plan, String> {
    let plan: Plan = serde_json::from_slice(bytes)
        .map_err(|_| "Helper output did not match the planning contract.".to_string())?;
    if plan.version != 1
        || plan.action != action.name()
        || plan.status != "planned"
        || plan.connected
        || plan.changes_applied
    {
        return Err("Unexpected helper output; no connection state can be verified.".into());
    }
    Ok(plan)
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
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout
            .by_ref()
            .take(65537)
            .read_to_end(&mut bytes)
            .map(|_| bytes)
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
    let bytes = reader
        .join()
        .map_err(|_| "Could not read plan.")?
        .map_err(|_| "Could not read plan.")?;
    if bytes.len() > 65536 {
        return Err("Plan exceeded the safe output limit.".into());
    }
    parse_plan(&bytes, action)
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
        let json=br#"{"version":1,"action":"connect","status":"planned","connected":false,"changes_applied":false,"namespace":"rr-r1","interface":"rrwgr1","steps":[{}]}"#;
        assert!(parse_plan(json, Action::Connect).is_ok());
        assert!(parse_plan(json, Action::Disconnect).is_err());
        let changed =
            String::from_utf8_lossy(json).replace("\"connected\":false", "\"connected\":true");
        assert!(parse_plan(changed.as_bytes(), Action::Connect).is_err());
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
