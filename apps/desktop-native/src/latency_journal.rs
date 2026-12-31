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
                "Journal is full. Copy the saved report or clear the journal before adding more."
                    .into(),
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
    /// Clear only the validated journal after the user explicitly confirms.
    /// No raw config, profile, app data or unrelated files are removed.
    pub fn clear(&self) -> Result<(), String> {
        if !self.check_dir(false)? {
            return Ok(());
        }
        let _lock = Lock::acquire(self.dir().join(LOCK))?;
        self.load()?;
        match fs::remove_file(self.path()) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err("Cannot clear journal; existing data was preserved.".into()),
        }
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
}
