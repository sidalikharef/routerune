//! Explicit local support snapshot composed exclusively of existing typed,
//! redacted diagnostics. No journal, user text, host identifiers or I/O.
use crate::{
    build_identity::BuildIdentity,
    connection_diagnostics::{Diagnostics, Readiness},
    route_report,
};
use routerune_route_directory::Assessment;
use serde::Serialize;
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sections {
    pub build: bool,
    pub connection: bool,
    pub evidence: bool,
}
impl Default for Sections {
    fn default() -> Self {
        Self {
            build: true,
            connection: true,
            evidence: false,
        }
    }
}
impl Sections {
    pub fn any(self) -> bool {
        self.build || self.connection || self.evidence
    }
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum RouteEvidence {
    Unavailable,
    Evaluated { report: serde_json::Value },
}

#[derive(Serialize)]
struct Snapshot {
    schema_version: u32,
    report_kind: &'static str,
    scope: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    build: Option<BuildIdentity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    connection: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    route_evidence: Option<RouteEvidence>,
}

pub fn snapshot(
    sections: Sections,
    diagnostics: &Diagnostics,
    readiness: Readiness,
    now: Instant,
    assessment: Option<&Assessment>,
) -> Result<String, &'static str> {
    if !sections.any() {
        return Err("Choose at least one support section.");
    }
    let route_evidence = if sections.evidence {
        Some(match assessment {
            None => RouteEvidence::Unavailable,
            Some(value) => {
                let report = route_report::redacted_route_report(value)
                    .and_then(|json| {
                        serde_json::from_str(&json).map_err(|_| "Invalid redacted report.".into())
                    })
                    .map_err(|_| "Could not create the redacted evidence section.")?;
                RouteEvidence::Evaluated { report }
            }
        })
    } else {
        None
    };
    serde_json::to_string_pretty(&Snapshot {
        schema_version: 1,
        report_kind: "routerune_redacted_support_snapshot",
        scope: "Local compile-time build identity, observed connection categories and optional offline evidence evaluation. Not a new scan, traffic proof, performance claim or signature. Share only if you choose.",
        build: sections.build.then(BuildIdentity::current),
        connection: sections.connection.then(|| diagnostics.redacted_report(readiness, now)),
        route_evidence,
    }).map_err(|_| "Could not create support snapshot.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        connection_diagnostics::Evidence,
        nm_tunnel::{Discovery, Profile, State},
    };
    #[test]
    fn defaults_and_section_omissions_are_exact_and_private() {
        let now = Instant::now();
        let mut diagnostics = Diagnostics::default();
        diagnostics.finished_scan(
            Some(&Discovery {
                profiles: vec![Profile {
                    uuid: "secret-uuid".into(),
                    name: "secret-network".into(),
                }],
                conflicting_tunnel: false,
                excluded_profiles: 0,
            }),
            now,
        );
        let readiness = Readiness {
            managed: false,
            selected: true,
            consent: true,
            connect_readiness: crate::tunnel_status::ConnectReadiness::Ready,
            operation: None,
            evidence: Evidence::from_observed(&State::Disconnected, None, now),
        };
        let raw = snapshot(Sections::default(), &diagnostics, readiness, now, None).unwrap();
        assert!(!raw.contains("secret-"));
        let val: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(val["schema_version"], 1);
        assert!(val.get("build").is_some() && val.get("connection").is_some());
        assert!(val.get("route_evidence").is_none());
        let val: serde_json::Value = serde_json::from_str(
            &snapshot(
                Sections {
                    build: false,
                    connection: false,
                    evidence: true,
                },
                &diagnostics,
                readiness,
                now,
                None,
            )
            .unwrap(),
        )
        .unwrap();
        assert!(val.get("build").is_none() && val.get("connection").is_none());
        assert_eq!(val["route_evidence"]["status"], "unavailable");
        assert!(snapshot(
            Sections {
                build: false,
                connection: false,
                evidence: false
            },
            &diagnostics,
            readiness,
            now,
            None
        )
        .is_err());
    }
}
