//! Per-local-account controller exclusion. Empty private marker and OS
//! lifetime lock only; no PID, profile, address or other private data.
//! Not a security boundary against deliberate same-user file manipulation.
use std::{
    fs::{self, File, Metadata, OpenOptions, TryLockError},
    io::ErrorKind,
    path::{Path, PathBuf},
};

const LOCK_DIR: &str = "cc.sidalikharef.RouteRune-controller";
const MARKER: &str = "controller.lock";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstanceFailure {
    AlreadyRunning,
    Unavailable,
}

pub struct InstanceGuard {
    // The open handle owns the OS lock; never delete/unlink the marker on
    // Drop, because another process may already be waiting on that inode.
    _file: File,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        // Called only once the normal controller lifetime has ended. On
        // Linux a concurrent fork can temporarily inherit the same open
        // file description before close-on-exec. Unlock explicitly rather
        // than waiting for its last duplicate to close. If unlock fails,
        // dropping the original handle is still the conservative fallback.
        // Abrupt termination still relies on OS handle lifetime, and the
        // immutable empty marker is never removed.
        let _ = self._file.unlock();
    }
}

impl InstanceGuard {
    pub fn local() -> Result<Self, InstanceFailure> {
        // Independent of display/journal XDG_DATA_HOME overrides so ordinary
        // launches from different checkouts still share one account marker.
        let root = if cfg!(target_os = "windows") {
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "linux") {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|home| home.join(".local/state"))
        } else {
            None
        };
        let root = root
            .filter(|path| path.is_absolute())
            .ok_or(InstanceFailure::Unavailable)?;
        Self::acquire(&root)
    }

    fn acquire(root: &Path) -> Result<Self, InstanceFailure> {
        if !root.is_absolute() {
            return Err(InstanceFailure::Unavailable);
        }
        fs::create_dir_all(root).map_err(|_| InstanceFailure::Unavailable)?;
        // Scope all marker operations under a fixed local directory; refuse
        // a final root reparse/symlink rather than following an unknown target.
        let root_meta = fs::symlink_metadata(root).map_err(|_| InstanceFailure::Unavailable)?;
        if !root_meta.is_dir() || link_like(&root_meta) {
            return Err(InstanceFailure::Unavailable);
        }
        let dir = root.join(LOCK_DIR);
        let mut builder = fs::DirBuilder::new();
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        match builder.create(&dir) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(_) => return Err(InstanceFailure::Unavailable),
        }
        let dir_meta = checked_directory(&dir)?;
        let marker = dir.join(MARKER);
        let file = open_marker(&marker)?;
        check_marker_binding(&marker, &file)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(InstanceFailure::AlreadyRunning),
            Err(TryLockError::Error(_)) => return Err(InstanceFailure::Unavailable),
        }
        // Recheck directory and named file after acquiring the lock before
        // enabling the controller. No reads/writes to the marker payload.
        let current_dir = checked_directory(&dir)?;
        if !same_regular_identity(&dir_meta, &current_dir) {
            return Err(InstanceFailure::Unavailable);
        }
        check_marker_binding(&marker, &file)?;
        Ok(Self { _file: file })
    }
}

fn link_like(meta: &Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        // Reject all reparse files, including junctions.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

fn private_mode(meta: &Metadata) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        // Check current-account ownership locally, never storing or exposing
        // the uid. No permission is changed on a pre-existing marker/dir.
        meta.mode() & 0o077 == 0 && meta.uid() == unsafe { libc::geteuid() }
    }
    #[cfg(not(target_os = "linux"))]
    {
        // Windows LocalAppData inherits the local account ACL. No ACL changes
        // or privilege escalation; the reparse/share guards are separate.
        let _ = meta;
        true
    }
}

fn checked_directory(path: &Path) -> Result<Metadata, InstanceFailure> {
    let meta = fs::symlink_metadata(path).map_err(|_| InstanceFailure::Unavailable)?;
    if !meta.is_dir() || link_like(&meta) || !private_mode(&meta) {
        return Err(InstanceFailure::Unavailable);
    }
    Ok(meta)
}

