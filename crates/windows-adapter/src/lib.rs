//! Windows tunnel service planning. This crate contains NO OS-mutating backend.
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::net::{IpAddr, SocketAddr};

pub mod simulation;

pub const MAX_CONFIG_BYTES: usize = 16 * 1024;
pub const STANDARD_WIREGUARD_EXE: &str = r"C:\Program Files\WireGuard\wireguard.exe";
pub const CONFIG_ROOT: &str = r"C:\ProgramData\RouteRune\WireGuard";
pub const MAX_TARGETS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanError {
    Name,
    Executable,
    ConfigPath,
    ConfigFormat,
    UnsupportedDirective,
    DuplicateDirective,
    InvalidKey,
    RequiredField,
    InvalidAddress,
    InvalidEndpoint,
    AddressConflict,
    DestinationMismatch,
}

impl PlanError {
    pub fn code(self) -> &'static str {
        match self {
            Self::Name => "invalid_tunnel_name",
            Self::Executable => "unapproved_wireguard_path",
            Self::ConfigPath => "unapproved_config_path",
            Self::ConfigFormat => "invalid_config_format",
            Self::UnsupportedDirective => "unsupported_directive",
            Self::DuplicateDirective => "duplicate_directive",
            Self::InvalidKey => "invalid_key_encoding",
            Self::RequiredField => "missing_required_field",
            Self::InvalidAddress => "non_private_or_non_host_route",
            Self::InvalidEndpoint => "invalid_numeric_endpoint",
            Self::AddressConflict => "recursive_or_overlapping_address",
            Self::DestinationMismatch => "destinations_not_explicitly_approved",
        }
    }
}
impl fmt::Display for PlanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for PlanError {}

/// The input borrows sensitive source text only during validation.
/// Intentionally does not implement Debug and never stores the keys in the plan.
pub struct PlanInput<'a> {
    pub tunnel_name: &'a str,
    pub executable: &'a str,
    pub config_path: &'a str,
    pub config_text: &'a str,
    pub approved_destinations: &'a [IpAddr],
}

/// A validated lexical preview, NOT a host attestation or permission to execute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    tunnel_name: String,
    executable: String,
    config_path: String,
    service_name: String,
    interface_addresses: Vec<IpAddr>,
    destinations: Vec<IpAddr>,
    endpoint: SocketAddr,
}

pub fn config_path(name: &str) -> String {
    format!(r"{}\{}.conf", CONFIG_ROOT, name)
}

pub fn validate(input: PlanInput<'_>) -> Result<Plan, PlanError> {
    let suffix = input
        .tunnel_name
        .strip_prefix("rr-")
        .ok_or(PlanError::Name)?;
    if suffix.len() != 8
        || !suffix
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(PlanError::Name);
    }
    if input.executable != STANDARD_WIREGUARD_EXE {
        return Err(PlanError::Executable);
    }
    // Exact supported shape; rejects relative paths, UNC/device paths, alternate
    // streams, quoting, traversal, and ambiguous service names. This is lexical
    // only: a future real backend must verify ACLs, canonical paths and reparse points.
    if input.config_path != config_path(input.tunnel_name) {
        return Err(PlanError::ConfigPath);
    }
    let (interface, peer) = parse_config(input.config_text)?;
    validate_key(required(&interface, "PrivateKey")?)?;
    validate_key(required(&peer, "PublicKey")?)?;
    if let Some(v) = peer.get("PresharedKey") {
        validate_key(v)?;
    }
    if let Some(v) = interface.get("ListenPort") {
        v.parse::<u16>().map_err(|_| PlanError::ConfigFormat)?;
    }
    if let Some(v) = interface.get("MTU") {
        if !(1280..=1500).contains(&v.parse::<u16>().map_err(|_| PlanError::ConfigFormat)?) {
            return Err(PlanError::ConfigFormat);
        }
    }
    if let Some(v) = peer.get("PersistentKeepalive") {
        v.parse::<u16>().map_err(|_| PlanError::ConfigFormat)?;
    }
    let addresses = host_list(required(&interface, "Address")?, 2)?;
    let destinations = host_list(required(&peer, "AllowedIPs")?, MAX_TARGETS)?;
    if input.approved_destinations.is_empty()
        || input.approved_destinations.len() > MAX_TARGETS
        || !input
            .approved_destinations
            .iter()
            .copied()
            .all(private_host)
        || input
            .approved_destinations
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            .len()
            != input.approved_destinations.len()
        || input
            .approved_destinations
            .iter()
            .copied()
            .collect::<BTreeSet<_>>()
            != destinations
    {
        return Err(PlanError::DestinationMismatch);
    }
    let endpoint_text = required(&peer, "Endpoint")?;
    if endpoint_text.contains('%') {
        return Err(PlanError::InvalidEndpoint);
    }
    let endpoint = endpoint_text
        .parse::<SocketAddr>()
        .map_err(|_| PlanError::InvalidEndpoint)?;
    if endpoint.port() == 0
        || !valid_endpoint(endpoint.ip())
        || matches!(endpoint, SocketAddr::V6(v) if v.scope_id()!=0 || v.flowinfo()!=0)
    {
        return Err(PlanError::InvalidEndpoint);
    }
    if addresses.iter().any(|ip| destinations.contains(ip))
        || addresses.contains(&endpoint.ip())
        || destinations.contains(&endpoint.ip())
    {
        return Err(PlanError::AddressConflict);
    }
    Ok(Plan {
        tunnel_name: input.tunnel_name.to_owned(),
        executable: input.executable.to_owned(),
        config_path: input.config_path.to_owned(),
        service_name: format!("WireGuardTunnel${}", input.tunnel_name),
        interface_addresses: addresses.into_iter().collect(),
        destinations: destinations.into_iter().collect(),
        endpoint,
    })
}

