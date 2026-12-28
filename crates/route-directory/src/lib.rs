//! Offline directory policy and route scoring. No network, tunnel or filesystem I/O.
use std::collections::{HashMap, HashSet};
use std::net::{IpAddr, SocketAddr};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Region {
    Paris,
    Marseille,
    Amsterdam,
    Frankfurt,
    London,
    Madrid,
    Other,
}
impl Region {
    fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "paris" => Self::Paris,
            "marseille" => Self::Marseille,
            "amsterdam" => Self::Amsterdam,
            "frankfurt" => Self::Frankfurt,
            "london" => Self::London,
            "madrid" => Self::Madrid,
            "other" => Self::Other,
            _ => return None,
        })
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Relay {
    pub id: String,
    pub provider: String,
    pub region: Region,
    pub probe: SocketAddr,
    pub profile: String,
}
/// Explicit operator decision, supplied independently from manifest data.
/// A signed transport is not implemented; callers must only approve locally
/// reviewed metadata after verifying provider permission and local profile.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Approval {
    pub relay: Relay,
    pub game_ids: Vec<String>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectoryError {
    InvalidLine,
    InvalidIdentifier,
    InvalidRegion,
    InvalidEndpoint,
    DuplicateId,
    DuplicateProfile,
    UnapprovedEntry,
    TooManyEntries,
    InvalidGame,
}
fn slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}
/// Only private WireGuard probes are accepted. No public, documentation,
/// loopback, DNS, wildcard, link-local or IPv4-mapped IPv6 endpoints.
fn private_probe(addr: SocketAddr) -> bool {
    if addr.port() == 0 {
        return false;
    }
    match addr.ip() {
        IpAddr::V4(ip) => ip.is_private(),
        IpAddr::V6(ip) => {
            ip.segments()[0] & 0xfe00 == 0xfc00
                && matches!(addr, SocketAddr::V6(v6) if v6.scope_id() == 0 && v6.flowinfo() == 0)
        }
    }
}
/// Tab-separated local manifest, with exact approved entries matched against
/// independent operator approvals. Bundled examples are rejected by design.
/// Empty directories produce direct-only selection.
#[derive(Clone, Debug)]
pub struct Directory {
    entries: Vec<Approval>,
}
impl Directory {
    pub fn import_local(manifest: &str, approvals: &[Approval]) -> Result<Self, DirectoryError> {
        if manifest.len() > 64 * 1024 || approvals.len() > 64 {
            return Err(DirectoryError::TooManyEntries);
        }
        let mut ids = HashSet::new();
        let mut profiles = HashSet::new();
        let mut entries = Vec::new();
        for line in manifest.lines() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<_> = line.split('\t').collect();
            if fields.len() != 5 || line.len() > 512 || entries.len() >= 64 {
                return Err(DirectoryError::InvalidLine);
            }
            let (id, provider, region, probe, profile) =
                (fields[0], fields[1], fields[2], fields[3], fields[4]);
            if ![id, provider, profile].iter().all(|s| slug(s)) {
                return Err(DirectoryError::InvalidIdentifier);
            }
            let region = Region::parse(region).ok_or(DirectoryError::InvalidRegion)?;
            let addr: SocketAddr = probe.parse().map_err(|_| DirectoryError::InvalidEndpoint)?;
            if !private_probe(addr) {
                return Err(DirectoryError::InvalidEndpoint);
            }
            if !ids.insert(id.to_string()) {
                return Err(DirectoryError::DuplicateId);
            }
            if !profiles.insert(profile.to_string()) {
                return Err(DirectoryError::DuplicateProfile);
            }
            let relay = Relay {
                id: id.to_string(),
                provider: provider.to_string(),
                region,
                probe: addr,
                profile: profile.to_string(),
            };
            let mut matches = approvals.iter().filter(|a| a.relay == relay);
            let approved = matches.next().ok_or(DirectoryError::UnapprovedEntry)?;
            if matches.next().is_some() {
                return Err(DirectoryError::UnapprovedEntry);
            }
            if approved.game_ids.is_empty()
                || approved.game_ids.len() > 64
                || !approved.game_ids.iter().all(|g| slug(g))
            {
                return Err(DirectoryError::InvalidGame);
            }
            entries.push(approved.clone());
        }
        Ok(Self { entries })
    }

    pub fn relays_for<'a>(&'a self, game: &'a str) -> impl Iterator<Item = &'a Relay> {
        self.entries
            .iter()
            .filter(move |a| a.game_ids.iter().any(|g| g == game))
            .map(|a| &a.relay)
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MeasurementKind {
    /// Actual RTT measured against the authorized common game/test target.
    /// Caller must establish this provenance, not substitute relay handshake.
    AuthorizedTargetRtt,
    RelayTcpHandshake,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Protocol {
    Udp,
    Tcp,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Target {
    pub game: String,
    pub endpoint: SocketAddr,
    pub protocol: Protocol,
    /// Non-secret benchmark configuration identifier: size, probe method, etc.
    pub method_id: String,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Path {
    Direct,
    Relay(String),
}
#[derive(Clone, Debug)]
pub struct Measurement {
    pub path: Path,
    pub target: Target,
    pub kind: MeasurementKind,
    pub sampled_at_unix_s: u64,
    pub sent: u16,
    pub received: u16,
    pub median_us: u32,
    pub jitter_us: u32,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Selection {
    Direct,
    Relay(Relay),
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DecisionReason {
    NoComparableDirectBaseline,
    NoEligibleRelay,
    NoSignificantImprovement,
    Improved,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Decision {
    pub selection: Selection,
    pub reason: DecisionReason,
    pub direct_score_us: Option<u64>,
    pub selected_score_us: Option<u64>,
}
const MAX_AGE_SECONDS: u64 = 300;
const MAX_ROUND_SKEW_SECONDS: u64 = 60;
const MIN_IMPROVEMENT_US: u64 = 5_000;

fn score(m: &Measurement, target: &Target, now: u64) -> Option<u64> {
    if &m.target != target
        || m.kind != MeasurementKind::AuthorizedTargetRtt
        || m.sampled_at_unix_s > now
        || now - m.sampled_at_unix_s > MAX_AGE_SECONDS
        || !(5..=128).contains(&m.sent)
        || m.received < 3
        || m.received > m.sent
        || m.median_us == 0
        || m.median_us > 10_000_000
        || m.jitter_us > 10_000_000
    {
        return None;
    }
    // Compare a common target with fixed units: 4ms penalty per loss percent.
    let loss_basis_points = (u64::from(m.sent - m.received) * 10_000) / u64::from(m.sent);
    Some(u64::from(m.median_us) + 2 * u64::from(m.jitter_us) + 40 * loss_basis_points)
}
fn direct(reason: DecisionReason, score: Option<u64>) -> Decision {
    Decision {
        selection: Selection::Direct,
        reason,
        direct_score_us: score,
        selected_score_us: score,
    }
}
/// Select only before a match. Same exact target, protocol, measurement method,
/// round timing and true target RTT required. Preference only breaks equal relay
/// scores; it does not override evidence. Duplicate candidate samples fail closed.
pub fn select(
    directory: &Directory,
    target: &Target,
    baseline: &Measurement,
    candidates: &[Measurement],
    now: u64,
    preferred_regions: &[Region],
) -> Decision {
    if !slug(&target.game)
        || !slug(&target.method_id)
        || target.endpoint.port() == 0
        || baseline.path != Path::Direct
    {
        return direct(DecisionReason::NoComparableDirectBaseline, None);
    }
    let direct_score = match score(baseline, target, now) {
        Some(s) => s,
        None => return direct(DecisionReason::NoComparableDirectBaseline, None),
    };
    let mut grouped: HashMap<&str, Vec<&Measurement>> = HashMap::new();
    if candidates.len() > 64 {
        return direct(DecisionReason::NoEligibleRelay, Some(direct_score));
    }
    for sample in candidates {
        if let Path::Relay(id) = &sample.path {
            grouped.entry(id).or_default().push(sample);
        }
    }
    let mut eligible = Vec::new();
    for relay in directory.relays_for(&target.game) {
        let Some(samples) = grouped.get(relay.id.as_str()) else {
            continue;
        };
        if samples.len() != 1 {
            continue;
        }
        let m = samples[0];
        if m.sampled_at_unix_s.abs_diff(baseline.sampled_at_unix_s) > MAX_ROUND_SKEW_SECONDS {
            continue;
        }
        // Exclude candidate routes with >25% packet failures. A degraded direct
        // baseline is still informative if sufficient samples exist.
        if (u32::from(m.sent.saturating_sub(m.received)) * 4) > u32::from(m.sent) {
            continue;
        }
        if let Some(s) = score(m, target, now) {
            let preference = preferred_regions
                .iter()
                .position(|r| *r == relay.region)
                .unwrap_or(usize::MAX);
            eligible.push((s, preference, relay.id.as_str(), relay));
        }
    }
    eligible.sort_by_key(|(s, preference, id, _)| (*s, *preference, *id));
    let Some((best_score, _, _, best)) = eligible.first() else {
        return direct(DecisionReason::NoEligibleRelay, Some(direct_score));
    };
    if best_score.saturating_add(MIN_IMPROVEMENT_US) > direct_score {
        return direct(DecisionReason::NoSignificantImprovement, Some(direct_score));
    }
    Decision {
        selection: Selection::Relay((*best).clone()),
        reason: DecisionReason::Improved,
        direct_score_us: Some(direct_score),
        selected_score_us: Some(*best_score),
    }
}
/// Session guard: a selection remains pinned until an explicit disconnect.
/// A disconnect is an application event, not a route command.
#[derive(Clone, Debug, Default)]
pub struct PinnedSession {
    active: Option<Selection>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AlreadyConnected;
impl PinnedSession {
    pub fn connect(&mut self, decision: &Decision) -> Result<&Selection, AlreadyConnected> {
        if self.active.is_some() {
            return Err(AlreadyConnected);
        }
        self.active = Some(decision.selection.clone());
        Ok(self.active.as_ref().expect("just assigned"))
    }
    pub fn selected(&self) -> Option<&Selection> {
        self.active.as_ref()
    }
    pub fn disconnect(&mut self) -> Option<Selection> {
        self.active.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn relay(id: &str, region: Region, addr: &str) -> Relay {
        Relay {
            id: id.into(),
            provider: "operator".into(),
            region,
            probe: addr.parse().unwrap(),
            profile: format!("wg-{id}"),
        }
    }
    fn directory() -> Directory {
        let paris = relay("paris-a", Region::Paris, "10.77.77.1:19090");
        let marseille = relay("marseille-a", Region::Marseille, "10.78.77.1:19090");
        let approvals = [
            Approval {
                relay: paris,
                game_ids: vec!["cs2".into()],
            },
            Approval {
                relay: marseille,
                game_ids: vec!["cs2".into()],
            },
        ];
        Directory::import_local("paris-a\toperator\tparis\t10.77.77.1:19090\twg-paris-a\nmarseille-a\toperator\tmarseille\t10.78.77.1:19090\twg-marseille-a\n", &approvals).unwrap()
    }
    fn target() -> Target {
        Target {
            game: "cs2".into(),
            endpoint: "198.51.100.7:27015".parse().unwrap(),
            protocol: Protocol::Udp,
            method_id: "fixture".into(),
        }
    }
    fn sample(path: Path, median_us: u32) -> Measurement {
        Measurement {
            path,
            target: target(),
            kind: MeasurementKind::AuthorizedTargetRtt,
            sampled_at_unix_s: 1000,
            sent: 10,
            received: 10,
            median_us,
            jitter_us: 0,
        }
    }
    #[test]
    fn documentation_addresses_and_unapproved_metadata_are_rejected() {
        for addr in [
            "192.0.2.1:19090",
            "8.8.8.8:19090",
            "127.0.0.1:19090",
            "[2001:db8::1]:19090",
            "[::ffff:10.1.2.3]:19090",
            "169.254.169.254:19090",
        ] {
            let manifest = format!("a\toperator\tparis\t{addr}\twg-a");
            assert_eq!(
                Directory::import_local(&manifest, &[]).unwrap_err(),
                DirectoryError::InvalidEndpoint
            );
        }
        assert_eq!(
            Directory::import_local("a\toperator\tparis\t10.1.2.3:19090\twg-a", &[]).unwrap_err(),
            DirectoryError::UnapprovedEntry
        );
        let approved = Approval {
            relay: relay("a", Region::Paris, "10.1.2.3:19090"),
            game_ids: vec!["cs2".into()],
        };
        assert_eq!(
            Directory::import_local(
                "a\toperator\tmarseille\t10.1.2.3:19090\twg-a",
                &[approved.clone()]
            )
            .unwrap_err(),
            DirectoryError::UnapprovedEntry
        );
        assert_eq!(
            Directory::import_local("a\toperator\tparis\t10.1.2.3:19090\t../../etc", &[approved])
                .unwrap_err(),
            DirectoryError::InvalidIdentifier
        );
    }
    #[test]
    fn compatible_target_improvement_and_preference_tie() {
        let d = directory();
        let base = sample(Path::Direct, 40_000);
        let a = sample(Path::Relay("paris-a".into()), 20_000);
        let b = sample(Path::Relay("marseille-a".into()), 20_000);
        assert!(
            matches!(select(&d, &target(), &base, &[a.clone(), b.clone()], 1020, &[Region::Paris]).selection, Selection::Relay(r) if r.id == "paris-a")
        );
        assert!(
            matches!(select(&d, &target(), &base, &[a, b], 1020, &[Region::Marseille]).selection, Selection::Relay(r) if r.id == "marseille-a")
        );
    }
    #[test]
    fn bad_target_stale_tcp_duplicates_and_loss_fail_closed() {
        let d = directory();
        let base = sample(Path::Direct, 50_000);
        let a = sample(Path::Relay("paris-a".into()), 10_000);
        let mut invalid = a.clone();
        invalid.target.protocol = Protocol::Tcp;
        assert_eq!(
            select(&d, &target(), &base, &[invalid], 1020, &[]).selection,
            Selection::Direct
        );
        let mut invalid = a.clone();
        invalid.kind = MeasurementKind::RelayTcpHandshake;
        assert_eq!(
            select(&d, &target(), &base, &[invalid], 1020, &[]).selection,
            Selection::Direct
        );
        let mut invalid = a.clone();
        invalid.sampled_at_unix_s = 900;
        assert_eq!(
            select(&d, &target(), &base, &[invalid], 1020, &[]).selection,
            Selection::Direct
        );
        let mut invalid = a.clone();
        invalid.received = 7;
        assert_eq!(
            select(&d, &target(), &base, &[invalid], 1020, &[]).selection,
            Selection::Direct
        );
        assert_eq!(
            select(&d, &target(), &base, &[a.clone(), a.clone()], 1020, &[]).selection,
            Selection::Direct
        );
        assert_eq!(
            select(&d, &target(), &base, &[a], 1400, &[]).reason,
            DecisionReason::NoComparableDirectBaseline
        );
    }
    #[test]
    fn direct_tie_and_jitter_or_loss_penalty() {
        let d = directory();
        let base = sample(Path::Direct, 30_000);
        let a = sample(Path::Relay("paris-a".into()), 30_000);
        assert_eq!(
            select(&d, &target(), &base, &[a], 1020, &[]).reason,
            DecisionReason::NoSignificantImprovement
        );
        let mut a = sample(Path::Relay("paris-a".into()), 10_000);
        a.jitter_us = 15_000;
        assert_eq!(
            select(&d, &target(), &base, &[a], 1020, &[]).selection,
            Selection::Direct
        );
        let mut b = sample(Path::Relay("marseille-a".into()), 5_000);
        b.received = 9;
        assert_eq!(
            select(&d, &target(), &base, &[b], 1020, &[]).selection,
            Selection::Direct
        );
    }
    #[test]
    fn session_pins_identity_until_explicit_disconnect() {
        let d = directory();
        let base = sample(Path::Direct, 40_000);
        let a = sample(Path::Relay("paris-a".into()), 10_000);
        let b = sample(Path::Relay("marseille-a".into()), 5_000);
        let initial = select(&d, &target(), &base, &[a], 1020, &[]);
        let changed = select(&d, &target(), &base, &[b], 1020, &[]);
        let mut session = PinnedSession::default();
        session.connect(&initial).unwrap();
        assert_eq!(session.connect(&changed), Err(AlreadyConnected));
        assert!(matches!(session.selected(), Some(Selection::Relay(r)) if r.id == "paris-a"));
        assert!(session.disconnect().is_some());
        assert!(
            matches!(session.connect(&changed).unwrap(), Selection::Relay(r) if r.id == "marseille-a")
        );
    }
}
