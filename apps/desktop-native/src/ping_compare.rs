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
fn ordered_observations(raw: &str) -> Result<Vec<u32>, &'static str> {
    if raw.len() > 2048 {
        return Err("Sample text is too long.");
    }
    let values = raw
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(parse_reading)
        .collect::<Result<Vec<_>, _>>()?;
    if !(10..=60).contains(&values.len()) {
        return Err("Enter 10–60 observations in each round.");
    }
    Ok(values)
}
pub fn stats(raw: &str) -> Result<Stats, &'static str> {
    let mut values = ordered_observations(raw)?;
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
/// Current confirmed manual entries in original entry order. Intentionally
/// not serializable, journal-compatible or a time series.
pub struct ObservationSequence {
    rounds: [Vec<u32>; 3],
    scale_max_ms: u32,
}
impl ObservationSequence {
    pub fn from_confirmed(rounds: [&str; 3], comparable: bool) -> Result<Self, &'static str> {
        if !comparable {
            return Err("Confirm comparable conditions before viewing the sample sequence.");
        }
        let rounds = [
            ordered_observations(rounds[0])?,
            ordered_observations(rounds[1])?,
            ordered_observations(rounds[2])?,
        ];
        if rounds[0].len() != rounds[1].len() || rounds[1].len() != rounds[2].len() {
            return Err("Use the same number of samples in every round.");
        }
        let scale_max_ms = rounds
            .iter()
            .flatten()
            .copied()
            .max()
            .ok_or("No observations.")?;
        Ok(Self {
            rounds,
            scale_max_ms,
        })
    }
    pub fn rounds(&self) -> [&[u32]; 3] {
        self.rounds.each_ref().map(Vec::as_slice)
    }
    pub fn scale_max_ms(&self) -> u32 {
        self.scale_max_ms
    }
}

/// User-marked quality issues; absence of a flag is not evidence of quality.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RoundIssue {
    #[default]
    Unmarked,
    Interrupted,
    ConditionsChanged,
}
impl RoundIssue {
    pub fn label(self) -> &'static str {
        match self {
            Self::Unmarked => "Not marked",
            Self::Interrupted => "Interrupted / incomplete",
            Self::ConditionsChanged => "Conditions changed",
        }
    }
}

/// Volatile quality markings are deliberately not serializable, not part of
/// the saved aggregate journal, and never inferred from RTT values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RoundQuality {
    issues: [RoundIssue; 3],
}
impl RoundQuality {
    pub fn issues(&self) -> [RoundIssue; 3] {
        self.issues
    }
    pub fn mark(&mut self, round: usize, issue: RoundIssue) -> bool {
        let Some(current) = self.issues.get_mut(round) else {
            return false;
        };
        let changed = *current != issue;
        *current = issue;
        changed
    }
    pub fn blocked(&self) -> bool {
        self.issues
            .iter()
            .any(|issue| *issue != RoundIssue::Unmarked)
    }
    pub fn compare(
        &self,
        rounds: [&str; 3],
        comparable: bool,
        disconnected: bool,
    ) -> Result<Comparison, &'static str> {
        if self.blocked() {
            return Err("Review or replace flagged rounds before comparing.");
        }
        compare(rounds[0], rounds[1], rounds[2], comparable, disconnected)
    }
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
    #[test]
    fn sequence_preserves_manual_entry_order_and_shared_max() {
        let a = "80,30 70 70 80 90 90 100 100 10000";
        let b = values(1);
        let c = values(82);
        let seq = ObservationSequence::from_confirmed([a, &b, &c], true).unwrap();
        assert_eq!(
            seq.rounds()[0],
            &[80, 30, 70, 70, 80, 90, 90, 100, 100, 10000]
        );
        assert_eq!(seq.rounds()[1], &[1; 10]);
        assert_eq!(seq.scale_max_ms(), 10000);
        assert_eq!(stats(a).unwrap().median_ms, 85.0);
        for invalid in [
            "",
            "0 1 2 3 4 5 6 7 8 9",
            "80 80 80 80 80 80 80 80 80 10001",
            "1 2 3 4 5 6 7 8 9 10 11",
        ] {
            assert!(ObservationSequence::from_confirmed([a, invalid, &c], true).is_err());
        }
        assert!(ObservationSequence::from_confirmed([a, &b, &c], false).is_err());
        let sixty = (1..=60)
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let sixty_one = format!("{sixty} 61");
        let seq = ObservationSequence::from_confirmed([&sixty; 3], true).unwrap();
        assert_eq!(seq.rounds()[0].len(), 60);
        assert_eq!(seq.rounds()[0][59], 60);
        assert!(ObservationSequence::from_confirmed([&sixty_one; 3], true).is_err());
        assert!(ObservationSequence::from_confirmed([a, &"1 ".repeat(1025), &c], true).is_err());
    }
    #[test]
    fn quality_flags_fail_closed_for_every_round_without_loosening_consent_or_caution() {
        let a = values(80);
        let b = values(60);
        let c = values(82);
        let rounds = [&a[..], &b[..], &c[..]];
        let mut quality = RoundQuality::default();
        assert!(!quality.blocked());
        assert!(quality.compare(rounds, false, false).is_err());
        assert_eq!(
            quality.compare(rounds, true, false).unwrap().verdict,
            Verdict::LowerInThisSample
        );
        for round in 0..3 {
            for issue in [RoundIssue::Interrupted, RoundIssue::ConditionsChanged] {
                assert!(quality.mark(round, issue));
                assert!(quality.blocked());
                assert!(quality.compare(rounds, true, false).is_err());
                assert!(quality.compare(rounds, true, true).is_err());
                assert!(!quality.mark(round, issue));
                assert!(quality.mark(round, RoundIssue::Unmarked));
                assert!(!quality.blocked());
                assert!(quality.compare(rounds, false, false).is_err());
                assert_eq!(
                    quality.compare(rounds, true, true).unwrap().verdict,
                    Verdict::ConnectionProblem
                );
            }
        }
        assert!(!quality.mark(3, RoundIssue::Interrupted));
        assert!(!quality.blocked());
    }
}
