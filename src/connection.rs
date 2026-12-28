// SPDX-License-Identifier: Apache-2.0
//! Side-effect-free planner with an opt-in experimental Linux helper.
use std::{
    collections::HashSet,
    fs::{self, File},
    io::Read,
    net::{IpAddr, SocketAddr},
    path::Path,
};

const MAX_CONFIG: usize = 32 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity(String);

impl Identity {
    pub fn parse(id: &str) -> Result<Self, &'static str> {
        if id.is_empty()
            || id.len() > 10
            || !id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        {
            return Err("connection id must be 1–10 lowercase ASCII letters/digits");
        }
        Ok(Self(id.into()))
    }
    fn namespace(&self) -> String {
        format!("rr-{}", self.0)
    }
    fn interface(&self) -> String {
        format!("rrwg{}", self.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Cidr {
    address: IpAddr,
    prefix: u8,
}

fn cidrs(value: &str, limit: usize) -> Result<Vec<Cidr>, &'static str> {
    let mut out = Vec::new();
    for value in value.split(',') {
        let (address, prefix) = value.trim().split_once('/').ok_or("CIDR prefix required")?;
        let address: IpAddr = address.parse().map_err(|_| "invalid address")?;
        let prefix: u8 = prefix.parse().map_err(|_| "invalid prefix")?;
        let max_prefix = if address.is_ipv4() { 32 } else { 128 };
        if prefix > max_prefix || out.len() >= limit {
            return Err("invalid CIDR prefix or too many CIDRs");
        }
        let cidr = Cidr { address, prefix };
        if out.contains(&cidr) {
            return Err("duplicate CIDR");
        }
        out.push(cidr);
    }
    Ok(out)
}

fn key_format(value: &str) -> bool {
    let b = value.as_bytes();
    b.len() == 44
        && b[43] == b'='
        && b[..43]
            .iter()
            .all(|c| c.is_ascii_alphanumeric() || *c == b'+' || *c == b'/')
}

/// Only operational metadata survives parsing; key contents aren't retained.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Config {
    addresses: Vec<Cidr>,
    routes: Vec<Cidr>,
    endpoint: SocketAddr,
    mtu: Option<u16>,
}

pub fn parse_config(text: &str) -> Result<Config, &'static str> {
    if text.len() > MAX_CONFIG {
        return Err("config exceeds 32 KiB");
    }
    let mut section = "";
    let mut sections = HashSet::new();
    let mut fields = HashSet::new();
    let (mut addresses, mut routes, mut endpoint, mut mtu) = (None, None, None, None);
    let (mut private_key, mut public_key) = (false, false);
    for raw in text.lines() {
        let line = raw.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        if line == "[Interface]" || line == "[Peer]" {
            if !sections.insert(line) || (line == "[Peer]" && !sections.contains("[Interface]")) {
                return Err("exactly one interface followed by one peer is supported");
            }
            section = line;
            continue;
        }
        let (field, value) = line.split_once('=').ok_or("invalid config syntax")?;
        let (field, value) = (field.trim(), value.trim());
        if value.is_empty() || !fields.insert((section, field)) {
            return Err("empty or duplicate field");
        }
        match (section, field) {
            ("[Interface]", "PrivateKey") => {
                if !key_format(value) {
                    return Err("invalid private key format");
                }
                private_key = true;
            }
            ("[Peer]", "PublicKey") | ("[Peer]", "PresharedKey") => {
                if !key_format(value) {
                    return Err("invalid peer key format");
                }
                if field == "PublicKey" {
                    public_key = true;
                }
            }
            ("[Interface]", "Address") => {
                let ips = cidrs(value, 8)?;
                if ips.iter().any(|i| {
                    i.address.is_unspecified()
                        || i.address.is_loopback()
                        || i.address.is_multicast()
                        || i.prefix == 0
                }) {
                    return Err("invalid interface address");
                }
                addresses = Some(ips);
            }
            ("[Peer]", "AllowedIPs") => routes = Some(cidrs(value, 32)?),
            ("[Peer]", "Endpoint") => {
                let addr: SocketAddr = value.parse().map_err(|_| "numeric endpoint required")?;
                if addr.port() == 0
                    || addr.ip().is_unspecified()
                    || addr.ip().is_loopback()
                    || addr.ip().is_multicast()
                {
                    return Err("invalid endpoint");
                }
                endpoint = Some(addr);
            }
            ("[Interface]", "MTU") => {
                let n = value.parse::<u16>().map_err(|_| "invalid MTU")?;
                if !(1280..=9000).contains(&n) {
                    return Err("MTU out of range");
                }
                mtu = Some(n);
            }
            ("[Interface]", "ListenPort") | ("[Peer]", "PersistentKeepalive") => {
                value.parse::<u16>().map_err(|_| "invalid numeric field")?;
            }
            _ => return Err("unsupported field; hooks, DNS, Table and SaveConfig forbidden"),
        }
    }
    if !private_key || !public_key {
        return Err("interface and peer keys required");
    }
    let addresses = addresses.ok_or("Address required")?;
    let routes = routes.ok_or("AllowedIPs required")?;
    if routes.iter().any(|r| {
        !addresses
            .iter()
            .any(|a| a.address.is_ipv4() == r.address.is_ipv4())
    }) {
        return Err("route family lacks interface address");
    }
    Ok(Config {
        addresses,
        routes,
        endpoint: endpoint.ok_or("Endpoint required")?,
        mtu,
    })
}

