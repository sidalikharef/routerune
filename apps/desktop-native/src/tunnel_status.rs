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

pub fn can_connect(
    discovery: Option<&Discovery>,
    chosen: Option<&str>,
    consent: bool,
    busy: bool,
    managed: bool,
) -> bool {
    !busy
        && !managed
        && consent
        && chosen.is_some_and(|id| discovery.is_some_and(|d| d.can_select(id)))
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
}
