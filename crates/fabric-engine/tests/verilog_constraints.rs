#![cfg(feature = "verilog")]
use fabric_engine::verilog_constraints::*;
use fabric_model::FabricDef;
use fabric_verilog::{constraints::*, elaborate::*, identity::*, specification::*};
use std::collections::BTreeMap;

/// Project root that rack diagnostics make HDL declaration paths relative to.
fn root() -> &'static std::path::Path {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn path(names: &[&str]) -> HierarchyPath {
    HierarchyPath(
        names
            .iter()
            .map(|n| PathSegment::Instance { name: (*n).into() })
            .collect(),
    )
}
fn design() -> ElaboratedDesign {
    let module: Module = serde_json::from_value(serde_json::json!({})).unwrap();
    let instances = [vec!["rack"], vec!["rack", "a"], vec!["rack", "b"]]
        .into_iter()
        .map(|names| Instance {
            path: path(&names),
            parent: path(&names[..names.len() - 1]),
            local_name: names.last().unwrap().to_string(),
            module_type: "empty".into(),
            original_module: "empty".into(),
            specification: None,
            source: "design.v".into(),
        })
        .collect();
    ElaboratedDesign {
        terms: None,
        top: "design".into(),
        modules: BTreeMap::from([("design".into(), module.clone()), ("empty".into(), module)]),
        declarations: BTreeMap::new(),
        instances,
        evidence: Evidence {
            profile: "test".into(),
            tool_version: "test".into(),
            inputs: vec![],
            parameters: BTreeMap::new(),
        },
    }
}
fn component(kind: &str, height: Option<u64>) -> std::sync::Arc<BoundSpecification> {
    let specification:ComponentSpecification=serde_json::from_value(serde_json::json!({"id":format!("test.{kind}.v1"),"revision":"1","kind":kind,"source":{"title":"Fixture","reference":"test","revision":"1"},"interfaces":{},"terminals":[],"modes":[]})).unwrap();
    std::sync::Arc::new(BoundSpecification {
        service_resources: BTreeMap::new(),
        specification,
        facts: BTreeMap::from([(
            "rack_units".into(),
            BoundQuantity {
                value: height,
                unit: Unit::RackUnits,
            },
        )]),
        modes: BTreeMap::new(),
        cable: None,
        numa: None,
    })
}
fn components() -> fabric_engine::verilog::BoundComponents {
    BTreeMap::from([
        ("rack".into(), component("rack", Some(42))),
        ("rack/a".into(), component("computer", Some(2))),
        ("rack/b".into(), component("computer", Some(2))),
    ])
}
fn constraints(rows: &[(&str, ConstraintProperty, ConstraintValue)]) -> ConstraintSet {
    ConstraintSet {
        profile: fabric_verilog::tcl_tool::TCL_PROFILE.into(),
        tcl_version: "test".into(),
        source_documents: Default::default(),
        domains: Default::default(),
        planes: Default::default(),
        contracts: Default::default(),
        wiring_rules: Default::default(),
        obligations: rows
            .iter()
            .map(|(target, property, value)| ConstraintObligation {
                target: (*target).into(),
                kind: if *property == ConstraintProperty::RackU {
                    ObjectKind::Cell
                } else {
                    ObjectKind::Net
                },
                property: *property,
                value: value.clone(),
                origins: vec![ConstraintOrigin {
                    file: "constraints.tcl".into(),
                    line: Some(1),
                }],
                is_default: false,
                scope: None,
            })
            .collect(),
    }
}
#[test]
fn native_rack_constraints_require_real_capacity_and_no_overlap() {
    let requirements = constraints(&[
        (
            "rack/a",
            ConstraintProperty::RackU,
            ConstraintValue::Unsigned(1),
        ),
        (
            "rack/b",
            ConstraintProperty::RackU,
            ConstraintValue::Unsigned(3),
        ),
    ]);
    let mut fabric = FabricDef::new("fixture");
    validate(
        &requirements,
        &design(),
        &components(),
        &mut fabric,
        &NetworkContext::default(),
        root(),
    )
    .unwrap();
}

