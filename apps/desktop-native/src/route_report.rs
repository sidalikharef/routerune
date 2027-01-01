//! Strict allowlisted JSON projection of a route policy assessment. The local
//! assessment contains approved relay metadata; none of those values enter
//! these serializable types. This module never copies, saves or sends anything.
use routerune_route_directory as policy;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Age {
    Fresh { seconds: u64 },
    Expired,
    Future,
    Unknown,
}
impl From<policy::EvidenceAge> for Age {
    fn from(age: policy::EvidenceAge) -> Self {
        match age {
            policy::EvidenceAge::Fresh(seconds) => Self::Fresh { seconds },
            policy::EvidenceAge::Expired => Self::Expired,
            policy::EvidenceAge::Future => Self::Future,
            policy::EvidenceAge::Unknown => Self::Unknown,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct Score {
    median_rtt_us: u64,
    jitter_penalty_us: u64,
    loss_basis_points: u64,
    loss_penalty_us: u64,
    total_heuristic_us: u64,
}
impl From<policy::ScoreBreakdown> for Score {
    fn from(score: policy::ScoreBreakdown) -> Self {
        Self {
            median_rtt_us: score.median_us,
            jitter_penalty_us: score.jitter_penalty_us,
            loss_basis_points: score.loss_basis_points,
            loss_penalty_us: score.loss_penalty_us,
            total_heuristic_us: score.total_us,
        }
    }
}
fn rejection(reason: policy::EvidenceRejection) -> &'static str {
    use policy::EvidenceRejection::*;
    match reason {
        InvalidTargetOrBaselinePath => "invalid_target_or_baseline_path",
        TargetMismatch => "target_or_method_mismatch",
        NotAuthorizedTargetRtt => "not_authorized_target_rtt",
        FutureTimestamp => "future_timestamp",
        Expired => "expired",
        InvalidSample => "invalid_or_insufficient_samples",
        MissingMeasurement => "missing_measurement",
        DuplicateMeasurement => "duplicate_measurement",
        RoundSkew => "round_skew",
        ExcessiveLoss => "excessive_candidate_loss",
        BaselineUnavailable => "baseline_unavailable",
        TooManyCandidates => "too_many_candidates",
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Eligibility {
    Eligible { score: Score },
    Rejected { reason: &'static str },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
struct Evidence {
    supplied_sample_age: Age,
    eligibility: Eligibility,
}
fn evidence(
    age: policy::EvidenceAge,
    result: Result<policy::ScoreBreakdown, policy::EvidenceRejection>,
) -> Evidence {
    Evidence {
        supplied_sample_age: age.into(),
        eligibility: match result {
            Ok(score) => Eligibility::Eligible {
                score: score.into(),
            },
            Err(reason) => Eligibility::Rejected {
                reason: rejection(reason),
            },
        },
    }
}
#[derive(Serialize)]
struct Candidate {
    anonymous_slot: usize,
    recommended: bool,
    evidence: Evidence,
}
#[derive(Serialize)]
struct Policy {
    maximum_evidence_age_seconds: u64,
    maximum_round_skew_seconds: u64,
    minimum_improvement_heuristic_us: u64,
    maximum_candidate_loss_percent: u32,
    jitter_penalty_multiplier: u64,
    loss_penalty_us_per_basis_point: u64,
    region_preference_breaks_equal_relay_scores_only: bool,
}
#[derive(Serialize)]
struct Decision {
    recommendation: &'static str,
    reason: &'static str,
    direct_heuristic_us: Option<u64>,
    recommended_heuristic_us: Option<u64>,
}
#[derive(Serialize)]
struct Report {
    schema_version: u32,
    report_kind: &'static str,
    scope: &'static str,
    units: &'static str,
    age_scope: &'static str,
    policy: Policy,
    decision: Decision,
    baseline: Evidence,
    approved_candidates: Vec<Candidate>,
}

/// Project only evaluation categories and aggregates. Slot ordering uses
/// anonymous outcome/score/relative age and recommendation flag, never IDs.
pub fn redacted_route_report(assessment: &policy::Assessment) -> Result<String, String> {
    use policy::{DecisionReason::*, Selection};
    let selected = match &assessment.decision.selection {
        Selection::Direct => None,
        Selection::Relay(relay) => Some(relay.id.as_str()),
    };
    let mut rows: Vec<_> = assessment
        .candidates
        .iter()
        .map(|row| {
            (
                selected == Some(row.relay_id.as_str()),
                evidence(row.sample_age, row.result),
            )
        })
        .collect();
    rows.sort_by_key(|(recommended, evidence)| (std::cmp::Reverse(*recommended), *evidence));
    let approved_candidates = rows
        .into_iter()
        .enumerate()
        .map(|(index, (recommended, evidence))| Candidate {
            anonymous_slot: index + 1,
            recommended,
            evidence,
        })
        .collect();
    let decision = Decision {
        recommendation: if selected.is_some() {
            "approved_relay"
        } else {
            "direct"
        },
        reason: match assessment.decision.reason {
            NoComparableDirectBaseline => "no_comparable_direct_baseline",
            NoEligibleRelay => "no_eligible_relay",
            NoSignificantImprovement => "no_significant_improvement",
            Improved => "improved_in_supplied_sample",
        },
        direct_heuristic_us: assessment.decision.direct_score_us,
        recommended_heuristic_us: assessment.decision.selected_score_us,
    };
    let report = Report {
        schema_version: 1,
        report_kind: "routerune_redacted_route_evidence",
        scope: "Offline evaluation of supplied authorized target RTT metadata only; not a connection status, independent verification or predicted performance gain.",
        units: "RTT and heuristic components in microseconds; total heuristic is not ping. Loss in integer basis points (100 = 1 percent).",
        age_scope: "Relative to local evaluation clock; fresh sample age only. Expired/future/unknown timestamps have no exact age. Age alone does not establish eligibility.",
        policy: Policy {
            maximum_evidence_age_seconds: policy::MAX_AGE_SECONDS,
            maximum_round_skew_seconds: policy::MAX_ROUND_SKEW_SECONDS,
            minimum_improvement_heuristic_us: policy::MIN_IMPROVEMENT_US,
            maximum_candidate_loss_percent: policy::MAX_CANDIDATE_LOSS_PERCENT,
            jitter_penalty_multiplier: policy::JITTER_PENALTY_MULTIPLIER,
            loss_penalty_us_per_basis_point: policy::LOSS_PENALTY_US_PER_BASIS_POINT,
            region_preference_breaks_equal_relay_scores_only: true,
        },
        decision,
        baseline: evidence(assessment.baseline_age, assessment.baseline),
        approved_candidates,
    };
    serde_json::to_string_pretty(&report)
        .map_err(|_| "Could not create the redacted evidence report.".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use policy::{Approval, Directory, Measurement, MeasurementKind, Path, Protocol, Target};

    fn fixture(prefix: &str, now: u64) -> policy::Assessment {
        let target = Target {
            game: format!("{prefix}-game"),
            endpoint: "198.51.100.77:27015".parse().unwrap(),
            protocol: Protocol::Udp,
            method_id: format!("{prefix}-method"),
        };
        let mut manifest = String::new();
        for (i, suffix) in ["best", "duplicate", "missing", "future", "handshake"]
            .into_iter()
            .enumerate()
        {
            manifest.push_str(&format!("{prefix}-{suffix}\t{prefix}-provider\tparis\t10.22.0.{}:19090\t{prefix}-profile-{suffix}\n", i + 1));
        }
        let approvals: Vec<_> = policy::validate_manifest(&manifest)
            .unwrap()
            .into_iter()
            .map(|row| Approval {
                relay: row.relay,
                game_ids: vec![target.game.clone()],
            })
            .collect();
        let dir = Directory::import_local(&manifest, &approvals).unwrap();
        let timestamp = 1_800_000_000;
        let measurement = |path, median_us, sampled_at_unix_s, kind| Measurement {
            path,
            target: target.clone(),
            kind,
            sampled_at_unix_s,
            sent: 10,
            received: 10,
            median_us,
            jitter_us: 1000,
        };
        let sample = |suffix, median, timestamp, kind| {
            measurement(
                Path::Relay(format!("{prefix}-{suffix}")),
                median,
                timestamp,
                kind,
            )
        };
        let base = measurement(
            Path::Direct,
            100_000,
            timestamp,
            MeasurementKind::AuthorizedTargetRtt,
        );
        let mut best = sample(
            "best",
            10_000,
            timestamp,
            MeasurementKind::AuthorizedTargetRtt,
        );
        best.received = 9;
        best.jitter_us = 2000;
        let dup = sample(
            "duplicate",
            1000,
            timestamp,
            MeasurementKind::AuthorizedTargetRtt,
        );
        let candidates = [
            best,
            dup.clone(),
            dup,
            sample(
                "future",
                1000,
                timestamp + 500,
                MeasurementKind::AuthorizedTargetRtt,
            ),
            sample(
                "handshake",
                1000,
                timestamp,
                MeasurementKind::RelayTcpHandshake,
            ),
            sample(
                "UNAPPROVED",
                1,
                timestamp,
                MeasurementKind::AuthorizedTargetRtt,
            ),
        ];
        policy::evaluate(&dir, &target, &base, &candidates, now, &[])
    }
    #[test]
    fn report_only_has_allowlisted_anonymous_components_and_deterministic_slots() {
        let assessment = fixture("privatefixture", 1_800_000_020);
        let report = redacted_route_report(&assessment).unwrap();
        for forbidden in [
            "privatefixture",
            "198.51.100.77",
            "27015",
            "10.22",
            "paris",
            "1800000000",
            "1800000020",
            "UNAPPROVED",
        ] {
            assert!(!report.contains(forbidden), "report leaked {forbidden}");
        }
        assert_eq!(
            report,
            redacted_route_report(&fixture("renamedfixture", 1_800_000_020)).unwrap()
        );
        let json: serde_json::Value = serde_json::from_str(&report).unwrap();
        assert_eq!(json["schema_version"], 1);
        assert_eq!(json["decision"]["recommendation"], "approved_relay");
        assert_eq!(json["decision"]["direct_heuristic_us"], 102000);
        assert_eq!(json["decision"]["recommended_heuristic_us"], 54000);
        assert_eq!(json["baseline"]["supplied_sample_age"]["seconds"], 20);
        assert_eq!(json["policy"]["maximum_evidence_age_seconds"], 300);
        assert_eq!(json["policy"]["maximum_round_skew_seconds"], 60);
        assert_eq!(json["policy"]["minimum_improvement_heuristic_us"], 5000);
        let candidates = json["approved_candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), 5);
        assert_eq!(candidates[0]["anonymous_slot"], 1);
        assert_eq!(candidates[0]["recommended"], true);
        assert_eq!(
            candidates
                .iter()
                .filter(|c| c["recommended"] == true)
                .count(),
            1
        );
        let score = &candidates[0]["evidence"]["eligibility"]["score"];
        assert_eq!(score["median_rtt_us"], 10000);
        assert_eq!(score["jitter_penalty_us"], 4000);
        assert_eq!(score["loss_basis_points"], 1000);
        assert_eq!(score["loss_penalty_us"], 40000);
        assert_eq!(score["total_heuristic_us"], 54000);
        for reason in [
            "duplicate_measurement",
            "missing_measurement",
            "future_timestamp",
            "not_authorized_target_rtt",
        ] {
            assert!(
                candidates
                    .iter()
                    .any(|c| c["evidence"]["eligibility"]["reason"] == reason),
                "missing {reason}"
            );
        }
        let future = candidates
            .iter()
            .find(|c| c["evidence"]["eligibility"]["reason"] == "future_timestamp")
            .unwrap();
        assert_eq!(
            future["evidence"]["supplied_sample_age"],
            serde_json::json!({"status":"future"})
        );
        let duplicate = candidates
            .iter()
            .find(|c| c["evidence"]["eligibility"]["reason"] == "duplicate_measurement")
            .unwrap();
        assert_eq!(
            duplicate["evidence"]["supplied_sample_age"],
            serde_json::json!({"status":"unknown"})
        );
    }
    #[test]
    fn expired_report_recommends_direct_without_stale_scores_or_exact_old_timestamp() {
        let exact_limit = fixture("fixture", 1_800_000_300);
        assert_eq!(exact_limit.baseline_age, policy::EvidenceAge::Fresh(300));
        let assessment = fixture("fixture", 1_800_000_301);
        let json: serde_json::Value =
            serde_json::from_str(&redacted_route_report(&assessment).unwrap()).unwrap();
        assert_eq!(json["decision"]["recommendation"], "direct");
        assert_eq!(json["decision"]["reason"], "no_comparable_direct_baseline");
        assert!(json["decision"]["direct_heuristic_us"].is_null());
        assert!(json["decision"]["recommended_heuristic_us"].is_null());
        assert_eq!(
            json["baseline"]["supplied_sample_age"],
            serde_json::json!({"status":"expired"})
        );
        assert_eq!(json["baseline"]["eligibility"]["reason"], "expired");
        for candidate in json["approved_candidates"].as_array().unwrap() {
            assert_eq!(candidate["recommended"], false);
            assert_eq!(
                candidate["evidence"]["eligibility"]["reason"],
                "baseline_unavailable"
            );
            assert!(candidate["evidence"]["eligibility"]["score"].is_null());
        }
    }
}
