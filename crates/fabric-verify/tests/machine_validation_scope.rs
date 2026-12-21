//! Each check applies when its subject exists; there is no validation scope (RT-ARCH-799).
use fabric_model::{ComputeDef, FabricDef, GroupDef, PortDef, PortDirection, SwitchDef};
use fabric_verify::{
    generators::build_graph_from_def_with_scope,
    invariants::{assert_nic_coverage_graph, check_all_fabricdef_invariants},
};

fn machine() -> FabricDef {
    let mut fabric = FabricDef::new("standalone");
    fabric.computes.push(ComputeDef {
        name: "host".into(),
        path: "host".into(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: "host/nic0".into(),
            direction: PortDirection::Fabric,
        }],
        ..Default::default()
    });
    fabric
}

fn checks(fabric: &FabricDef) -> Vec<String> {
    let catalog = fabric_model::breakout::default_connector_catalog();
    check_all_fabricdef_invariants(fabric, &catalog)
        .iter()
        .map(|v| v.invariant.to_string())
        .collect()
}

fn switch_fabric() -> FabricDef {
    let mut fabric = machine();
    fabric.switches.push(SwitchDef {
        path: "switch".into(),
        ..Default::default()
    });
    fabric
}

#[test]
fn network_checks_apply_exactly_when_the_design_declares_a_network() {
    // No switch, panel or cable: the NIC is optional inventory, nothing to cover.
    let standalone = machine();
    assert!(!standalone.declares_external_network());
    assert!(checks(&standalone).is_empty());
    // The same NIC beside a declared switch and no cabling is uncovered.
    let networked = switch_fabric();
    assert!(networked.declares_external_network());
    let direct = checks(&networked);
    assert!(direct.iter().any(|v| v == "E2:NicCoverage"), "{direct:?}");
    assert!(
        direct.iter().any(|v| v == "E7:NonEmptyOutput"),
        "{direct:?}"
    );
}

#[test]
fn a_design_with_nothing_declared_has_no_subject_for_the_non_empty_checks() {
    let mut empty = machine();
    empty.computes.clear();
    assert!(checks(&empty).is_empty());
}

#[test]
fn a_declared_switch_still_needs_cabling() {
    for defect in ["switch", "group_switch"] {
        let mut fabric = machine();
        match defect {
            "switch" => fabric.switches.push(SwitchDef {
                path: "switch".into(),
                ..Default::default()
            }),
            "group_switch" => fabric.groups.push(GroupDef {
                switches: vec![SwitchDef {
                    path: "switch".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
            _ => unreachable!(),
        }
        let direct = checks(&fabric);
        assert!(
            direct.iter().any(|v| v == "E7:NonEmptyOutput"),
            "{defect}: {direct:?}"
        );
    }
}

#[test]
fn a_scope_member_is_no_longer_part_of_a_fabric_definition() {
    let mut value = serde_json::to_value(machine()).unwrap();
    value["validation_scope"] = serde_json::json!("machine");
    let error = serde_json::from_value::<FabricDef>(value).unwrap_err();
    assert!(error.to_string().contains("validation_scope"), "{error}");
}

#[test]
fn graph_nic_identity_and_type_checks_apply_to_every_existing_nic() {
    let fabric = machine();
    let scope = fabric_graph::ReachabilityScopeContract::Global;
    let (graph, _dir) = build_graph_from_def_with_scope(&fabric, scope.clone()).unwrap();
    assert_nic_coverage_graph(&fabric, &graph).unwrap();
    let mut missing = fabric.clone();
    missing.computes[0].ports.clear();
    missing.computes[0].num_nics = 0;
    let (graph, _dir) = build_graph_from_def_with_scope(&missing, scope).unwrap();
    let error = assert_nic_coverage_graph(&fabric, &graph).unwrap_err();
    assert!(error.message.contains("missing from graph"), "{error:?}");
}

#[test]
fn unattached_nics_each_form_their_own_domain_without_peer_obligations() {
    let mut fabric = machine();
    fabric.groups.push(GroupDef {
        name: "group".into(),
        computes: vec![ComputeDef {
            name: "second".into(),
            path: "second".into(),
            num_nics: 2,
            ports: vec![
                PortDef {
                    index: 0,
                    path: "second/a".into(),
                    direction: PortDirection::Fabric,
                },
                PortDef {
                    index: 1,
                    path: "second/b".into(),
                    direction: PortDirection::Fabric,
                },
            ],
            ..Default::default()
        }],
        ..Default::default()
    });
    assert_eq!(
        fabric_engine::native_reachability_scope_contract(&fabric).unwrap(),
        fabric_graph::ReachabilityScopeContract::Domains(
            ["host/nic0", "second/a", "second/b"]
                .into_iter()
                .map(|path| fabric_graph::ReachabilityDomain::new(vec![
                    fabric_graph::VertexId::from_path(path)
                ]))
                .collect()
        )
    );
    assert!(checks(&fabric).is_empty());
}

fn cabled(fabric: &mut FabricDef, nic: &str, to: &str) {
    fabric.connections.push(fabric_model::ConnectionDef {
        src_path: nic.into(),
        dst_path: to.into(),
        positions: 1,
        length_nm: Some(fabric_model::Length::from_cm(1).unwrap()),
        length_unknown: None,
        cable_name: None,
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: fabric_model::CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    });
}

#[test]
fn the_contract_follows_what_is_attached() {
    use fabric_graph::{ReachabilityDomain, ReachabilityScopeContract as Scope, VertexId};
    let vertex = VertexId::from_path;
    let domain =
        |paths: &[&str]| ReachabilityDomain::new(paths.iter().map(|p| vertex(p)).collect());
    let mut fabric = machine();
    fabric.groups.push(GroupDef {
        name: "group".into(),
        computes: vec![ComputeDef {
            name: "second".into(),
            path: "second".into(),
            num_nics: 2,
            ports: ["second/a", "second/b"]
                .iter()
                .enumerate()
                .map(|(index, path)| PortDef {
                    index: index as u32,
                    path: (*path).into(),
                    direction: PortDirection::Fabric,
                })
                .collect(),
            ..Default::default()
        }],
        ..Default::default()
    });
    // Nothing attached: every NIC is its own domain.
    assert_eq!(
        fabric_engine::native_reachability_scope_contract(&fabric).unwrap(),
        Scope::Domains(vec![
            domain(&["host/nic0"]),
            domain(&["second/a"]),
            domain(&["second/b"])
        ])
    );
    // Some attached: they share the global obligation; the rest carry none.
    cabled(&mut fabric, "host/nic0", "second/a");
    assert_eq!(
        fabric_engine::native_reachability_scope_contract(&fabric).unwrap(),
        Scope::Domains(vec![
            domain(&["host/nic0", "second/a"]),
            domain(&["second/b"])
        ])
    );
    // All attached: the plain global obligation.
    cabled(&mut fabric, "second/b", "switch/p0");
    assert_eq!(
        fabric_engine::native_reachability_scope_contract(&fabric).unwrap(),
        Scope::Global
    );
    // No NIC at all: global over nothing.
    assert_eq!(
        fabric_engine::native_reachability_scope_contract(&FabricDef::new("empty")).unwrap(),
        Scope::Global
    );
}