type Fields<'a> = BTreeMap<&'a str, &'a str>;
fn required<'a>(fields: &Fields<'a>, key: &str) -> Result<&'a str, PlanError> {
    fields.get(key).copied().ok_or(PlanError::RequiredField)
}

fn parse_config(text: &str) -> Result<(Fields<'_>, Fields<'_>), PlanError> {
    if text.len() > MAX_CONFIG_BYTES
        || !text
            .bytes()
            .all(|b| matches!(b, b'\n' | b'\r' | b'\t' | 32..=126))
    {
        return Err(PlanError::ConfigFormat);
    }
    let mut interface = BTreeMap::new();
    let mut peer = BTreeMap::new();
    let mut section = 0u8;
    for line in text.lines() {
        if line.len() > 1024 || line.contains('\r') {
            return Err(PlanError::ConfigFormat);
        }
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match line {
            "[Interface]" if section == 0 => {
                section = 1;
                continue;
            }
            "[Peer]" if section == 1 => {
                section = 2;
                continue;
            }
            _ if line.starts_with('[') || section == 0 => return Err(PlanError::ConfigFormat),
            _ => {}
        }
        let (key, value) = line.split_once('=').ok_or(PlanError::ConfigFormat)?;
        let (key, value) = (key.trim(), value.trim());
        if value.is_empty() || value.contains('#') || value.contains(';') {
            return Err(PlanError::ConfigFormat);
        }
        // Strict allowlist: no DNS, hooks, Table, executable options, extension keys,
        // extra peers or comment syntax that may be parsed differently by WireGuard.
        let fields = if section == 1 {
            if !matches!(key, "PrivateKey" | "Address" | "ListenPort" | "MTU") {
                return Err(PlanError::UnsupportedDirective);
            }
            &mut interface
        } else {
            if !matches!(
                key,
                "PublicKey" | "PresharedKey" | "AllowedIPs" | "Endpoint" | "PersistentKeepalive"
            ) {
                return Err(PlanError::UnsupportedDirective);
            }
            &mut peer
        };
        if fields.insert(key, value).is_some() {
            return Err(PlanError::DuplicateDirective);
        }
    }
    if section != 2 {
        return Err(PlanError::RequiredField);
    }
    Ok((interface, peer))
}

// 32-byte canonical base64 encoding. Does not claim cryptographic key validation.
fn validate_key(value: &str) -> Result<(), PlanError> {
    let b = value.as_bytes();
    const LAST: &[u8] = b"AEIMQUYcgkosw048";
    if b.len() != 44
        || b[43] != b'='
        || !LAST.contains(&b[42])
        || !b[..43]
            .iter()
            .all(|v| v.is_ascii_alphanumeric() || *v == b'+' || *v == b'/')
        || b[..43].iter().all(|v| *v == b'A')
    {
        return Err(PlanError::InvalidKey);
    }
    Ok(())
}

