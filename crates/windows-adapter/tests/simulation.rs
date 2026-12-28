use routerune_windows_adapter::simulation::{
    MockEvidence, MockInstall, MockRemove, MockServices, SimulatedChange as C, SimulationState as S,
};
use routerune_windows_adapter::{config_path, validate, Plan, PlanInput, STANDARD_WIREGUARD_EXE};

fn plan() -> Plan {
    let key = "BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBA=";
    let config = format!("[Interface]\nPrivateKey={key}\nAddress=10.99.0.2/32\n[Peer]\nPublicKey={key}\nAllowedIPs=10.99.0.1/32\nEndpoint=192.0.2.10:51820\n");
    validate(PlanInput {
        tunnel_name: "rr-0123abcd",
        executable: STANDARD_WIREGUARD_EXE,
        config_path: &config_path("rr-0123abcd"),
        config_text: &config,
        approved_destinations: &["10.99.0.1".parse().unwrap()],
    })
    .unwrap()
}
fn controller() -> MockServices {
    let mut m = MockServices::default();
    m.seed_foreign("WireGuardTunnel$operator-vpn");
    m
}
fn check_other(m: &MockServices) {
    assert!(m.service_exists("WireGuardTunnel$operator-vpn"));
    assert!(m.operations().iter().all(|a| !a.contains("operator-vpn")));
}

#[test]
fn consent_and_all_capability_evidence_required() {
    let p = plan();
    let mut m = controller();
    assert_eq!(
        m.apply(&p, false, MockEvidence::all_verified()).state,
        S::ConsentRequired
    );
    let mut evidence = MockEvidence::all_verified();
    evidence.no_reparse_points = false;
    assert_eq!(m.apply(&p, true, evidence).state, S::CapabilityDenied);
    m.initial_query_unavailable = true;
    assert_eq!(
        m.apply(&p, true, MockEvidence::all_verified()).state,
        S::PreflightUnobservable
    );
    assert!(m.operations().is_empty());
    check_other(&m);
}
#[test]
fn refuses_any_existing_service_including_case_insensitive_name() {
    let p = plan();
    let mut m = controller();
    m.seed_foreign(&p.service_name().to_ascii_uppercase());
    assert_eq!(
        m.apply(&p, true, MockEvidence::all_verified()).state,
        S::TargetAlreadyExists
    );
    assert!(m.operations().is_empty());
    assert!(m.service_exists(p.service_name()));
    check_other(&m);
}
#[test]
fn owned_service_success_and_explicit_disconnect() {
    let p = plan();
    let mut m = controller();
    let r = m.apply(&p, true, MockEvidence::all_verified());
    assert_eq!(r.state, S::Connected);
    assert_eq!(r.simulated_change, C::Created);
    assert!(!r.host_changed());
    let receipt = r.receipt.unwrap();
    assert_eq!(
        m.disconnect(&receipt, false, MockEvidence::all_verified())
            .state,
        S::ConsentRequired
    );
    assert!(m.service_exists(p.service_name()));
    assert_eq!(
        m.disconnect(&receipt, true, MockEvidence::all_verified())
            .state,
        S::Disconnected
    );
    assert!(!m.service_exists(p.service_name()));
    assert_eq!(
        m.disconnect(&receipt, true, MockEvidence::all_verified())
            .state,
        S::AlreadyAbsent
    );
    check_other(&m);
}
#[test]
fn failure_before_creation_is_noop_and_owned_partial_is_rolled_back() {
    let p = plan();
    for behavior in [
        MockInstall::FailedBeforeCreation,
        MockInstall::FailedAfterOwnedCreation,
        MockInstall::OwnedButStopped,
    ] {
        let mut m = controller();
        m.install_behavior = behavior;
        let r = m.apply(&p, true, MockEvidence::all_verified());
        let expected = if behavior == MockInstall::FailedBeforeCreation {
            S::NotInstalled
        } else {
            S::RolledBack
        };
        assert_eq!(r.state, expected);
        assert!(!m.service_exists(p.service_name()));
        assert_eq!(
            m.operations().len(),
            if expected == S::NotInstalled { 1 } else { 2 }
        );
        check_other(&m);
    }
}
#[test]
fn foreign_collision_or_unobservable_readback_never_attempts_uninstall() {
    let p = plan();
    for behavior in [
        MockInstall::ForeignCollision,
        MockInstall::ReadbackUnavailable,
    ] {
        let mut m = controller();
        m.install_behavior = behavior;
        let r = m.apply(&p, true, MockEvidence::all_verified());
        assert_eq!(r.state, S::ManualReview);
        assert_eq!(r.simulated_change, C::Uncertain);
        assert_eq!(m.operations().len(), 1);
        assert!(m.service_exists(p.service_name()));
        check_other(&m);
    }
}
#[test]
fn rollback_not_claimed_without_verified_absence() {
    let p = plan();
    for remove in [
        MockRemove::FailedStillPresent,
        MockRemove::ReadbackUnavailable,
        MockRemove::FailedButAbsent,
    ] {
        let mut m = controller();
        m.install_behavior = MockInstall::FailedAfterOwnedCreation;
        m.remove_behavior = remove;
        let r = m.apply(&p, true, MockEvidence::all_verified());
        assert_eq!(
            r.state,
            if remove == MockRemove::FailedButAbsent {
                S::RolledBack
            } else {
                S::ManualReview
            }
        );
        check_other(&m);
    }
}
#[test]
fn disconnect_rejects_replaced_and_cross_controller_ownership() {
    let p = plan();
    let mut m = controller();
    let r = m
        .apply(&p, true, MockEvidence::all_verified())
        .receipt
        .unwrap();
    let mut second = controller();
    let foreign = second
        .apply(&p, true, MockEvidence::all_verified())
        .receipt
        .unwrap();
    assert_eq!(
        m.disconnect(&foreign, true, MockEvidence::all_verified())
            .state,
        S::ManualReview
    );
    m.replace_receipt_with_foreign(&r);
    assert_eq!(
        m.disconnect(&r, true, MockEvidence::all_verified()).state,
        S::ManualReview
    );
    assert_eq!(m.operations().len(), 1);
    assert!(m.service_exists(p.service_name()));
    check_other(&m);
}
