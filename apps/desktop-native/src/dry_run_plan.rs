//! Strict version-1 preview-only helper response. No operation here executes
//! a step; generic labels are fixed and never include a local ID or config.
use crate::{valid_relay_id, Action};
use serde::{Deserialize, Serialize};
use std::fmt;

pub const MAX_PLAN_BYTES: usize = 65536;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum PlanStep {
    ReserveOwnedIdentity,
    CreateNamespace,
    CreateWireGuardLink,
    MoveLinkIntoNamespace,
    ConfigureWireGuard,
    BringLoopbackUp,
    ConfigureAddresses,
    ConfigureMtu,
    BringLinkUp,
    InstallNamespaceRoutes,
    VerifyNamespaceIsolation,
    MarkReady,
    AssertOwnedIdentity,
    StopOwnedProcesses,
    DeleteOwnedLink,
    DeleteOwnedNamespace,
    ReleaseOwnership,
}
impl PlanStep {
    pub fn label(self) -> &'static str {
        match self {
            Self::ReserveOwnedIdentity => "Reserve a dedicated local identity",
            Self::CreateNamespace => "Create an isolated network namespace",
            Self::CreateWireGuardLink => "Create a dedicated WireGuard interface",
            Self::MoveLinkIntoNamespace => "Place the dedicated interface in its namespace",
            Self::ConfigureWireGuard => "Configure WireGuard inside the planned namespace",
            Self::BringLoopbackUp => "Prepare namespace loopback",
            Self::ConfigureAddresses => "Configure namespace addresses",
            Self::ConfigureMtu => "Configure optional interface MTU",
            Self::BringLinkUp => "Bring the dedicated interface up",
            Self::InstallNamespaceRoutes => "Install namespace-only routes",
            Self::VerifyNamespaceIsolation => "Check intended namespace isolation",
            Self::MarkReady => "Mark namespace prepared (not connected)",
            Self::AssertOwnedIdentity => "Verify dedicated resource ownership",
            Self::StopOwnedProcesses => "Stop only owned namespace processes",
            Self::DeleteOwnedLink => "Remove only the owned interface",
            Self::DeleteOwnedNamespace => "Remove only the owned namespace",
            Self::ReleaseOwnership => "Release the managed identity",
        }
    }
}
use PlanStep::*;

const CONNECT_STEPS: [PlanStep; 11] = [
    ReserveOwnedIdentity,
    CreateNamespace,
    CreateWireGuardLink,
    MoveLinkIntoNamespace,
    ConfigureWireGuard,
    BringLoopbackUp,
    ConfigureAddresses,
    BringLinkUp,
    InstallNamespaceRoutes,
    VerifyNamespaceIsolation,
    MarkReady,
];
const CONNECT_WITH_MTU: [PlanStep; 12] = [
    ReserveOwnedIdentity,
    CreateNamespace,
    CreateWireGuardLink,
    MoveLinkIntoNamespace,
    ConfigureWireGuard,
    BringLoopbackUp,
    ConfigureAddresses,
    ConfigureMtu,
    BringLinkUp,
    InstallNamespaceRoutes,
    VerifyNamespaceIsolation,
    MarkReady,
];
const DISCONNECT_STEPS: [PlanStep; 5] = [
    AssertOwnedIdentity,
    StopOwnedProcesses,
    DeleteOwnedLink,
    DeleteOwnedNamespace,
    ReleaseOwnership,
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WirePlan {
    version: u32,
    action: String,
    status: String,
    connected: bool,
    changes_applied: bool,
    namespace: String,
    interface: String,
    steps: Vec<PlanStep>,
}

/// Only a successfully parsed, complete version-1 plan can create this type.
#[derive(Clone)]
pub struct Plan {
    action: Action,
    id: String,
    steps: Vec<PlanStep>,
}
impl fmt::Debug for Plan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Plan")
            .field("action", &self.action)
            .field("steps", &self.steps)
            .finish_non_exhaustive()
    }
}
impl Plan {
    pub fn action(&self) -> Action {
        self.action
    }
    pub fn steps(&self) -> &[PlanStep] {
        &self.steps
    }
    pub(crate) fn matches_id(&self, id: &str) -> bool {
        self.id == id
    }
    /// Check the in-flight UI request without exposing the local identifier.
    pub fn matches_selection(&self, action: Action, id: &str) -> bool {
        self.action == action && self.matches_id(id)
    }
    pub fn redacted_json(&self) -> Result<String, &'static str> {
        #[derive(Serialize)]
        struct Report<'a> {
            schema_version: u32,
            report_kind: &'static str,
            helper_contract_version: u32,
            action: &'static str,
            status: &'static str,
            connected: bool,
            changes_applied: bool,
            scope: &'static str,
            planned_steps: &'a [PlanStep],
        }
        serde_json::to_string_pretty(&Report {
            schema_version: 1,
            report_kind: "routerune_redacted_dry_run_plan",
            helper_contract_version: 1,
            action: self.action.name(),
            status: "planned",
            connected: false,
            changes_applied: false,
            scope: "Dry-run intentions only; no steps executed, connection, handshake, egress or performance verified. No local identifiers or configuration values.",
            planned_steps: &self.steps,
        }).map_err(|_| "Could not create redacted plan.")
    }
}
pub fn parse_plan(bytes: &[u8], action: Action) -> Result<Plan, String> {
    if bytes.len() > MAX_PLAN_BYTES {
        return Err("Plan exceeded the safe output limit.".into());
    }
    let plan: WirePlan = serde_json::from_slice(bytes)
        .map_err(|_| "Helper output did not match the planning contract.".to_string())?;
    if plan.version != 1
        || plan.action != action.name()
        || plan.status != "planned"
        || plan.connected
        || plan.changes_applied
    {
        return Err("Unexpected helper output; no connection state can be verified.".into());
    }
    let id = plan
        .namespace
        .strip_prefix("rr-")
        .filter(|id| valid_relay_id(id) && plan.interface == format!("rrwg{id}"))
        .ok_or("Helper plan identity did not match the planning contract.")?;
    let valid_sequence = match action {
        Action::Connect => plan.steps == CONNECT_STEPS || plan.steps == CONNECT_WITH_MTU,
        Action::Disconnect => plan.steps == DISCONNECT_STEPS,
    };
    if !valid_sequence {
        return Err("Helper plan steps did not match the expected version-1 sequence.".into());
    }
    Ok(Plan {
        action,
        id: id.into(),
        steps: plan.steps,
    })
}