fn checked_marker(meta: &Metadata) -> Result<(), InstanceFailure> {
    if !meta.is_file() || link_like(meta) || meta.len() != 0 || !private_mode(meta) {
        return Err(InstanceFailure::Unavailable);
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() != 1 {
            return Err(InstanceFailure::Unavailable);
        }
    }
    Ok(())
}

fn same_regular_identity(path: &Metadata, opened: &Metadata) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        path.dev() == opened.dev() && path.ino() == opened.ino()
    }
    #[cfg(target_os = "windows")]
    {
        // The opened Windows file handle denies delete sharing, so the named
        // marker cannot be renamed or replaced during its lifetime. Avoid
        // comparing path-derived and descriptor mode/ctime representations.
        path.is_file() == opened.is_file() && path.is_dir() == opened.is_dir()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (path, opened);
        false
    }
}

fn check_marker_binding(path: &Path, file: &File) -> Result<(), InstanceFailure> {
    let named = fs::symlink_metadata(path).map_err(|_| InstanceFailure::Unavailable)?;
    let opened = file.metadata().map_err(|_| InstanceFailure::Unavailable)?;
    checked_marker(&named)?;
    checked_marker(&opened)?;
    if !same_regular_identity(&named, &opened) {
        return Err(InstanceFailure::Unavailable);
    }
    Ok(())
}

fn options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.read(true).write(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT; allow ordinary read/write sharing
        // (other launches can reach the OS lock), but deny delete sharing.
        options.custom_flags(0x0020_0000).share_mode(0x0000_0003);
    }
    options
}

