//! Bounded, process-memory-only diagnostics for observed local controller
//! activity. Deliberately store typed categories and counts, never raw OS
//! errors, profile names/IDs, interfaces, addresses or network contents.

use crate::{
    nm_tunnel::{Discovery, State},
    tunnel_status::{Operation, Proof},
};
use std::{collections::VecDeque, time::Instant};

pub const MAX_ACTIVITY: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scan {
    Unobserved,
    Checking,
    Available {
        manual: usize,
        excluded: usize,
        conflict: bool,
    },
    Unavailable,
}
impl Scan {
    fn from_discovery(d: &Discovery) -> Self {
        Self::Available {
            manual: d.profiles.len(),
            excluded: d.excluded_profiles,
            conflict: d.conflicting_tunnel,
        }
    }
    pub fn text(self) -> String {
        match self {
            Self::Unobserved => "No local profile inspection yet.".into(),
            Self::Checking => "Local profile inspection in progress.".into(),
            Self::Unavailable => "Local profile inspection unavailable.".into(),
            Self::Available {
                manual,
                excluded,
                conflict,
            } => format!(
                "{manual} manual-start candidate(s); {excluded} excluded; {} in {}.",
                if conflict {
                    "other active or transitioning tunnel reported"
                } else {
                    "no conflicting tunnel reported"
                },
                if cfg!(target_os = "windows") {
                    "official WireGuard service inspection"
                } else {
                    "NetworkManager VPN/WireGuard inspection"
                }
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Observation {
    Inactive,
    Active,
    TrafficVerified,
    HandshakeVerified,
    Unknown,
    InactiveRecoveryRequired,
}
impl Observation {
    fn from_state(state: &State, explicit_recovery: bool) -> Self {
        match state {
            State::Disconnected if explicit_recovery => Self::InactiveRecoveryRequired,
            State::Disconnected => Self::Inactive,
            State::Active(_) => Self::Active,
            State::TrafficVerified(_) => Self::TrafficVerified,
            State::HandshakeVerified(_) => Self::HandshakeVerified,
            State::Unknown => Self::Unknown,
        }
    }
    /// Polling does not repeat explicit verification evidence, and the same
    /// observed active state is not a new lifecycle transition.
    fn lifecycle(self) -> Self {
        match self {
            Self::TrafficVerified | Self::HandshakeVerified => Self::Active,
            other => other,
        }
    }
    pub fn text(self, operation: Operation) -> &'static str {
        match self {
            Self::Inactive if operation == Operation::Connect => {
                "Connect ended without a managed active profile."
            }
            Self::Inactive => "Selected profile reported inactive.",
            Self::Active => {
                "Selected profile reported active; no new traffic proof in this observation."
            }
            Self::TrafficVerified => "Selected profile active; bound IPv4 HTTPS check succeeded.",
            Self::HandshakeVerified => "Selected profile active; recent kernel handshake observed.",
            Self::Unknown => "Selected profile state unknown; recovery required.",
            Self::InactiveRecoveryRequired => {
                "Inactive reported; explicit disconnect recovery still required."
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceKind {
    Ipv4Https,
    KernelHandshake,
}
impl EvidenceKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ipv4Https => "bound IPv4 HTTPS",
            Self::KernelHandshake => "kernel handshake",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    None,
    Recent { kind: EvidenceKind, age: u64 },
    Historical { kind: EvidenceKind, age: u64 },
}
impl Evidence {
    /// Deliberately derive this from the actual proof and currently observed
    /// interface in memory; no private interface strings leave this function.
    pub fn from_observed(state: &State, proof: Option<&Proof>, now: Instant) -> Self {
        let Some(proof) = proof else {
            return Self::None;
        };
        let device = match state {
            State::Active(dev) | State::TrafficVerified(dev) | State::HandshakeVerified(dev) => {
                dev.as_str()
            }
            _ => return Self::None,
        };
        if proof.interface != device {
            return Self::None;
        }
        let Some(age) = now.checked_duration_since(proof.at) else {
            return Self::None;
        };
        let kind = if proof.handshake {
            EvidenceKind::KernelHandshake
        } else {
            EvidenceKind::Ipv4Https
        };
        if proof.recent(device, now) {
            Self::Recent {
                kind,
                age: age.as_secs(),
            }
        } else {
            Self::Historical {
                kind,
                age: age.as_secs(),
            }
        }
    }
    pub fn text(self) -> String {
        match self {
            Self::None => "No current verification evidence.".into(),
            Self::Recent { kind, age } => format!(
                "Last successful {} check {age}s ago; point-in-time evidence only.",
                kind.label()
            ),
            Self::Historical { kind, age } => format!(
                "Historical {} check {age}s ago; evidence expired.",
                kind.label()
            ),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    ScanStarted,
    ScanFinished(Scan),
    Requested(Operation),
    Observed(Operation, Observation),
    EvidenceExpired(EvidenceKind),
    EvidenceCleared,
}
impl ActivityKind {
    pub fn text(self) -> String {
        match self {
            Self::ScanStarted => "Read-only local profile inspection started.".into(),
            Self::ScanFinished(scan) => scan.text(),
            Self::Requested(Operation::Connect) => "Explicit activation requested.".into(),
            Self::Requested(Operation::Disconnect) => {
                "Explicit deactivation / recovery requested.".into()
            }
            Self::Requested(Operation::Verify) => "Explicit verification requested.".into(),
            Self::Requested(Operation::Poll) => "Local status check requested.".into(),
            Self::Observed(operation, outcome) => format!(
                "{}: {}",
                operation_label(operation),
                outcome.text(operation)
            ),
            Self::EvidenceExpired(kind) => format!("Previous {} evidence expired.", kind.label()),
            Self::EvidenceCleared => {
                "Previous verification evidence cleared or no longer applicable.".into()
            }
        }
    }
}

fn operation_label(op: Operation) -> &'static str {
    match op {
        Operation::Connect => "Activation observation",
        Operation::Disconnect => "Deactivation observation",
        Operation::Verify => "Verification observation",
        Operation::Poll => "Local status observation",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Activity {
    pub elapsed_seconds: u64,
    pub kind: ActivityKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Readiness {
    pub managed: bool,
    pub selected: bool,
    pub consent: bool,
    pub connect_enabled: bool,
    pub operation: Option<Operation>,
    pub evidence: Evidence,
}
impl Readiness {
    pub fn selection_text(&self) -> &'static str {
        if self.managed {
            "Selection retained for the managed session."
        } else if self.selected {
            "Selected profile was listed as a manual-start candidate at the last inspection."
        } else {
            "No eligible selected candidate."
        }
    }
    pub fn consent_text(&self) -> &'static str {
        if self.consent {
            "Current authorization checkbox confirmed."
        } else {
            "Current authorization checkbox not confirmed."
        }
    }
    pub fn control_text(&self) -> String {
        if let Some(operation) = self.operation {
            return format!(
                "{} pending; last observation is historical until it completes.",
                match operation {
                    Operation::Connect => "Activation",
                    Operation::Disconnect => "Deactivation",
                    Operation::Verify => "Verification",
                    Operation::Poll => "Status observation",
                }
            );
        }
        if self.managed {
            "RouteRune retains selected-profile control or unresolved recovery.".into()
        } else if self.connect_enabled {
            "Connect currently available; OS authorization and activation still need to succeed."
                .into()
        } else {
            "Connect currently unavailable.".into()
        }
    }
}

pub struct Diagnostics {
    started: Instant,
    events: VecDeque<Activity>,
    scan: Scan,
    scan_elapsed: Option<u64>,
    scan_observed_at: Option<Instant>,
    last_observed: Option<(Operation, Observation, u64)>,
    previous_poll_state: Option<Observation>,
    previous_evidence: Evidence,
}
impl Default for Diagnostics {
    fn default() -> Self {
        Self::at(Instant::now())
    }
}
impl Diagnostics {
    fn at(started: Instant) -> Self {
        Self {
            started,
            events: VecDeque::new(),
            scan: Scan::Unobserved,
            scan_elapsed: None,
            scan_observed_at: None,
            last_observed: None,
            previous_poll_state: None,
            previous_evidence: Evidence::None,
        }
    }
    fn elapsed(&self, now: Instant) -> u64 {
        now.saturating_duration_since(self.started).as_secs()
    }
    fn push(&mut self, kind: ActivityKind, now: Instant) {
        if self.events.len() == MAX_ACTIVITY {
            self.events.pop_front();
        }
        self.events.push_back(Activity {
            elapsed_seconds: self.elapsed(now),
            kind,
        });
    }
    pub fn begin_scan(&mut self, now: Instant) {
        self.scan = Scan::Checking;
        self.scan_elapsed = None;
        self.scan_observed_at = None;
        self.push(ActivityKind::ScanStarted, now);
    }
    pub fn finished_scan(&mut self, discovery: Option<&Discovery>, now: Instant) {
        self.scan = discovery.map_or(Scan::Unavailable, Scan::from_discovery);
        self.scan_elapsed = Some(self.elapsed(now));
        self.scan_observed_at = Some(now);
        self.push(ActivityKind::ScanFinished(self.scan), now);
    }
    /// Conservative recent local observation, not a guarantee that external
    /// OS state has remained unchanged since the read-only inspection.
    pub fn recent_non_conflicting_scan(&self, now: Instant, max_age_seconds: u64) -> bool {
        matches!(
            self.scan,
            Scan::Available {
                conflict: false,
                ..
            }
        ) && self
            .scan_observed_at
            .and_then(|at| now.checked_duration_since(at))
            .is_some_and(|age| age <= std::time::Duration::from_secs(max_age_seconds))
    }
    pub fn requested(&mut self, operation: Operation, now: Instant) {
        if operation != Operation::Poll {
            self.push(ActivityKind::Requested(operation), now);
        }
    }
    pub fn observed(
        &mut self,
        operation: Operation,
        state: &State,
        explicit_recovery: bool,
        now: Instant,
    ) {
        let observation = Observation::from_state(state, explicit_recovery);
        self.last_observed = Some((operation, observation, self.elapsed(now)));
        let lifecycle = observation.lifecycle();
        if operation != Operation::Poll || self.previous_poll_state != Some(lifecycle) {
            self.push(ActivityKind::Observed(operation, observation), now);
        }
        self.previous_poll_state = Some(lifecycle);
    }
    pub fn evidence(&mut self, current: Evidence, now: Instant) {
        match (self.previous_evidence, current) {
            (Evidence::Recent { kind: previous, .. }, Evidence::Historical { kind, .. })
                if previous == kind =>
            {
                self.push(ActivityKind::EvidenceExpired(kind), now)
            }
            (Evidence::Recent { .. } | Evidence::Historical { .. }, Evidence::None) => {
                self.push(ActivityKind::EvidenceCleared, now)
            }
            _ => {}
        }
        self.previous_evidence = current;
    }
    pub fn events(&self) -> impl DoubleEndedIterator<Item = &Activity> {
        self.events.iter()
    }
    pub fn clear_activity(&mut self) {
        self.events.clear();
    }
    pub fn scan_text(&self, managed: bool, now: Instant) -> String {
        let time = self
            .scan_elapsed
            .map(|seconds| {
                format!(
                    " ({}s ago{})",
                    self.elapsed(now).saturating_sub(seconds),
                    if managed {
                        "; before managed session"
                    } else {
                        ""
                    }
                )
            })
            .unwrap_or_default();
        format!("{}{}", self.scan.text(), time)
    }
    pub fn observation_text(&self, now: Instant) -> String {
        match self.last_observed {
            Some((op, outcome, seconds)) => format!(
                "{} ({}s ago).",
                outcome.text(op).trim_end_matches('.'),
                self.elapsed(now).saturating_sub(seconds)
            ),
            None => "No selected-profile operation has been observed.".into(),
        }
    }
    /// Explicit caller-controlled report. No arbitrary user/system text is
    /// accepted here; all strings come from fixed categories.
    pub fn redacted_report(&self, readiness: Readiness, now: Instant) -> String {
        let platform = if cfg!(target_os = "windows") {
            "Windows local WireGuard controller"
        } else {
            "Linux local NetworkManager controller"
        };
        let mut report = format!(
            "RouteRune · redacted connection diagnostics\n{platform}\nMemory-only observed categories and relative times. No profile identifiers, interface names, addresses, raw OS messages, credentials or traffic contents. Not evidence of gameplay performance.\n\nInspection: {}\nSelection: {}\nConsent: {}\nControl: {}\nLast observation: {}\nVerification: {}\nOS permission is not pre-tested by this panel.\n\nRecent lifecycle activity (relative to app start):\n",
            self.scan_text(readiness.managed, now), readiness.selection_text(), readiness.consent_text(), readiness.control_text(), self.observation_text(now), readiness.evidence.text()
        );
        if self.events.is_empty() {
            report.push_str("No retained activity.\n");
        }
        for entry in self.events() {
            report.push_str(&format!(
                "+{}s · {}\n",
                entry.elapsed_seconds,
                entry.kind.text()
            ));
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nm_tunnel::Profile;
    use std::time::Duration;

    fn ready() -> Readiness {
        Readiness {
            managed: false,
            selected: true,
            consent: true,
            connect_enabled: true,
            operation: None,
            evidence: Evidence::None,
        }
    }

    #[test]
    fn discovery_and_report_never_retain_private_fields_or_claim_activation() {
        let at = Instant::now();
        let mut d = Diagnostics::at(at);
        let private = Discovery {
            profiles: vec![Profile {
                uuid: "decoy-private-uuid".into(),
                name: "Private profile 10.99.77.12".into(),
            }],
            excluded_profiles: 2,
            conflicting_tunnel: false,
        };
        d.begin_scan(at);
        d.finished_scan(Some(&private), at + Duration::from_secs(1));
        let report = d.redacted_report(ready(), at + Duration::from_secs(4));
        assert!(report.contains("1 manual-start candidate(s); 2 excluded"));
        assert!(report.contains("3s ago"));
        assert!(report.contains("OS authorization and activation still need to succeed"));
        assert!(report.contains("No selected-profile operation has been observed."));
        assert!(!report.contains("decoy-private-uuid"));
        assert!(!report.contains("10.99.77.12"));
        assert!(!report.contains("Private profile"));
        assert!(!report.contains("Selected profile reported active"));
        d.begin_scan(at + Duration::from_secs(5));
        assert!(d
            .scan_text(false, at + Duration::from_secs(5))
            .contains("in progress"));
        d.finished_scan(None, at + Duration::from_secs(6));
        assert!(d
            .scan_text(false, at + Duration::from_secs(7))
            .contains("unavailable"));
    }

    #[test]
    fn stable_polls_do_not_flood_and_observation_age_updates() {
        let at = Instant::now();
        let mut d = Diagnostics::at(at);
        d.requested(Operation::Connect, at);
        d.observed(
            Operation::Connect,
            &State::Active("secret-interface".into()),
            false,
            at,
        );
        for i in 1..=100 {
            let now = at + Duration::from_secs(i * 5);
            d.requested(Operation::Poll, now);
            d.observed(
                Operation::Poll,
                &State::Active("secret-interface".into()),
                false,
                now,
            );
        }
        assert_eq!(d.events().count(), 2);
        let now = at + Duration::from_secs(503);
        assert!(d.observation_text(now).contains("3s ago"));
        assert!(!d.redacted_report(ready(), now).contains("secret-interface"));
        d.observed(Operation::Poll, &State::Unknown, false, now);
        d.observed(Operation::Poll, &State::Unknown, false, now);
        assert_eq!(d.events().count(), 3);
    }

    #[test]
    fn inactive_uncertain_requires_explicit_recovery_and_is_deduplicated() {
        let at = Instant::now();
        let mut d = Diagnostics::at(at);
        d.observed(Operation::Connect, &State::Unknown, false, at);
        d.observed(Operation::Poll, &State::Disconnected, true, at);
        d.observed(Operation::Poll, &State::Disconnected, true, at);
        assert_eq!(d.events().count(), 2);
        assert!(d
            .observation_text(at)
            .contains("explicit disconnect recovery still required"));
        d.requested(Operation::Disconnect, at);
        d.observed(Operation::Disconnect, &State::Disconnected, false, at);
        assert!(d.observation_text(at).contains("reported inactive"));
        assert!(!d.observation_text(at).contains("still required"));
        d.observed(Operation::Connect, &State::Disconnected, false, at);
        assert!(d
            .observation_text(at)
            .contains("without a managed active profile"));
    }

    #[test]
    fn evidence_is_point_in_time_expires_once_and_is_not_transferred() {
        let at = Instant::now();
        let mut d = Diagnostics::at(at);
        let state = State::Active("wg-private".into());
        let proof = Proof {
            interface: "wg-private".into(),
            at,
            handshake: false,
        };
        let observed = Evidence::from_observed(&state, Some(&proof), at + Duration::from_secs(60));
        assert_eq!(
            observed,
            Evidence::Recent {
                kind: EvidenceKind::Ipv4Https,
                age: 60
            }
        );
        d.evidence(observed, at + Duration::from_secs(60));
        for seconds in [61, 62, 70] {
            let now = at + Duration::from_secs(seconds);
            d.evidence(Evidence::from_observed(&state, Some(&proof), now), now);
        }
        assert_eq!(d.events().count(), 1);
        assert!(matches!(
            d.events().next().unwrap().kind,
            ActivityKind::EvidenceExpired(EvidenceKind::Ipv4Https)
        ));
        let changed = State::Active("another-private-device".into());
        let no_proof =
            Evidence::from_observed(&changed, Some(&proof), at + Duration::from_secs(71));
        assert_eq!(no_proof, Evidence::None);
        d.evidence(no_proof, at + Duration::from_secs(71));
        d.evidence(no_proof, at + Duration::from_secs(72));
        assert_eq!(d.events().count(), 2);
        let handshake = Proof {
            interface: "new".into(),
            at,
            handshake: true,
        };
        assert_eq!(
            Evidence::from_observed(
                &State::Active("new".into()),
                Some(&handshake),
                at + Duration::from_secs(181)
            ),
            Evidence::Historical {
                kind: EvidenceKind::KernelHandshake,
                age: 181
            }
        );
    }

    #[test]
    fn memory_activity_is_bounded_clear_preserves_observed_facts() {
        let at = Instant::now();
        let mut d = Diagnostics::at(at);
        d.finished_scan(
            Some(&Discovery {
                profiles: vec![],
                excluded_profiles: 1,
                conflicting_tunnel: true,
            }),
            at,
        );
        for i in 1..=40 {
            d.requested(Operation::Verify, at + Duration::from_secs(i));
        }
        assert_eq!(d.events().count(), MAX_ACTIVITY);
        assert_eq!(d.events().next().unwrap().elapsed_seconds, 17);
        d.clear_activity();
        assert_eq!(d.events().count(), 0);
        assert!(d
            .scan_text(true, at + Duration::from_secs(45))
            .contains("before managed session"));
        assert!(d
            .scan_text(true, at + Duration::from_secs(45))
            .contains("other active or transitioning tunnel reported"));
        assert!(d
            .redacted_report(ready(), at)
            .contains("No retained activity."));
    }
}
