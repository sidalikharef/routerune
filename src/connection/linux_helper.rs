// SPDX-License-Identifier: Apache-2.0
//! Experimental Linux-only namespace helper. Never invoked by dry runs.
use super::{parse_config, Config, Identity, MAX_CONFIG};
use std::{
    fs::{self, DirBuilder, File, OpenOptions},
    io::{Read, Write},
    os::fd::AsRawFd,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
};

const ROOT: &str = "/run/routerune";
const IP: &str = "/usr/sbin/ip";
const WG: &str = "/usr/bin/wg";
const TIMEOUT: &str = "/usr/bin/timeout";
const O_NOFOLLOW: i32 = 0x20000;
const O_NONBLOCK: i32 = 0x800;
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

unsafe extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
    fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
}
extern "C" fn on_signal(_: i32) {
    INTERRUPTED.store(true, Ordering::SeqCst);
}
fn signal_setup() -> Result<(), &'static str> {
    INTERRUPTED.store(false, Ordering::SeqCst);
    // SAFETY: Linux signal handler only writes a lock-free atomic bool.
    if unsafe { signal(2, on_signal) } == usize::MAX
        || unsafe { signal(15, on_signal) } == usize::MAX
    {
        return Err("cannot install interruption handlers");
    }
    Ok(())
}
fn check_interrupt() -> Result<(), &'static str> {
    if INTERRUPTED.load(Ordering::SeqCst) {
        Err("interrupted")
    } else {
        Ok(())
    }
}
fn require_root() -> Result<(), &'static str> {
    let status =
        fs::read_to_string("/proc/self/status").map_err(|_| "cannot verify effective uid")?;
    let uid = status
        .lines()
        .find_map(|l| l.strip_prefix("Uid:"))
        .and_then(|v| v.split_whitespace().nth(1));
    if uid != Some("0") {
        return Err("experimental apply requires an explicitly elevated root helper");
    }
    Ok(())
}

fn root_dir() -> Result<PathBuf, &'static str> {
    let dir = PathBuf::from(ROOT);
    match DirBuilder::new().mode(0o700).create(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(_) => return Err("cannot create root-owned state directory"),
    }
    let m = fs::symlink_metadata(&dir).map_err(|_| "cannot inspect root-owned state directory")?;
    if !m.is_dir() || m.uid() != 0 || m.mode() & 0o777 != 0o700 {
        return Err("unsafe state directory owner or permissions");
    }
    Ok(dir)
}
fn open_private(path: &Path, create: bool) -> Result<File, &'static str> {
    let f = OpenOptions::new()
        .read(true)
        .write(true)
        .create(create)
        .truncate(false)
        .mode(0o600)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(path)
        .map_err(|_| "cannot open state file")?;
    let m = f.metadata().map_err(|_| "cannot inspect state file")?;
    if !m.is_file() || m.uid() != 0 || m.mode() & 0o777 != 0o600 || m.nlink() != 1 {
        return Err("unsafe state file");
    }
    Ok(f)
}
fn lock(dir: &Path, id: &Identity) -> Result<File, &'static str> {
    let f = open_private(&dir.join(format!("{}.lock", id.namespace())), true)?;
    // SAFETY: file descriptor owned by f; kernel releases flock on close/crash.
    if unsafe { flock(f.as_raw_fd(), 2 | 4) } != 0 {
        return Err("connection helper is already running");
    }
    Ok(f)
}
fn token() -> Result<String, &'static str> {
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|_| "cannot generate ownership token")?;
    let mut hex = String::with_capacity(bytes.len() * 2);
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    for b in bytes {
        hex.push(char::from(DIGITS[(b >> 4) as usize]));
        hex.push(char::from(DIGITS[(b & 0xf) as usize]));
    }
    Ok(hex)
}
#[derive(Debug, PartialEq, Eq)]
struct Journal {
    token: String,
    ns: Option<(u64, u64)>,
    ready: bool,
}
impl Journal {
    fn encode(&self) -> String {
        let (dev, ino) = self.ns.unwrap_or((0, 0));
        format!(
            "v1\n{}\n{dev}\n{ino}\n{}\n",
            self.token,
            if self.ready { "ready" } else { "pending" }
        )
    }
    fn parse(text: &str) -> Result<Self, &'static str> {
        let lines: Vec<_> = text.lines().collect();
        if lines.len() != 5
            || lines[0] != "v1"
            || lines[1].len() != 32
            || !lines[1].bytes().all(|c| c.is_ascii_hexdigit())
        {
            return Err("invalid ownership journal");
        }
        let dev: u64 = lines[2].parse().map_err(|_| "invalid ownership journal")?;
        let ino: u64 = lines[3].parse().map_err(|_| "invalid ownership journal")?;
        let ns = match (dev, ino) {
            (0, 0) => None,
            (_, 0) => return Err("invalid ownership journal"),
            pair => Some(pair),
        };
        let ready = match lines[4] {
            "pending" => false,
            "ready" => true,
            _ => return Err("invalid ownership journal"),
        };
        if ready && ns.is_none() {
            return Err("invalid ownership journal");
        }
        Ok(Self {
            token: lines[1].into(),
            ns,
            ready,
        })
    }
    fn alias(&self) -> String {
        format!("routerune:{}", self.token)
    }
}
fn journal_path(dir: &Path, id: &Identity) -> PathBuf {
    dir.join(format!("{}.state", id.namespace()))
}
fn save(dir: &Path, id: &Identity, j: &Journal) -> Result<(), &'static str> {
    let tmp = dir.join(format!("{}.{}.tmp", id.namespace(), token()?));
    let result = (|| -> Result<(), &'static str> {
        let mut f = OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .custom_flags(O_NOFOLLOW)
            .open(&tmp)
            .map_err(|_| "cannot stage ownership journal")?;
        f.write_all(j.encode().as_bytes())
            .and_then(|_| f.sync_all())
            .map_err(|_| "cannot persist ownership journal")?;
        fs::rename(&tmp, journal_path(dir, id)).map_err(|_| "cannot commit ownership journal")?;
        File::open(dir)
            .and_then(|f| f.sync_all())
            .map_err(|_| "cannot sync ownership journal")
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
fn load(dir: &Path, id: &Identity) -> Result<Journal, &'static str> {
    let f = open_private(&journal_path(dir, id), false)?;
    let mut text = String::new();
    f.take(1024)
        .read_to_string(&mut text)
        .map_err(|_| "cannot read ownership journal")?;
    Journal::parse(&text)
}
fn exists(path: &Path) -> Result<bool, &'static str> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("cannot verify object existence"),
    }
}
fn ns_identity(id: &Identity) -> Result<Option<(u64, u64)>, &'static str> {
    let path = Path::new("/run/netns").join(id.namespace());
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_file() => Ok(Some((m.dev(), m.ino()))),
        Ok(_) => Err("unsafe namespace marker"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("cannot verify namespace marker"),
    }
}

