//! In-memory guided manual sample draft. The pacing cue reads only monotonic
//! local time; it does not measure anything or interact with networking.
use crate::ping_compare::parse_reading;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Setup,
    DirectBefore,
    Tunnel,
    DirectAfter,
    Review,
}
impl Phase {
    fn index(self) -> Option<usize> {
        match self {
            Self::DirectBefore => Some(0),
            Self::Tunnel => Some(1),
            Self::DirectAfter => Some(2),
            _ => None,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Setup => "Setup",
            Self::DirectBefore => "1 · Direct before",
            Self::Tunnel => "2 · Tunnel",
            Self::DirectAfter => "3 · Direct after",
            Self::Review => "Review captured readings",
        }
    }
    pub fn instruction(self) -> &'static str {
        match self {
            Self::Setup => "Choose the same game, region, mode, sample count and interval for all three rounds.",
            Self::DirectBefore => "Start with direct connectivity you independently verified. Enter actual observed readings only.",
            Self::Tunnel => "Only start once you independently verified your intended tunnel, outside a match. This assistant does not connect it.",
            Self::DirectAfter => "Only start once you returned to direct connectivity outside a match. This assistant does not disconnect anything.",
            Self::Review => "Check all three rounds; applying the draft does not confirm that the observations are comparable.",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Cue {
    Off,
    Stopped,
    Waiting(u64),
    Due,
}
#[derive(Debug)]
pub struct Capture {
    phase: Phase,
    target: usize,
    interval: Option<Duration>,
    cue_started: Option<Instant>,
    rounds: [Vec<u32>; 3],
}
impl Default for Capture {
    fn default() -> Self {
        Self {
            phase: Phase::Setup,
            target: 10,
            interval: None,
            cue_started: None,
            rounds: Default::default(),
        }
    }
}
impl Capture {
    pub fn phase(&self) -> Phase {
        self.phase
    }
    pub fn target(&self) -> usize {
        self.target
    }
    pub fn interval(&self) -> Option<Duration> {
        self.interval
    }
    pub fn counts(&self) -> [usize; 3] {
        self.rounds.each_ref().map(Vec::len)
    }
    pub fn current(&self) -> &[u32] {
        self.phase
            .index()
            .map(|i| self.rounds[i].as_slice())
            .unwrap_or(&[])
    }
    pub fn start(
        &mut self,
        target: usize,
        interval_seconds: Option<u64>,
    ) -> Result<(), &'static str> {
        if self.phase != Phase::Setup
            || !(10..=60).contains(&target)
            || interval_seconds.is_some_and(|s| !(1..=60).contains(&s))
        {
            return Err("Choose 10–60 readings and an optional 1–60 second cue in setup.");
        }
        self.target = target;
        self.interval = interval_seconds.map(Duration::from_secs);
        self.phase = Phase::DirectBefore;
        Ok(())
    }
    pub fn log(&mut self, raw: &str, now: Instant) -> Result<(), &'static str> {
        let i = self.phase.index().ok_or("Choose a capture phase first.")?;
        if self.rounds[i].len() >= self.target {
            return Err("This round has its selected number of readings.");
        }
        let value = parse_reading(raw.trim())?;
        self.rounds[i].push(value);
        if self.cue_started.is_some() {
            self.cue_started = Some(now);
        }
        Ok(())
    }
    pub fn undo(&mut self) -> bool {
        self.phase
            .index()
            .is_some_and(|i| self.rounds[i].pop().is_some())
    }
    pub fn advance(&mut self) -> Result<(), &'static str> {
        let i = self.phase.index().ok_or("No capture round to advance.")?;
        if self.rounds[i].len() != self.target {
            return Err("Complete the selected count before advancing.");
        }
        self.cue_started = None;
        self.phase = match self.phase {
            Phase::DirectBefore => Phase::Tunnel,
            Phase::Tunnel => Phase::DirectAfter,
            Phase::DirectAfter => Phase::Review,
            _ => unreachable!("phase.index() checked above"),
        };
        Ok(())
    }
    pub fn start_cue(&mut self, now: Instant) {
        if self.phase.index().is_some()
            && self.interval.is_some()
            && self.current().len() < self.target
        {
            self.cue_started = Some(now);
        }
    }
    pub fn stop_cue(&mut self) {
        self.cue_started = None;
    }
    pub fn cue(&self, now: Instant) -> Cue {
        let Some(interval) = self.interval else {
            return Cue::Off;
        };
        if self.current().len() >= self.target || self.phase.index().is_none() {
            return Cue::Stopped;
        }
        let Some(start) = self.cue_started else {
            return Cue::Stopped;
        };
        let remaining = interval.saturating_sub(now.saturating_duration_since(start));
        if remaining.is_zero() {
            Cue::Due
        } else {
            Cue::Waiting(remaining.as_secs() + u64::from(remaining.subsec_nanos() != 0))
        }
    }
    /// Return exact manually supplied observations, not an approved comparison.
    pub fn reviewed_rounds(&self) -> Option<[String; 3]> {
        if self.phase != Phase::Review || self.counts() != [self.target; 3] {
            return None;
        }
        Some(self.rounds.each_ref().map(|values| {
            values
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(" ")
        }))
    }
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ping_compare::{compare, Verdict};
    #[test]
    fn manual_only_cue_and_invalid_readings_never_generate_samples() {
        let mut c = Capture::default();
        let now = Instant::now();
        assert!(c.start(9, None).is_err());
        assert!(c.start(10, Some(0)).is_err());
        c.start(10, Some(5)).unwrap();
        assert!(c.start(20, None).is_err());
        c.start_cue(now);
        assert_eq!(c.cue(now), Cue::Waiting(5));
        assert_eq!(c.cue(now + Duration::from_millis(4500)), Cue::Waiting(1));
        assert_eq!(c.cue(now + Duration::from_secs(5)), Cue::Due);
        assert_eq!(c.counts(), [0, 0, 0]);
        for invalid in ["", "0", "10001", "abc", "50 60", "1.5"] {
            assert!(c.log(invalid, now).is_err());
        }
        assert_eq!(c.counts(), [0, 0, 0]);
        assert_eq!(c.cue(now + Duration::from_secs(5)), Cue::Due);
        c.log(" 72 ", now + Duration::from_secs(5)).unwrap();
        assert_eq!(c.current(), &[72]);
        assert_eq!(c.cue(now + Duration::from_secs(6)), Cue::Waiting(4));
        assert!(c.undo());
        assert!(!c.undo());
        c.stop_cue();
        assert_eq!(c.cue(now), Cue::Stopped);
        assert!(c.advance().is_err());
        assert!(c.reviewed_rounds().is_none());
    }
    #[test]
    fn explicit_equal_rounds_only_and_existing_comparison_policy() {
        let mut c = Capture::default();
        let now = Instant::now();
        c.start(10, Some(5)).unwrap();
        for (phase, reading) in [
            (Phase::DirectBefore, "80"),
            (Phase::Tunnel, "60"),
            (Phase::DirectAfter, "82"),
        ] {
            assert_eq!(c.phase(), phase);
            c.start_cue(now);
            for _ in 0..10 {
                c.log(reading, now).unwrap();
            }
            assert!(c.log("1", now).is_err());
            assert_eq!(c.cue(now + Duration::from_secs(60)), Cue::Stopped);
            c.advance().unwrap();
            assert_eq!(c.cue(now), Cue::Stopped);
        }
        assert_eq!(c.phase(), Phase::Review);
        let [a, b, d] = c.reviewed_rounds().unwrap();
        assert!(compare(&a, &b, &d, false, false).is_err());
        assert_eq!(
            compare(&a, &b, &d, true, false).unwrap().verdict,
            Verdict::LowerInThisSample
        );
        c.reset();
        assert_eq!(c.phase(), Phase::Setup);
        assert_eq!(c.counts(), [0, 0, 0]);
        assert!(c.reviewed_rounds().is_none());
    }
}