#[test]
fn rack_placements_persist_without_invented_coordinates() {
    let requirements = constraints(&[(
        "rack/a",
        ConstraintProperty::RackU,
        ConstraintValue::Unsigned(7),
    )]);
    let mut fabric = FabricDef::new("fixture");
    validate(
        &requirements,
        &design(),
        &components(),
        &mut fabric,
        &NetworkContext::default(),
        root(),
    )
    .unwrap();
    let placement = &fabric.device_rack_placements["rack/a"];
    assert_eq!(
        (&*placement.rack_path, placement.start_u, placement.height_u),
        ("rack", 7, 2)
    );
    assert!(fabric.racks.is_empty()); // Placement does not manufacture world-space rack/device records.
    let restored: FabricDef =
        serde_json::from_value(serde_json::to_value(&fabric).unwrap()).unwrap();
    assert_eq!(
        restored.device_rack_placements,
        fabric.device_rack_placements
    );
}
#[test]
fn native_rack_overlap_capacity_and_unknown_height_fail() {
    for rows in [
        vec![
            (
                "rack/a",
                ConstraintProperty::RackU,
                ConstraintValue::Unsigned(1),
            ),
            (
                "rack/b",
                ConstraintProperty::RackU,
                ConstraintValue::Unsigned(2),
            ),
        ],
        vec![(
            "rack/a",
            ConstraintProperty::RackU,
            ConstraintValue::Unsigned(42),
        )],
    ] {
        let mut fabric = FabricDef::new("fixture");
        assert!(validate(
            &constraints(&rows),
            &design(),
            &components(),
            &mut fabric,
            &NetworkContext::default(),
            root(),
        )
        .is_err());
        assert!(fabric.device_rack_placements.is_empty());
    }
    let mut unknown = components();
    std::sync::Arc::make_mut(unknown.get_mut("rack/a").unwrap())
        .facts
        .get_mut("rack_units")
        .unwrap()
        .value = None;
    let error = validate(
        &constraints(&[(
            "rack/a",
            ConstraintProperty::RackU,
            ConstraintValue::Unsigned(1),
        )]),
        &design(),
        &unknown,
        &mut FabricDef::new("fixture"),
        &NetworkContext::default(),
        root(),
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("missing rack_units fact"));
}
fn network() -> NetworkContext {
    NetworkContext {
        net_cables: BTreeMap::from([
            ("rack/uplink".into(), ["cable".into()].into_iter().collect()),
            ("alias".into(), ["cable".into()].into_iter().collect()),
        ]),
        cables: BTreeMap::from([(
            "cable".into(),
            ConfiguredCable {
                mode: "eth100".into(),
                rate_bps: Some(100_000_000_000),
                length_nm: Some(1_000_000_000),
            },
        )]),
        length_unknown: BTreeMap::new(),
    }
}
#[test]
fn native_network_obligations_check_actual_mode_rate_and_reach() {
    let rows = [
        (
            "rack/uplink",
            ConstraintProperty::RequireRateBps,
            ConstraintValue::Unsigned(100_000_000_000),
        ),
        (
            "alias",
            ConstraintProperty::RequireMode,
            ConstraintValue::Text("eth100".into()),
        ),
        (
            "rack/uplink",
            ConstraintProperty::MaxLengthMm,
            ConstraintValue::Unsigned(1_000),
        ),
    ];
    validate(
        &constraints(&rows),
        &design(),
        &components(),
        &mut FabricDef::new("fixture"),
        &network(),
        root(),
    )
    .unwrap();
    for (property, value) in [
        (
            ConstraintProperty::RequireRateBps,
            ConstraintValue::Unsigned(400_000_000_000),
        ),
        (
            ConstraintProperty::RequireMode,
            ConstraintValue::Text("eth400".into()),
        ),
        (
            ConstraintProperty::MaxLengthMm,
            ConstraintValue::Unsigned(999),
        ),
    ] {
        let error = validate(
            &constraints(&[("alias", property, value)]),
            &design(),
            &components(),
            &mut FabricDef::new("fixture"),
            &network(),
            root(),
        )
        .unwrap_err();
        assert!(format!("{error:#}").contains("cable cable"));
    }
}
#[test]
fn missing_rate_and_unrealized_nets_fail_instead_of_guessing() {
    let rows = constraints(&[(
        "rack/uplink",
        ConstraintProperty::RequireRateBps,
        ConstraintValue::Unsigned(100_000_000_000),
    )]);
    let mut missing = network();
    missing.cables.get_mut("cable").unwrap().rate_bps = None;
    let error = validate(
        &rows,
        &design(),
        &components(),
        &mut FabricDef::new("fixture"),
        &missing,
        root(),
    )
    .unwrap_err();
    assert!(format!("{error:#}").contains("missing configured link rate"));
    assert!(validate(
        &rows,
        &design(),
        &components(),
        &mut FabricDef::new("fixture"),
        &NetworkContext::default(),
        root(),
    )
    .is_err());
}
fn pin_fixture() -> (ElaboratedDesign, fabric_engine::verilog::BoundComponents) {
    let mut design = design();
    let module = design.modules.get_mut("empty").unwrap();
    for (name, bit) in [("uplink", 2), ("backup", 3)] {
        module.ports.insert(
            name.into(),
            Port {
                direction: "inout".into(),
                bits: vec![Bit::Wire(bit)].into(),
                offset: 0,
                upto: 0,
            },
        );
    }
    let mut components = components();
    let spec = &mut std::sync::Arc::make_mut(components.get_mut("rack/a").unwrap()).specification;
    for (name, allowed) in [("uplink", vec!["nic0", "nic1"]), ("backup", vec!["nic0"])] {
        spec.interfaces.insert(
            name.into(),
            Interface {
                direction: fabric_verilog::specification::PortDirection::Inout,
                granularity: Granularity::Link,
                binding: TerminalBinding::Pool {
                    allowed: allowed.into_iter().map(str::to_string).collect(),
                    width: 1,
                },
                required: true,
            },
        );
    }
    (design, components)
}
fn pin_constraints(target: &str, value: &str) -> ConstraintSet {
    let mut set = constraints(&[(
        target,
        ConstraintProperty::PhysicalPort,
        ConstraintValue::Text(value.into()),
    )]);
    set.obligations[0].kind = ObjectKind::Pin;
    set
}
#[test]
fn port_pool_matching_finds_feasible_assignment_without_greedy_starvation() {
    let (design, mut components) = pin_fixture();
    // Lexically first interface has the wider pool, to defeat first-fit allocation.
    let spec = &mut std::sync::Arc::make_mut(components.get_mut("rack/a").unwrap()).specification;
    let backup = spec.interfaces.get_mut("backup").unwrap();
    backup.binding = TerminalBinding::Pool {
        allowed: vec!["nic0".into(), "nic1".into()],
        width: 1,
    };
    spec.interfaces.get_mut("uplink").unwrap().binding = TerminalBinding::Pool {
        allowed: vec!["nic0".into()],
        width: 1,
    };
    let resolved = resolve_port_bindings(&design, &components, &constraints(&[])).unwrap();
    assert_eq!(resolved[&("rack/a".into(), "backup".into())], vec!["nic1"]);
    assert_eq!(resolved[&("rack/a".into(), "uplink".into())], vec!["nic0"]);
}
#[test]
fn port_bindings_reject_out_of_pool_duplicate_and_fixed_map_overrides() {
    let (design, mut components) = pin_fixture();
    assert!(resolve_port_bindings(
        &design,
        &components,
        &pin_constraints("rack/a/uplink", "missing")
    )
    .is_err());
    assert!(resolve_port_bindings(
        &design,
        &components,
        &pin_constraints("rack/a/uplink", "nic0")
    )
    .is_err()); // backup has only nic0.
    let resolved = resolve_port_bindings(
        &design,
        &components,
        &pin_constraints("rack/a/uplink[0]", "nic1"),
    )
    .unwrap();
    assert_eq!(resolved[&("rack/a".into(), "uplink".into())], vec!["nic1"]);
    std::sync::Arc::make_mut(components.get_mut("rack/a").unwrap())
        .specification
        .interfaces
        .get_mut("uplink")
        .unwrap()
        .binding = TerminalBinding::Fixed {
        terminals: vec!["nic1".into()],
    };
    assert!(resolve_port_bindings(
        &design,
        &components,
        &pin_constraints("rack/a/uplink", "nic0")
    )
    .is_err());
    assert!(resolve_port_bindings(
        &design,
        &components,
        &pin_constraints("rack/a/uplink", "nic1")
    )
    .is_ok());
}
#[test]
fn vector_pin_constraints_require_exact_bit_and_preserve_hdl_index_order() {
    let (mut design, mut components) = pin_fixture();
    let port = design
        .modules
        .get_mut("empty")
        .unwrap()
        .ports
        .get_mut("uplink")
        .unwrap();
    port.bits = vec![Bit::Wire(2), Bit::Wire(4)].into();
    port.offset = 3;
    port.upto = 1;
    let spec = &mut std::sync::Arc::make_mut(components.get_mut("rack/a").unwrap()).specification;
    spec.interfaces.remove("backup");
    spec.interfaces.get_mut("uplink").unwrap().binding = TerminalBinding::Pool {
        allowed: vec!["nic0".into(), "nic1".into()],
        width: 2,
    };
    assert!(resolve_port_bindings(
        &design,
        &components,
        &pin_constraints("rack/a/uplink", "nic1")
    )
    .is_err());
    let resolved = resolve_port_bindings(
        &design,
        &components,
        &pin_constraints("rack/a/uplink[4]", "nic1"),
    )
    .unwrap();
    assert_eq!(
        resolved[&("rack/a".into(), "uplink".into())],
        vec!["nic1", "nic0"]
    );
}
#[test]
fn real_tcl_constraints_bind_and_validate_two_instances_independently() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("design.v"),
        "module design; endmodule",
    )
    .unwrap();
    std::fs::write(directory.path().join("design.json"),r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"constraints":["constraints.tcl"]}"#).unwrap();
    std::fs::write(
        directory.path().join("constraints.tcl"),
        "set_property RT_RACK_U 1 [get_cells rack/a]\nset_property RT_RACK_U 5 [get_cells rack/b]",
    )
    .unwrap();
    let project =
        fabric_verilog::project::Project::load(directory.path().join("design.json")).unwrap();
    let mut captured_design = design();
    captured_design.evidence.inputs =
        vec![fabric_verilog::project::digest(&directory.path().join("constraints.tcl")).unwrap()];
    let requirements = prepare(&project, &captured_design, &components()).unwrap();
    let mut fabric = FabricDef::new("fixture");
    validate(
        &requirements,
        &design(),
        &components(),
        &mut fabric,
        &NetworkContext::default(),
        root(),
    )
    .unwrap();
    assert_eq!(fabric.device_rack_placements["rack/a"].start_u, 1);
    assert_eq!(fabric.device_rack_placements["rack/b"].start_u, 5);
    std::fs::write(
        directory.path().join("constraints.tcl"),
        // RT-ARCH-124 enabled RT_REQUIRED_ROUTE, the last registered-but-unenforced
        // property; an unregistered name must still fail closed in the evaluator.
        "set_property RT_UNREGISTERED_ROUTE {a b} [get_cells rack/a]",
    )
    .unwrap();
    captured_design.evidence.inputs =
        vec![fabric_verilog::project::digest(&directory.path().join("constraints.tcl")).unwrap()];
    let error = prepare(&project, &captured_design, &components()).unwrap_err();
    assert!(format!("{error:#}").contains("unsupported property RT_UNREGISTERED_ROUTE"));
}
#[test]
fn genvar_observation_nets_are_not_physical_constraint_objects() {
    let mut design = design();
    let module = design.modules.get_mut("design").unwrap();
    module.netnames.insert(
        "hosts[0].i".into(),
        serde_json::from_value(
            serde_json::json!({"bits":["0","0"],"attributes":{"localparam":"0001"},"signed":1}),
        )
        .unwrap(),
    );
    module.netnames.insert(
        "real_wire".into(),
        serde_json::from_value(serde_json::json!({"bits":[2],"attributes":{}})).unwrap(),
    );
    let names = net_selectors(&design)
        .unwrap()
        .into_iter()
        .map(|s| s.path)
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["real_wire", "real_wire[0]"]);
    module_constant_regression(&mut design);
}
fn module_constant_regression(design: &mut ElaboratedDesign) {
    design.modules.get_mut("design").unwrap().netnames.insert(
        "constant_physical".into(),
        serde_json::from_value(serde_json::json!({"bits":["1"],"attributes":{}})).unwrap(),
    );
    assert!(net_selectors(design)
        .unwrap()
        .iter()
        .any(|s| s.path == "constant_physical" && matches!(s.bits.get(0), Some(Bit::Constant(_)))));
}
#[test]
fn known_constraint_rejections_are_distinct_from_missing_facts() {
    let rows = constraints(&[(
        "rack/uplink",
        ConstraintProperty::RequireRateBps,
        ConstraintValue::Unsigned(400_000_000_000),
    )]);
    let mismatch = validate(
        &rows,
        &design(),
        &components(),
        &mut FabricDef::new("fixture"),
        &network(),
        root(),
    )
    .unwrap_err();
    assert!(
        mismatch.downcast_ref::<ConstraintRejection>().is_some(),
        "{mismatch:#}"
    );
    let mut missing = network();
    missing.cables.get_mut("cable").unwrap().rate_bps = None;
    let missing = validate(
        &rows,
        &design(),
        &components(),
        &mut FabricDef::new("fixture"),
        &missing,
        root(),
    )
    .unwrap_err();
    assert!(missing.downcast_ref::<ConstraintRejection>().is_none());
}
#[test]
fn configured_modes_honor_hard_requirements_before_preferences() {
    let candidates = vec![
        ConfiguredCable {
            mode: "eth400".into(),
            rate_bps: Some(400_000_000_000),
            length_nm: Some(1_000_000_000),
        },
        ConfiguredCable {
            mode: "eth100".into(),
            rate_bps: Some(100_000_000_000),
            length_nm: Some(1_000_000_000),
        },
    ];
    let rows = constraints(&[
        (
            "rack/uplink",
            ConstraintProperty::RequireRateBps,
            ConstraintValue::Unsigned(100_000_000_000),
        ),
        (
            "rack/uplink",
            ConstraintProperty::PreferredMode,
            ConstraintValue::Alternatives(vec!["eth400".into(), "eth100".into()]),
        ),
    ]);
    let selected = select_cable_mode(
        "cable",
        &candidates,
        &rows,
        &network(),
        &["RT_PREFERRED_MODE".into()],
    )
    .unwrap();
    assert_eq!(selected.mode, "eth100");
}
#[test]
fn preferences_rank_actual_modes_and_stock_without_excluding_other_choices() {
    let rows = constraints(&[
        (
            "rack/uplink",
            ConstraintProperty::PreferredMode,
            ConstraintValue::Alternatives(vec!["eth400".into(), "eth100".into()]),
        ),
        (
            "alias",
            ConstraintProperty::PreferredCableStock,
            ConstraintValue::Alternatives(vec!["preferred.stock".into()]),
        ),
    ]);
    let mut components = components();
    components.insert("cable".into(), component("cable", None));
    let assessments = assess_preferences(&rows, &network(), &components).unwrap();
    assert_eq!(assessments.len(), 2);
    assert!(assessments.iter().all(|a| a.rank == 1));
}
#[test]
fn mode_preference_ranking_and_canonical_ties_are_order_independent() {
    let mut candidates = vec![
        ConfiguredCable {
            mode: "eth400".into(),
            rate_bps: Some(400_000_000_000),
            length_nm: Some(1_000_000_000),
        },
        ConfiguredCable {
            mode: "eth100".into(),
            rate_bps: Some(100_000_000_000),
            length_nm: Some(1_000_000_000),
        },
    ];
    let preferred = constraints(&[(
        "rack/uplink",
        ConstraintProperty::PreferredMode,
        ConstraintValue::Alternatives(vec!["eth400".into()]),
    )]);
    for _ in 0..2 {
        assert_eq!(
            select_cable_mode(
                "cable",
                &candidates,
                &preferred,
                &network(),
                &["RT_PREFERRED_MODE".into()]
            )
            .unwrap()
            .mode,
            "eth400"
        );
        assert_eq!(
            select_cable_mode("cable", &candidates, &constraints(&[]), &network(), &[])
                .unwrap()
                .mode,
            "eth100"
        );
        candidates.reverse();
    }
    let unavailable_preference = constraints(&[(
        "rack/uplink",
        ConstraintProperty::PreferredMode,
        ConstraintValue::Alternatives(vec!["eth800".into()]),
    )]);
    assert_eq!(
        select_cable_mode(
            "cable",
            &candidates,
            &unavailable_preference,
            &network(),
            &["RT_PREFERRED_MODE".into()]
        )
        .unwrap()
        .mode,
        "eth100"
    );
    assert!(select_cable_mode("cable", &candidates, &preferred, &network(), &[]).is_err());
    assert!(select_cable_mode(
        "cable",
        &candidates,
        &constraints(&[]),
        &network(),
        &["RT_UNKNOWN".into()]
    )
    .is_err());
}
#[test]
fn mode_choice_cannot_turn_unknown_required_facts_into_infeasibility() {
    let rows = constraints(&[(
        "rack/uplink",
        ConstraintProperty::RequireRateBps,
        ConstraintValue::Unsigned(100_000_000_000),
    )]);
    let candidate = ConfiguredCable {
        mode: "eth100".into(),
        rate_bps: None,
        length_nm: Some(1_000_000_000),
    };
    let error = select_cable_mode("cable", &[candidate], &rows, &network(), &[]).unwrap_err();
    assert!(error.downcast_ref::<ConstraintRejection>().is_none());
    assert!(format!("{error:#}").contains("missing configured link rate"));
    let contradictory = constraints(&[
        (
            "rack/uplink",
            ConstraintProperty::RequireRateBps,
            ConstraintValue::Unsigned(100_000_000_000),
        ),
        (
            "alias",
            ConstraintProperty::RequireRateBps,
            ConstraintValue::Unsigned(400_000_000_000),
        ),
    ]);
    let error = select_cable_mode(
        "cable",
        &[network().cables["cable"].clone()],
        &contradictory,
        &network(),
        &[],
    )
    .unwrap_err();
    assert!(error.downcast_ref::<ConstraintRejection>().is_some());
}
#[test]
fn multi_object_preference_vectors_follow_canonical_target_and_cable_order() {
    let mut network = network();
    network.net_cables.insert(
        "z/link".into(),
        ["other".into(), "cable".into()].into_iter().collect(),
    );
    network.cables.insert(
        "other".into(),
        ConfiguredCable {
            mode: "eth400".into(),
            rate_bps: Some(400_000_000_000),
            length_nm: Some(1_000_000_000),
        },
    );
    let rows = constraints(&[
        (
            "z/link",
            ConstraintProperty::PreferredMode,
            ConstraintValue::Alternatives(vec!["eth100".into(), "eth400".into()]),
        ),
        (
            "alias",
            ConstraintProperty::PreferredMode,
            ConstraintValue::Alternatives(vec!["eth400".into(), "eth100".into()]),
        ),
    ]);
    let actual = assess_preferences(&rows, &network, &components()).unwrap();
    let vector = actual
        .iter()
        .map(|a| (a.target.as_str(), a.cable.as_str(), a.rank))
        .collect::<Vec<_>>();
    assert_eq!(
        vector,
        vec![
            ("alias", "cable", 1),
            ("z/link", "cable", 0),
            ("z/link", "other", 1)
        ]
    );
}