fn open_marker(path: &Path) -> Result<File, InstanceFailure> {
    match options().create_new(true).open(path) {
        Ok(file) => Ok(file),
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            // Existing regular empty marker: don't truncate, read content,
            // rewrite metadata, or remove it. Stale markers are harmless.
            let meta = fs::symlink_metadata(path).map_err(|_| InstanceFailure::Unavailable)?;
            checked_marker(&meta)?;
            options()
                .open(path)
                .map_err(|_| InstanceFailure::Unavailable)
        }
        Err(_) => Err(InstanceFailure::Unavailable),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "routerune-instance-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
        fn marker(&self) -> PathBuf {
            self.0.join(LOCK_DIR).join(MARKER)
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn two_handles_and_stale_marker_recover_without_writing_or_deleting() {
        let root = Fixture::new();
        let first = InstanceGuard::acquire(&root.0).unwrap();
        assert_eq!(fs::metadata(root.marker()).unwrap().len(), 0);
        assert_eq!(
            InstanceGuard::acquire(&root.0).err(),
            Some(InstanceFailure::AlreadyRunning)
        );
        drop(first);
        assert!(root.marker().is_file());
        let second = InstanceGuard::acquire(&root.0).unwrap();
        drop(second);
        assert_eq!(fs::metadata(root.marker()).unwrap().len(), 0);
        assert_eq!(fs::read_dir(&root.0).unwrap().count(), 1);
    }

    #[test]
    fn child_lock_fixture() {
        // Ordinary test invocation does not access any actual user storage.
        let Some(root) = std::env::var_os("ROUTERUNE_TEST_INSTANCE_ROOT") else {
            return;
        };
        let result = InstanceGuard::acquire(Path::new(&root));
        if std::env::var_os("ROUTERUNE_TEST_INSTANCE_LOCKED").as_deref()
            == Some(std::ffi::OsStr::new("1"))
        {
            assert_eq!(result.err(), Some(InstanceFailure::AlreadyRunning));
        } else {
            assert!(result.is_ok());
            if std::env::var_os("ROUTERUNE_TEST_INSTANCE_EXIT_WITHOUT_DROP").is_some() {
                // Only an isolated test subprocess; intentionally bypass
                // Rust Drop to exercise OS handle release on abnormal exit.
                std::process::exit(0);
            }
        }
    }

    #[test]
    fn explicit_fixture_exit_without_drop_releases_os_lock() {
        let root = Fixture::new();
        let child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "instance_guard::tests::child_lock_fixture",
                "--nocapture",
            ])
            .env("ROUTERUNE_TEST_INSTANCE_ROOT", &root.0)
            .env("ROUTERUNE_TEST_INSTANCE_LOCKED", "0")
            .env("ROUTERUNE_TEST_INSTANCE_EXIT_WITHOUT_DROP", "1")
            .output()
            .unwrap();
        assert!(child.status.success());
        assert!(InstanceGuard::acquire(&root.0).is_ok());
        assert_eq!(fs::metadata(root.marker()).unwrap().len(), 0);
    }

    #[test]
    fn distinct_process_cannot_acquire_until_first_handle_released() {
        let root = Fixture::new();
        let first = InstanceGuard::acquire(&root.0).unwrap();
        let child = |locked: bool| {
            let result = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "instance_guard::tests::child_lock_fixture",
                    "--nocapture",
                ])
                .env("ROUTERUNE_TEST_INSTANCE_ROOT", &root.0)
                .env(
                    "ROUTERUNE_TEST_INSTANCE_LOCKED",
                    if locked { "1" } else { "0" },
                )
                .output()
                .unwrap();
            assert!(result.status.success(), "disposable child fixture failed");
            assert!(String::from_utf8_lossy(&result.stdout).contains("1 passed"));
        };
        child(true);
        drop(first);
        child(false);
        assert_eq!(fs::metadata(root.marker()).unwrap().len(), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn inherited_handle_child_fixture() {
        use std::io::{Read, Write};
        let Some(raw) = std::env::var_os("ROUTERUNE_TEST_INHERITED_LOCK_FD") else {
            return;
        };
        let fd: i32 = raw.to_str().unwrap().parse().unwrap();
        // The separate fixture process intentionally has only the inherited
        // disposable descriptor. No controller/discovery is created.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
        assert!(flags >= 0 && flags & libc::FD_CLOEXEC == 0);
        println!("inherited fixture ready");
        std::io::stdout().flush().unwrap();
        let _ = std::io::stdin().read(&mut [0u8]).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn normal_controller_end_releases_lock_even_with_inherited_child_descriptor() {
        use std::{
            io::{BufRead, BufReader},
            os::{fd::AsRawFd, unix::process::CommandExt},
            process::Stdio,
        };
        let root = Fixture::new();
        let first = InstanceGuard::acquire(&root.0).unwrap();
        let fd = first._file.as_raw_fd();
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "instance_guard::tests::inherited_handle_child_fixture",
                "--nocapture",
            ])
            .env("ROUTERUNE_TEST_INHERITED_LOCK_FD", fd.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        // Only in this disposable Linux fixture, make the already inherited
        // lock descriptor survive exec, modeling the short pre-exec window
        // left by a concurrent fork. fcntl is async-signal-safe in pre_exec.
        unsafe {
            command.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command.spawn().unwrap();
        let mut stdout = BufReader::new(child.stdout.take().unwrap());
        let mut line = String::new();
        loop {
            line.clear();
            assert_ne!(
                stdout.read_line(&mut line).unwrap(),
                0,
                "child fixture exited early"
            );
            if line.contains("inherited fixture ready") {
                break;
            }
        }
        assert_eq!(
            InstanceGuard::acquire(&root.0).err(),
            Some(InstanceFailure::AlreadyRunning)
        );
        drop(first);
        // The other process still holds the same open file description.
        // A normal controller shutdown must nevertheless release its own
        // ownership so an ordinary next launch can proceed immediately.
        let reacquired = InstanceGuard::acquire(&root.0);
        let second_blocks = reacquired.is_ok()
            && InstanceGuard::acquire(&root.0).err() == Some(InstanceFailure::AlreadyRunning);
        let still_running = child.try_wait().unwrap().is_none();
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
        assert!(still_running, "inherited fixture must still be alive");
        assert!(
            reacquired.is_ok(),
            "normal shutdown left inherited lock: {:?}",
            reacquired.err()
        );
        assert!(second_blocks, "the next controller must still be exclusive");
        assert_eq!(fs::metadata(root.marker()).unwrap().len(), 0);
    }

    #[test]
    fn foreign_nonempty_marker_is_not_overwritten_or_deleted() {
        let root = Fixture::new();
        drop(InstanceGuard::acquire(&root.0).unwrap());
        fs::write(root.marker(), b"synthetic foreign marker").unwrap();
        assert_eq!(
            InstanceGuard::acquire(&root.0).err(),
            Some(InstanceFailure::Unavailable)
        );
        assert_eq!(
            fs::read(root.marker()).unwrap(),
            b"synthetic foreign marker"
        );
    }

    #[test]
    fn directory_at_marker_is_refused_and_preserved() {
        let root = Fixture::new();
        drop(InstanceGuard::acquire(&root.0).unwrap());
        fs::remove_file(root.marker()).unwrap();
        fs::create_dir(root.marker()).unwrap();
        assert_eq!(
            InstanceGuard::acquire(&root.0).err(),
            Some(InstanceFailure::Unavailable)
        );
        assert!(root.marker().is_dir());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_open_marker_cannot_be_renamed_until_handle_is_released() {
        let root = Fixture::new();
        let first = InstanceGuard::acquire(&root.0).unwrap();
        let other = root.0.join("synthetic-rename");
        assert!(fs::rename(root.marker(), &other).is_err());
        assert!(root.marker().is_file());
        drop(first);
        fs::rename(root.marker(), &other).unwrap();
        fs::rename(&other, root.marker()).unwrap();
        assert!(InstanceGuard::acquire(&root.0).is_ok());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_reparse_marker_when_fixture_symlinks_are_available_fails_closed() {
        use std::os::windows::fs::symlink_file;
        let root = Fixture::new();
        drop(InstanceGuard::acquire(&root.0).unwrap());
        fs::remove_file(root.marker()).unwrap();
        let other = root.0.join("synthetic-other");
        fs::write(&other, b"").unwrap();
        // Some Windows runners lack symlink privilege; ordinary file,
        // directory and locking tests still run there.
        if symlink_file(&other, root.marker()).is_ok() {
            assert_eq!(
                InstanceGuard::acquire(&root.0).err(),
                Some(InstanceFailure::Unavailable)
            );
            assert!(fs::symlink_metadata(root.marker())
                .unwrap()
                .file_type()
                .is_symlink());
        }
        assert_eq!(fs::metadata(other).unwrap().len(), 0);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linked_marker_and_nonprivate_directory_fail_closed() {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let root = Fixture::new();
        drop(InstanceGuard::acquire(&root.0).unwrap());
        let other = root.0.join("synthetic-other");
        fs::write(&other, b"").unwrap();
        fs::set_permissions(&other, fs::Permissions::from_mode(0o600)).unwrap();
        fs::remove_file(root.marker()).unwrap();
        symlink(&other, root.marker()).unwrap();
        assert_eq!(
            InstanceGuard::acquire(&root.0).err(),
            Some(InstanceFailure::Unavailable)
        );
        fs::remove_file(root.marker()).unwrap();
        fs::hard_link(&other, root.marker()).unwrap();
        assert_eq!(
            InstanceGuard::acquire(&root.0).err(),
            Some(InstanceFailure::Unavailable)
        );
        fs::remove_file(root.marker()).unwrap();
        fs::set_permissions(root.0.join(LOCK_DIR), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            InstanceGuard::acquire(&root.0).err(),
            Some(InstanceFailure::Unavailable)
        );
        assert!(other.is_file());
        assert!(!root.marker().exists());
    }
}