fn command(args: &[&str], input: Option<&[u8]>) -> Result<String, &'static str> {
    // Only fixed executable paths and typed arguments produced here; no shell.
    let mut cmd = Command::new(TIMEOUT);
    cmd.args(["--kill-after=1s", "5s", IP])
        .args(args)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin")
        .env("LC_ALL", "C")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().map_err(|_| "cannot start namespace tool")?;
    if let Some(bytes) = input {
        let written = child
            .stdin
            .take()
            .ok_or("cannot open config pipe")
            .and_then(|mut stdin| {
                stdin
                    .write_all(bytes)
                    .map_err(|_| "cannot transfer configuration")
            });
        if written.is_err() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("cannot transfer configuration");
        }
    }
    let out = child
        .wait_with_output()
        .map_err(|_| "namespace operation failed")?;
    if !out.status.success() || out.stdout.len() > 65536 {
        return Err("namespace operation failed");
    }
    String::from_utf8(out.stdout).map_err(|_| "invalid namespace operation output")
}
fn names(ns: Option<&str>) -> Result<Vec<String>, &'static str> {
    let output = match ns {
        Some(ns) => command(&["-n", ns, "-o", "link", "show"], None)?,
        None => command(&["-o", "link", "show"], None)?,
    };
    parse_names(&output)
}
fn parse_names(output: &str) -> Result<Vec<String>, &'static str> {
    output
        .lines()
        .map(|line| {
            let (_, rest) = line.split_once(": ").ok_or("invalid link listing")?;
            let (name, _) = rest.split_once(": ").ok_or("invalid link listing")?;
            Ok(name
                .split('@')
                .next()
                .ok_or("invalid link name")?
                .to_owned())
        })
        .collect()
}
fn has_alias(ns: Option<&str>, iface: &str, expected: &str) -> Result<bool, &'static str> {
    let output = match ns {
        Some(ns) => command(&["-n", ns, "-details", "link", "show", "dev", iface], None)?,
        None => command(&["-details", "link", "show", "dev", iface], None)?,
    };
    Ok(output
        .lines()
        .any(|l| l.trim().strip_prefix("alias ") == Some(expected)))
}
fn config_snapshot(path: &Path) -> Result<(Config, String), &'static str> {
    // Linux O_NOFOLLOW + O_NONBLOCK prevents final symlinks and FIFO hangs.
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(path)
        .map_err(|_| "cannot securely open operator configuration")?;
    let m = f
        .metadata()
        .map_err(|_| "cannot inspect operator configuration")?;
    let sudo_uid = std::env::var("SUDO_UID")
        .ok()
        .and_then(|v| v.parse::<u32>().ok());
    if !m.is_file() || m.mode() & 0o077 != 0 || (m.uid() != 0 && Some(m.uid()) != sudo_uid) {
        return Err(
            "operator config must be regular, private and owned by root or invoking sudo user",
        );
    }
    let mut snapshot = String::new();
    f.take((MAX_CONFIG + 1) as u64)
        .read_to_string(&mut snapshot)
        .map_err(|_| "cannot read operator configuration")?;
    let config = parse_config(&snapshot)?;
    Ok((config, wg_only(&snapshot)))
}
fn wg_only(snapshot: &str) -> String {
    // Only after strict parser validation. wg(8) receives no wg-quick fields.
    let mut out = String::new();
    for raw in snapshot.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line == "[Interface]" || line == "[Peer]" {
            out.push_str(line);
            out.push('\n');
            continue;
        }
        if let Some((field, value)) = line.split_once('=') {
            let field = field.trim();
            if matches!(
                field,
                "PrivateKey"
                    | "ListenPort"
                    | "PublicKey"
                    | "PresharedKey"
                    | "Endpoint"
                    | "AllowedIPs"
                    | "PersistentKeepalive"
            ) {
                out.push_str(field);
                out.push_str(" = ");
                out.push_str(value.trim());
                out.push('\n');
            }
        }
    }
    out
}

