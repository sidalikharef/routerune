//! User-facing evidence and recovery presentation independent of the native UI.
use crate::nm_tunnel::{Discovery, State};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    Connect,
    Disconnect,
    Verify,
    Poll,
}

#[derive(Debug)]
pub struct Proof {
    pub interface: String,
    pub at: Instant,
    pub handshake: bool,
}

impl Proof {
    /// A point-in-time check remains historical. Do not show it as recent
    /// indefinitely or transfer evidence to another interface.
    pub fn recent(&self, interface: &str, now: Instant) -> bool {
        let max_age = if self.handshake { 180 } else { 60 };
        self.interface == interface
            && now
                .checked_duration_since(self.at)
                .is_some_and(|age| age <= Duration::from_secs(max_age))
    }
}

/// Prioritized observed Connect eligibility, not a system authorization or
/// activation result. The same evaluator drives the control and explanation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectReadiness {
    Managed,
    Busy,
    InspectionUnavailable,
    ConflictingTunnel,
    NoEligibleProfile,
    ProfileSetupRequired,
    StaleInspection,
    SelectProfile,
    SelectionUnavailable,
    Authorize,
    Ready,
}
impl ConnectReadiness {
    pub fn enabled(self) -> bool {
        self == Self::Ready
    }
    pub fn code(self) -> &'static str {
        match self {
            Self::Managed => "managed_session_or_recovery",
            Self::Busy => "operation_pending",
            Self::InspectionUnavailable => "inspection_unavailable",
            Self::ConflictingTunnel => "conflicting_tunnel",
            Self::NoEligibleProfile => "no_eligible_profile",
            Self::ProfileSetupRequired => "profile_setup_required",
            Self::StaleInspection => "inspection_expired",
            Self::SelectProfile => "select_profile",
            Self::SelectionUnavailable => "selected_profile_unavailable",
            Self::Authorize => "authorization_required",
            Self::Ready => "ready_to_request",
        }
    }
    pub fn guidance(self) -> &'static str {
        match self {
            Self::Managed => "Use Disconnect to finish the managed profile or confirm recovery first.",
            Self::Busy => "Wait for the current local operation to finish.",
            Self::InspectionUnavailable => "Refresh the local profile inspection.",
            Self::ConflictingTunnel => "Stop the other VPN or transitioning tunnel in system settings, then Refresh.",
            Self::NoEligibleProfile => "Prepare your own eligible manual-start WireGuard profile, then Refresh.",
            Self::ProfileSetupRequired => "Review the excluded profiles and local setup instructions, then Refresh.",
            Self::StaleInspection => "Refresh the expired local inspection and authorize again.",
            Self::SelectProfile => "Choose an eligible local profile above.",
            Self::SelectionUnavailable => "Choose an eligible profile from the current inspection.",
            Self::Authorize => "Confirm that you authorize this profile and accept system-wide routing changes.",
            Self::Ready => "Ready to request connection; OS authorization and activation still need to succeed.",
        }
    }
}

pub fn connect_readiness(
    discovery: Option<&Discovery>,
    chosen: Option<&str>,
    consent: bool,
    busy: bool,
    managed: bool,
    fresh: bool,
) -> ConnectReadiness {
    use ConnectReadiness::*;
    if managed {
        return Managed;
    }
    if busy {
        return Busy;
    }
    let Some(discovery) = discovery else {
        return InspectionUnavailable;
    };
    if discovery.conflicting_tunnel {
        return ConflictingTunnel;
    }
    if discovery.profiles.is_empty() {
        return if discovery.excluded_profiles > 0 {
            ProfileSetupRequired
        } else {
            NoEligibleProfile
        };
    }
    if !fresh {
        return StaleInspection;
    }
    let Some(chosen) = chosen else {
        return SelectProfile;
    };
    if !discovery.can_select(chosen) {
        return SelectionUnavailable;
    }
    if !consent {
        return Authorize;
    }
    Ready
}

/// Compatibility predicate for callers without a preflight clock. Native
/// callers additionally pass the actual bounded inspection freshness.
pub fn can_connect(
    discovery: Option<&Discovery>,
    chosen: Option<&str>,
    consent: bool,
    busy: bool,
    managed: bool,
) -> bool {
    connect_readiness(discovery, chosen, consent, busy, managed, true).enabled()
}

