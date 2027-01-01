//! Offline, manually entered in-game latency observations. Not a network probe,
//! benchmark certification, game hook or automatic routing recommendation.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stats {
    pub median_ms: f64,
    pub p95_ms: u32,
    pub count: usize,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    LowerInThisSample,
    NoClearGain,
    UnstableBaseline,
    ConnectionProblem,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Comparison {
    pub direct_before: Stats,
    pub tunnel: Stats,
    pub direct_after: Stats,
    pub conservative_gain_ms: f64,
    pub verdict: Verdict,
}
/// Parse one manually observed integer RTT; shared by pasted and guided entry.
pub fn parse_reading(raw: &str) -> Result<u32, &'static str> {
    raw.parse::<u32>()
        .ok()
        .filter(|n| (1..=10000).contains(n))
        .ok_or("Use numeric ping values from 1 to 10000 ms.")
}
pub fn stats(raw: &str) -> Result<Stats, &'static str> {
    if raw.len() > 2048 {
        return Err("Sample text is too long.");
    }
    let mut values = raw
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(parse_reading)
        .collect::<Result<Vec<_>, _>>()?;
    if !(10..=60).contains(&values.len()) {
        return Err("Enter 10–60 observations in each round.");
    }
    values.sort_unstable();
    let n = values.len();
    let median = if n % 2 == 1 {
        f64::from(values[n / 2])
    } else {
        f64::from(values[n / 2 - 1] + values[n / 2]) / 2.0
    };
    Ok(Stats {
        median_ms: median,
        p95_ms: values[(95 * n).div_ceil(100) - 1],
        count: n,
    })
}
pub fn compare(
    before: &str,
    tunnel: &str,
    after: &str,
    comparable: bool,
    disconnected: bool,
) -> Result<Comparison, &'static str> {
    if !comparable {
        return Err(
            "Confirm the rounds use the same game, region, mode and similar network conditions.",
        );
    }
    let a = stats(before)?;
    let b = stats(tunnel)?;
    let c = stats(after)?;
    comparison_from_stats(a, b, c, disconnected)
}

/// The journal retains only validated aggregates, never raw observations. A
/// loaded journal re-derives the verdict rather than trusting a stored claim.
pub(crate) fn comparison_from_stats(
    a: Stats,
    b: Stats,
    c: Stats,
    disconnected: bool,
) -> Result<Comparison, &'static str> {
    for s in [a, b, c] {
        if !(10..=60).contains(&s.count)
            || !s.median_ms.is_finite()
            || !(1.0..=10000.0).contains(&s.median_ms)
            || (s.median_ms * 2.0).fract() != 0.0
            || (s.count % 2 == 1 && s.median_ms.fract() != 0.0)
            || !(1..=10000).contains(&s.p95_ms)
            || f64::from(s.p95_ms) < s.median_ms
        {
            return Err("Invalid aggregate measurements.");
        }
    }
    if a.count != b.count || b.count != c.count {
        return Err("Use the same number of samples in every round.");
    }
    let gain = a.median_ms.min(c.median_ms) - b.median_ms;
    let verdict = if disconnected {
        Verdict::ConnectionProblem
    } else if (a.median_ms - c.median_ms).abs() > 10.0 {
        Verdict::UnstableBaseline
    } else if gain >= 5.0 && b.p95_ms <= a.p95_ms.min(c.p95_ms) {
        Verdict::LowerInThisSample
    } else {
        Verdict::NoClearGain
    };
    Ok(Comparison {
        direct_before: a,
        tunnel: b,
        direct_after: c,
        conservative_gain_ms: gain,
        verdict,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    fn values(n: u32) -> String {
        vec![n.to_string(); 10].join(" ")
    }
    #[test]
    fn stable_improvement() {
        let c = compare(&values(70), &values(59), &values(72), true, false).unwrap();
        assert_eq!(c.verdict, Verdict::LowerInThisSample);
        assert_eq!(c.conservative_gain_ms, 11.0);
    }
    #[test]
    fn no_gain_even_when_tunnel_is_up() {
        assert_eq!(
            compare(&values(50), &values(54), &values(51), true, false)
                .unwrap()
                .verdict,
            Verdict::NoClearGain
        );
    }
    #[test]
    fn reject_baseline_drift_and_disconnect() {
        assert_eq!(
            compare(&values(80), &values(55), &values(55), true, false)
                .unwrap()
                .verdict,
            Verdict::UnstableBaseline
        );
        assert_eq!(
            compare(&values(80), &values(55), &values(80), true, true)
                .unwrap()
                .verdict,
            Verdict::ConnectionProblem
        );
    }
    #[test]
    fn spikes_preclude_win() {
        let v = "50 50 50 50 50 50 50 50 50 500";
        assert_eq!(
            compare(&values(80), v, &values(80), true, false)
                .unwrap()
                .verdict,
            Verdict::NoClearGain
        );
    }
    #[test]
    fn rejects_insufficient_mismatched_and_unconfirmed() {
        assert!(compare("1 2 3", &values(3), &values(3), true, false).is_err());
        assert!(compare(&values(3), &values(3), &values(3), false, false).is_err());
        assert!(compare(
            &values(3),
            &values(3),
            &format!("{} 3", values(3)),
            true,
            false
        )
        .is_err());
        assert!(stats("0 1 2 3 4 5 6 7 8 9").is_err());
    }
}