fn verify_ns(id: &Identity, journal: &Journal) -> Result<bool, &'static str> {
    match ns_identity(id)? {
        None => Ok(false),
        Some(actual) if journal.ns == Some(actual) => Ok(true),
        Some(_) => Err("namespace ownership uncertain; no cleanup attempted"),
    }
}
fn cleanup(dir: &Path, id: &Identity, j: &Journal) -> Result<(), &'static str> {
    let ns = id.namespace();
    let iface = id.interface();
    let alive = verify_ns(id, j)?;
    let alias = j.alias();
    let host_link = names(None)?.contains(&iface);
    if host_link && !has_alias(None, &iface, &alias)? {
        return Err("host link ownership uncertain; no cleanup attempted");
    }
    if alive {
        if !command(&["netns", "pids", &ns], None)?.trim().is_empty() {
            return Err(
                "namespace has active processes; stop them separately, no cleanup attempted",
            );
        }
        let links = names(Some(&ns))?;
        if links.iter().any(|l| l != "lo" && l != &iface) {
            return Err("foreign namespace link; no cleanup attempted");
        }
        let inside = links.contains(&iface);
        if inside && (!has_alias(Some(&ns), &iface, &alias)? || host_link) {
            return Err("namespace link ownership uncertain; no cleanup attempted");
        }
        if inside {
            command(&["-n", &ns, "link", "delete", "dev", &iface], None)?;
        }
    }
    if host_link {
        command(&["link", "delete", "dev", &iface], None)?;
    }
    if alive {
        // Recheck identity/processes immediately before deletion. Root administrator
        // concurrency is outside helper trust model; never kill namespace processes.
        if !verify_ns(id, j)?
            || !command(&["netns", "pids", &ns], None)?.trim().is_empty()
            || names(Some(&ns))?.iter().any(|l| l != "lo")
        {
            return Err("namespace changed; retained recovery journal");
        }
        command(&["netns", "delete", &ns], None)?;
    }
    fs::remove_file(journal_path(dir, id)).map_err(|_| "cannot remove recovery journal")?;
    File::open(dir)
        .and_then(|f| f.sync_all())
        .map_err(|_| "cannot sync recovery journal")?;
    Ok(())
}
fn setup(
    dir: &Path,
    id: &Identity,
    j: &mut Journal,
    config: Config,
    wg: &str,
) -> Result<(), &'static str> {
    let ns = id.namespace();
    let iface = id.interface();
    check_interrupt()?;
    command(&["netns", "add", &ns], None)?;
    j.ns = ns_identity(id)?;
    if j.ns.is_none() {
        return Err("namespace ownership could not be established");
    }
    save(dir, id, j)?;
    check_interrupt()?;
    command(&["link", "add", "dev", &iface, "type", "wireguard"], None)?;
    command(&["link", "set", "dev", &iface, "alias", &j.alias()], None)?;
    check_interrupt()?;
    command(&["link", "set", "dev", &iface, "netns", &ns], None)?;
    if !verify_ns(id, j)? || !has_alias(Some(&ns), &iface, &j.alias())? {
        return Err("moved interface ownership could not be verified");
    }
    check_interrupt()?;
    command(
        &["netns", "exec", &ns, WG, "setconf", &iface, "/dev/stdin"],
        Some(wg.as_bytes()),
    )?;
    command(&["-n", &ns, "link", "set", "dev", "lo", "up"], None)?;
    for address in config.addresses {
        check_interrupt()?;
        let cidr = format!("{}/{}", address.address, address.prefix);
        command(&["-n", &ns, "address", "add", &cidr, "dev", &iface], None)?;
    }
    if let Some(mtu) = config.mtu {
        command(
            &[
                "-n",
                &ns,
                "link",
                "set",
                "dev",
                &iface,
                "mtu",
                &mtu.to_string(),
            ],
            None,
        )?;
    }
    command(&["-n", &ns, "link", "set", "dev", &iface, "up"], None)?;
    for route in config.routes {
        check_interrupt()?;
        let cidr = format!("{}/{}", route.address, route.prefix);
        let family = if route.address.is_ipv4() { "-4" } else { "-6" };
        command(
            &["-n", &ns, family, "route", "replace", &cidr, "dev", &iface],
            None,
        )?;
    }
    check_interrupt()?;
    if !verify_ns(id, j)?
        || !has_alias(Some(&ns), &iface, &j.alias())?
        || names(Some(&ns))?.iter().any(|l| l != "lo" && l != &iface)
    {
        return Err("namespace isolation verification failed");
    }
    j.ready = true;
    save(dir, id, j)?;
    check_interrupt()
}
pub fn apply_connect(id: &Identity, path: &Path) -> Result<(), &'static str> {
    require_root()?;
    signal_setup()?;
    let (config, wg) = config_snapshot(path)?;
    let dir = root_dir()?;
    let _lock = lock(&dir, id)?;
    // Refuse all collisions, including stale/partial ownership journals.
    if exists(&journal_path(&dir, id))?
        || ns_identity(id)?.is_some()
        || names(None)?.contains(&id.interface())
        || exists(&Path::new("/etc/netns").join(id.namespace()))?
    {
        return Err("connection identity already exists; no changes made");
    }
    let mut j = Journal {
        token: token()?,
        ns: None,
        ready: false,
    };
    save(&dir, id, &j)?;
    if setup(&dir, id, &mut j, config, &wg).is_err() {
        // Ownership ambiguity retains the journal rather than deleting foreign
        // objects. No config contents or external command diagnostics emitted.
        return if cleanup(&dir, id, &j).is_ok() {
            Err("setup failed; managed resources rolled back")
        } else {
            Err("setup failed; recovery journal retained; inspect ownership before cleanup")
        };
    }
    Ok(())
}
pub fn apply_disconnect(id: &Identity) -> Result<(), &'static str> {
    require_root()?;
    let dir = root_dir()?;
    let _lock = lock(&dir, id)?;
    let j = load(&dir, id)?;
    cleanup(&dir, id, &j)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn state_codec_rejects_invalid_and_unowned_ready() {
        let j = Journal {
            token: "0123456789abcdef0123456789abcdef".into(),
            ns: Some((3, 4)),
            ready: true,
        };
        assert_eq!(Journal::parse(&j.encode()), Ok(j));
        assert!(Journal::parse("v1\ninvalid\n0\n0\nready\n").is_err());
        assert!(Journal::parse("v1\n0123456789abcdef0123456789abcdef\n0\n0\nready\n").is_err());
    }
    #[test]
    fn link_listing_and_wg_filter() {
        assert_eq!(
            parse_names("1: lo: <UP>\\\n3: rrwga@if4: <UP>\\\n").unwrap(),
            vec!["lo", "rrwga"]
        );
        assert!(parse_names("ambiguous").is_err());
        let text = "[Interface]\nPrivateKey = redacted\nAddress = 10.0.0.1/32\nMTU = 1420\n[Peer]\nPublicKey = redacted\nAllowedIPs = 0.0.0.0/0\n";
        let filtered = wg_only(text);
        assert!(!filtered.contains("Address"));
        assert!(!filtered.contains("MTU"));
        assert!(filtered.contains("AllowedIPs"));
    }
}