#[cfg(test)]
pub(crate) fn fixture_json(action: Action, id: &str, mtu: bool) -> String {
    let steps: &[PlanStep] = match (action, mtu) {
        (Action::Connect, false) => &CONNECT_STEPS,
        (Action::Connect, true) => &CONNECT_WITH_MTU,
        (Action::Disconnect, _) => &DISCONNECT_STEPS,
    };
    serde_json::json!({"version":1,"action":action.name(),"status":"planned","connected":false,"changes_applied":false,"namespace":format!("rr-{id}"),"interface":format!("rrwg{id}"),"steps":steps}).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_complete_connect_disconnect_and_optional_mtu() {
        for (action, mtu, count) in [
            (Action::Connect, false, 11),
            (Action::Connect, true, 12),
            (Action::Disconnect, false, 5),
        ] {
            let raw = fixture_json(action, "private123", mtu);
            let plan = parse_plan(raw.as_bytes(), action).unwrap();
            assert_eq!(plan.steps().len(), count);
            assert_eq!(plan.action(), action);
            assert!(plan.matches_id("private123") && !plan.matches_id("wrong"));
            let redacted = plan.redacted_json().unwrap();
            assert!(
                !redacted.contains("private123") && !format!("{plan:?}").contains("private123")
            );
            let report: serde_json::Value = serde_json::from_str(&redacted).unwrap();
            assert_eq!(report["connected"], false);
            assert_eq!(report["changes_applied"], false);
            assert_eq!(report["planned_steps"].as_array().unwrap().len(), count);
            assert!(report.get("namespace").is_none() && report.get("interface").is_none());
        }
    }

    #[test]
    fn rejects_unknown_extra_missing_reordered_duplicate_and_private_fields() {
        let original: serde_json::Value =
            serde_json::from_str(&fixture_json(Action::Connect, "r1", true)).unwrap();
        let mut bad = Vec::new();
        let mutate_steps = |f: fn(&mut Vec<serde_json::Value>)| {
            let mut v = original.clone();
            f(v["steps"].as_array_mut().unwrap());
            v
        };
        bad.push(mutate_steps(|steps| {
            steps.pop();
        }));
        bad.push(mutate_steps(|steps| {
            steps.push(serde_json::json!("MarkReady"));
        }));
        bad.push(mutate_steps(|steps| steps.swap(0, 1)));
        bad.push(mutate_steps(|steps| {
            steps[0] = serde_json::json!("private-unknown-step");
        }));
        bad.push(mutate_steps(|steps| {
            steps[0] = serde_json::json!({"cmd":"private-command"});
        }));
        for (field, value) in [
            ("version", serde_json::json!(2)),
            ("action", serde_json::json!("disconnect")),
            ("status", serde_json::json!("namespace_ready")),
            ("connected", serde_json::json!(true)),
            ("changes_applied", serde_json::json!(true)),
            ("interface", serde_json::json!("rrwgwrong")),
            ("namespace", serde_json::json!("rr-private/path")),
            ("unknown", serde_json::json!("private-unknown-value")),
        ] {
            let mut v = original.clone();
            v[field] = value;
            bad.push(v);
        }
        let mut missing = original.clone();
        missing.as_object_mut().unwrap().remove("changes_applied");
        bad.push(missing);
        for v in bad {
            let error = parse_plan(v.to_string().as_bytes(), Action::Connect).unwrap_err();
            assert!(!error.contains("private-"));
        }
        let duplicate = format!("{{\"version\":1,{}", &original.to_string()[1..]);
        assert!(parse_plan(duplicate.as_bytes(), Action::Connect).is_err());
        assert!(parse_plan(&vec![b' '; MAX_PLAN_BYTES + 1], Action::Connect).is_err());
        assert!(parse_plan(
            fixture_json(Action::Disconnect, "r1", false).as_bytes(),
            Action::Connect
        )
        .is_err());
    }
}
