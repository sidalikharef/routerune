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
/// A validated metadata row, not authorization to use the relay.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ManifestRow {
    pub line: usize,
    pub relay: Relay,
}
/// Fixed rejection category and source line; never echoes the input.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ManifestError {
    pub line: Option<usize>,
    pub reason: DirectoryError,
}
/// Strict offline syntactic validation shared by staging and authorized import.
/// No approvals, network traffic, filesystem reads or route changes.
pub fn validate_manifest(manifest: &str) -> Result<Vec<ManifestRow>, ManifestError> {
    if manifest.len() > 64 * 1024 {
        return Err(ManifestError {
            line: None,
            reason: DirectoryError::TooManyEntries,
        });
    }
    let mut ids = HashSet::new();
    let mut profiles = HashSet::new();
    let mut entries = Vec::new();
    for (index, line) in manifest.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let error = |reason| ManifestError {
            line: Some(index + 1),
            reason,
        };
        let fields: Vec<_> = line.split('\t').collect();
        if fields.len() != 5 || line.len() > 512 || entries.len() >= 64 {
            return Err(error(DirectoryError::InvalidLine));
        }
        let (id, provider, region, probe, profile) =
            (fields[0], fields[1], fields[2], fields[3], fields[4]);
        if ![id, provider, profile].iter().all(|s| slug(s)) {
            return Err(error(DirectoryError::InvalidIdentifier));
        }
        let region = Region::parse(region).ok_or_else(|| error(DirectoryError::InvalidRegion))?;
        let addr: SocketAddr = probe
            .parse()
            .map_err(|_| error(DirectoryError::InvalidEndpoint))?;
        if !private_probe(addr) {
            return Err(error(DirectoryError::InvalidEndpoint));
        }
        if !ids.insert(id.to_string()) {
            return Err(error(DirectoryError::DuplicateId));
        }
        if !profiles.insert(profile.to_string()) {
            return Err(error(DirectoryError::DuplicateProfile));
        }
        entries.push(ManifestRow {
            line: index + 1,
            relay: Relay {
                id: id.to_string(),
                provider: provider.to_string(),
                region,
                probe: addr,
                profile: profile.to_string(),
            },
        });
    }
    Ok(entries)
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
        if approvals.len() > 64 {
            return Err(DirectoryError::TooManyEntries);
        }
        let rows = validate_manifest(manifest).map_err(|e| e.reason)?;
        let mut entries = Vec::new();
        for row in rows {
            let mut matches = approvals.iter().filter(|a| a.relay == row.relay);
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
pub const MAX_AGE_SECONDS: u64 = 300;
pub const MAX_ROUND_SKEW_SECONDS: u64 = 60;
pub const MIN_IMPROVEMENT_US: u64 = 5_000;
pub const MAX_CANDIDATE_LOSS_PERCENT: u32 = 25;
pub const JITTER_PENALTY_MULTIPLIER: u64 = 2;
pub const LOSS_PENALTY_US_PER_BASIS_POINT: u64 = 40;

/// Supplied timestamp recency relative to the evaluation clock. Expired or
/// future values deliberately do not retain an exact age or timestamp.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvidenceAge {
    Fresh(u64),
    Expired,
    Future,
    Unknown,
}
fn evidence_age(m: &Measurement, now: u64) -> EvidenceAge {
    match now.checked_sub(m.sampled_at_unix_s) {
        None => EvidenceAge::Future,
        Some(age) if age > MAX_AGE_SECONDS => EvidenceAge::Expired,
        Some(age) => EvidenceAge::Fresh(age),
    }
}

