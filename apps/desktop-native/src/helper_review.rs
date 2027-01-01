//! Explicit local helper path review. Metadata only, no executable reads,
//! installs, invocations, background searches, or authenticity claims.
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
};
const MAX_PATH_ENTRIES: usize = 64;
const MAX_PATH_BYTES: usize = 4096;
#[cfg(target_os = "linux")]
const MAX_HELPER_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, PartialEq, Eq)]
struct Identity {
    #[cfg(target_os = "linux")]
    device: u64,
    #[cfg(target_os = "linux")]
    inode: u64,
    #[cfg(target_os = "linux")]
    mode: u32,
    #[cfg(target_os = "linux")]
    owner: u32,
    #[cfg(target_os = "linux")]
    group: u32,
    #[cfg(target_os = "linux")]
    size: u64,
    #[cfg(target_os = "linux")]
    modified: (i64, i64),
    #[cfg(target_os = "linux")]
    changed: (i64, i64),
}

#[derive(Clone, PartialEq, Eq)]
pub struct HelperReview {
    requested: PathBuf,
    resolved: PathBuf,
    identity: Identity,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelperError {
    Unsupported,
    InvalidPath,
    NotRegularExecutable,
    Changed,
    NotFound,
}

impl HelperError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Unsupported => "The game-route dry-run helper is Linux-only.",
            Self::InvalidPath => "Choose an existing absolute local helper path.",
            Self::NotRegularExecutable => "Choose a bounded regular executable with no setuid/setgid mode.",
            Self::Changed => "Reviewed helper metadata or path changed. Review it again before previewing.",
            Self::NotFound => "No eligible absolute helper candidate found in the first 64 PATH entries. Choose a trusted local executable.",
        }
    }
}

impl HelperReview {
    #[cfg(target_os = "linux")]
    pub fn review(path: &Path) -> Result<Self, HelperError> {
        use std::os::unix::fs::MetadataExt;
        if !path.is_absolute() || path.as_os_str().as_encoded_bytes().len() > MAX_PATH_BYTES {
            return Err(HelperError::InvalidPath);
        }
        let resolved = std::fs::canonicalize(path).map_err(|_| HelperError::InvalidPath)?;
        if !resolved.is_absolute() || resolved.as_os_str().as_encoded_bytes().len() > MAX_PATH_BYTES
        {
            return Err(HelperError::InvalidPath);
        }
        let meta = std::fs::symlink_metadata(&resolved).map_err(|_| HelperError::InvalidPath)?;
        if !meta.is_file()
            || meta.file_type().is_symlink()
            || meta.len() == 0
            || meta.len() > MAX_HELPER_BYTES
            || meta.mode() & 0o111 == 0
            || meta.mode() & 0o6000 != 0
        {
            return Err(HelperError::NotRegularExecutable);
        }
        Ok(Self {
            requested: path.to_owned(),
            resolved,
            identity: Identity {
                device: meta.dev(),
                inode: meta.ino(),
                mode: meta.mode(),
                owner: meta.uid(),
                group: meta.gid(),
                size: meta.len(),
                modified: (meta.mtime(), meta.mtime_nsec()),
                changed: (meta.ctime(), meta.ctime_nsec()),
            },
        })
    }

    #[cfg(not(target_os = "linux"))]
    pub fn review(_path: &Path) -> Result<Self, HelperError> {
        Err(HelperError::Unsupported)
    }

    // Compare the selected path's current resolved identity only at explicit
    // preview/copy actions or completion of that requested operation.
    pub fn recheck(&self) -> Result<(), HelperError> {
        if Self::review(&self.requested).is_ok_and(|now| now == *self) {
            Ok(())
        } else {
            Err(HelperError::Changed)
        }
    }

    pub fn requested_path(&self) -> &Path {
        &self.requested
    }

    pub fn resolved_path(&self) -> &Path {
        &self.resolved
    }
}

