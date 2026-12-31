// SPDX-License-Identifier: Apache-2.0
//! Operator-only same-target TCP benchmark. It never changes routes or
//! interprets a synthetic TCP handshake as gameplay latency or UDP loss.
use crate::{has_device, ip_output, is_wireguard_link, safe_name, Metrics};
use std::{
    io::{self, IsTerminal, Write},
    net::{Ipv4Addr, SocketAddrV4, TcpStream},
    thread,
    time::{Duration, Instant},
};

const COUNT: usize = 10;
const TIMEOUT: Duration = Duration::from_millis(1000);

#[derive(Debug, Clone)]
struct Round {
    metrics: Metrics,
    p95_ms: Option<f64>,
}

impl Round {
    fn from_samples(samples: &[Option<Duration>]) -> Self {
        let mut values: Vec<_> = samples
            .iter()
            .flatten()
            .map(|x| x.as_secs_f64() * 1000.0)
            .collect();
        values.sort_by(f64::total_cmp);
        let p95_ms = if values.is_empty() {
            None
        } else {
            Some(values[(95 * values.len()).div_ceil(100) - 1])
        };
        Self {
            metrics: Metrics::from_samples(samples),
            p95_ms,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    KeepDirect,
    Inconclusive,
    RepeatPromisingRelay,
}

fn verdict(before: &Round, relay: &Round, after: &Round) -> Verdict {
    let (a, b, c) = (&before.metrics, &relay.metrics, &after.metrics);
    if a.attempts != COUNT as u32
        || b.attempts != a.attempts
        || c.attempts != a.attempts
        || a.successes != a.attempts
        || c.successes != c.attempts
    {
        return Verdict::Inconclusive;
    }
    let (Some(am), Some(cm), Some(aj), Some(cj)) =
        (a.median_ms, c.median_ms, a.jitter_ms, c.jitter_ms)
    else {
        return Verdict::Inconclusive;
    };
    if (am - cm).abs() > 10.0 {
        return Verdict::Inconclusive;
    }
    if b.successes != b.attempts {
        return Verdict::KeepDirect;
    }
    match (
        b.median_ms,
        b.jitter_ms,
        before.p95_ms,
        relay.p95_ms,
        after.p95_ms,
    ) {
        (Some(bm), Some(bj), Some(ap), Some(bp), Some(cp))
            if bm + 5.0 <= am.min(cm) && bp <= ap.min(cp) && bj <= aj.min(cj) =>
        {
            Verdict::RepeatPromisingRelay
        }
        _ => Verdict::KeepDirect,
    }
}

// Owned, publicly routed IPv4 test destination only. Block private, special,
// documentation, multicast, carrier NAT and common cloud infrastructure ranges.
fn public_target(ip: Ipv4Addr) -> bool {
    let [a, b, c, d] = ip.octets();
    let special = matches!(a, 0 | 10 | 127 | 224..=255)
        || (a == 100 && (64..=127).contains(&b))
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && (b == 168 || (b == 0 && (c == 0 || c == 2)) || (b == 88 && c == 99)))
        || (a == 198 && (b == 18 || b == 19 || (b == 51 && c == 100)))
        || (a == 203 && b == 0 && c == 113)
        || [a, b, c, d] == [168, 63, 129, 16];
    !special
}

fn verify_path(target: SocketAddrV4, device: &str, via_relay: bool) -> Result<(), String> {
    let link = ip_output(&["-details", "link", "show", "dev", device])?;
    if via_relay {
        if !is_wireguard_link(&link) {
            return Err("Expected interface is not a WireGuard link.".into());
        }
    } else if is_wireguard_link(&link)
        || !link
            .lines()
            .any(|line| line.split_whitespace().next() == Some("link/ether"))
    {
        return Err(
            "Direct test requires the actual Ethernet/Wi-Fi interface, not WireGuard.".into(),
        );
    }
    let ip = target.ip().to_string();
    let route = ip_output(&["-4", "route", "get", &ip])?;
    if !has_device(&route, device) {
        return Err("Target route does not use the expected interface. Stop the test.".into());
    }
    Ok(())
}

fn measure(target: SocketAddrV4, device: &str, via_relay: bool) -> Result<Round, String> {
    let mut samples = Vec::with_capacity(COUNT);
    for i in 0..COUNT {
        verify_path(target, device, via_relay)?;
        let start = Instant::now();
        let success = TcpStream::connect_timeout(&target.into(), TIMEOUT).is_ok();
        let elapsed = start.elapsed();
        verify_path(target, device, via_relay)?;
        samples.push(success.then_some(elapsed));
        if i + 1 < COUNT {
            thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(Round::from_samples(&samples))
}

fn prompt(message: &str) -> Result<(), String> {
    print!("{message}\nPress Enter only when ready (Ctrl-C to stop): ");
    io::stdout()
        .flush()
        .map_err(|_| "Unable to display prompt")?;
    let mut input = String::new();
    if io::stdin()
        .read_line(&mut input)
        .map_err(|_| "Unable to read confirmation")?
        == 0
        || !input.trim().is_empty()
    {
        return Err("Benchmark canceled.".into());
    }
    Ok(())
}

fn report(label: &str, r: &Round) {
    let fmt = |v: Option<f64>| v.map_or("n/a".into(), |n| format!("{n:.2}ms"));
    println!(
        "{label}: {}/{} TCP connects, median {}, p95 {}, adjacent jitter {}",
        r.metrics.successes,
        r.metrics.attempts,
        fmt(r.metrics.median_ms),
        fmt(r.p95_ms),
        fmt(r.metrics.jitter_ms)
    );
}

pub fn run(mut args: impl Iterator<Item = String>) -> Result<bool, String> {
    let (mut target, mut direct, mut relay, mut authorized) = (None, None, None, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--owned-target" if target.is_none() => {
                let value = args.next().ok_or("Missing target.")?;
                let address: SocketAddrV4 = value.parse().map_err(|_| "Use numeric IPv4:port.")?;
                if address.port() == 0 || !public_target(*address.ip()) {
                    return Err("Owned target must have public IPv4 and nonzero port.".into());
                }
                target = Some(address);
            }
            "--direct-interface" if direct.is_none() => {
                direct = Some(args.next().ok_or("Missing direct interface.")?);
            }
            "--relay-interface" if relay.is_none() => {
                relay = Some(args.next().ok_or("Missing relay interface.")?);
            }
            "--i-own-or-am-authorized" if !authorized => authorized = true,
            _ => return Err("Unknown or duplicate benchmark option.".into()),
        }
    }
    let target = target.ok_or("Owned target required.")?;
    let direct = direct.ok_or("Direct interface required.")?;
    let relay = relay.ok_or("Relay interface required.")?;
    if !authorized || !safe_name(&direct, 15) || !safe_name(&relay, 15) || direct == relay {
        return Err(
            "Explicit target permission and two distinct valid interfaces required.".into(),
        );
    }
    if !cfg!(target_os = "linux") || !io::stdin().is_terminal() {
        return Err("Benchmark requires an interactive Linux terminal.".into());
    }
    println!("Single authorized target {target}. TCP connection time only, not game RTT or UDP loss. No routing changes made by this command. If canceled or interrupted, manually disconnect the test relay in RouteRune/NetworkManager.");
    prompt("1/3: Disconnect the dedicated VPN in RouteRune. Keep the normal direct route.")?;
    let before = measure(target, &direct, false)?;
    report("Direct before", &before);
    prompt("2/3: Connect the authorized dedicated relay; confirm route to the same target. Do not change routes during sampling.")?;
    let tunneled = measure(target, &relay, true)?;
    report("Relay", &tunneled);
    prompt("3/3: Disconnect the relay. Restore the original direct route.")?;
    let after = measure(target, &direct, false)?;
    report("Direct after", &after);
    let result = verdict(&before, &tunneled, &after);
    println!("{}", match result {
        Verdict::KeepDirect => "KEEP DIRECT: no robust synthetic TCP improvement.",
        Verdict::Inconclusive => "KEEP DIRECT: baseline failure or drift; repeat under stable conditions.",
        Verdict::RepeatPromisingRelay => "PROMISING TEST: relay beat both baselines; repeat and verify actual gameplay before selecting.",
    });
    println!("Use RouteRune/NetworkManager to disconnect the test relay if still active.");
    Ok(result == Verdict::RepeatPromisingRelay)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn round(ms: u64) -> Round {
        Round::from_samples(&[Some(Duration::from_millis(ms)); COUNT])
    }
    #[test]
    fn norway_style_regression_keeps_direct() {
        assert_eq!(
            verdict(&round(80), &round(110), &round(80)),
            Verdict::KeepDirect
        );
        assert_eq!(
            verdict(&round(80), &round(170), &round(80)),
            Verdict::KeepDirect
        );
    }
    #[test]
    fn stable_gain_is_only_promising() {
        assert_eq!(
            verdict(&round(80), &round(70), &round(81)),
            Verdict::RepeatPromisingRelay
        );
    }
    #[test]
    fn reject_drift_and_failed_samples() {
        let mut samples = [Some(Duration::from_millis(60)); COUNT];
        samples[0] = None;
        let failed = Round::from_samples(&samples);
        assert_eq!(
            verdict(&round(80), &failed, &round(80)),
            Verdict::KeepDirect
        );
        assert_eq!(
            verdict(&round(80), &round(60), &round(60)),
            Verdict::Inconclusive
        );
    }
    #[test]
    fn tail_latency_prevents_false_win() {
        let mut samples = [Some(Duration::from_millis(50)); COUNT];
        samples[COUNT - 1] = Some(Duration::from_millis(100));
        assert_eq!(
            verdict(&round(80), &Round::from_samples(&samples), &round(80)),
            Verdict::KeepDirect
        );
    }
    #[test]
    fn no_special_use_targets() {
        for address in [
            "127.0.0.1",
            "10.0.0.1",
            "100.64.0.1",
            "169.254.169.254",
            "192.0.2.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "168.63.129.16",
        ] {
            assert!(!public_target(address.parse().unwrap()), "{address}");
        }
        // Parsing only. No public endpoint is contacted by tests.
        assert!(public_target("93.184.216.34".parse().unwrap()));
    }
    #[test]
    fn invalid_cli_fails_before_network() {
        assert!(run(["--owned-target", "127.0.0.1:19090"]
            .into_iter()
            .map(str::to_owned))
        .is_err());
        assert!(run([
            "--owned-target",
            "93.184.216.34:19090",
            "--direct-interface",
            "eth0",
            "--relay-interface",
            "rr0"
        ]
        .into_iter()
        .map(str::to_owned))
        .is_err());
    }
}
