// SPDX-License-Identifier: Apache-2.0
use std::{
    net::{IpAddr, SocketAddr, TcpStream},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

pub const MAX_RELAYS: usize = 8;
pub const MAX_PROBES: u32 = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relay {
    pub name: String,
    pub interface: String,
    pub address: SocketAddr,
}

fn safe_name(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.'))
}

pub fn private_peer(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => v.is_private() && !v.is_unspecified(),
        IpAddr::V6(v) => (v.octets()[0] & 0xfe) == 0xfc,
    }
}

impl Relay {
    /// NAME@INTERFACE@IP:PORT. Numeric private addresses only; never resolves DNS.
    pub fn parse(value: &str) -> Result<Self, String> {
        let parts: Vec<_> = value.split('@').collect();
        if parts.len() != 3 || !safe_name(parts[0], 32) || !safe_name(parts[1], 15) {
            return Err("relay requires NAME@WIREGUARD_INTERFACE@PRIVATE_IP:PORT".into());
        }
        let address: SocketAddr = parts[2]
            .parse()
            .map_err(|_| "invalid numeric relay address")?;
        if address.port() == 0 || !private_peer(address.ip()) {
            return Err(
                "relay must be a private RFC1918 or IPv6 ULA address with a nonzero port".into(),
            );
        }
        Ok(Self {
            name: parts[0].into(),
            interface: parts[1].into(),
            address,
        })
    }
}

/// Read-only Linux iproute2 queries. Fail closed on missing tools, timeout,
/// non-WireGuard interfaces or routes that do not use the configured device.
fn ip_output(args: &[&str]) -> Result<String, String> {
    let out = Command::new("/usr/bin/timeout")
        .arg("2s")
        .arg("/usr/sbin/ip")
        .args(args)
        .env_clear()
        .env("PATH", "/usr/sbin:/usr/bin")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "route verification requires Linux iproute2 and GNU timeout")?;
    if !out.status.success() || out.stdout.len() > 4096 {
        return Err("route verification failed".into());
    }
    String::from_utf8(out.stdout).map_err(|_| "invalid route verification output".into())
}

fn has_device(route: &str, device: &str) -> bool {
    let tokens: Vec<_> = route.split_whitespace().collect();
    tokens.windows(2).any(|w| w == ["dev", device])
        && !tokens
            .iter()
            .any(|t| matches!(*t, "unreachable" | "blackhole" | "prohibit"))
}

fn is_wireguard_link(output: &str) -> bool {
    // ip -details link emits a separate indented "wireguard" link-kind line.
    output
        .lines()
        .any(|line| line.split_whitespace().next() == Some("wireguard"))
}

pub fn verify_relay(relay: &Relay) -> Result<(), String> {
    if !private_peer(relay.address.ip())
        || relay.address.port() == 0
        || !safe_name(&relay.interface, 15)
    {
        return Err("invalid relay configuration".into());
    }
    let link = ip_output(&["-details", "link", "show", "dev", &relay.interface])?;
    if !is_wireguard_link(&link) {
        return Err("configured device is not a WireGuard link".into());
    }
    let ip = relay.address.ip().to_string();
    let family = if relay.address.is_ipv4() { "-4" } else { "-6" };
    let route = ip_output(&[family, "route", "get", &ip])?;
    if !has_device(&route, &relay.interface) {
        return Err("peer is not routed through its configured WireGuard interface".into());
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq)]
pub struct Metrics {
    pub attempts: u32,
    pub successes: u32,
    pub median_ms: Option<f64>,
    pub jitter_ms: Option<f64>,
    /// Failed TCP connections, not UDP gameplay or packet-level loss.
    pub failure_percent: f64,
}
impl Metrics {
    pub fn from_samples(samples: &[Option<Duration>]) -> Self {
        let values: Vec<f64> = samples
            .iter()
            .flatten()
            .map(|d| d.as_secs_f64() * 1000.0)
            .collect();
        let median_ms = median(&values);
        // Only adjacent successful attempts, never bridge a timeout.
        let diffs: Vec<f64> = samples
            .windows(2)
            .filter_map(|w| Some((w[0]?.as_secs_f64() - w[1]?.as_secs_f64()).abs() * 1000.0))
            .collect();
        Self {
            attempts: samples.len() as u32,
            successes: values.len() as u32,
            median_ms,
            jitter_ms: median(&diffs),
            failure_percent: if samples.is_empty() {
                100.0
            } else {
                (samples.len() - values.len()) as f64 * 100.0 / samples.len() as f64
            },
        }
    }
    pub fn score(&self) -> Option<f64> {
        if self.attempts < 2 || self.failure_percent > 25.0 || self.successes < 2 {
            return None;
        }
        Some(self.median_ms? + 2.0 * self.jitter_ms? + 4.0 * self.failure_percent)
    }
}
fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    Some(if n % 2 == 0 {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    } else {
        sorted[n / 2]
    })
}