fn private_host(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private(),
        IpAddr::V6(v) => (v.segments()[0] & 0xfe00) == 0xfc00,
    }
}

fn valid_endpoint(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let first = v.octets()[0];
            first > 0 && first < 224 && !v.is_loopback() && !v.is_link_local() && !v.is_broadcast()
        }
        IpAddr::V6(v) => {
            let prefix = v.segments()[0];
            ((prefix & 0xe000) == 0x2000 || (prefix & 0xfe00) == 0xfc00)
                && v.to_ipv4_mapped().is_none()
        }
    }
}

fn host_list(value: &str, max: usize) -> Result<BTreeSet<IpAddr>, PlanError> {
    let mut result = BTreeSet::new();
    for value in value.split(',') {
        let (ip, mask) = value
            .trim()
            .split_once('/')
            .ok_or(PlanError::InvalidAddress)?;
        let ip: IpAddr = ip.parse().map_err(|_| PlanError::InvalidAddress)?;
        if !private_host(ip) || (ip.is_ipv4() && mask != "32") || (ip.is_ipv6() && mask != "128") {
            return Err(PlanError::InvalidAddress);
        }
        if !result.insert(ip) || result.len() > max {
            return Err(PlanError::InvalidAddress);
        }
    }
    Ok(result)
}

fn j(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => {
                if (c as u32) <= 0xffff {
                    out.push_str(&format!("\\u{:04x}", c as u32));
                } else {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_ips(ips: &[IpAddr]) -> String {
    let values = ips
        .iter()
        .map(|ip| j(&format!("{}/{}", ip, if ip.is_ipv4() { 32 } else { 128 })))
        .collect::<Vec<_>>();
    format!("[{}]", values.join(","))
}
fn json_args(args: &[&str]) -> String {
    format!(
        "[{}]",
        args.iter().map(|a| j(a)).collect::<Vec<_>>().join(",")
    )
}

impl Plan {
    pub fn service_name(&self) -> &str {
        &self.service_name
    }
    pub fn tunnel_name(&self) -> &str {
        &self.tunnel_name
    }
    pub fn executable(&self) -> &str {
        &self.executable
    }
    pub fn config_path(&self) -> &str {
        &self.config_path
    }
    pub fn destinations(&self) -> &[IpAddr] {
        &self.destinations
    }

    /// Program and arguments remain separate, never a shell command string.
    pub fn install_arguments(&self) -> [&str; 2] {
        ["/installtunnelservice", &self.config_path]
    }
    pub fn remove_arguments(&self) -> [&str; 2] {
        ["/uninstalltunnelservice", &self.tunnel_name]
    }

    /// A deterministic preview. No key, config contents, or verified host status.
    pub fn to_json(&self) -> String {
        format!(
            r#"{{"status":"preview","tunnel":{},"service":{},"executable":{},"install_args":{},"remove_args":{},"interface_addresses":{},"destination_routes":{},"endpoint":{},"requires_admin":true,"explicit_consent_required":true,"host_verified":false,"live_apply_enabled":false,"system_wide_host_routes":true,"per_game_isolation":false,"changed":false}}"#,
            j(&self.tunnel_name),
            j(&self.service_name),
            j(&self.executable),
            json_args(&self.install_arguments()),
            json_args(&self.remove_arguments()),
            json_ips(&self.interface_addresses),
            json_ips(&self.destinations),
            j(&self.endpoint.to_string())
        )
    }
}

pub fn capability_json() -> String {
    format!(
        r#"{{"status":"preview_only","platform_windows":{},"installed_wireguard":"not_checked","driver_signature":"not_checked","service_ownership":"not_checked","isolated_windows_vm_verified":false,"live_apply_enabled":false,"changed":false}}"#,
        cfg!(target_os = "windows")
    )
}

/// Live operations have no implementation and cannot be unlocked at runtime,
/// even with explicit consent, on any OS or build configuration.
pub fn blocked_json(consent: bool) -> &'static str {
    if consent {
        r#"{"status":"blocked","reason":"windows_vm_validation_required","live_apply_enabled":false,"changed":false}"#
    } else {
        r#"{"status":"blocked","reason":"explicit_consent_required","live_apply_enabled":false,"changed":false}"#
    }
}