pub fn read_config(path: &Path) -> Result<Config, &'static str> {
    if !fs::symlink_metadata(path)
        .map_err(|_| "cannot inspect configuration")?
        .is_file()
    {
        return Err("configuration must be a regular file, not a symlink");
    }
    let file = File::open(path).map_err(|_| "cannot open configuration")?;
    if !file
        .metadata()
        .map_err(|_| "cannot inspect configuration")?
        .is_file()
    {
        return Err("configuration must be a regular file");
    }
    let mut text = String::new();
    file.take((MAX_CONFIG + 1) as u64)
        .read_to_string(&mut text)
        .map_err(|_| "cannot read UTF-8 configuration")?;
    parse_config(&text)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    ReserveOwnedIdentity,
    CreateNamespace,
    CreateWireGuardLink,
    MoveLinkIntoNamespace,
    ConfigureWireGuard,
    BringLoopbackUp,
    ConfigureAddresses,
    ConfigureMtu,
    BringLinkUp,
    InstallNamespaceRoutes,
    VerifyNamespaceIsolation,
    MarkReady,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    identity: Identity,
    steps: Vec<Step>,
}

impl Plan {
    pub fn connect(identity: Identity, config: Config) -> Self {
        let Config {
            addresses: _addresses,
            routes: _routes,
            endpoint: _endpoint,
            mtu,
        } = config;
        let mut steps = vec![
            Step::ReserveOwnedIdentity,
            Step::CreateNamespace,
            Step::CreateWireGuardLink,
            Step::MoveLinkIntoNamespace,
            Step::ConfigureWireGuard,
            Step::BringLoopbackUp,
            Step::ConfigureAddresses,
        ];
        if mtu.is_some() {
            steps.push(Step::ConfigureMtu);
        }
        steps.extend([
            Step::BringLinkUp,
            Step::InstallNamespaceRoutes,
            Step::VerifyNamespaceIsolation,
            Step::MarkReady,
        ]);
        Self { identity, steps }
    }
    pub fn render(&self, json: bool) -> String {
        let steps: Vec<String> = self.steps.iter().map(|s| format!("{s:?}")).collect();
        render("connect", &self.identity, &steps, json)
    }
}

pub fn disconnect_plan(id: &Identity, json: bool) -> String {
    let steps = [
        "AssertOwnedIdentity",
        "StopOwnedProcesses",
        "DeleteOwnedLink",
        "DeleteOwnedNamespace",
        "ReleaseOwnership",
    ]
    .map(str::to_owned);
    render("disconnect", id, &steps, json)
}

fn render(action: &str, id: &Identity, steps: &[String], json: bool) -> String {
    // All serialized strings are fixed enums or strictly ASCII identifiers.
    if json {
        let steps = steps
            .iter()
            .map(|s| format!("\"{s}\""))
            .collect::<Vec<_>>()
            .join(",");
        format!("{{\"version\":1,\"action\":\"{action}\",\"status\":\"planned\",\"connected\":false,\"namespace\":\"{}\",\"interface\":\"{}\",\"steps\":[{steps}],\"changes_applied\":false}}\n", id.namespace(), id.interface())
    } else {
        format!("DRY RUN ONLY: {action}; no changes made\nnamespace={} interface={}\nsteps={}\nNot connected; plan only.\n", id.namespace(), id.interface(), steps.join(", "))
    }
}

/// Mockable lifecycle contract. No live implementation exists.
/// Rollback includes a potentially partially completed current intent; a
/// future runner must make rollback idempotent and ownership-checked.
pub trait Runner {
    fn apply(&mut self, step: Step) -> Result<(), &'static str>;
    fn rollback(&mut self, attempted: &[Step]) -> Result<(), &'static str>;
}

pub fn simulate_lifecycle(
    plan: &Plan,
    runner: &mut impl Runner,
    mut interrupted: impl FnMut() -> bool,
) -> Result<(), &'static str> {
    let mut attempted = Vec::new();
    for step in &plan.steps {
        if interrupted() {
            runner.rollback(&attempted)?;
            return Err("interrupted; rollback requested");
        }
        attempted.push(*step);
        if runner.apply(*step).is_err() {
            runner.rollback(&attempted)?;
            return Err("intent failed; rollback requested");
        }
    }
    if interrupted() {
        runner.rollback(&attempted)?;
        return Err("interrupted; rollback requested");
    }
    Ok(())
}

#[cfg(all(
    feature = "experimental-namespace-helper",
    target_os = "linux",
    target_arch = "x86_64"
))]
mod linux_helper;

