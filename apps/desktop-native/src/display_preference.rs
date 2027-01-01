//! Optional local accessibility preference. Exactly one coarse display-size
//! preset, never connection, profile, identity, path or benchmark data.
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};

const APP_DIR: &str = "cc.sidalikharef.RouteRune";
const FILE: &str = "display-preference-v1.json";
const LOCK: &str = ".display-preference-v1.lock";
const MAX_BYTES: u64 = 128;
const VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DisplaySize {
    #[default]
    Standard,
    Larger,
    Largest,
}
impl DisplaySize {
    pub fn percent(self) -> u16 {
        match self {
            Self::Standard => 100,
            Self::Larger => 115,
            Self::Largest => 130,
        }
    }
    pub fn scale(self) -> f32 {
        f32::from(self.percent()) / 100.0
    }
    pub fn from_scale(scale: f32) -> Option<Self> {
        [Self::Standard, Self::Larger, Self::Largest]
            .into_iter()
            .find(|preset| (preset.scale() - scale).abs() < 0.001)
    }
    fn from_percent(value: u16) -> Option<Self> {
        match value {
            100 => Some(Self::Standard),
            115 => Some(Self::Larger),
            130 => Some(Self::Largest),
            _ => None,
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    version: u32,
    scale_percent: u16,
}

#[derive(Clone)]
pub struct DisplayStore {
    root: PathBuf,
}
impl DisplayStore {
    pub fn local() -> Result<Self, &'static str> {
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
        };
        Self::from_data_root(root.ok_or("Local display preference storage unavailable.")?)
    }
    pub fn from_data_root(root: PathBuf) -> Result<Self, &'static str> {
        if !root.is_absolute() {
            return Err("Local display preference storage unavailable.");
        }
        Ok(Self { root })
    }
    fn dir(&self) -> PathBuf {
        self.root.join(APP_DIR)
    }
    fn path(&self) -> PathBuf {
        self.dir().join(FILE)
    }
    fn check_dir(&self, create: bool) -> Result<bool, &'static str> {
        let dir = self.dir();
        match fs::symlink_metadata(&dir) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => Ok(true),
            Ok(_) => Err("Display preference directory is not a regular directory."),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                if !create {
                    return Ok(false);
                }
                fs::create_dir_all(&self.root)
                    .map_err(|_| "Cannot prepare local display preference directory.")?;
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
                    Err(_) => Err("Cannot prepare local display preference directory."),
                }
            }
            Err(_) => Err("Cannot inspect local display preference directory."),
        }
    }
    /// Opening the app only reads this one small preference. Missing storage
    /// never creates a directory, lock or preference.
    pub fn load(&self) -> Result<Option<DisplaySize>, &'static str> {
        if !self.check_dir(false)? {
            return Ok(None);
        }
        let path = self.path();
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("Cannot inspect display preference."),
        };
        if !meta.is_file() || meta.file_type().is_symlink() || meta.len() > MAX_BYTES {
            return Err("Display preference is not a bounded regular file.");
        }
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|_| "Cannot read display preference.")?
            .take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Cannot read display preference.")?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err("Display preference exceeds its size limit.");
        }
        let doc: Document =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid display preference format.")?;
        if doc.version != VERSION {
            return Err("Unsupported display preference version.");
        }
        DisplaySize::from_percent(doc.scale_percent)
            .map(Some)
            .ok_or("Invalid display size preset.")
    }
    /// Explicit user remember. Compare the observed old value under the lock;
    /// invalid or externally changed storage is not overwritten.
    pub fn remember(
        &self,
        expected: Option<DisplaySize>,
        preset: DisplaySize,
    ) -> Result<(), &'static str> {
        if !self.check_dir(expected.is_none())? {
            return Err("Display preference changed; reopen the app before saving.");
        }
        let _lock = Lock::acquire(self.dir().join(LOCK))?;
        if self.load()? != expected {
            return Err("Display preference changed; reopen the app before saving.");
        }
        if expected == Some(preset) {
            return Ok(());
        }
        let doc = Document {
            version: VERSION,
            scale_percent: preset.percent(),
        };
        let bytes = serde_json::to_vec(&doc).map_err(|_| "Cannot encode display preference.")?;
        static NONCE: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "System clock unavailable.")?
            .as_nanos();
        let temp = self.dir().join(format!(
            ".display-pref-{stamp:x}-{}-{}",
            std::process::id(),
            NONCE.fetch_add(1, Ordering::Relaxed)
        ));
        let mut file = private_new(&temp).map_err(|_| "Cannot stage display preference.")?;
        let write = file.write_all(&bytes).and_then(|_| file.sync_all());
        drop(file);
        let result = write.and_then(|_| fs::rename(&temp, self.path()));
        if result.is_err() {
            let _ = fs::remove_file(&temp);
            return Err("Cannot save display preference; previous data preserved.");
        }
        Ok(())
    }
    /// Forget only the exact observed preference; preserve all other app data.
    pub fn forget(&self, expected: DisplaySize) -> Result<(), &'static str> {
        if !self.check_dir(false)? {
            return Err("Display preference changed; reopen the app before forgetting.");
        }
        let _lock = Lock::acquire(self.dir().join(LOCK))?;
        if self.load()? != Some(expected) {
            return Err("Display preference changed; reopen the app before forgetting.");
        }
        fs::remove_file(self.path())
            .map_err(|_| "Cannot forget display preference; existing data preserved.")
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
    fn acquire(path: PathBuf) -> Result<Self, &'static str> {
        private_new(&path)
            .map_err(|_| "Display preference is locked or unavailable; no changes made.")?;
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
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "routerune-display-pref-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
        fn store(&self) -> DisplayStore {
            DisplayStore::from_data_root(self.0.clone()).unwrap()
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn opt_in_read_only_start_remember_replace_and_forget_without_other_state() {
        let temp = Temp::new();
        let store = temp.store();
        assert_eq!(store.load().unwrap(), None);
        assert!(!store.dir().exists());
        store.remember(None, DisplaySize::Larger).unwrap();
        assert_eq!(temp.store().load().unwrap(), Some(DisplaySize::Larger));
        let raw: serde_json::Value =
            serde_json::from_slice(&fs::read(store.path()).unwrap()).unwrap();
        assert_eq!(raw, serde_json::json!({"version":1,"scale_percent":115}));
        let unrelated = store.dir().join("latency-journal-v1.json");
        fs::write(&unrelated, "fixture journal").unwrap();
        assert!(store.remember(None, DisplaySize::Largest).is_err());
        store
            .remember(Some(DisplaySize::Larger), DisplaySize::Largest)
            .unwrap();
        assert!(store.forget(DisplaySize::Larger).is_err());
        assert_eq!(store.load().unwrap(), Some(DisplaySize::Largest));
        store.forget(DisplaySize::Largest).unwrap();
        assert_eq!(store.load().unwrap(), None);
        assert_eq!(fs::read_to_string(unrelated).unwrap(), "fixture journal");
    }
    #[test]
    fn malformed_unknown_oversized_or_locked_preference_never_overwritten() {
        let temp = Temp::new();
        let store = temp.store();
        store.remember(None, DisplaySize::Standard).unwrap();
        let good = fs::read(store.path()).unwrap();
        let lock = Lock::acquire(store.dir().join(LOCK)).unwrap();
        assert!(store
            .remember(Some(DisplaySize::Standard), DisplaySize::Larger)
            .is_err());
        assert!(store.forget(DisplaySize::Standard).is_err());
        assert_eq!(fs::read(store.path()).unwrap(), good);
        drop(lock);
        for bad in [
            b"{\"version\":1,\"scale_percent\":999}".to_vec(),
            b"{\"version\":1,\"scale_percent\":115,\"profile\":\"private\"}".to_vec(),
            b"{\"version\":2,\"scale_percent\":115}".to_vec(),
            vec![b' '; MAX_BYTES as usize + 1],
        ] {
            fs::write(store.path(), &bad).unwrap();
            assert!(store.load().is_err());
            assert!(store.remember(None, DisplaySize::Larger).is_err());
            assert!(store.forget(DisplaySize::Standard).is_err());
            assert_eq!(fs::read(store.path()).unwrap(), bad);
        }
    }
    #[cfg(unix)]
    #[test]
    fn symlinked_preference_or_directory_not_followed_and_permissions_private() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let temp = Temp::new();
        let store = temp.store();
        store.remember(None, DisplaySize::Largest).unwrap();
        assert_eq!(
            fs::metadata(store.path()).unwrap().permissions().mode() & 0o777,
            0o600
        );
        let target = temp.0.join("unrelated");
        fs::write(&target, "preserve").unwrap();
        fs::remove_file(store.path()).unwrap();
        symlink(&target, store.path()).unwrap();
        assert!(store.load().is_err() && store.remember(None, DisplaySize::Standard).is_err());
        assert!(store.forget(DisplaySize::Largest).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "preserve");
        fs::remove_file(store.path()).unwrap();
        fs::remove_dir(store.dir()).unwrap();
        let elsewhere = temp.0.join("other-dir");
        fs::create_dir(&elsewhere).unwrap();
        symlink(&elsewhere, store.dir()).unwrap();
        assert!(store.load().is_err() && store.remember(None, DisplaySize::Standard).is_err());
        assert_eq!(fs::read_dir(elsewhere).unwrap().count(), 0);
    }
}
