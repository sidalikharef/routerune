//! Local-only relay review and evidence import. No probes or route changes.
use routerune_route_directory as policy;
use serde::Deserialize;
use std::{io::Read, net::SocketAddr, path::Path};
const MAX_FILE: usize = 64 * 1024;
pub const REGIONS: [policy::Region; 7] = [
    policy::Region::Paris,
    policy::Region::Marseille,
    policy::Region::Amsterdam,
    policy::Region::Frankfurt,
    policy::Region::London,
    policy::Region::Madrid,
    policy::Region::Other,
];
pub fn region_name(r: policy::Region) -> &'static str {
    match r {
        policy::Region::Paris => "Paris",
        policy::Region::Marseille => "Marseille",
        policy::Region::Amsterdam => "Amsterdam",
        policy::Region::Frankfurt => "Frankfurt",
        policy::Region::London => "London",
        policy::Region::Madrid => "Madrid",
        policy::Region::Other => "Other",
    }
}
pub fn game_id_valid(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}
pub fn read_local_file(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|_| "Could not open the selected local file.")?;
    if !meta.is_file() || meta.len() > MAX_FILE as u64 {
        return Err("Choose a regular local file (maximum 64 KiB).".into());
    }
    let file = std::fs::File::open(path).map_err(|_| "Could not read the selected local file.")?;
    let mut bytes = Vec::new();
    file.take(MAX_FILE as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read the selected local file.")?;
    if bytes.len() > MAX_FILE {
        return Err("Local file exceeds 64 KiB.".into());
    }
    String::from_utf8(bytes).map_err(|_| "The selected file must be UTF-8 text.".into())
}
#[derive(Clone, Debug)]
pub struct ReviewRow {
    pub relay: policy::Relay,
    pub approved: bool,
    line: String,
}
pub fn stage_manifest(text: &str) -> Result<Vec<ReviewRow>, String> {
    let rows = policy::validate_manifest(text).map_err(|error| {
        use policy::DirectoryError::*;
        let category = match error.reason {
            InvalidLine => "Invalid tab-separated row, row length or entry count",
            InvalidIdentifier => "Invalid relay, provider or profile identifier",
            InvalidRegion => "Unsupported region",
            InvalidEndpoint => "Probe must be an allowed private numeric socket",
            DuplicateId => "Duplicate relay identifier",
            DuplicateProfile => "Duplicate local profile identifier",
            TooManyEntries => "Manifest exceeds the size or entry limit",
            UnapprovedEntry => "Relay approval required",
            InvalidGame => "Invalid game identifier",
        };
        match error.line {
            Some(line) => format!("Manifest rejected at line {line}: {category}."),
            None => format!("Manifest rejected: {category}."),
        }
    })?;
    let lines: Vec<_> = text.lines().collect();
    Ok(rows
        .into_iter()
        .map(|row| ReviewRow {
            relay: row.relay,
            approved: false,
            line: lines[row.line - 1].to_owned(),
        })
        .collect())
}
/// Redacted syntax-review summary: no row values, file paths or identifiers.
pub fn manifest_summary(rows: &[ReviewRow]) -> String {
    let regions = REGIONS
        .iter()
        .filter(|&&region| rows.iter().any(|r| r.relay.region == region))
        .count();
    format!("{} valid metadata row(s) across {regions} region(s). Syntax only; no authorization or connectivity verified.", rows.len())
}
pub fn import_reviewed(rows: &[ReviewRow], game: &str) -> Result<policy::Directory, String> {
    if !game_id_valid(game) {
        return Err("Choose a valid lowercase game ID.".into());
    }
    let mut lines = Vec::new();
    let mut approvals = Vec::new();
    for r in rows.iter().filter(|r| r.approved) {
        lines.push(r.line.as_str());
        approvals.push(policy::Approval {
            relay: r.relay.clone(),
            game_ids: vec![game.into()],
        });
    }
    if approvals.is_empty() {
        return Err("Review and approve at least one authorized relay for this game.".into());
    }
    policy::Directory::import_local(&lines.join("\n"), &approvals)
        .map_err(|e| format!("Relay list rejected: {e:?}."))
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TargetInput {
    game: String,
    endpoint: SocketAddr,
    protocol: ProtocolInput,
    method_id: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ProtocolInput {
    Udp,
    Tcp,
}
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum PathInput {
    Direct,
    Relay { id: String },
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum KindInput {
    AuthorizedTargetRtt,
    RelayTcpHandshake,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SampleInput {
    path: PathInput,
    target: TargetInput,
    kind: KindInput,
    sampled_at_unix_s: u64,
    sent: u16,
    received: u16,
    median_us: u32,
    jitter_us: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoundInput {
    version: u32,
    target: TargetInput,
    baseline: SampleInput,
    candidates: Vec<SampleInput>,
}
fn target(t: TargetInput) -> policy::Target {
    policy::Target {
        game: t.game,
        endpoint: t.endpoint,
        protocol: match t.protocol {
            ProtocolInput::Udp => policy::Protocol::Udp,
            ProtocolInput::Tcp => policy::Protocol::Tcp,
        },
        method_id: t.method_id,
    }
}
fn sample(m: SampleInput) -> policy::Measurement {
    policy::Measurement {
        path: match m.path {
            PathInput::Direct => policy::Path::Direct,
            PathInput::Relay { id } => policy::Path::Relay(id),
        },
        target: target(m.target),
        kind: match m.kind {
            KindInput::AuthorizedTargetRtt => policy::MeasurementKind::AuthorizedTargetRtt,
            KindInput::RelayTcpHandshake => policy::MeasurementKind::RelayTcpHandshake,
        },
        sampled_at_unix_s: m.sampled_at_unix_s,
        sent: m.sent,
        received: m.received,
        median_us: m.median_us,
        jitter_us: m.jitter_us,
    }
}
pub struct MeasurementRound {
    target: policy::Target,
    baseline: policy::Measurement,
    candidates: Vec<policy::Measurement>,
}
pub fn parse_round(text: &str, game: &str, consent: bool) -> Result<MeasurementRound, String> {
    if !consent {
        return Err("Confirm that these are authorized, actual target measurements.".into());
    }
    if text.len() > MAX_FILE {
        return Err("Measurement file exceeds 64 KiB.".into());
    }
    let input: RoundInput = serde_json::from_str(text)
        .map_err(|_| "Invalid measurement JSON; see README schema.".to_string())?;
    if input.version != 1
        || input.target.game != game
        || !game_id_valid(game)
        || input.candidates.len() > 64
    {
        return Err("Measurement version, game or candidate count is invalid.".into());
    }
    Ok(MeasurementRound {
        target: target(input.target),
        baseline: sample(input.baseline),
        candidates: input.candidates.into_iter().map(sample).collect(),
    })
}
impl MeasurementRound {
    pub fn decide(
        &self,
        dir: &policy::Directory,
        now: u64,
        preferred: Option<policy::Region>,
    ) -> policy::Decision {
        self.assess(dir, now, preferred).decision
    }
    pub fn assess(
        &self,
        dir: &policy::Directory,
        now: u64,
        preferred: Option<policy::Region>,
    ) -> policy::Assessment {
        let preferences: Vec<_> = preferred.into_iter().collect();
        policy::evaluate(
            dir,
            &self.target,
            &self.baseline,
            &self.candidates,
            now,
            &preferences,
        )
    }
    pub fn candidate_count(&self) -> usize {
        self.candidates.len()
    }
    pub fn target_label(&self) -> String {
        // Do not display unbounded or invalid method text from a rejected
        // measurement. Numeric address and valid method are local UI only.
        if !game_id_valid(&self.target.method_id) || self.target.endpoint.port() == 0 {
            return "Invalid target metadata (details withheld)".into();
        }
        format!(
            "{} · {:?} · {}",
            self.target.endpoint, self.target.protocol, self.target.method_id
        )
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPin {
    pub game: String,
    pub region: Option<policy::Region>,
    pub relay: Option<String>,
    pub helper_id: String,
    pub profile_path: String,
}
#[derive(Default)]
pub struct SessionGuard {
    active: Option<SessionPin>,
}
impl SessionGuard {
    pub fn pin(&mut self, selection: SessionPin) -> Result<(), String> {
        if self.active.is_some() {
            return Err("End the pinned session before selecting another route.".into());
        }
        self.active = Some(selection);
        Ok(())
    }
    pub fn active(&self) -> Option<&SessionPin> {
        self.active.as_ref()
    }
    pub fn unpin(&mut self) {
        self.active = None;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn approval_requires_review_and_private_socket() {
        let mut rows =
            stage_manifest("relay-a\toperator\tparis\t10.1.2.3:19090\tprofile-a").unwrap();
        assert!(!rows[0].approved);
        assert!(import_reviewed(&rows, "cs2").is_err());
        rows[0].approved = true;
        let d = import_reviewed(&rows, "cs2").unwrap();
        assert_eq!(d.relays_for("cs2").count(), 1);
        assert_eq!(d.relays_for("other").count(), 0);
        assert!(stage_manifest("a\toperator\tparis\t192.0.2.1:19090\tp").is_err());
        assert!(stage_manifest("a\toperator\tparis\t10.1.2.3:19090\t../secret").is_err());
    }
    #[test]
    fn staged_review_has_shared_strict_errors_and_redacted_summary() {
        let first = "sensitive-id\tprivate-provider\tparis\t10.1.2.3:19090\tprivate-profile";
        let rows = stage_manifest(first).unwrap();
        let summary = manifest_summary(&rows);
        assert_eq!(summary, "1 valid metadata row(s) across 1 region(s). Syntax only; no authorization or connectivity verified.");
        assert!(
            !summary.contains("private-")
                && !summary.contains("10.1.2.3")
                && !summary.contains("sensitive-id")
        );
        assert!(!rows[0].approved);
        let duplicate =
            format!("{first}\nother\tprivate-provider\tparis\t10.1.2.4:19090\tprivate-profile");
        let error = stage_manifest(&duplicate).unwrap_err();
        assert_eq!(
            error,
            "Manifest rejected at line 2: Duplicate local profile identifier."
        );
        assert!(!error.contains("private-") && !error.contains("10.1.2.4"));
    }
    #[test]
    fn pin_requires_explicit_unpin() {
        let mut g = SessionGuard::default();
        let a = SessionPin {
            game: "cs2".into(),
            region: Some(policy::Region::Paris),
            relay: Some("a".into()),
            helper_id: "qa".into(),
            profile_path: "fixture.conf".into(),
        };
        g.pin(a.clone()).unwrap();
        let mut b = a.clone();
        b.game = "custom".into();
        assert!(g.pin(b.clone()).is_err());
        assert_eq!(g.active(), Some(&a));
        g.unpin();
        g.pin(b.clone()).unwrap();
        assert_eq!(g.active(), Some(&b));
    }
    #[test]
    fn rounds_never_rank_handshake_or_stale() {
        let mut rows = stage_manifest("a\toperator\tparis\t10.1.2.3:19090\tp").unwrap();
        rows[0].approved = true;
        let d = import_reviewed(&rows, "cs2").unwrap();
        let t = serde_json::json!({"game":"cs2","endpoint":"198.51.100.7:27015","protocol":"udp","method_id":"fixture"});
        let b = serde_json::json!({"path":{"type":"direct"},"target":t,"kind":"authorized_target_rtt","sampled_at_unix_s":1000,"sent":10,"received":10,"median_us":40000,"jitter_us":0});
        let c = serde_json::json!({"path":{"type":"relay","id":"a"},"target":t,"kind":"relay_tcp_handshake","sampled_at_unix_s":1000,"sent":10,"received":10,"median_us":20000,"jitter_us":0});
        let mut j = serde_json::json!({"version":1,"target":t,"baseline":b,"candidates":[c]});
        assert!(parse_round(&j.to_string(), "cs2", false).is_err());
        let r = parse_round(&j.to_string(), "cs2", true).unwrap();
        assert_eq!(
            r.decide(&d, 1020, None).selection,
            policy::Selection::Direct
        );
        j["candidates"][0]["kind"] = "authorized_target_rtt".into();
        let r = parse_round(&j.to_string(), "cs2", true).unwrap();
        assert!(
            matches!(r.decide(&d,1020,None).selection,policy::Selection::Relay(x) if x.id=="a")
        );
        assert_eq!(
            r.decide(&d, 1500, None).selection,
            policy::Selection::Direct
        );
    }
}