/// Polling cannot silently release uncertain ownership, as delayed activation
/// or a failed service transition may not be resolved yet.
pub fn needs_explicit_recovery(current: &State, observed: &State, action: Operation) -> bool {
    *current == State::Unknown
        && *observed == State::Disconnected
        && action != Operation::Disconnect
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nm_tunnel::Profile;

    #[test]
    fn readiness_requires_discovery_and_explicit_consent() {
        let mut d = Discovery {
            profiles: vec![Profile {
                uuid: "test".into(),
                name: "Test".into(),
            }],
            conflicting_tunnel: false,
            excluded_profiles: 0,
        };
        assert!(can_connect(Some(&d), Some("test"), true, false, false));
        assert!(!can_connect(None, Some("test"), true, false, false));
        assert!(!can_connect(Some(&d), Some("wrong"), true, false, false));
        assert!(!can_connect(Some(&d), Some("test"), false, false, false));
        assert!(!can_connect(Some(&d), Some("test"), true, true, false));
        assert!(!can_connect(Some(&d), Some("test"), true, false, true));
        d.conflicting_tunnel = true;
        assert!(!can_connect(Some(&d), Some("test"), true, false, false));
    }

    #[test]
    fn evidence_expires_and_cannot_move_to_a_different_interface() {
        let at = Instant::now();
        for (handshake, max_age) in [(true, 180), (false, 60)] {
            let proof = Proof {
                interface: "wg0".into(),
                at,
                handshake,
            };
            assert!(proof.recent("wg0", at + Duration::from_secs(max_age)));
            assert!(!proof.recent("wg0", at + Duration::from_secs(max_age + 1)));
            assert!(!proof.recent("wg1", at));
        }
    }

    #[test]
    fn only_explicit_disconnect_confirms_uncertain_inactive_recovery() {
        for action in [Operation::Connect, Operation::Verify, Operation::Poll] {
            assert!(needs_explicit_recovery(
                &State::Unknown,
                &State::Disconnected,
                action
            ));
        }
        assert!(!needs_explicit_recovery(
            &State::Unknown,
            &State::Disconnected,
            Operation::Disconnect
        ));
        assert!(!needs_explicit_recovery(
            &State::Active("wg0".into()),
            &State::Disconnected,
            Operation::Poll
        ));
    }
    #[test]
    fn prioritized_reasons_and_exact_previous_gate_for_all_combinations() {
        use ConnectReadiness::*;
        let row = Profile {
            uuid: "allowed-id".into(),
            name: "private name".into(),
        };
        let d = Discovery {
            profiles: vec![row],
            conflicting_tunnel: false,
            excluded_profiles: 0,
        };
        let no_profiles = Discovery {
            profiles: vec![],
            conflicting_tunnel: false,
            excluded_profiles: 0,
        };
        let excluded = Discovery {
            excluded_profiles: 2,
            ..no_profiles.clone()
        };
        let conflict = Discovery {
            conflicting_tunnel: true,
            ..d.clone()
        };
        for (discovery, chosen, consent, busy, managed, fresh, expected) in [
            (Some(&conflict), None, false, true, true, false, Managed),
            (None, None, false, true, false, false, Busy),
            (
                None,
                None,
                false,
                false,
                false,
                false,
                InspectionUnavailable,
            ),
            (
                Some(&conflict),
                None,
                false,
                false,
                false,
                false,
                ConflictingTunnel,
            ),
            (
                Some(&no_profiles),
                None,
                false,
                false,
                false,
                false,
                NoEligibleProfile,
            ),
            (
                Some(&excluded),
                None,
                false,
                false,
                false,
                false,
                ProfileSetupRequired,
            ),
            (Some(&d), None, false, false, false, false, StaleInspection),
            (Some(&d), None, false, false, false, true, SelectProfile),
            (
                Some(&d),
                Some("wrong"),
                true,
                false,
                false,
                true,
                SelectionUnavailable,
            ),
            (
                Some(&d),
                Some("allowed-id"),
                false,
                false,
                false,
                true,
                Authorize,
            ),
            (
                Some(&d),
                Some("allowed-id"),
                true,
                false,
                false,
                true,
                Ready,
            ),
        ] {
            let actual = connect_readiness(discovery, chosen, consent, busy, managed, fresh);
            assert_eq!(actual, expected);
            assert!(
                !actual.guidance().contains("allowed-id")
                    && !actual.guidance().contains("private name")
            );
        }
        for discovery in [
            None,
            Some(&d),
            Some(&no_profiles),
            Some(&excluded),
            Some(&conflict),
        ] {
            for chosen in [None, Some("allowed-id"), Some("wrong")] {
                for consent in [false, true] {
                    for busy in [false, true] {
                        for managed in [false, true] {
                            for fresh in [false, true] {
                                let old = fresh
                                    && !busy
                                    && !managed
                                    && consent
                                    && chosen.is_some_and(|id| {
                                        discovery.is_some_and(|d| d.can_select(id))
                                    });
                                assert_eq!(
                                    connect_readiness(
                                        discovery, chosen, consent, busy, managed, fresh
                                    )
                                    .enabled(),
                                    old
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}