fn top_port_fixture() -> (ElaboratedDesign, fabric_engine::verilog::BoundComponents) {
    let mut design = design();
    design
        .instances
        .retain(|instance| instance.path == path(&["rack"]));
    design.instances[0].path = path(&["host"]);
    design.instances[0].parent = HierarchyPath::default();
    design.instances[0].local_name = "host".into();
    let top = design.modules.get_mut("design").unwrap();
    top.ports.insert(
        "external".into(),
        Port {
            direction: "inout".into(),
            bits: vec![Bit::Wire(8)].into(),
            offset: 0,
            upto: 0,
        },
    );
    top.cells.insert("host".into(),serde_json::from_value(serde_json::json!({"type":"empty","connections":{"uplink":[8]},"port_directions":{"uplink":"inout"}})).unwrap());
    design.modules.get_mut("empty").unwrap().ports.insert(
        "uplink".into(),
        Port {
            direction: "inout".into(),
            bits: vec![Bit::Wire(2)].into(),
            offset: 0,
            upto: 0,
        },
    );
    let mut host = component("computer", Some(2));
    std::sync::Arc::make_mut(&mut host)
        .specification
        .interfaces
        .insert(
            "uplink".into(),
            Interface {
                direction: fabric_verilog::specification::PortDirection::Inout,
                granularity: Granularity::Link,
                binding: TerminalBinding::Pool {
                    allowed: vec!["nic0".into(), "nic1".into()],
                    width: 1,
                },
                required: false,
            },
        );
    (design, BTreeMap::from([("host".into(), host)]))
}
fn top_constraint(target: &str, value: &str) -> ConstraintSet {
    let mut result = pin_constraints(target, value);
    result.obligations[0].kind = ObjectKind::Port;
    result
}
#[test]
fn top_level_port_constraint_resolves_to_declared_physical_pin_pool() {
    let (design, components) = top_port_fixture();
    let bindings =
        resolve_port_bindings(&design, &components, &top_constraint("external", "nic1")).unwrap();
    assert_eq!(bindings[&("host".into(), "uplink".into())], vec!["nic1"]);
}
#[test]
fn top_level_aliases_reject_multiple_devices_and_conflicting_duplicate_selectors() {
    let (mut design, mut components) = top_port_fixture();
    let mut other = design.instances[0].clone();
    other.path = path(&["other"]);
    other.local_name = "other".into();
    design.instances.push(other);
    let cell = design.modules["design"].cells["host"].clone();
    design
        .modules
        .get_mut("design")
        .unwrap()
        .cells
        .insert("other".into(), cell);
    components.insert("other".into(), components["host"].clone());
    let error = resolve_port_bindings(&design, &components, &top_constraint("external", "nic1"))
        .unwrap_err();
    assert!(format!("{error:#}").contains("ambiguous top-level port external"));
    assert!(format!("{error:#}").contains("constraints.tcl:1"));
    let (mut design, components) = top_port_fixture();
    let port = design.modules["design"].ports["external"].clone();
    design
        .modules
        .get_mut("design")
        .unwrap()
        .ports
        .insert("duplicate".into(), port);
    let mut requirements = top_constraint("external", "nic0");
    requirements
        .obligations
        .extend(top_constraint("duplicate", "nic1").obligations);
    let error = resolve_port_bindings(&design, &components, &requirements).unwrap_err();
    assert!(error.downcast_ref::<ConstraintRejection>().is_some());
    assert!(format!("{error:#}").contains("conflicting alias pin bindings"));
}
#[test]
fn top_level_bindings_preserve_fixed_maps_and_reject_unowned_attachments() {
    let (mut design, mut components) = top_port_fixture();
    std::sync::Arc::make_mut(components.get_mut("host").unwrap())
        .specification
        .interfaces
        .get_mut("uplink")
        .unwrap()
        .binding = TerminalBinding::Fixed {
        terminals: vec!["nic1".into()],
    };
    assert!(
        resolve_port_bindings(&design, &components, &top_constraint("external", "nic1")).is_ok()
    );
    let error = resolve_port_bindings(&design, &components, &top_constraint("external", "nic0"))
        .unwrap_err();
    assert!(format!("{error:#}").contains("immutable pin map external"));
    design
        .modules
        .get_mut("design")
        .unwrap()
        .cells
        .get_mut("host")
        .unwrap()
        .connections
        .clear();
    let error = resolve_port_bindings(&design, &components, &top_constraint("external", "nic1"))
        .unwrap_err();
    assert!(format!("{error:#}").contains("no owning physical device pin"));
}
#[test]
fn top_level_vector_binding_uses_explicit_hdl_index_direction() {
    let (mut design, mut components) = top_port_fixture();
    let top = design.modules.get_mut("design").unwrap();
    let port = top.ports.get_mut("external").unwrap();
    port.bits = vec![Bit::Wire(8), Bit::Wire(9)].into();
    port.offset = 3;
    port.upto = 1;
    top.cells
        .get_mut("host")
        .unwrap()
        .connections
        .insert("uplink".into(), vec![Bit::Wire(8), Bit::Wire(9)].into());
    design
        .modules
        .get_mut("empty")
        .unwrap()
        .ports
        .get_mut("uplink")
        .unwrap()
        .bits = vec![Bit::Wire(2), Bit::Wire(3)].into();
    std::sync::Arc::make_mut(components.get_mut("host").unwrap())
        .specification
        .interfaces
        .get_mut("uplink")
        .unwrap()
        .binding = TerminalBinding::Pool {
        allowed: vec!["nic0".into(), "nic1".into()],
        width: 2,
    };
    assert!(
        resolve_port_bindings(&design, &components, &top_constraint("external", "nic1")).is_err()
    );
    let bindings =
        resolve_port_bindings(&design, &components, &top_constraint("external[4]", "nic1"))
            .unwrap();
    assert_eq!(
        bindings[&("host".into(), "uplink".into())],
        vec!["nic1", "nic0"]
    );
}
#[test]
fn explicitly_exported_child_pin_is_one_top_level_physical_attachment() {
    let (mut design, mut components) = top_port_fixture();
    let mut child = design.instances[0].clone();
    child.path = path(&["host", "nic"]);
    child.parent = path(&["host"]);
    child.local_name = "nic".into();
    child.module_type = "nic".into();
    design.instances.push(child);
    let mut module: Module = serde_json::from_value(serde_json::json!({})).unwrap();
    module.ports.insert(
        "uplink".into(),
        Port {
            direction: "inout".into(),
            bits: vec![Bit::Wire(5)].into(),
            offset: 0,
            upto: 0,
        },
    );
    design.modules.insert("nic".into(), module);
    design.modules.get_mut("empty").unwrap().cells.insert("nic".into(),serde_json::from_value(serde_json::json!({"type":"nic","connections":{"uplink":[2]},"port_directions":{"uplink":"inout"}})).unwrap());
    let host = &mut std::sync::Arc::make_mut(components.get_mut("host").unwrap()).specification;
    host.interfaces.get_mut("uplink").unwrap().binding = TerminalBinding::Fixed {
        terminals: vec!["nic0".into()],
    };
    host.terminals.push(serde_json::from_value(serde_json::json!({"id":"nic0","modes":[],"export":{"instance":["nic"],"interface":"uplink","bit":0}})).unwrap());
    let mut nic = component("nic_controller", None);
    std::sync::Arc::make_mut(&mut nic)
        .specification
        .interfaces
        .insert(
            "uplink".into(),
            Interface {
                direction: fabric_verilog::specification::PortDirection::Inout,
                granularity: Granularity::Link,
                binding: TerminalBinding::Fixed {
                    terminals: vec!["phy0".into()],
                },
                required: false,
            },
        );
    components.insert("host/nic".into(), nic);
    let bindings =
        resolve_port_bindings(&design, &components, &top_constraint("external", "nic0")).unwrap();
    assert_eq!(bindings[&("host".into(), "uplink".into())], vec!["nic0"]);
    assert_eq!(
        bindings[&("host/nic".into(), "uplink".into())],
        vec!["phy0"]
    );
}
#[test]
fn production_tcl_get_ports_binds_through_real_yosys_elaboration() {
    let directory = tempfile::tempdir().unwrap();
    std::fs::write(
        directory.path().join("design.v"),
        r#"
(* blackbox, rt_spec = "test.computer.v1" *) module host(inout wire uplink); endmodule
(* blackbox, rt_spec = "test.fiber.v1" *) module fiber(inout wire a,b); endmodule
module design(inout wire external);
 wire right;
 host h(.uplink(external));
 host other(.uplink(right));
 fiber cable(.a(external),.b(right));
endmodule
"#,
    )
    .unwrap();
    std::fs::write(directory.path().join("design.json"),r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"specifications":["devices.json"],"constraints":["constraints.tcl"]}"#).unwrap();
    std::fs::write(
        directory.path().join("constraints.tcl"),
        "set_property RT_PHYSICAL_PORT nic1 [get_ports external]\n",
    )
    .unwrap();
    let (_, components) = top_port_fixture();
    let mut spec = components["host"].specification.clone();
    for i in 0..2 {
        spec.terminals.push(serde_json::from_value(serde_json::json!({"id":format!("nic{i}"),"logical_index":i,"modes":["eth100"],"connector":"LcDuplex"})).unwrap());
    }
    spec.modes.push(serde_json::from_value(serde_json::json!({"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000_u64},"lanes":{"literal":1}})).unwrap());
    let cable = serde_json::json!({
        "id":"test.fiber.v1","revision":"1","kind":"cable",
        "source":{"title":"Illustrative cable","reference":"fixture","revision":"1"},
        "interfaces":{
            "a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]},"required":true},
            "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]},"required":true}},
        "terminals":[{"id":"a","modes":["eth100"],"connector":"LcDuplex"},{"id":"b","modes":["eth100"],"connector":"LcDuplex"}],
        "modes":[{"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000_u64},"lanes":{"literal":1}}],
        "cable":{"medium":"fiber","positions":{"literal":2}},
        "facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}}
    });
    std::fs::write(directory.path().join("devices.json"),serde_json::to_vec(&serde_json::json!({"format":"computwin.specifications.v1","components":[serde_json::to_value(spec).unwrap(),cable]})).unwrap()).unwrap();
    let compiled = crate::phys::build(&directory.path().join("design.v")).unwrap();
    assert_eq!(compiled.fabric.computes.len(), 2);
    assert_eq!(compiled.fabric.connections.len(), 1);
    let edge = &compiled.fabric.connections[0];
    let endpoints = [edge.src_path.as_str(), edge.dst_path.as_str()]
        .into_iter()
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(endpoints, ["h/nic1", "other/nic0"].into_iter().collect());
    assert_eq!(compiled.constraints().obligations[0].target, "external");
    std::fs::write(
        directory.path().join("constraints.tcl"),
        "set_property RT_PHYSICAL_PORT missing [get_ports external]\n",
    )
    .unwrap();
    assert!(crate::phys::build(&directory.path().join("design.v")).is_err());
}

fn allowed_stock_project() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(base.join("devices.json")).unwrap()).unwrap();
    let cable = specs["components"][1].clone();
    specs["components"][1]["id"] = serde_json::json!("stock.a.v1");
    let mut second = cable;
    second["id"] = serde_json::json!("stock.b.v1");
    specs["components"].as_array_mut().unwrap().push(second);
    std::fs::write(
        directory.path().join("devices.json"),
        serde_json::to_vec(&specs).unwrap(),
    )
    .unwrap();
    std::fs::write(
        directory.path().join("design.v"),
        r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "stock.a.v1" *) module cable_a(inout wire a,b); endmodule
(* blackbox, rt_spec = "stock.b.v1" *) module cable_b(inout wire a,b); endmodule
module design #(parameter STOCK = 0);
 wire left_end,right_end;
 server left(.uplink(left_end)); server right(.uplink(right_end));
 generate if(STOCK == 0) begin: first_stock
   cable_a cable(.a(left_end),.b(right_end));
 end else begin: second_stock
   cable_b cable(.a(left_end),.b(right_end));
 end endgenerate
endmodule
"#,
    )
    .unwrap();
    std::fs::write(directory.path().join("design.json"),r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"specifications":["devices.json"],"constraints":["constraints.tcl"],"parameter_domains":{"STOCK":[0,1]}}"#).unwrap();
    std::fs::write(
        directory.path().join("constraints.tcl"),
        "set_property RT_ALLOWED_CABLE_STOCK {stock.b.v1} [get_nets left_end]\n",
    )
    .unwrap();
    directory
}
#[test]
fn allowed_stock_selects_the_feasible_finite_parameter_variant() {
    let directory = allowed_stock_project();
    let compiled = crate::phys::build(&directory.path().join("design.v")).unwrap();
    let resolution = compiled.resolution();
    assert_eq!(
        resolution.selected["STOCK"],
        fabric_verilog::project::ParameterValue::Integer(1)
    );
    assert_eq!(
        compiled.components["second_stock/cable"].specification.id,
        "stock.b.v1"
    );
    assert_eq!(
        resolution
            .candidates
            .iter()
            .filter(|candidate| candidate.feasible)
            .count(),
        1
    );
}
#[test]
fn hard_mode_cannot_select_an_unused_matching_specification_mode_id() {
    let directory = allowed_stock_project();
    let path = directory.path().join("devices.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for component in specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .skip(1)
    {
        let mut unused = component["modes"][0].clone();
        unused["id"] = serde_json::json!("unused_eth100");
        component["modes"].as_array_mut().unwrap().push(unused);
    }
    std::fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    std::fs::write(
        directory.path().join("constraints.tcl"),
        "set_property RT_REQUIRE_MODE unused_eth100 [get_nets left_end]\n",
    )
    .unwrap();
    let error = crate::phys::build(&directory.path().join("design.v"))
        .err()
        .expect("mode not supported by cable terminals must not become configured mode");
    assert!(matches!(
        error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>(),
        Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(_))
    ));
}
#[test]
fn allowed_stock_is_hard_even_when_disallowed_stock_is_preferred() {
    let directory = allowed_stock_project();
    let path = directory.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["objectives"] = serde_json::json!(["RT_PREFERRED_CABLE_STOCK"]);
    std::fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::write(directory.path().join("constraints.tcl"),"set_property RT_ALLOWED_CABLE_STOCK {stock.a.v1} [get_nets left_end]\nset_property RT_PREFERRED_CABLE_STOCK {stock.b.v1 stock.a.v1} [get_nets left_end]\n").unwrap();
    let compiled = crate::phys::build(&directory.path().join("design.v")).unwrap();
    let resolution = compiled.resolution();
    assert_eq!(
        resolution.selected["STOCK"],
        fabric_verilog::project::ParameterValue::Integer(0)
    );
    assert_eq!(compiled.preference_assessments()[0].rank, 1);
    assert_eq!(
        resolution
            .candidates
            .iter()
            .filter(|candidate| candidate.feasible)
            .count(),
        1
    );
}
#[test]
fn fully_disallowed_stock_variants_produce_exhaustive_typed_infeasibility() {
    let directory = allowed_stock_project();
    std::fs::write(
        directory.path().join("constraints.tcl"),
        "set_property RT_ALLOWED_CABLE_STOCK {stock.unavailable.v1} [get_nets left_end]\n",
    )
    .unwrap();
    let error = crate::phys::build(&directory.path().join("design.v"))
        .err()
        .unwrap();
    match error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>() {
        Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(candidates)) => {
            assert_eq!(candidates.len(), 2);
            for candidate in candidates {
                let message = candidate.rejection.as_ref().unwrap();
                assert!(
                    message.contains("RT_ALLOWED_CABLE_STOCK")
                        && message.contains("constraints.tcl:1")
                        && message.contains("outside allowed stock set"),
                    "{message}"
                );
            }
        }
        other => panic!("expected exhaustive typed infeasibility, got {other:?}: {error:#}"),
    }
}
#[test]
fn allowed_stock_requires_actual_bound_stock_facts() {
    let rows = constraints(&[(
        "rack/uplink",
        ConstraintProperty::AllowedCableStock,
        ConstraintValue::Alternatives(vec!["test.cable.v1".into()]),
    )]);
    let missing = validate(
        &rows,
        &design(),
        &components(),
        &mut FabricDef::new("fixture"),
        &network(),
        root(),
    )
    .unwrap_err();
    assert!(missing.downcast_ref::<ConstraintRejection>().is_none());
    assert!(format!("{missing:#}").contains("missing actual cable stock"));
    let mut components = components();
    components.insert("cable".into(), component("cable", None));
    validate(
        &rows,
        &design(),
        &components,
        &mut FabricDef::new("fixture"),
        &network(),
        root(),
    )
    .unwrap();
    let forbidden = constraints(&[(
        "rack/uplink",
        ConstraintProperty::AllowedCableStock,
        ConstraintValue::Alternatives(vec!["another.stock.v1".into()]),
    )]);
    let error = validate(
        &forbidden,
        &design(),
        &components,
        &mut FabricDef::new("fixture"),
        &network(),
        root(),
    )
    .unwrap_err();
    assert!(error.downcast_ref::<ConstraintRejection>().is_some());
}
#[test]
fn hard_mode_requires_support_on_both_actual_cable_terminals() {
    let directory = allowed_stock_project();
    let path = directory.path().join("devices.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    for component in specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .skip(1)
    {
        let mut partial = component["modes"][0].clone();
        partial["id"] = serde_json::json!("one_sided");
        component["modes"].as_array_mut().unwrap().push(partial);
        component["terminals"][0]["modes"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!("one_sided"));
    }
    std::fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
    std::fs::write(
        directory.path().join("constraints.tcl"),
        "set_property RT_REQUIRE_MODE one_sided [get_nets left_end]\n",
    )
    .unwrap();
    let error = crate::phys::build(&directory.path().join("design.v"))
        .err()
        .expect("a mode admitted by only one terminal must be infeasible");
    assert!(matches!(
        error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>(),
        Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(_))
    ));

    // Declaring support on the second terminal makes exactly the same mode
    // admissible. This distinguishes terminal membership from tuple matching.
    for component in specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .skip(1)
    {
        component["terminals"][1]["modes"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!("one_sided"));
    }
    std::fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let compiled = crate::phys::build(&directory.path().join("design.v")).unwrap();
    assert_eq!(
        compiled.link_configurations()["first_stock/cable"].mode,
        "one_sided"
    );
}

#[test]
fn cumulative_length_bounds_select_the_feasible_stock_and_preserve_clauses() {
    for (first, second) in [(2500, 1500), (1500, 2500)] {
        let directory = allowed_stock_project();
        let path = directory.path().join("devices.json");
        let mut specs: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        specs["components"][2]["facts"]["length"]["value"]["literal"] = serde_json::json!(2000);
        std::fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
        for value in [first, second] {
            std::fs::write(
                directory.path().join(format!("maximum-{value}.tcl")),
                format!("set_property RT_MAX_LENGTH_MM {value} [get_nets left_end]\n"),
            )
            .unwrap();
        }
        let path = directory.path().join("design.json");
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        manifest["constraints"] = serde_json::json!([
            format!("maximum-{first}.tcl"),
            format!("maximum-{second}.tcl")
        ]);
        std::fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let compiled = crate::phys::build(&directory.path().join("design.v")).unwrap();
        let resolution = compiled.resolution();
        let constraints = compiled.constraints();
        assert_eq!(
            resolution.selected["STOCK"],
            fabric_verilog::project::ParameterValue::Integer(0)
        );
        assert_eq!(constraints.obligations.len(), 2);
        assert_eq!(constraints.obligations[0].origins[0].line, Some(1));
        assert_eq!(constraints.obligations[1].origins[0].line, Some(1));
        assert_eq!(
            constraints.obligations[0].origins[0].file,
            format!("maximum-{first}.tcl")
        );
        assert_eq!(
            constraints.obligations[1].origins[0].file,
            format!("maximum-{second}.tcl")
        );
        assert_eq!(
            resolution
                .candidates
                .iter()
                .filter(|candidate| candidate.feasible)
                .count(),
            1
        );
        let rejected = resolution
            .candidates
            .iter()
            .find(|candidate| !candidate.feasible)
            .unwrap();
        let message = rejected.rejection.as_ref().unwrap();
        assert!(
            message.contains("maximum-1500.tcl:1") && message.contains("maximum-2500.tcl:1"),
            "{message}"
        );
    }
}

#[test]
fn changed_constraint_bytes_cannot_reuse_elaboration_evidence() {
    let directory = allowed_stock_project();
    let project =
        fabric_verilog::project::Project::load(directory.path().join("design.json")).unwrap();
    let design = Elaborator::default()
        .elaborate(
            &project,
            &BTreeMap::from([(
                "STOCK".into(),
                fabric_verilog::project::ParameterValue::Integer(0),
            )]),
        )
        .unwrap();
    let constraints_path = directory.path().join("constraints.tcl");
    let original = std::fs::read(&constraints_path).unwrap();
    prepare(&project, &design, &BTreeMap::new()).unwrap();
    std::fs::write(
        &constraints_path,
        "set_property RT_MAX_LENGTH_MM 1500 [get_nets left_end]\n",
    )
    .unwrap();
    let error = prepare(&project, &design, &BTreeMap::new())
        .expect_err("changed Tcl bytes must not use old input evidence");
    assert!(
        format!("{error:#}").contains("changed since elaboration"),
        "{error:#}"
    );
    assert!(error.downcast_ref::<ConstraintRejection>().is_none());
    assert!(error
        .downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
        .is_none());
    std::fs::write(&constraints_path, original).unwrap();
    prepare(&project, &design, &BTreeMap::new()).unwrap();
    let mut unbound = design;
    let canonical = constraints_path.canonicalize().unwrap();
    unbound
        .evidence
        .inputs
        .retain(|input| input.path != canonical);
    assert!(prepare(&project, &unbound, &BTreeMap::new()).is_err());
}

/// RT-ARCH-332: each cable property keeps its exact declared kind set. Net-only
/// properties reject any Cell clause; the two cable-stock properties admit a
/// Cell only when it is a realized `link_request` (RT-ARCH-122), so a clause on
/// an ordinary or unrealized cell is rejected as malformed input, never as an
/// infeasible candidate.
#[test]
fn cable_constraint_kind_checks_survive_mode_selection_prefiltering() {
    let net_only: &[ObjectKind] = &[ObjectKind::Net];
    let net_or_link_request: &[ObjectKind] = &[ObjectKind::Net, ObjectKind::Cell];
    for (property, value, kinds) in [
        (
            ConstraintProperty::RequireMode,
            ConstraintValue::Text("eth100".into()),
            net_only,
        ),
        (
            ConstraintProperty::RequireRateBps,
            ConstraintValue::Unsigned(100_000_000_000),
            net_only,
        ),
        (
            ConstraintProperty::MaxLengthMm,
            ConstraintValue::Unsigned(1000),
            net_only,
        ),
        (
            ConstraintProperty::AllowedCableStock,
            ConstraintValue::Alternatives(vec!["stock".into()]),
            net_or_link_request,
        ),
        (
            ConstraintProperty::PreferredMode,
            ConstraintValue::Alternatives(vec!["eth100".into()]),
            net_only,
        ),
        (
            ConstraintProperty::PreferredCableStock,
            ConstraintValue::Alternatives(vec!["stock".into()]),
            net_or_link_request,
        ),
    ] {
        assert_eq!(property.descriptor().kinds, kinds, "{}", property.name());
        let preference = matches!(
            property,
            ConstraintProperty::PreferredMode | ConstraintProperty::PreferredCableStock
        );
        let cell_error = |target: &str| {
            let mut clauses = constraints(&[(target, property, value.clone())]);
            clauses.obligations[0].kind = ObjectKind::Cell;
            let error = if preference {
                assess_preferences(&clauses, &network(), &components()).unwrap_err()
            } else {
                validate(
                    &clauses,
                    &design(),
                    &components(),
                    &mut FabricDef::new("fixture"),
                    &network(),
                    root(),
                )
                .unwrap_err()
            };
            assert!(
                error.downcast_ref::<ConstraintRejection>().is_none(),
                "{}: {error:#}",
                property.name()
            );
            format!("{error:#}")
        };
        // `rack/a` is an ordinary computer cell; `alias` names no bound cell.
        // Every clause error is reported with its authored source and target.
        let exact = |target: &str, message: String| {
            format!(
                "constraints.tcl:1: {} on {target}: {message}",
                property.name()
            )
        };
        let expected = ["rack/a", "alias"].map(|target| {
            exact(
                target,
                match property {
                    ConstraintProperty::AllowedCableStock if target == "rack/a" => {
                        format!("link_request {target} was not realized as cable stock")
                    }
                    ConstraintProperty::AllowedCableStock => {
                        format!("link_request {target} was not realized")
                    }
                    ConstraintProperty::PreferredCableStock => {
                        format!(
                            "stock preference on cell {target} requires a realized link_request"
                        )
                    }
                    ConstraintProperty::PreferredMode => "network preference requires a net".into(),
                    _ => "network requirement requires a net".into(),
                },
            )
        });
        assert_eq!(
            [cell_error("rack/a"), cell_error("alias")],
            expected,
            "{}",
            property.name()
        );
    }

    // Positive control: a realized link_request cell (bound to cable stock)
    // satisfies both cable-stock properties.
    let mut bound = components();
    bound.insert("link".into(), component("cable", None));
    for property in [
        ConstraintProperty::AllowedCableStock,
        ConstraintProperty::PreferredCableStock,
    ] {
        let mut clauses = constraints(&[(
            "link",
            property,
            ConstraintValue::Alternatives(vec!["test.cable.v1".into()]),
        )]);
        clauses.obligations[0].kind = ObjectKind::Cell;
        if property == ConstraintProperty::PreferredCableStock {
            let assessments = assess_preferences(&clauses, &network(), &bound).unwrap();
            assert_eq!(assessments.len(), 1);
            assert_eq!(assessments[0].cable, "link");
            assert_eq!(assessments[0].rank, 0);
        } else {
            validate(
                &clauses,
                &design(),
                &bound,
                &mut FabricDef::new("fixture"),
                &network(),
                root(),
            )
            .unwrap();
        }
    }
}

/// RT-ARCH-124: a cable stock preference assessment cites its
/// `RT_PREFERRED_CABLE_STOCK` clause (line 2), is persisted with the resolution
/// evidence token and is rechecked on reload.
#[test]
fn persisted_stock_preference_assessments_are_source_bound() {
    use fabric_engine::model_store::{physical, MODEL_FILE};
    use fabric_model::optical::ConstraintMode;
    use rusqlite::Connection;

    let directory = allowed_stock_project();
    let path = directory.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["objectives"] = serde_json::json!(["RT_PREFERRED_CABLE_STOCK"]);
    std::fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::write(directory.path().join("constraints.tcl"),"set_property RT_ALLOWED_CABLE_STOCK {stock.a.v1} [get_nets left_end]\nset_property RT_PREFERRED_CABLE_STOCK {stock.b.v1 stock.a.v1} [get_nets left_end]\n").unwrap();
    let entry = directory.path().join("design.v");
    let compiled = crate::phys::build(&entry).unwrap();
    let assessments = compiled.preference_assessments();
    assert_eq!(assessments.len(), 1);
    assert_eq!(
        assessments[0].sources,
        vec![fabric_verilog::constraints::ConstraintOrigin {
            file: "constraints.tcl".into(),
            line: Some(2),
        }]
    );
    compiled.assert_round_trip();
    let base_assessments = serde_json::to_value(&assessments).unwrap();
    let tampers: [(&str, serde_json::Value); 5] = [
        (
            "sources",
            serde_json::json!([{"file":"constraints.tcl","line":1}]),
        ),
        ("sources", serde_json::json!([])),
        (
            "sources",
            serde_json::json!([{"file":"other.tcl","line":2}]),
        ),
        // A rank or cable no recomputation produces.
        ("rank", serde_json::json!(0)),
        ("cable", serde_json::json!("invented")),
    ];
    for (field, forged) in tampers {
        let mut bad = base_assessments.clone();
        bad[0][field] = forged.clone();
        let copy = compiled.clone_archive();
        {
            let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            db.execute(
                "UPDATE assessment SET result = ?1 WHERE name = 'preference_assessments'",
                [bad.to_string()],
            )
            .unwrap();
        }
        assert!(
            physical::open_archive(copy.path()).is_err(),
            "unresealed {field} = {forged} was accepted"
        );
        let forged_seal = crate::phys::reseal(copy.path());
        let replay = tempfile::tempdir().unwrap();
        assert!(
            physical::rebuild_matching(&entry, replay.path(), ConstraintMode::Strict, &forged_seal)
                .is_err(),
            "resealed {field} = {forged} matched authored sources"
        );
    }
    for sql in [
        "UPDATE authored_clause SET location = 'constraints.tcl:1' WHERE rule = 'RT_PREFERRED_CABLE_STOCK'",
        "UPDATE authored_clause SET location = 'other.tcl:2' WHERE rule = 'RT_PREFERRED_CABLE_STOCK'",
        "DELETE FROM authored_clause WHERE rule = 'RT_PREFERRED_CABLE_STOCK'",
    ] {
        let copy = compiled.clone_archive();
        {
            let db = Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            db.execute(sql, []).unwrap();
        }
        crate::phys::reseal(copy.path());
        let (_seal, db) = physical::open_archive(copy.path()).unwrap();
        assert!(
            physical::load_primary(&db).is_err(),
            "forged authored_clause ({sql}) was accepted"
        );
    }
}

fn failure_class(error: &anyhow::Error) -> String {
    fabric_engine::verilog_diagnostics::authoring_error(error)
        .class
        .to_string()
}

/// RT-ARCH-766 F9: a missing rate under RT_REQUIRE_RATE_BPS is the same
/// missing-fact class as under RT_MIN_RATE_BPS.
#[test]
fn missing_required_rate_is_incomplete_facts() {
    use fabric_verilog::constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass};
    let rows = constraints(&[(
        "rack/uplink",
        ConstraintProperty::RequireRateBps,
        ConstraintValue::Unsigned(100_000_000_000),
    )]);
    let mut missing = network();
    missing.cables.get_mut("cable").unwrap().rate_bps = None;
    let error = validate(
        &rows,
        &design(),
        &components(),
        &mut FabricDef::new("fixture"),
        &missing,
        root(),
    )
    .unwrap_err();
    assert_eq!(
        error.downcast_ref::<ConstraintFailure>().map(|f| f.class),
        Some(ConstraintFailureClass::IncompleteFacts),
        "{error:#}"
    );
    assert_eq!(failure_class(&error), "incomplete_facts");
}

/// RT-ARCH-766 F9: a missing length under RT_MAX_LENGTH_MM is incomplete facts.
#[test]
fn missing_length_under_max_length_is_incomplete_facts() {
    let rows = constraints(&[(
        "rack/uplink",
        ConstraintProperty::MaxLengthMm,
        ConstraintValue::Unsigned(5000),
    )]);
    let mut missing = network();
    missing.cables.get_mut("cable").unwrap().length_nm = None;
    let error = validate(
        &rows,
        &design(),
        &components(),
        &mut FabricDef::new("fixture"),
        &missing,
        root(),
    )
    .unwrap_err();
    assert_eq!(failure_class(&error), "incomplete_facts", "{error:#}");
    assert!(format!("{error:#}").contains("missing cable length fact"));
}

/// RT-ARCH-766 F9: mode selection reports missing required rate or length
/// facts as incomplete facts naming the clause property.
#[test]
fn select_cable_mode_missing_required_rate_or_length_is_incomplete_facts() {
    use fabric_verilog::constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass};
    for (property, value, candidate) in [
        (
            ConstraintProperty::RequireRateBps,
            100_000_000_000,
            ConfiguredCable {
                mode: "eth100".into(),
                rate_bps: None,
                length_nm: Some(1_000_000_000),
            },
        ),
        (
            ConstraintProperty::MaxLengthMm,
            5000,
            ConfiguredCable {
                mode: "eth100".into(),
                rate_bps: Some(100_000_000_000),
                length_nm: None,
            },
        ),
    ] {
        let name = format!("{property:?}");
        let rows = constraints(&[("rack/uplink", property, ConstraintValue::Unsigned(value))]);
        let error = select_cable_mode("cable", &[candidate], &rows, &network(), &[]).unwrap_err();
        let failure = error
            .downcast_ref::<ConstraintFailure>()
            .unwrap_or_else(|| panic!("{name}: {error:#}"));
        assert_eq!(failure.class, ConstraintFailureClass::IncompleteFacts);
        assert!(
            failure
                .diagnostics
                .iter()
                .flat_map(|d| &d.obligations)
                .any(|o| o.property == property.name()),
            "{name}: {failure:?}"
        );
    }
}