pub fn apply_connect(id: &Identity, path: &Path, json: bool) -> Result<String, &'static str> {
    #[cfg(all(
        feature = "experimental-namespace-helper",
        target_os = "linux",
        target_arch = "x86_64"
    ))]
    {
        linux_helper::apply_connect(id, path)?;
        Ok(render_applied("connect", id, json))
    }
    #[cfg(not(all(
        feature = "experimental-namespace-helper",
        target_os = "linux",
        target_arch = "x86_64"
    )))]
    {
        let _ = (id, path, json);
        Err("privileged connection helper unavailable; no changes made")
    }
}
pub fn apply_disconnect(id: &Identity, json: bool) -> Result<String, &'static str> {
    #[cfg(all(
        feature = "experimental-namespace-helper",
        target_os = "linux",
        target_arch = "x86_64"
    ))]
    {
        linux_helper::apply_disconnect(id)?;
        Ok(render_applied("disconnect", id, json))
    }
    #[cfg(not(all(
        feature = "experimental-namespace-helper",
        target_os = "linux",
        target_arch = "x86_64"
    )))]
    {
        let _ = (id, json);
        Err("privileged connection helper unavailable; no changes made")
    }
}
#[cfg(all(
    feature = "experimental-namespace-helper",
    target_os = "linux",
    target_arch = "x86_64"
))]
fn render_applied(action: &str, id: &Identity, json: bool) -> String {
    let status = if action == "connect" {
        "namespace_ready"
    } else {
        "namespace_removed"
    };
    if json {
        format!("{{\"version\":1,\"action\":\"{action}\",\"status\":\"{status}\",\"connected\":false,\"namespace\":\"{}\",\"interface\":\"{}\",\"steps\":[],\"changes_applied\":true}}\n",id.namespace(),id.interface())
    } else {
        format!(
            "{status}: namespace={} interface={}; no game traffic or handshake verified\n",
            id.namespace(),
            id.interface()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=";
    fn fixture() -> String {
        format!("[Interface]\nPrivateKey={KEY}\nAddress=10.44.0.2/32\nMTU=1420\n[Peer]\nPublicKey={KEY}\nEndpoint=192.0.2.1:51820\nAllowedIPs=0.0.0.0/0\n")
    }
    #[test]
    fn validates_and_redacts_configuration() {
        let plan = Plan::connect(
            Identity::parse("qa").unwrap(),
            parse_config(&fixture()).unwrap(),
        );
        let json = plan.render(true);
        assert!(json.contains("\"connected\":false"));
        assert!(json.contains("rr-qa"));
        assert!(!json.contains(KEY));
        assert!(!json.contains("192.0.2.1"));
        for field in [
            "PreUp=touch /tmp/x",
            "PostUp=ip route flush table main",
            "DNS=8.8.8.8",
            "Table=main",
            "SaveConfig=true",
        ] {
            assert!(
                parse_config(&fixture().replace("[Peer]", &format!("{field}\n[Peer]"))).is_err()
            );
        }
        assert!(parse_config(&fixture().replace("192.0.2.1", "example.com")).is_err());
        assert!(Identity::parse("../escape").is_err());
        assert!(Identity::parse("a;rm").is_err());
    }
    struct Mock {
        calls: Vec<Step>,
        rollback: Vec<Step>,
        fail: Option<Step>,
    }
    impl Runner for Mock {
        fn apply(&mut self, step: Step) -> Result<(), &'static str> {
            self.calls.push(step);
            if self.fail == Some(step) {
                Err("injected")
            } else {
                Ok(())
            }
        }
        fn rollback(&mut self, attempted: &[Step]) -> Result<(), &'static str> {
            self.rollback = attempted.iter().rev().copied().collect();
            Ok(())
        }
    }
    #[test]
    fn mock_lifecycle_failure_and_interruption() {
        let plan = Plan::connect(
            Identity::parse("qa").unwrap(),
            parse_config(&fixture()).unwrap(),
        );
        let mut mock = Mock {
            calls: vec![],
            rollback: vec![],
            fail: Some(Step::MoveLinkIntoNamespace),
        };
        assert!(simulate_lifecycle(&plan, &mut mock, || false).is_err());
        assert_eq!(mock.rollback.first(), Some(&Step::MoveLinkIntoNamespace));
        assert_eq!(mock.rollback.last(), Some(&Step::ReserveOwnedIdentity));
        let mut mock = Mock {
            calls: vec![],
            rollback: vec![],
            fail: None,
        };
        let mut checks = 0;
        assert!(simulate_lifecycle(&plan, &mut mock, || {
            checks += 1;
            checks == 3
        })
        .is_err());
        assert_eq!(
            mock.rollback,
            vec![Step::CreateNamespace, Step::ReserveOwnedIdentity]
        );
        let mut mock = Mock {
            calls: vec![],
            rollback: vec![],
            fail: None,
        };
        assert!(simulate_lifecycle(&plan, &mut mock, || false).is_ok());
        assert_eq!(mock.calls.last(), Some(&Step::MarkReady));
        assert!(mock.rollback.is_empty());
    }
}