/// The reasons an observation cannot support a route recommendation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EvidenceRejection {
    InvalidTargetOrBaselinePath,
    TargetMismatch,
    NotAuthorizedTargetRtt,
    FutureTimestamp,
    Expired,
    InvalidSample,
    MissingMeasurement,
    DuplicateMeasurement,
    RoundSkew,
    ExcessiveLoss,
    BaselineUnavailable,
    TooManyCandidates,
}
/// A heuristic, not an observed round-trip time.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScoreBreakdown {
    pub median_us: u64,
    pub jitter_penalty_us: u64,
    pub loss_basis_points: u64,
    pub loss_penalty_us: u64,
    pub total_us: u64,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CandidateAssessment {
    pub relay_id: String,
    pub region: Region,
    pub result: Result<ScoreBreakdown, EvidenceRejection>,
    pub sample_age: EvidenceAge,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Assessment {
    pub decision: Decision,
    pub baseline: Result<ScoreBreakdown, EvidenceRejection>,
    pub baseline_age: EvidenceAge,
    /// Only explicitly approved candidates for this target's game are shown.
    pub candidates: Vec<CandidateAssessment>,
}

fn score(m: &Measurement, target: &Target, now: u64) -> Result<ScoreBreakdown, EvidenceRejection> {
    use EvidenceRejection::*;
    if &m.target != target {
        return Err(TargetMismatch);
    }
    if m.kind != MeasurementKind::AuthorizedTargetRtt {
        return Err(NotAuthorizedTargetRtt);
    }
    match evidence_age(m, now) {
        EvidenceAge::Future => return Err(FutureTimestamp),
        EvidenceAge::Expired => return Err(Expired),
        EvidenceAge::Fresh(_) => {}
        EvidenceAge::Unknown => unreachable!("single observation always has a supplied timestamp"),
    }
    if !(5..=128).contains(&m.sent)
        || m.received < 3
        || m.received > m.sent
        || m.median_us == 0
        || m.median_us > 10_000_000
        || m.jitter_us > 10_000_000
    {
        return Err(InvalidSample);
    }
    let median_us = u64::from(m.median_us);
    let jitter_penalty_us = JITTER_PENALTY_MULTIPLIER * u64::from(m.jitter_us);
    // Compare a common target with fixed units: 4ms penalty per loss percent.
    let loss_basis_points = (u64::from(m.sent - m.received) * 10_000) / u64::from(m.sent);
    let loss_penalty_us = LOSS_PENALTY_US_PER_BASIS_POINT * loss_basis_points;
    Ok(ScoreBreakdown {
        median_us,
        jitter_penalty_us,
        loss_basis_points,
        loss_penalty_us,
        total_us: median_us + jitter_penalty_us + loss_penalty_us,
    })
}
fn direct(reason: DecisionReason, score: Option<u64>) -> Decision {
    Decision {
        selection: Selection::Direct,
        reason,
        direct_score_us: score,
        selected_score_us: score,
    }
}
/// Evaluate only before a match. Same exact target, protocol, measurement method,
/// round timing and true target RTT required. Preference only breaks equal relay
/// scores; it does not override evidence. Duplicate candidate samples fail closed.
pub fn evaluate(
    directory: &Directory,
    target: &Target,
    baseline: &Measurement,
    candidates: &[Measurement],
    now: u64,
    preferred_regions: &[Region],
) -> Assessment {
    use EvidenceRejection::*;
    let baseline_result = if !slug(&target.game)
        || !slug(&target.method_id)
        || target.endpoint.port() == 0
        || baseline.path != Path::Direct
    {
        Err(InvalidTargetOrBaselinePath)
    } else {
        score(baseline, target, now)
    };
    let mut grouped: HashMap<&str, Vec<&Measurement>> = HashMap::new();
    if candidates.len() <= 64 {
        for sample in candidates {
            if let Path::Relay(id) = &sample.path {
                grouped.entry(id).or_default().push(sample);
            }
        }
    }
    let mut rows = Vec::new();
    let mut eligible = Vec::new();
    for relay in directory.relays_for(&target.game) {
        let samples = grouped.get(relay.id.as_str()).map(Vec::as_slice);
        let sample_age = match samples {
            Some([sample]) => evidence_age(sample, now),
            _ => EvidenceAge::Unknown,
        };
        let result = if baseline_result.is_err() {
            Err(BaselineUnavailable)
        } else if candidates.len() > 64 {
            Err(TooManyCandidates)
        } else {
            match samples {
                None => Err(MissingMeasurement),
                Some([m]) => score(m, target, now).and_then(|components| {
                    if m.sampled_at_unix_s.abs_diff(baseline.sampled_at_unix_s)
                        > MAX_ROUND_SKEW_SECONDS
                    {
                        return Err(RoundSkew);
                    }
                    // A degraded direct baseline is informative if sufficient
                    // samples exist; candidates must not exceed 25% loss.
                    if u32::from(m.sent - m.received) * 100
                        > u32::from(m.sent) * MAX_CANDIDATE_LOSS_PERCENT
                    {
                        return Err(ExcessiveLoss);
                    }
                    Ok(components)
                }),
                Some(_) => Err(DuplicateMeasurement),
            }
        };
        if let Ok(components) = result {
            let preference = preferred_regions
                .iter()
                .position(|r| *r == relay.region)
                .unwrap_or(usize::MAX);
            eligible.push((components.total_us, preference, relay.id.as_str(), relay));
        }
        rows.push(CandidateAssessment {
            relay_id: relay.id.clone(),
            region: relay.region,
            result,
            sample_age,
        });
    }
    eligible.sort_by_key(|(s, preference, id, _)| (*s, *preference, *id));
    rows.sort_by(|a, b| a.relay_id.cmp(&b.relay_id));
    let decision = match (baseline_result, eligible.first()) {
        (Err(_), _) => direct(DecisionReason::NoComparableDirectBaseline, None),
        (Ok(base), None) => direct(DecisionReason::NoEligibleRelay, Some(base.total_us)),
        (Ok(base), Some((best_score, _, _, _)))
            if best_score.saturating_add(MIN_IMPROVEMENT_US) > base.total_us =>
        {
            direct(
                DecisionReason::NoSignificantImprovement,
                Some(base.total_us),
            )
        }
        (Ok(base), Some((best_score, _, _, best))) => Decision {
            selection: Selection::Relay((*best).clone()),
            reason: DecisionReason::Improved,
            direct_score_us: Some(base.total_us),
            selected_score_us: Some(*best_score),
        },
    };
    Assessment {
        decision,
        baseline: baseline_result,
        baseline_age: evidence_age(baseline, now),
        candidates: rows,
    }
}
/// Compatibility wrapper: the decision uses the exact same evaluation shown in
/// the evidence report, not a separate scoring implementation.
pub fn select(
    directory: &Directory,
    target: &Target,
    baseline: &Measurement,
    candidates: &[Measurement],
    now: u64,
    preferred_regions: &[Region],
) -> Decision {
    evaluate(
        directory,
        target,
        baseline,
        candidates,
        now,
        preferred_regions,
    )
    .decision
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
                std::slice::from_ref(&approved)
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
    fn shared_manifest_validation_rejects_duplicates_before_authorization() {
        let first = "a\toperator\tparis\t10.1.2.3:19090\tprofile-a";
        let duplicate_id =
            format!("# review\n{first}\na\toperator\tparis\t10.1.2.4:19090\tprofile-b");
        let duplicate_profile = format!("{first}\nb\toperator\tparis\t10.1.2.4:19090\tprofile-a");
        for (manifest, line, reason) in [
            (duplicate_id, 3, DirectoryError::DuplicateId),
            (duplicate_profile, 2, DirectoryError::DuplicateProfile),
            (
                format!("{first}\nwith-private-unexpected-text"),
                2,
                DirectoryError::InvalidLine,
            ),
            (
                format!("{first}\nb\toperator\tunknown\t10.1.2.4:19090\tprofile-b"),
                2,
                DirectoryError::InvalidRegion,
            ),
            (
                format!("{first}\nb\toperator\tparis\t192.0.2.1:19090\tprofile-b"),
                2,
                DirectoryError::InvalidEndpoint,
            ),
        ] {
            let error = validate_manifest(&manifest).unwrap_err();
            assert_eq!(
                error,
                ManifestError {
                    line: Some(line),
                    reason: reason.clone()
                }
            );
            assert_eq!(Directory::import_local(&manifest, &[]).unwrap_err(), reason);
            assert!(!format!("{error:?}").contains("private-unexpected"));
        }
        let manifest =
            format!("# comment\n\n{first}\nb\toperator\tmarseille\t10.1.2.4:19090\tprofile-b");
        let rows = validate_manifest(&manifest).unwrap();
        assert_eq!(rows.iter().map(|r| r.line).collect::<Vec<_>>(), vec![3, 4]);
        assert_eq!(
            Directory::import_local(&manifest, &[]).unwrap_err(),
            DirectoryError::UnapprovedEntry
        );
        let approvals: Vec<_> = rows
            .iter()
            .map(|r| Approval {
                relay: r.relay.clone(),
                game_ids: vec!["cs2".into()],
            })
            .collect();
        assert_eq!(
            Directory::import_local(&manifest, &approvals)
                .unwrap()
                .relays_for("cs2")
                .count(),
            2
        );
        assert_eq!(
            validate_manifest(&"x".repeat(65537)).unwrap_err(),
            ManifestError {
                line: None,
                reason: DirectoryError::TooManyEntries
            }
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
    fn report_explains_every_approved_candidate_and_never_lists_unapproved() {
        use EvidenceRejection::*;
        let d = directory();
        let mut base = sample(Path::Direct, 100_000);
        base.received = 7; // Degraded direct baseline remains valid.
        let mut a = sample(Path::Relay("paris-a".into()), 20_000);
        a.jitter_us = 3_000;
        a.received = 9;
        let unknown = sample(Path::Relay("private-unapproved".into()), 1);
        let assessment = evaluate(&d, &target(), &base, &[a.clone(), unknown], 1300, &[]);
        assert_eq!(assessment.baseline.unwrap().total_us, 220_000);
        assert_eq!(assessment.candidates.len(), 2);
        assert_eq!(assessment.candidates[0].relay_id, "marseille-a");
        assert_eq!(assessment.candidates[0].result, Err(MissingMeasurement));
        assert_eq!(assessment.candidates[1].relay_id, "paris-a");
        let expected = ScoreBreakdown {
            median_us: 20_000,
            jitter_penalty_us: 6_000,
            loss_basis_points: 1000,
            loss_penalty_us: 40_000,
            total_us: 66_000,
        };
        assert_eq!(assessment.candidates[1].result, Ok(expected));
        assert_eq!(
            assessment.decision.selected_score_us,
            Some(expected.total_us)
        );
        assert_eq!(
            assessment.decision,
            select(&d, &target(), &base, &[a], 1300, &[])
        );
        let expired = evaluate(&d, &target(), &base, &[], 1301, &[]);
        assert_eq!(expired.baseline, Err(Expired));
        assert_eq!(expired.decision.selection, Selection::Direct);
        assert!(expired
            .candidates
            .iter()
            .all(|c| c.result == Err(BaselineUnavailable)));
    }
    #[test]
    fn rejection_categories_cover_bad_rounds_without_loosening_policy() {
        use EvidenceRejection::*;
        let d = directory();
        let base = sample(Path::Direct, 80_000);
        let good = sample(Path::Relay("paris-a".into()), 15_000);
        let assess = |samples: Vec<Measurement>, now: u64| {
            let a = evaluate(&d, &target(), &base, &samples, now, &[]);
            assert_eq!(a.decision.selection, Selection::Direct);
            a.candidates[1].result
        };
        let mut bad = good.clone();
        bad.target.method_id = "different".into();
        assert_eq!(assess(vec![bad], 1020), Err(TargetMismatch));
        let mut bad = good.clone();
        bad.kind = MeasurementKind::RelayTcpHandshake;
        assert_eq!(assess(vec![bad], 1020), Err(NotAuthorizedTargetRtt));
        let mut bad = good.clone();
        bad.sampled_at_unix_s = 1021;
        assert_eq!(assess(vec![bad], 1020), Err(FutureTimestamp));
        let mut bad = good.clone();
        bad.sampled_at_unix_s = 970;
        assert_eq!(assess(vec![bad], 1300), Err(Expired));
        let mut bad = good.clone();
        bad.sampled_at_unix_s = 939;
        assert_eq!(assess(vec![bad], 1020), Err(RoundSkew));
        let mut bad = good.clone();
        bad.received = 7;
        assert_eq!(assess(vec![bad], 1020), Err(ExcessiveLoss));
        let mut bad = good.clone();
        bad.received = 11;
        assert_eq!(assess(vec![bad], 1020), Err(InvalidSample));
        assert_eq!(
            assess(vec![good.clone(), good.clone()], 1020),
            Err(DuplicateMeasurement)
        );
        assert_eq!(assess(vec![good.clone(); 65], 1020), Err(TooManyCandidates));
        let mut invalid = base.clone();
        invalid.path = Path::Relay("paris-a".into());
        assert_eq!(
            evaluate(
                &d,
                &target(),
                &invalid,
                std::slice::from_ref(&good),
                1020,
                &[]
            )
            .baseline,
            Err(InvalidTargetOrBaselinePath)
        );
        // Loss boundary: exactly 25% remains eligible; score can still lose.
        let mut boundary = good.clone();
        boundary.sent = 8;
        boundary.received = 6;
        let report = evaluate(&d, &target(), &base, &[boundary], 1020, &[]);
        assert!(report.candidates[1].result.is_ok());
        assert_eq!(
            report.decision.reason,
            DecisionReason::NoSignificantImprovement
        );
        let equal_threshold = sample(Path::Relay("paris-a".into()), 75_000);
        assert_eq!(
            evaluate(&d, &target(), &base, &[equal_threshold], 1020, &[])
                .decision
                .reason,
            DecisionReason::Improved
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
