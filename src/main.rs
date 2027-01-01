// SPDX-License-Identifier: Apache-2.0
use routerune::connection::{
    apply_connect, apply_disconnect, disconnect_plan, read_config, Identity, Plan,
};
use routerune::{probe_loopback, probe_relay, Metrics, Relay, MAX_RELAYS};
use std::{collections::HashSet, net::SocketAddr, process::ExitCode, time::Duration};

const HELP: &str = "RouteRune 0.1.0 — local route measurement (does not alter system routing)
Usage:
  routerune connect --id ID --config FILE [--dry-run|--apply] [--json]
  routerune disconnect --id ID [--dry-run|--apply] [--json]
  routerune measure --baseline 127.0.0.1:PORT [--relay NAME@WG_INTERFACE@PRIVATE_IP:PORT]...
                    [--count 2..8] [--timeout-ms 50..1500]
  routerune benchmark-owned --owned-target IPV4:PORT --direct-interface DEVICE\n                          --relay-interface WG_DEVICE --i-own-or-am-authorized [--redacted-json]\nBaseline is a loopback control, not a gameplay RTT baseline.
Relays must be user-controlled private WireGuard peers with a listening TCP service.
Connect/disconnect default to dry-run. --apply requires the experimental Linux helper build, root and explicit opt-in.
No relay is selected or connected automatically. No game traffic is redirected.";

fn report(name: &str, metrics: &Metrics) {
    let ms = |v: Option<f64>| {
        v.map(|v| format!("{v:.2}ms"))
            .unwrap_or_else(|| "n/a".into())
    };
    println!(
        "{name}: {}/{} successes; median {}; adjacent jitter {}; TCP failure {:.1}%; score {}",
        metrics.successes,
        metrics.attempts,
        ms(metrics.median_ms),
        ms(metrics.jitter_ms),
        metrics.failure_percent,
        metrics
            .score()
            .map(|v| format!("{v:.2}"))
            .unwrap_or_else(|| "unranked".into())
    );
}

fn connection_command(
    action: &str,
    mut args: impl Iterator<Item = String>,
) -> Result<bool, String> {
    let (mut id, mut config) = (None, None);
    let (mut dry_seen, mut json, mut apply) = (false, false, false);
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--id" if id.is_none() => {
                id = Some(Identity::parse(&args.next().ok_or("missing id")?)?)
            }
            "--config" if action == "connect" && config.is_none() => {
                config = Some(args.next().ok_or("missing config path")?)
            }
            "--dry-run" if !dry_seen => dry_seen = true,
            "--json" if !json => json = true,
            "--apply" if !apply => apply = true,
            _ => return Err("unknown or duplicate connection option".into()),
        }
    }
    if dry_seen && apply {
        return Err("choose either --dry-run or --apply".into());
    }
    let id = id.ok_or("connection id required")?;
    if action == "connect" {
        let path = config.ok_or("operator configuration required")?;
        if apply {
            print!("{}", apply_connect(&id, std::path::Path::new(&path), json)?);
        } else {
            let config = read_config(std::path::Path::new(&path))?;
            print!("{}", Plan::connect(id, config).render(json));
        }
    } else if apply {
        print!("{}", apply_disconnect(&id, json)?);
    } else {
        print!("{}", disconnect_plan(&id, json));
    }
    Ok(true)
}

fn run() -> Result<bool, String> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        None | Some("-h" | "--help") => {
            println!("{HELP}");
            return Ok(true);
        }
        Some("--version") => {
            println!("routerune {}", env!("CARGO_PKG_VERSION"));
            return Ok(true);
        }
        Some(action @ ("connect" | "disconnect")) => return connection_command(action, args),
        Some("benchmark-owned") => return routerune::target_benchmark::run(args),
        Some("measure") => {}
        _ => return Err("unknown command; use --help".into()),
    }
    let mut baseline: Option<SocketAddr> = None;
    let mut relays = Vec::new();
    let mut names = HashSet::new();
    let mut count = 4u32;
    let mut timeout_ms = 750u64;
    let mut options = HashSet::new();
    while let Some(flag) = args.next() {
        if flag != "--relay" && !options.insert(flag.clone()) {
            return Err("repeated option".into());
        }
        let value = args.next().ok_or("missing option value")?;
        match flag.as_str() {
            "--baseline" => {
                let addr: SocketAddr = value
                    .parse()
                    .map_err(|_| "invalid numeric baseline address")?;
                if !addr.ip().is_loopback() || addr.port() == 0 {
                    return Err("baseline must be loopback with nonzero port".into());
                }
                baseline = Some(addr);
            }
            "--relay" => {
                if relays.len() >= MAX_RELAYS {
                    return Err("at most 8 relays".into());
                }
                let relay = Relay::parse(&value)?;
                if !names.insert(relay.name.clone()) || relay.name == "baseline" {
                    return Err("duplicate or reserved relay name".into());
                }
                relays.push(relay);
            }
            "--count" => count = value.parse().map_err(|_| "invalid probe count")?,
            "--timeout-ms" => timeout_ms = value.parse().map_err(|_| "invalid timeout")?,
            _ => return Err("unknown option".into()),
        }
    }
    let baseline = baseline.ok_or("baseline is required")?;
    if !(2..=8).contains(&count) || !(50..=1500).contains(&timeout_ms) {
        return Err("probe bounds: 2..=8 attempts, 50..=1500ms timeout".into());
    }
    let timeout = Duration::from_millis(timeout_ms);
    let b = probe_loopback(baseline, count, timeout)?;
    report("baseline (local control)", &b);
    if b.successes != b.attempts {
        println!("Baseline unhealthy; no relay recommendation.");
        return Ok(false);
    }
    let mut ranked = Vec::new();
    for relay in relays {
        match probe_relay(&relay, count, timeout) {
            Ok(m) => {
                report(&relay.name, &m);
                if let Some(score) = m.score() {
                    ranked.push((score, relay.name));
                }
            }
            Err(e) => println!("{}: skipped ({e})", relay.name),
        }
    }
    ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    if ranked.is_empty() {
        println!("No eligible relay; keep existing route. No routing changes were made.");
        return Ok(false);
    }
    println!("Eligible relay ranking (lower heuristic score is better; endpoints differ):");
    for (index, (score, name)) in ranked.iter().enumerate() {
        println!("  {}. {name}: {score:.2}", index + 1);
    }
    println!("No game-server latency benefit is established. No routing changes were made.");
    Ok(true)
}
fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(2),
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::from(1)
        }
    }
}
