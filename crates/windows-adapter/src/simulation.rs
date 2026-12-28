//! In-memory service lifecycle model. No process spawning, registry, SCM, filesystem,
//! driver installation, or route changes. Evidence flags here are test fixtures ONLY.
use crate::Plan;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
static NEXT_CONTROLLER: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MockEvidence {
    pub elevated: bool,
    pub signed_operator_wireguard: bool,
    pub protected_canonical_config: bool,
    pub no_reparse_points: bool,
    pub unchanged_validated_config: bool,
    pub isolated_windows_vm_verified: bool,
}
impl MockEvidence {
    pub fn all_verified() -> Self {
        Self {
            elevated: true,
            signed_operator_wireguard: true,
            protected_canonical_config: true,
            no_reparse_points: true,
            unchanged_validated_config: true,
            isolated_windows_vm_verified: true,
        }
    }
    fn allows(self) -> bool {
        self == Self::all_verified()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MockInstall {
    #[default]
    Running,
    FailedBeforeCreation,
    FailedAfterOwnedCreation,
    OwnedButStopped,
    ForeignCollision,
    ReadbackUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MockRemove {
    #[default]
    Removed,
    FailedStillPresent,
    FailedButAbsent,
    ReadbackUnavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimulationState {
    ConsentRequired,
    CapabilityDenied,
    PreflightUnobservable,
    TargetAlreadyExists,
    NotInstalled,
    Connected,
    RolledBack,
    ManualReview,
    AlreadyAbsent,
    Disconnected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimulatedChange {
    None,
    Created,
    Restored,
    Removed,
    Uncertain,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    service: String,
    executable: String,
    config: String,
    // A model-only operation ID stands in for a protected, unpredictable
    // ownership journal and service identity in a future reviewed backend.
    controller: u64,
    sequence: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SimulationReport {
    pub state: SimulationState,
    pub simulated_change: SimulatedChange,
    pub receipt: Option<Receipt>,
}
impl SimulationReport {
    fn new(state: SimulationState, change: SimulatedChange) -> Self {
        Self {
            state,
            simulated_change: change,
            receipt: None,
        }
    }
    /// Even if the model succeeds, this type can never report a real OS change.
    pub fn host_changed(&self) -> bool {
        false
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Service {
    executable: String,
    config: String,
    operation: Option<(u64, u64)>,
    running: bool,
}
impl Service {
    fn matches(&self, receipt: &Receipt) -> bool {
        self.operation == Some((receipt.controller, receipt.sequence))
            && self.executable == receipt.executable
            && self.config == receipt.config
    }
}

pub struct MockServices {
    services: BTreeMap<String, Service>,
    operations: Vec<String>,
    controller: u64,
    sequence: u64,
    pub install_behavior: MockInstall,
    pub remove_behavior: MockRemove,
    pub initial_query_unavailable: bool,
}
impl Default for MockServices {
    fn default() -> Self {
        Self {
            services: BTreeMap::new(),
            operations: Vec::new(),
            controller: NEXT_CONTROLLER.fetch_add(1, Ordering::Relaxed),
            sequence: 0,
            install_behavior: MockInstall::default(),
            remove_behavior: MockRemove::default(),
            initial_query_unavailable: false,
        }
    }
}
impl MockServices {
    /// Seed an unrelated or unowned service. Windows service names are case insensitive.
    pub fn seed_foreign(&mut self, name: &str) {
        self.services.insert(
            name.to_ascii_lowercase(),
            Service {
                executable: crate::STANDARD_WIREGUARD_EXE.to_owned(),
                config: r"C:\Other\operator.conf".to_owned(),
                operation: None,
                running: true,
            },
        );
    }
    pub fn service_exists(&self, name: &str) -> bool {
        self.services.contains_key(&name.to_ascii_lowercase())
    }
    pub fn operations(&self) -> &[String] {
        &self.operations
    }

    /// Test only: a matching service image/config alone is NOT sufficient ownership.
    pub fn replace_receipt_with_foreign(&mut self, receipt: &Receipt) {
        if let Some(s) = self.services.get_mut(&receipt.service.to_ascii_lowercase()) {
            s.operation = None;
        }
    }

    pub fn apply(
        &mut self,
        plan: &Plan,
        consent: bool,
        evidence: MockEvidence,
    ) -> SimulationReport {
        use SimulatedChange as C;
        use SimulationState as S;
        if !consent {
            return SimulationReport::new(S::ConsentRequired, C::None);
        }
        if !evidence.allows() {
            return SimulationReport::new(S::CapabilityDenied, C::None);
        }
        if self.initial_query_unavailable {
            return SimulationReport::new(S::PreflightUnobservable, C::None);
        }
        let service = plan.service_name().to_ascii_lowercase();
        if self.services.contains_key(&service) {
            return SimulationReport::new(S::TargetAlreadyExists, C::None);
        }
        self.sequence += 1;
        let receipt = Receipt {
            service: plan.service_name().to_owned(),
            executable: plan.executable().to_owned(),
            config: plan.config_path().to_owned(),
            controller: self.controller,
            sequence: self.sequence,
        };
        self.operations.push(format!("install:{}", receipt.service));
        let mut command_success = false;
        match self.install_behavior {
            MockInstall::FailedBeforeCreation => {}
            MockInstall::ForeignCollision => self.seed_foreign(&receipt.service),
            behavior => {
                let running = matches!(
                    behavior,
                    MockInstall::Running | MockInstall::ReadbackUnavailable
                );
                command_success = matches!(
                    behavior,
                    MockInstall::Running
                        | MockInstall::OwnedButStopped
                        | MockInstall::ReadbackUnavailable
                );
                self.services.insert(
                    service.clone(),
                    Service {
                        executable: receipt.executable.clone(),
                        config: receipt.config.clone(),
                        operation: Some((receipt.controller, receipt.sequence)),
                        running,
                    },
                );
            }
        }
        if self.install_behavior == MockInstall::ReadbackUnavailable {
            return SimulationReport::new(S::ManualReview, C::Uncertain);
        }
        match self.services.get(&service) {
            None => SimulationReport::new(S::NotInstalled, C::None),
            Some(s) if !s.matches(&receipt) => SimulationReport::new(S::ManualReview, C::Uncertain),
            Some(s) if command_success && s.running => {
                let mut report = SimulationReport::new(S::Connected, C::Created);
                report.receipt = Some(receipt);
                report
            }
            Some(_) => {
                // Installation failed or service not running. Undo only if ownership
                // was positively established. Verify absence after rollback.
                self.remove_owned(&receipt, true, evidence)
            }
        }
    }

    pub fn disconnect(
        &mut self,
        receipt: &Receipt,
        consent: bool,
        evidence: MockEvidence,
    ) -> SimulationReport {
        if !consent {
            return SimulationReport::new(SimulationState::ConsentRequired, SimulatedChange::None);
        }
        self.remove_owned(receipt, false, evidence)
    }

    fn remove_owned(
        &mut self,
        receipt: &Receipt,
        rollback: bool,
        evidence: MockEvidence,
    ) -> SimulationReport {
        use SimulatedChange as C;
        use SimulationState as S;
        if !evidence.allows() || self.initial_query_unavailable {
            return SimulationReport::new(S::ManualReview, C::Uncertain);
        }
        let key = receipt.service.to_ascii_lowercase();
        match self.services.get(&key) {
            None => return SimulationReport::new(S::AlreadyAbsent, C::None),
            Some(s) if !s.matches(receipt) => {
                return SimulationReport::new(S::ManualReview, C::Uncertain)
            }
            Some(_) => {}
        }
        self.operations
            .push(format!("uninstall:{}", receipt.service));
        if matches!(
            self.remove_behavior,
            MockRemove::Removed | MockRemove::FailedButAbsent | MockRemove::ReadbackUnavailable
        ) {
            self.services.remove(&key);
        }
        if self.remove_behavior == MockRemove::ReadbackUnavailable
            || self.services.contains_key(&key)
        {
            return SimulationReport::new(S::ManualReview, C::Uncertain);
        }
        SimulationReport::new(
            if rollback {
                S::RolledBack
            } else {
                S::Disconnected
            },
            if rollback { C::Restored } else { C::Removed },
        )
    }
}