/// Bounded explicit PATH lookup. A found path is only a draft candidate,
/// not an approval; no process or executable contents are opened.
pub fn find_on_path(path: Option<&OsStr>) -> Result<PathBuf, HelperError> {
    if !cfg!(target_os = "linux") {
        return Err(HelperError::Unsupported);
    }
    let path = path.ok_or(HelperError::NotFound)?;
    for directory in std::env::split_paths(path).take(MAX_PATH_ENTRIES) {
        if !directory.is_absolute()
            || directory.as_os_str().as_encoded_bytes().len() > MAX_PATH_BYTES
        {
            continue;
        }
        let candidate = directory.join("routerune");
        if HelperReview::review(&candidate).is_ok() {
            return Ok(candidate);
        }
    }
    Err(HelperError::NotFound)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{symlink, PermissionsExt},
        time::{SystemTime, UNIX_EPOCH},
    };
    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "routerune-helper-review-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn executable(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, b"synthetic metadata fixture, never executed").unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            path
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_absolute_regular_nonprivileged_executable_metadata_is_reviewed() {
        let root = Fixture::new();
        let file = root.executable("routerune");
        assert!(matches!(
            HelperReview::review(Path::new("routerune")),
            Err(HelperError::InvalidPath)
        ));
        assert!(matches!(
            HelperReview::review(&root.0),
            Err(HelperError::NotRegularExecutable)
        ));
        let reviewed = HelperReview::review(&file).unwrap();
        assert_eq!(reviewed.resolved_path(), fs::canonicalize(&file).unwrap());
        assert!(reviewed.recheck().is_ok());
        for mode in [0o600, 0o4700, 0o2700] {
            fs::set_permissions(&file, fs::Permissions::from_mode(mode)).unwrap();
            assert!(matches!(
                HelperReview::review(&file),
                Err(HelperError::NotRegularExecutable)
            ));
            assert_eq!(reviewed.recheck(), Err(HelperError::Changed));
        }
        fs::set_permissions(&file, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(&file, b"").unwrap();
        assert!(matches!(
            HelperReview::review(&file),
            Err(HelperError::NotRegularExecutable)
        ));
    }

    #[test]
    fn changed_file_replacement_and_symlink_target_invalidate_exact_review() {
        let root = Fixture::new();
        let file = root.executable("routerune");
        let previous = HelperReview::review(&file).unwrap();
        fs::write(&file, b"different fixture").unwrap();
        assert_eq!(previous.recheck(), Err(HelperError::Changed));
        let previous = HelperReview::review(&file).unwrap();
        let replacement = root.executable("replacement");
        fs::rename(replacement, &file).unwrap();
        assert_eq!(previous.recheck(), Err(HelperError::Changed));
        let path = root.0.join("alias");
        symlink(&file, &path).unwrap();
        let alias = HelperReview::review(&path).unwrap();
        assert_eq!(alias.resolved_path(), fs::canonicalize(&file).unwrap());
        let target = root.executable("another");
        fs::remove_file(&path).unwrap();
        symlink(target, &path).unwrap();
        assert_eq!(alias.recheck(), Err(HelperError::Changed));
    }

    #[test]
    fn lookup_skips_relative_nonexecutables_and_never_scans_beyond_bound() {
        let root = Fixture::new();
        let first = root.0.join("first");
        let second = root.0.join("second");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        fs::write(first.join("routerune"), b"nonexecutable").unwrap();
        let valid = second.join("routerune");
        fs::write(&valid, b"never execute fixture").unwrap();
        fs::set_permissions(&valid, fs::Permissions::from_mode(0o700)).unwrap();
        let paths = std::env::join_paths([Path::new("."), &first, &second]).unwrap();
        assert_eq!(find_on_path(Some(&paths)).unwrap(), valid);
        let mut entry = vec![PathBuf::from("."); MAX_PATH_ENTRIES];
        entry.push(second);
        let paths = std::env::join_paths(entry).unwrap();
        assert_eq!(find_on_path(Some(&paths)), Err(HelperError::NotFound));
    }
}
