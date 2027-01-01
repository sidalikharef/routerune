//! Opt-in local history for manual comparisons. No raw ping text, free-form
//! labels, endpoints, interface IDs, provider details or credentials are stored.
use crate::ping_compare::{comparison_from_stats, Comparison, Stats, Verdict};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

pub const MAX_SESSIONS: usize = 30;
const MAX_BYTES: u64 = 32 * 1024;
const VERSION: u32 = 1;
const PORTABLE_KIND: &str = "routerune_portable_latency_journal";
const PORTABLE_VERSION: u32 = 1;
pub const PORTABLE_MAX_BYTES: usize = MAX_BYTES as usize;
const APP_DIR: &str = "cc.sidalikharef.RouteRune";
const FILE: &str = "latency-journal-v1.json";
const LOCK: &str = ".latency-journal-v1.lock";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameTag {
    #[default]
    Private,
    LeagueOfLegends,
    CounterStrike2,
    Valorant,
    Other,
}
impl GameTag {
    pub const ALL: [Self; 5] = [
        Self::Private,
        Self::LeagueOfLegends,
        Self::CounterStrike2,
        Self::Valorant,
        Self::Other,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Private => "Not specified",
            Self::LeagueOfLegends => "League of Legends",
            Self::CounterStrike2 => "Counter-Strike 2",
            Self::Valorant => "Valorant",
            Self::Other => "Other game",
        }
    }
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RegionTag {
    #[default]
    Private,
    EuropeWest,
    EuropeEast,
    NorthAmerica,
    SouthAmerica,
    MiddleEastAfrica,
    AsiaPacific,
    Other,
}
impl RegionTag {
    pub const ALL: [Self; 8] = [
        Self::Private,
        Self::EuropeWest,
        Self::EuropeEast,
        Self::NorthAmerica,
        Self::SouthAmerica,
        Self::MiddleEastAfrica,
        Self::AsiaPacific,
        Self::Other,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Private => "Not specified",
            Self::EuropeWest => "Europe West",
            Self::EuropeEast => "Europe East",
            Self::NorthAmerica => "North America",
            Self::SouthAmerica => "South America",
            Self::MiddleEastAfrica => "Middle East / Africa",
            Self::AsiaPacific => "Asia Pacific",
            Self::Other => "Other region",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Session {
    timestamp_utc: u64,
    pub game: GameTag,
    pub region: RegionTag,
    direct_before: Stats,
    tunnel: Stats,
    direct_after: Stats,
    connection_problem: bool,
}

impl Session {
    pub fn now(comparison: Comparison, game: GameTag, region: RegionTag) -> Result<Self, String> {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "System clock unavailable.")?
            .as_secs();
        Self::new(time, comparison, game, region)
    }
    fn new(
        timestamp_utc: u64,
        c: Comparison,
        game: GameTag,
        region: RegionTag,
    ) -> Result<Self, String> {
        let session = Self {
            timestamp_utc,
            game,
            region,
            direct_before: c.direct_before,
            tunnel: c.tunnel,
            direct_after: c.direct_after,
            connection_problem: c.verdict == Verdict::ConnectionProblem,
        };
        session.validate()?;
        Ok(session)
    }
    fn validate(&self) -> Result<(), String> {
        self.date()
            .ok_or("Journal timestamp is outside the supported UTC range.")?;
        self.comparison()?;
        Ok(())
    }
    pub fn comparison(&self) -> Result<Comparison, String> {
        comparison_from_stats(
            self.direct_before,
            self.tunnel,
            self.direct_after,
            self.connection_problem,
        )
        .map_err(str::to_owned)
    }
    /// A bounded Gregorian calendar conversion. Date/time is UTC and minute
    /// precision, not local timezone or location metadata.
    pub fn date(&self) -> Option<String> {
        if self.timestamp_utc >= 4_133_980_800 {
            // first second of 2101
            return None;
        }
        let mut days = self.timestamp_utc / 86400;
        let clock = self.timestamp_utc % 86400;
        let leap = |year: u64| {
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
        };
        let mut year = 1970;
        while days >= if leap(year) { 366 } else { 365 } {
            days -= if leap(year) { 366 } else { 365 };
            year += 1;
        }
        let months = [
            31,
            if leap(year) { 29 } else { 28 },
            31,
            30,
            31,
            30,
            31,
            31,
            30,
            31,
            30,
            31,
        ];
        let mut month = 0;
        while days >= months[month] {
            days -= months[month];
            month += 1;
        }
        Some(format!(
            "{year:04}-{:02}-{:02} {:02}:{:02} UTC",
            month + 1,
            days + 1,
            clock / 3600,
            clock % 3600 / 60
        ))
    }
    fn portable_minute(self) -> Self {
        // Existing journal retains its original local timestamp; only the
        // portable copy and its dedupe identity use UTC minute precision.
        Self {
            timestamp_utc: self.timestamp_utc - self.timestamp_utc % 60,
            ..self
        }
    }
    pub fn summary(&self) -> Result<String, String> {
        self.validate()?;
        let c = self.comparison()?;
        let verdict = match c.verdict {
            Verdict::LowerInThisSample => "Lower in this sample; repeat before concluding.",
            Verdict::NoClearGain => "No clear improvement; keep direct.",
            Verdict::UnstableBaseline => "Direct baseline changed; repeat comparison.",
            Verdict::ConnectionProblem => "Connection problem; stop testing and keep direct.",
        };
        let mut report = format!(
            "{} · {} · {}\nSamples per round: {}\nDirect before: {:.1} ms median, {} ms p95\nTunnel: {:.1} ms median, {} ms p95\nDirect after: {:.1} ms median, {} ms p95\nVerdict: {verdict}",
            self.date().ok_or("Invalid date.")?, self.game.label(), self.region.label(),
            c.direct_before.count, c.direct_before.median_ms, c.direct_before.p95_ms,
            c.tunnel.median_ms, c.tunnel.p95_ms, c.direct_after.median_ms, c.direct_after.p95_ms
        );
        if matches!(c.verdict, Verdict::LowerInThisSample | Verdict::NoClearGain) {
            report.push_str(&format!(
                "\nLower direct median − tunnel median: {:+.1} ms",
                c.conservative_gain_ms
            ));
        }
        Ok(report)
    }
}

pub fn redacted_report(sessions: &[Session]) -> Result<String, String> {
    if sessions.is_empty() || sessions.len() > MAX_SESSIONS {
        return Err("Select one or more valid saved comparisons.".into());
    }
    let mut report = String::from("RouteRune · manual latency observations\nUser-entered aggregates, not verified identical network paths, automatic recommendations, packet loss estimates or a guarantee. No host, IP, profile ID, credentials, raw readings or free-text label included.\n");
    for session in sessions {
        report.push('\n');
        report.push_str(&session.summary()?);
        report.push('\n');
    }
    Ok(report)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PortableDocument {
    kind: String,
    version: u32,
    sessions: Vec<Session>,
}

/// Only validated saved aggregates and optional coarse tags are copied. This
/// schema is separate from the on-device file and rounds timestamps to minutes.
pub fn portable_json(sessions: &[Session]) -> Result<String, String> {
    if sessions.is_empty() || sessions.len() > MAX_SESSIONS {
        return Err("Select one or more valid saved comparisons.".into());
    }
    for session in sessions {
        session.validate()?;
    }
    let text = serde_json::to_string_pretty(&PortableDocument {
        kind: PORTABLE_KIND.into(),
        version: PORTABLE_VERSION,
        sessions: sessions
            .iter()
            .copied()
            .map(Session::portable_minute)
            .collect(),
    })
    .map_err(|_| "Cannot encode portable comparisons.")?;
    if text.len() > PORTABLE_MAX_BYTES {
        return Err("Portable comparisons exceed the size limit.".into());
    }
    Ok(text)
}

/// Reviewed append-only proposal. No write or authorization until the caller
/// explicitly requests merge; the exact existing snapshot must still match.
pub struct PortableReview {
    existing: Vec<Session>,
    additions: Vec<Session>,
    skipped: usize,
}
impl PortableReview {
    pub fn additions(&self) -> &[Session] {
        &self.additions
    }
    pub fn existing_count(&self) -> usize {
        self.existing.len()
    }
    pub fn new_count(&self) -> usize {
        self.additions.len()
    }
    pub fn skipped_count(&self) -> usize {
        self.skipped
    }
    pub fn total_after(&self) -> usize {
        self.existing.len() + self.additions.len()
    }
}
/// One selected position in the exact validated local journal snapshot.
/// Identical sessions may occur; a reviewed position removes exactly one.
pub struct DeleteReview {
    existing: Vec<Session>,
    index: usize,
}
impl DeleteReview {
    pub fn index(&self) -> usize {
        self.index
    }
    pub fn session(&self) -> Session {
        self.existing[self.index]
    }
}
/// Exact full-journal snapshot reviewed before clearing. Consumed on the
/// explicit confirmation; an intervening write requires another review.
pub struct ClearReview {
    existing: Vec<Session>,
}
impl ClearReview {
    pub fn count(&self) -> usize {
        self.existing.len()
    }
}
fn parse_portable(text: &str) -> Result<Vec<Session>, String> {
    if text.len() > PORTABLE_MAX_BYTES {
        return Err("Portable comparisons exceed 32 KiB. Existing data was not changed.".into());
    }
    let doc: PortableDocument = serde_json::from_str(text)
        .map_err(|_| "Invalid portable comparison format. Existing data was not changed.")?;
    if doc.kind != PORTABLE_KIND
        || doc.version != PORTABLE_VERSION
        || doc.sessions.is_empty()
        || doc.sessions.len() > MAX_SESSIONS
    {
        return Err(
            "Unsupported or oversized portable comparisons. Existing data was not changed.".into(),
        );
    }
    for session in &doc.sessions {
        session.validate()?;
        if session.timestamp_utc % 60 != 0 {
            return Err("Portable timestamps must use UTC minute precision.".into());
        }
    }
    Ok(doc.sessions)
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    sessions: Vec<Session>,
}
impl Document {
    fn checked(self) -> Result<Vec<Session>, String> {
        if self.version != VERSION || self.sessions.len() > MAX_SESSIONS {
            return Err("Unsupported or oversized journal. Existing data was not changed.".into());
        }
        for session in &self.sessions {
            session.validate()?;
        }
        Ok(self.sessions)
    }
}

#[derive(Debug, Clone)]
pub struct Journal {
    root: PathBuf,
}
impl Journal {
    pub fn local() -> Result<Self, String> {
        let root = if cfg!(target_os = "windows") {
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "linux") {
            std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .or_else(|| {
                    std::env::var_os("HOME")
                        .map(PathBuf::from)
                        .filter(|p| p.is_absolute())
                        .map(|p| p.join(".local/share"))
                })
        } else {
            None
        }
        .filter(|p| p.is_absolute())
        .ok_or("Local user data directory unavailable.")?;
        Self::from_data_root(root)
    }
    /// Construct the same scoped journal beneath a caller-selected absolute
    /// user data root. Useful for portable local environments and tests.
    pub fn from_data_root(root: PathBuf) -> Result<Self, String> {
        if !root.is_absolute() {
            return Err("Local data root must be absolute.".into());
        }
        Ok(Self { root })
    }
    fn dir(&self) -> PathBuf {
        self.root.join(APP_DIR)
    }
    fn path(&self) -> PathBuf {
        self.dir().join(FILE)
    }

    fn check_dir(&self, create: bool) -> Result<bool, String> {
        let dir = self.dir();
        match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => Ok(true),
            Ok(_) => Err("Journal data directory is not a regular directory.".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !create {
                    return Ok(false);
                }
                fs::create_dir_all(&self.root)
                    .map_err(|_| "Cannot prepare local user data directory.")?;
                let mut builder = fs::DirBuilder::new();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::DirBuilderExt;
                    builder.mode(0o700);
                }
                match builder.create(&dir) {
                    Ok(()) => Ok(true),
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        self.check_dir(false)
                    }
                    Err(_) => Err("Cannot create local journal directory.".into()),
                }
            }
            Err(_) => Err("Cannot inspect local journal directory.".into()),
        }
    }
    /// Read only. Opening an empty journal never creates files or directories.
    pub fn load(&self) -> Result<Vec<Session>, String> {
        if !self.check_dir(false)? {
            return Ok(vec![]);
        }
        let path = self.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(_) => return Err("Cannot inspect saved journal.".into()),
        };
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_BYTES {
            return Err(
                "Journal is not a bounded regular file. Existing data was not changed.".into(),
            );
        }
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|_| "Cannot read local journal.")?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Cannot read local journal.")?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("Local journal exceeds its size limit.".into());
        }
        let document: Document = serde_json::from_slice(&bytes)
            .map_err(|_| "Invalid journal format. Existing data was not changed.")?;
        document.checked()
    }
    /// Read-only staged review. Canonical duplicate identity is exact validated
    /// aggregate + optional tags + connection flag + UTC minute. Existing
    /// record values and original timestamp precision are retained; a
    /// duplicate-only merge performs no write.
    pub fn review_portable(&self, text: &str) -> Result<PortableReview, String> {
        let incoming = parse_portable(text)?;
        let existing = self.load()?;
        let mut known: Vec<_> = existing
            .iter()
            .copied()
            .map(Session::portable_minute)
            .collect();
        let mut additions = Vec::new();
        let mut skipped = 0;
        for session in incoming {
            if known.contains(&session) {
                skipped += 1;
            } else {
                known.push(session);
                additions.push(session);
            }
        }
        if existing.len() + additions.len() > MAX_SESSIONS {
            return Err("Not enough journal capacity for this entire import. Existing data was not changed.".into());
        }
        Ok(PortableReview {
            existing,
            additions,
            skipped,
        })
    }

    /// Explicit merge rechecks the exact reviewed local state under the
    /// existing private journal lock; append only and commit via atomic writer.
    pub fn merge_portable(&self, review: &PortableReview) -> Result<Vec<Session>, String> {
        if review.additions.is_empty() {
            // Duplicate-only review performs no write or directory creation.
            let current = self.load()?;
            if current != review.existing {
                return Err("Local journal changed; review the portable comparisons again.".into());
            }
            return Ok(current);
        }
        if !self.check_dir(true)? {
            return Err("Cannot prepare local journal.".into());
        }
        let _lock = Lock::acquire(self.dir().join(LOCK))?;
        let mut current = self.load()?;
        if current != review.existing {
            return Err("Local journal changed; review the portable comparisons again.".into());
        }
        if current.len() + review.additions.len() > MAX_SESSIONS {
            return Err("Not enough journal capacity for this entire import. Existing data was not changed.".into());
        }
        current.extend(review.additions.iter().copied());
        self.write(&current)?;
        Ok(current)
    }
    /// Read-only review of exactly the row the UI displayed. Reject an
    /// already-stale visible snapshot before offering destructive confirmation.
    pub fn review_delete(
        &self,
        displayed: &[Session],
        index: usize,
    ) -> Result<DeleteReview, String> {
        if index >= displayed.len() {
            return Err("Select an existing saved comparison.".into());
        }
        let existing = self.load()?;
        if existing != displayed {
            return Err("Local journal changed; refresh before deleting a comparison.".into());
        }
        Ok(DeleteReview { existing, index })
    }
    /// Explicit per-entry deletion. Recheck under the private lock and replace
    /// the bounded validated document atomically, retaining every other row.
    /// No new directory is created if the reviewed journal vanished.
    pub fn delete_reviewed(&self, review: DeleteReview) -> Result<Vec<Session>, String> {
        if !self.check_dir(false)? {
            return Err("Local journal changed; refresh before deleting a comparison.".into());
        }
        let _lock = Lock::acquire(self.dir().join(LOCK))?;
        let mut current = self.load()?;
        if current != review.existing || current.get(review.index) != Some(&review.session()) {
            return Err("Local journal changed; refresh before deleting a comparison.".into());
        }
        current.remove(review.index);
        self.write(&current)?;
        Ok(current)
    }
    /// Explicit Save, serialized across instances and committed as a single
    /// atomic replacement. A corrupted journal is never silently overwritten.
    pub fn save(&self, session: Session) -> Result<Vec<Session>, String> {
        session.validate()?;
        if !self.check_dir(true)? {
            return Err("Cannot prepare local journal.".into());
        }
        let _lock = Lock::acquire(self.dir().join(LOCK))?;
        let mut sessions = self.load()?;
        if sessions.len() >= MAX_SESSIONS {
            return Err(
                "Journal is full. Remove unneeded saved comparisons before adding more.".into(),
            );
        }
        sessions.insert(0, session);
        self.write(&sessions)?;
        Ok(sessions)
    }
    fn write(&self, sessions: &[Session]) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(&Document {
            version: VERSION,
            sessions: sessions.to_vec(),
        })
        .map_err(|_| "Cannot encode journal.")?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("Journal exceeds its size limit.".into());
        }
        static NONCE: AtomicU64 = AtomicU64::new(0);
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "System clock unavailable.")?
            .as_nanos();
        let temp = self.dir().join(format!(
            ".latency-journal-tmp-{time:x}-{}-{}",
            std::process::id(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = private_new(&temp).map_err(|_| "Cannot stage local journal.")?;
        let result = file.write_all(&bytes).and_then(|_| file.sync_all());
        drop(file);
        let result = result.and_then(|_| fs::rename(&temp, self.path()));
        if result.is_err() {
            let _ = fs::remove_file(&temp);
            return Err("Cannot save journal. Previous data was preserved.".into());
        }
        Ok(())
    }
    /// Read-only review of the exact displayed entire journal.
    pub fn review_clear(&self, displayed: &[Session]) -> Result<ClearReview, String> {
        let existing = self.load()?;
        if existing != displayed || existing.is_empty() {
            return Err("Local journal changed or is empty; refresh before clearing.".into());
        }
        Ok(ClearReview { existing })
    }
    /// Explicit confirmed clear rechecks the same complete snapshot under the
    /// existing lock. Never delete entries added after the user's review.
    pub fn clear_reviewed(&self, review: ClearReview) -> Result<(), String> {
        if !self.check_dir(false)? {
            return if review.existing.is_empty() {
                Ok(())
            } else {
                Err("Local journal changed; refresh before clearing.".into())
            };
        }
        let _lock = Lock::acquire(self.dir().join(LOCK))?;
        if self.load()? != review.existing {
            return Err("Local journal changed; refresh before clearing.".into());
        }
        match fs::remove_file(self.path()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && review.existing.is_empty() => {
                Ok(())
            }
            Err(_) => Err("Cannot clear journal; existing data was preserved.".into()),
        }
    }
    /// Compatibility for direct callers. Snapshot before locking and still
    /// fail closed on intervening changes; native UI uses review + confirm.
    pub fn clear(&self) -> Result<(), String> {
        let existing = self.load()?;
        self.clear_reviewed(ClearReview { existing })
    }
}

fn private_new(path: &Path) -> std::io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}
struct Lock(PathBuf);
impl Lock {
    fn acquire(path: PathBuf) -> Result<Self, String> {
        private_new(&path).map_err(|_| "Journal busy or locked. Close other RouteRune windows; if this persists after a crash, inspect the local journal lock file before retrying.")?;
        Ok(Self(path))
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ping_compare::{compare, Verdict};

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static ID: AtomicU64 = AtomicU64::new(0);
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let path = std::env::temp_dir().join(format!(
                "routerune-journal-test-{}-{now}-{}",
                std::process::id(),
                ID.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn journal(&self) -> Journal {
            Journal {
                root: self.0.clone(),
            }
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn values(ms: u32) -> String {
        vec![ms.to_string(); 10].join(" ")
    }
    fn session(before: u32, via: u32, after: u32, problem: bool) -> Session {
        let c = compare(&values(before), &values(via), &values(after), true, problem).unwrap();
        Session::new(1_704_067_200, c, GameTag::Private, RegionTag::Private).unwrap()
    }

    #[test]
    fn save_load_and_clear_explicitly_without_unrelated_changes() {
        let temp = Temp::new();
        let journal = temp.journal();
        assert_eq!(journal.load().unwrap(), vec![]);
        assert!(!journal.dir().exists(), "read must not create storage");
        let first = session(70, 60, 71, false);
        let second = session(50, 56, 50, false);
        assert_eq!(journal.save(first).unwrap(), vec![first]);
        assert_eq!(journal.save(second).unwrap(), vec![second, first]);
        // A fresh Journal instance sees history from the prior session.
        assert_eq!(temp.journal().load().unwrap(), vec![second, first]);
        let unrelated = journal.dir().join("user-settings.txt");
        fs::write(&unrelated, "unchanged").unwrap();
        journal.clear().unwrap();
        assert!(!journal.path().exists());
        assert_eq!(fs::read_to_string(unrelated).unwrap(), "unchanged");
        assert!(journal.load().unwrap().is_empty());
    }

    #[test]
    fn reports_derive_verdict_and_hide_invalid_gain() {
        let good = session(70, 60, 72, false);
        let bad = session(80, 50, 55, false);
        let disconnected = session(70, 40, 70, true);
        assert_eq!(
            good.comparison().unwrap().verdict,
            Verdict::LowerInThisSample
        );
        assert!(good.summary().unwrap().contains("+10.0 ms"));
        assert!(!bad.summary().unwrap().contains("median −"));
        assert!(!disconnected.summary().unwrap().contains("median −"));
        let report = redacted_report(&[good, disconnected]).unwrap();
        assert!(report.contains("2024-01-01 00:00 UTC"));
        assert!(report.contains("Not specified"));
        assert!(report.contains("Connection problem"));
        assert!(report.contains("not verified identical network paths"));
        let json = serde_json::to_value(good).unwrap();
        let keys: std::collections::BTreeSet<_> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "timestamp_utc",
                "game",
                "region",
                "direct_before",
                "tunnel",
                "direct_after",
                "connection_problem"
            ]
            .into_iter()
            .collect()
        );
    }

    #[test]
    fn calendar_is_utc_and_bounded() {
        let mut s = session(70, 60, 70, false);
        for (seconds, expected) in [
            (0, "1970-01-01 00:00 UTC"),
            (951_782_400, "2000-02-29 00:00 UTC"),
            (1_709_251_200, "2024-03-01 00:00 UTC"),
            (4_102_444_799, "2099-12-31 23:59 UTC"),
        ] {
            s.timestamp_utc = seconds;
            assert_eq!(s.date().as_deref(), Some(expected));
        }
        s.timestamp_utc = u64::MAX;
        assert!(s.validate().is_err());
    }

    #[test]
    fn malformed_aggregate_or_extra_field_cannot_be_loaded_and_is_not_erased() {
        let temp = Temp::new();
        let journal = temp.journal();
        let valid = session(70, 60, 70, false);
        journal.save(valid).unwrap();
        let mut doc: serde_json::Value =
            serde_json::from_slice(&fs::read(journal.path()).unwrap()).unwrap();
        doc["sessions"][0]["tunnel"]["median_ms"] = serde_json::json!(0);
        let damaged = serde_json::to_vec(&doc).unwrap();
        fs::write(journal.path(), &damaged).unwrap();
        assert!(journal.load().is_err());
        assert!(journal.save(valid).is_err());
        assert!(journal.clear().is_err());
        assert_eq!(fs::read(journal.path()).unwrap(), damaged);
        doc["sessions"][0]["tunnel"]["median_ms"] = serde_json::json!(60);
        doc["sessions"][0]["private_text"] = serde_json::json!("not allowed");
        fs::write(journal.path(), serde_json::to_vec(&doc).unwrap()).unwrap();
        assert!(journal.load().is_err());
    }

    #[test]
    fn full_or_locked_journal_is_not_overwritten() {
        let temp = Temp::new();
        let journal = temp.journal();
        let s = session(70, 60, 70, false);
        for _ in 0..MAX_SESSIONS {
            journal.save(s).unwrap();
        }
        let bytes = fs::read(journal.path()).unwrap();
        assert!(journal.save(s).is_err());
        assert_eq!(fs::read(journal.path()).unwrap(), bytes);
        let lock = Lock::acquire(journal.dir().join(LOCK)).unwrap();
        assert!(journal.clear().is_err());
        assert!(journal.save(s).is_err());
        assert_eq!(fs::read(journal.path()).unwrap(), bytes);
        drop(lock);
        journal.clear().unwrap();
    }

    #[test]
    fn portable_rounds_time_only_and_rejects_unrecognized_or_invalid_data() {
        let mut original = session(70, 60, 72, false);
        original.timestamp_utc += 37;
        original.game = GameTag::CounterStrike2;
        let text = portable_json(&[original]).unwrap();
        assert!(!text.contains("1704067237"));
        assert!(text.contains("1704067200"));
        let item = parse_portable(&text).unwrap()[0];
        assert_eq!(item, original.portable_minute());
        assert_eq!(item.comparison().unwrap(), original.comparison().unwrap());
        assert_eq!(original.timestamp_utc, 1_704_067_237);
        let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(doc["kind"], PORTABLE_KIND);
        assert_eq!(doc["version"], PORTABLE_VERSION);
        let fields = doc["sessions"][0].as_object().unwrap();
        assert_eq!(fields.len(), 7);
        for field in [
            "timestamp_utc",
            "game",
            "region",
            "direct_before",
            "tunnel",
            "direct_after",
            "connection_problem",
        ] {
            assert!(fields.contains_key(field));
        }
        for (field, raw) in [
            ("timestamp_utc", serde_json::json!(1_704_067_237)),
            ("game", serde_json::json!("unrecognized-private-game")),
            ("profile", serde_json::json!("private-file-identifier")),
            ("verdict", serde_json::json!("fake-improvement")),
        ] {
            let mut bad = doc.clone();
            bad["sessions"][0][field] = raw;
            assert!(parse_portable(&bad.to_string()).is_err());
        }
        let mut bad = doc.clone();
        bad["sessions"][0]["tunnel"]["p95_ms"] = serde_json::json!(1);
        assert!(parse_portable(&bad.to_string()).is_err());
        let mut bad = doc.clone();
        bad["sessions"][0]["tunnel"]["count"] = serde_json::json!(11);
        assert!(parse_portable(&bad.to_string()).is_err());
        let mut bad = doc.clone();
        bad["version"] = serde_json::json!(999);
        assert!(parse_portable(&bad.to_string()).is_err());
        assert!(parse_portable(&"x".repeat(PORTABLE_MAX_BYTES + 1)).is_err());
        assert!(portable_json(&[original; 31]).is_err());
        assert!(portable_json(&[]).is_err());
        let temp = Temp::new();
        let journal = temp.journal();
        assert!(journal.review_portable("private-malformed-json").is_err());
        assert!(!journal.dir().exists());
    }
    #[test]
    fn reviewed_portable_merge_is_append_only_deduplicated_and_idempotent() {
        let temp = Temp::new();
        let journal = temp.journal();
        let mut first = session(70, 60, 70, false);
        first.timestamp_utc += 37;
        journal.save(first).unwrap();
        let before = fs::read(journal.path()).unwrap();
        let new = session(80, 59, 80, true);
        let text = portable_json(&[first, new, new]).unwrap();
        let review = journal.review_portable(&text).unwrap();
        assert_eq!(review.existing_count(), 1);
        assert_eq!(review.new_count(), 1);
        assert_eq!(review.skipped_count(), 2);
        assert_eq!(review.total_after(), 2);
        assert_eq!(review.additions(), &[new.portable_minute()]);
        assert_eq!(fs::read(journal.path()).unwrap(), before);
        assert_eq!(
            journal.merge_portable(&review).unwrap(),
            vec![first, new.portable_minute()]
        );
        let merged = fs::read(journal.path()).unwrap();
        let duplicate_review = journal.review_portable(&text).unwrap();
        assert_eq!(duplicate_review.new_count(), 0);
        assert_eq!(duplicate_review.skipped_count(), 3);
        assert_eq!(
            journal.merge_portable(&duplicate_review).unwrap(),
            vec![first, new.portable_minute()]
        );
        assert_eq!(fs::read(journal.path()).unwrap(), merged);
        assert_eq!(
            journal.load().unwrap()[1].comparison().unwrap().verdict,
            Verdict::ConnectionProblem
        );
    }
    #[test]
    fn portable_merge_fails_closed_on_stale_review_lock_corruption_and_capacity() {
        let temp = Temp::new();
        let journal = temp.journal();
        let old = session(70, 60, 70, false);
        let another = session(71, 61, 71, false);
        let imported = session(90, 60, 90, false);
        let second_imported = session(91, 60, 91, false);
        journal.save(old).unwrap();
        let text = portable_json(&[imported]).unwrap();
        let review = journal.review_portable(&text).unwrap();
        let before = fs::read(journal.path()).unwrap();
        let lock = Lock::acquire(journal.dir().join(LOCK)).unwrap();
        assert!(journal.merge_portable(&review).is_err());
        assert_eq!(fs::read(journal.path()).unwrap(), before);
        drop(lock);
        journal.save(another).unwrap();
        let changed = fs::read(journal.path()).unwrap();
        assert!(journal.merge_portable(&review).is_err());
        assert_eq!(fs::read(journal.path()).unwrap(), changed);
        let review = journal.review_portable(&text).unwrap();
        fs::write(journal.path(), b"malformed local journal").unwrap();
        assert!(journal.merge_portable(&review).is_err());
        assert_eq!(
            fs::read(journal.path()).unwrap(),
            b"malformed local journal"
        );

        let other_temp = Temp::new();
        let full = other_temp.journal();
        for _ in 0..29 {
            full.save(old).unwrap();
        }
        let before = fs::read(full.path()).unwrap();
        assert!(full
            .review_portable(&portable_json(&[imported, second_imported]).unwrap())
            .is_err());
        assert_eq!(fs::read(full.path()).unwrap(), before);
        let review = full.review_portable(&text).unwrap();
        assert_eq!(review.total_after(), 30);
        full.merge_portable(&review).unwrap();
        assert_eq!(full.load().unwrap().len(), 30);
    }

    #[test]
    fn oversized_file_is_not_read_or_removed() {
        let temp = Temp::new();
        let journal = temp.journal();
        fs::create_dir(journal.dir()).unwrap();
        fs::write(journal.path(), vec![b'x'; MAX_BYTES as usize + 1]).unwrap();
        assert!(journal.load().is_err());
        assert!(journal.clear().is_err());
        assert!(journal.path().exists());
    }

    #[cfg(unix)]
    #[test]
    fn private_permissions_and_symlinked_app_directory_refused() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let temp = Temp::new();
        let journal = temp.journal();
        let session = session(70, 60, 70, false);
        journal.save(session).unwrap();
        assert_eq!(
            fs::metadata(journal.dir()).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(
            fs::metadata(journal.path()).unwrap().permissions().mode() & 0o777,
            0o600
        );
        journal.clear().unwrap();
        fs::remove_dir(journal.dir()).unwrap();
        let outside = temp.0.join("unrelated");
        fs::create_dir(&outside).unwrap();
        symlink(&outside, journal.dir()).unwrap();
        assert!(journal.load().is_err());
        assert!(journal.save(session).is_err());
        assert!(journal.clear().is_err());
        assert_eq!(fs::read_dir(outside).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_journal_is_never_followed_or_removed() {
        use std::os::unix::fs::symlink;
        let temp = Temp::new();
        let journal = temp.journal();
        fs::create_dir(journal.dir()).unwrap();
        let elsewhere = temp.0.join("unrelated");
        fs::write(&elsewhere, "keep").unwrap();
        symlink(&elsewhere, journal.path()).unwrap();
        assert!(journal.load().is_err());
        assert!(journal.save(session(70, 60, 70, false)).is_err());
        assert!(journal.clear().is_err());
        assert!(fs::symlink_metadata(journal.path())
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(fs::read_to_string(elsewhere).unwrap(), "keep");
    }
    #[test]
    fn delete_reviewed_exact_position_retains_other_rows_even_with_identical_duplicates() {
        let temp = Temp::new();
        let journal = temp.journal();
        let first = session(80, 60, 82, false);
        let other = session(40, 50, 42, false);
        journal.save(first).unwrap();
        journal.save(other).unwrap();
        let snapshot = journal.save(first).unwrap();
        assert_eq!(snapshot, vec![first, other, first]);
        let unrelated = journal.dir().join("unrelated.txt");
        fs::write(&unrelated, "preserve").unwrap();
        let review = journal.review_delete(&snapshot, 2).unwrap();
        assert_eq!(review.index(), 2);
        assert_eq!(review.session(), first);
        assert_eq!(journal.load().unwrap(), snapshot, "review cannot write");
        let stale_review = journal.review_delete(&snapshot, 2).unwrap();
        assert_eq!(journal.delete_reviewed(review).unwrap(), vec![first, other]);
        assert!(
            journal.delete_reviewed(stale_review).is_err(),
            "single use against exact snapshot"
        );
        assert_eq!(journal.load().unwrap(), vec![first, other]);
        assert_eq!(fs::read_to_string(unrelated).unwrap(), "preserve");
        let displayed = journal.load().unwrap();
        let review = journal.review_delete(&displayed, 0).unwrap();
        assert_eq!(journal.delete_reviewed(review).unwrap(), vec![other]);
        let displayed = journal.load().unwrap();
        assert!(journal
            .delete_reviewed(journal.review_delete(&displayed, 0).unwrap())
            .unwrap()
            .is_empty());
        assert!(journal.path().is_file(), "empty validated journal retained");
        assert!(journal.load().unwrap().is_empty());
    }

    #[test]
    fn per_entry_delete_rejects_stale_lock_corruption_and_missing_journal() {
        let temp = Temp::new();
        let journal = temp.journal();
        let a = session(80, 60, 82, false);
        let b = session(60, 65, 60, false);
        let displayed = journal.save(a).unwrap();
        let review = journal.review_delete(&displayed, 0).unwrap();
        let newest = journal.save(b).unwrap();
        let bytes = fs::read(journal.path()).unwrap();
        assert!(journal.review_delete(&displayed, 0).is_err());
        assert!(journal.review_delete(&newest, 2).is_err());
        assert!(journal.delete_reviewed(review).is_err());
        assert_eq!(fs::read(journal.path()).unwrap(), bytes);
        let review = journal.review_delete(&newest, 1).unwrap();
        let corrupt_review = journal.review_delete(&newest, 1).unwrap();
        let missing_review = journal.review_delete(&newest, 1).unwrap();
        let lock = Lock::acquire(journal.dir().join(LOCK)).unwrap();
        assert!(journal.delete_reviewed(review).is_err());
        drop(lock);
        assert_eq!(fs::read(journal.path()).unwrap(), bytes);
        fs::write(journal.path(), b"corrupt").unwrap();
        assert!(journal.delete_reviewed(corrupt_review).is_err());
        assert_eq!(fs::read(journal.path()).unwrap(), b"corrupt");
        fs::remove_file(journal.path()).unwrap();
        fs::remove_dir(journal.dir()).unwrap();
        assert!(journal.delete_reviewed(missing_review).is_err());
        assert!(
            !journal.dir().exists(),
            "must not recreate vanished journal"
        );
    }
    #[test]
    fn clear_all_review_never_removes_rows_added_after_confirmation_or_locked_file() {
        let temp = Temp::new();
        let journal = temp.journal();
        let a = session(80, 60, 82, false);
        let b = session(60, 65, 60, false);
        let displayed = journal.save(a).unwrap();
        let review = journal.review_clear(&displayed).unwrap();
        assert_eq!(review.count(), 1);
        assert_eq!(journal.load().unwrap(), displayed);
        let updated = journal.save(b).unwrap();
        let bytes = fs::read(journal.path()).unwrap();
        assert!(journal.clear_reviewed(review).is_err());
        assert_eq!(fs::read(journal.path()).unwrap(), bytes);
        assert!(journal.review_clear(&displayed).is_err());
        let lock_review = journal.review_clear(&updated).unwrap();
        let valid_review = journal.review_clear(&updated).unwrap();
        let lock = Lock::acquire(journal.dir().join(LOCK)).unwrap();
        assert!(journal.clear_reviewed(lock_review).is_err());
        assert_eq!(fs::read(journal.path()).unwrap(), bytes);
        drop(lock);
        journal.clear_reviewed(valid_review).unwrap();
        assert!(!journal.path().exists());
    }
}