fn sample(address: SocketAddr, count: u32, timeout: Duration) -> Result<Metrics, String> {
    if !(2..=MAX_PROBES).contains(&count) || !(50..=1500).contains(&timeout.as_millis()) {
        return Err("probe bounds: 2..=8 attempts, 50..=1500ms timeout".into());
    }
    let mut samples = Vec::with_capacity(count as usize);
    for i in 0..count {
        let start = Instant::now();
        let result = TcpStream::connect_timeout(&address, timeout);
        let elapsed = start.elapsed();
        samples.push(result.ok().map(|stream| {
            drop(stream);
            elapsed
        }));
        if i + 1 < count {
            thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(Metrics::from_samples(&samples))
}

pub fn probe_loopback(
    address: SocketAddr,
    count: u32,
    timeout: Duration,
) -> Result<Metrics, String> {
    if !address.ip().is_loopback() || address.port() == 0 {
        return Err(
            "direct baseline requires a numeric loopback endpoint with a nonzero port".into(),
        );
    }
    sample(address, count, timeout)
}
pub fn probe_relay(relay: &Relay, count: u32, timeout: Duration) -> Result<Metrics, String> {
    verify_relay(relay)?;
    let metrics = sample(relay.address, count, timeout)?;
    verify_relay(relay)?;
    Ok(metrics)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    #[test]
    fn restrict_addresses_and_names() {
        assert!(Relay::parse("a@wg0@10.0.0.2:9090").is_ok());
        assert!(Relay::parse("a@wg0@[fd01::1]:9090").is_ok());
        for s in [
            "a@wg0@1.1.1.1:443",
            "a@wg0@127.0.0.1:10",
            "a@wg0@192.168.1.1:0",
            "a@-x@10.0.0.1:1",
            "a@wg0@example.org:80",
        ] {
            assert!(Relay::parse(s).is_err(), "{s}");
        }
        assert!(probe_loopback(
            "192.168.1.3:9000".parse().unwrap(),
            2,
            Duration::from_millis(100)
        )
        .is_err());
    }
    #[test]
    fn route_must_match_device_and_kind() {
        assert!(has_device("10.0.0.2 dev wg0 src 10.0.0.1", "wg0"));
        assert!(!has_device("10.0.0.2 dev wg01", "wg0"));
        assert!(!has_device("unreachable 10.0.0.2 dev wg0", "wg0"));
        assert!(is_wireguard_link("4: wg0: <UP>\n    wireguard\n"));
        assert!(!is_wireguard_link("5: wireguard: <UP>\n    dummy\n"));
    }
    #[test]
    fn metrics_handle_loss_and_rank() {
        let ms = |n| Some(Duration::from_millis(n));
        let m = Metrics::from_samples(&[ms(10), ms(14), None, ms(12)]);
        assert_eq!(m.median_ms, Some(12.0));
        assert!((m.jitter_ms.unwrap() - 4.0).abs() < 1e-9);
        assert_eq!(m.failure_percent, 25.0);
        assert!(m.score().is_some());
        assert!(Metrics::from_samples(&[None, ms(5)]).score().is_none());
        assert!(Metrics::from_samples(&[ms(5), None, ms(5), None])
            .jitter_ms
            .is_none());
    }
    #[test]
    fn real_loopback_tcp_probe() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for _ in 0..2 {
                listener.accept().unwrap();
            }
        });
        let m = probe_loopback(addr, 2, Duration::from_millis(500)).unwrap();
        server.join().unwrap();
        assert_eq!(m.successes, 2);
        assert!(m.median_ms.is_some());
    }
}

/// Read-only connection planning and mock lifecycle contracts.
pub mod connection;

/// Operator-only matched synthetic target benchmark.
pub mod target_benchmark;
