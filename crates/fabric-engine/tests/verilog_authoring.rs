#![cfg(feature = "verilog")]

//! Production authoring acceptance: HDL endpoints become native system-model endpoints.
use fabric_graph::EdgeSink;
use std::fs;

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    dir
}

fn assert_unsupported_specification(
    mut change: impl FnMut(&mut serde_json::Value),
    expected: &str,
) {
    let dir = project();
    let path = dir.path().join("devices.json");
    let mut specs: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    change(&mut specs["components"][0]);
    // The schema accepts this well-formed declaration; native lowering owns
    // whether its semantics can be represented in the current system model.
    fabric_verilog::specification::SpecificationRegistry::from_json(&specs.to_string()).unwrap();
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("native lowering silently ignored {expected}"),
        Err(error) => error,
    };
    assert!(format!("{error:#}").contains(expected), "{error:#}");
    assert!(error
        .downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
        .is_none());
}

#[test]
fn unimplemented_attachment_granularity_is_not_reinterpreted_as_complete_links() {
    // Pin/bus lower only through explicit internal links (tests/verilog_bus_interfaces.rs);
    // a computer's cabled uplink cannot carry them.
    for (granularity, expected) in [
        ("lane", "unsupported interface granularity"),
        ("pin", "cannot carry Pin granularity"),
        ("bus", "cannot carry Bus granularity"),
    ] {
        assert_unsupported_specification(
            |spec| spec["interfaces"]["uplink"]["granularity"] = serde_json::json!(granularity),
            expected,
        );
    }
}

#[test]
fn unimplemented_attachment_lane_groups_cannot_be_ignored() {
    assert_unsupported_specification(
        |spec| {
            spec["terminals"][0]["lane_group"] = serde_json::json!("lanes");
            spec["lane_groups"] = serde_json::json!([{"id":"lanes","terminals":["nic0"]}]);
        },
        "unsupported lane group lowering",
    );
    let dir = project();
    let path = dir.path().join("devices.json");
    let mut specs: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut unused = specs["components"][0].clone();
    unused["id"] = serde_json::json!("unused.lane_device.v1");
    unused["interfaces"]["uplink"]["granularity"] = serde_json::json!("lane");
    unused["terminals"][0]["lane_group"] = serde_json::json!("lanes");
    unused["lane_groups"] = serde_json::json!([{"id":"lanes","terminals":["nic0"]}]);
    specs["components"].as_array_mut().unwrap().push(unused);
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    assert!(crate::phys::build(&dir.path().join("design.v")).is_ok());
}

#[test]
fn unimplemented_attachment_breakouts_cannot_be_ignored() {
    // Device port breakouts now lower natively (tests/verilog_breakouts.rs):
    // the cabled parent leaves its unused branch as a distinct native port.
    let dir = project();
    let path = dir.path().join("devices.json");
    let original: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut specs = original.clone();
    let server = &mut specs["components"][0];
    let mut branch = server["terminals"][0].clone();
    branch["id"] = serde_json::json!("branch");
    branch["logical_index"] = serde_json::json!(1);
    server["terminals"].as_array_mut().unwrap().push(branch);
    server["breakouts"] =
        serde_json::json!([{"id":"split","upstream":"nic0","downstream":["branch"]}]);
    fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let model = crate::phys::build(&dir.path().join("design.v"))
        .unwrap_or_else(|error| panic!("device breakout must lower: {error:#}"));
    let ports: Vec<_> = model.fabric.computes[0]
        .ports
        .iter()
        .map(|p| p.path.as_str())
        .collect();
    assert_eq!(ports, ["left/nic0", "left/branch"]);
    // A cable breakout without an authored RT-ARCH-105 strand map fails closed.
    let mut specs = original;
    specs["components"][1]["breakouts"] =
        serde_json::json!([{"id":"split","upstream":"a","downstream":["b"]}]);
    fabric_verilog::specification::SpecificationRegistry::from_json(&specs.to_string()).unwrap();
    fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let error = crate::phys::build(&dir.path().join("design.v"))
        .err()
        .expect("native lowering silently ignored a cable breakout");
    assert!(
        format!("{error:#}").contains("requires an explicit assembly strand map"),
        "{error:#}"
    );
}

#[test]
fn explicit_hpc_protocols_preserve_identity_and_reject_mixed_protocols() {
    for protocol in ["infiniband"] {
        let dir = project();
        let path = dir.path().join("devices.json");
        let mut specs: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        for component in specs["components"].as_array_mut().unwrap() {
            component["modes"][0]["protocol"] = serde_json::json!(protocol);
        }
        fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
        let result = crate::phys::build(&dir.path().join("design.v"))
            .unwrap_or_else(|error| panic!("explicit {protocol} must compile: {error:#}"));
        assert_eq!(result.fabric.connections.len(), 1);
        let link_configurations = result.link_configurations();
        let mode_id = &link_configurations["cable"].mode;
        let mode = &result.components["cable"].modes[mode_id];
        assert_eq!(serde_json::to_value(mode.protocol).unwrap(), protocol);
        assert_eq!(mode.rate_bps, Some(100_000_000_000));
        // Protocol identity is independent of these equal numeric capabilities.
        specs["components"][0]["modes"][0]["protocol"] = serde_json::json!("ethernet");
        fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
        let error = match crate::phys::build(&dir.path().join("design.v")) {
            Ok(_) => panic!("mixed protocol must reject"),
            Err(error) => error,
        };
        assert!(
            format!("{error:#}").contains("no compatible physical protocol mode"),
            "{error:#}"
        );
    }
}

#[test]
fn direct_nvlink_terminals_require_explicit_chip_ownership() {
    assert_unsupported_specification(
        |spec| spec["modes"][0]["protocol"] = serde_json::json!("nvlink"),
        "requires explicit chip ownership export",
    );
}

#[test]
fn authored_verilog_builds_exact_native_endpoints() {
    let dir = project();
    let result = crate::phys::build(&dir.path().join("design.v")).unwrap_or_else(|error| {
        panic!("authored Verilog must enter the production engine: {error:#}")
    });
    let fabric = result.fabric;
    assert_eq!(fabric.computes.len(), 2);
    assert_eq!(fabric.connections.len(), 1);
    let connection = &fabric.connections[0];
    let mut endpoints = vec![connection.src_path.as_str(), connection.dst_path.as_str()];
    endpoints.sort();
    assert_eq!(endpoints, ["left/nic0", "right/nic0"]);
    assert_eq!(connection.cable_name.as_deref(), Some("cable"));
    assert_eq!(connection.length_nm.unwrap().nm(), 1000000000);
    assert_eq!(connection.positions, 2);
    let count = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    assert_eq!(count.num_vertices, 2);
    assert_eq!(count.num_edges, 2);
}

#[test]
fn authored_verilog_is_readable_through_native_graph() {
    let dir = project();
    let fabric = crate::phys::build(&dir.path().join("design.v"))
        .unwrap()
        .fabric;
    let output = tempfile::tempdir().unwrap();
    let count = fabric_engine::graph_lowering_cardinality(&fabric).unwrap();
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        output.path(),
        fabric_graph::TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(
        &fabric,
        fabric_graph::ReachabilityScopeContract::Global,
        &mut builder,
    )
    .unwrap();
    builder.finish().unwrap();
    let graph = fabric_graph::FabricGraph::open(output.path()).unwrap();
    assert_eq!(graph.num_vertices(), 2);
    assert_eq!(graph.num_edges(), 2);
}

#[test]
fn authored_duplicate_cable_rejects_physical_port_reuse() {
    let dir = project();
    let source = fs::read_to_string(dir.path().join("design.v"))
        .unwrap()
        .replace(
        "fiber cable(.a(left_end), .b(right_end));",
        "fiber cable(.a(left_end), .b(right_end));\n fiber duplicate(.a(left_end), .b(right_end));",
    );
    fs::write(dir.path().join("design.v"), source).unwrap();
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("duplicate physical cable unexpectedly accepted"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains("exactly one physical endpoint")
            || error.contains("duplicate physical port"),
        "{error}"
    );
}

fn set_cable_length(dir: &std::path::Path, length: Option<serde_json::Value>) {
    let path = dir.join("devices.json");
    let mut specifications: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let facts = specifications["components"][1]["facts"]
        .as_object_mut()
        .unwrap();
    match length {
        Some(value) => facts["length"]["value"] = value,
        None => {
            facts.remove("length");
        }
    }
    fs::write(path, serde_json::to_vec(&specifications).unwrap()).unwrap();
}

#[test]
fn missing_cable_length_is_not_invented() {
    let dir = project();
    set_cable_length(dir.path(), None);
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("missing cable length unexpectedly accepted"),
        Err(error) => error,
    };
    // RT-ARCH-766 F9: a missing length is missing facts, not an authoring error.
    assert_eq!(
        fabric_engine::verilog_diagnostics::authoring_error(&error).class,
        "incomplete_facts",
        "{error:#}"
    );
    let error = format!("{error:#}");
    assert!(error.contains("missing cable length fact"), "{error}");
}

/// RT-ARCH-794: an explicitly unknown length builds, stays unknown with its
/// authored reason, in the one FabricDef format. It is never replaced by a placeholder or a
/// geometric inference.
#[test]
fn explicitly_unknown_cable_length_builds_with_its_reason() {
    let dir = project();
    set_cable_length(
        dir.path(),
        Some(serde_json::json!({"unknown":"stock length not supplied"})),
    );
    let model = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert_eq!(model.fabric.format, fabric_model::FabricDefFormat::Current);
    assert_eq!(model.fabric.connections.len(), 1);
    let connection = &model.fabric.connections[0];
    assert_eq!(connection.length_nm, None);
    assert_eq!(
        connection.length_unknown.as_deref(),
        Some("stock length not supplied")
    );
    model.fabric.validate_cable_lengths().unwrap();
    let view = fabric_engine::materialization::materialize(
        &model.fabric,
        fabric_model::MaterializeDefaults::default(),
    )
    .unwrap();
    assert_eq!(view.cables.len(), 1);
    assert_eq!(view.cables[0].length_m, None);
    assert_eq!(view.cables[0].total_weight_kg, None);
    assert_eq!(
        view.cables[0].length_unknown.as_deref(),
        Some("stock length not supplied")
    );
}

/// RT-ARCH-794: a known design is written in the same one format as an unknown one.
#[test]
fn known_cable_length_is_written_in_the_one_format() {
    let dir = project();
    let model = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert_eq!(model.fabric.format, fabric_model::FabricDefFormat::Current);
    assert_eq!(model.fabric.connections[0].length_unknown, None);
    let encoded = serde_json::to_value(&model.fabric).unwrap();
    assert_eq!(encoded["format"], "computwin.fabric-def.v1");
    assert!(encoded["connections"][0].get("length_unknown").is_none());
}

#[test]
fn zero_and_empty_unknown_cable_lengths_are_rejected() {
    let dir = project();
    set_cable_length(dir.path(), Some(serde_json::json!({"literal":0})));
    assert!(
        crate::phys::build(&dir.path().join("design.v")).is_err(),
        "a zero length is not a length"
    );
    set_cable_length(dir.path(), Some(serde_json::json!({"unknown":""})));
    assert!(
        crate::phys::build(&dir.path().join("design.v")).is_err(),
        "an unknown length needs its reason"
    );
}

/// RT-ARCH-794: a constraint that needs the length cannot pass on an
/// unknown one; it reports incomplete facts naming the cable.
#[test]
fn length_constraint_on_unknown_length_is_incomplete() {
    let dir = constrained_project("set_property RT_MAX_LENGTH_MM 1500 [get_nets {left_end}]");
    set_cable_length(
        dir.path(),
        Some(serde_json::json!({"unknown":"stock length not supplied"})),
    );
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("a length constraint passed on an unknown length"),
        Err(error) => error,
    };
    assert_eq!(
        fabric_engine::verilog_diagnostics::authoring_error(&error).class,
        "incomplete_facts",
        "{error:#}"
    );
    let error = format!("{error:#}");
    assert!(
        error.contains("cable cable length is explicitly unknown (stock length not supplied)"),
        "{error}"
    );
}

fn constrained_project(script: &str) -> tempfile::TempDir {
    let dir = project();
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    let path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    dir
}

#[test]
fn net_rate_constraint_is_enforced_on_the_native_cable() {
    let dir =
        constrained_project("set_property RT_REQUIRE_RATE_BPS 200000000000 [get_nets {left_end}]");
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("100G physical link accepted a 200G hard requirement"),
        Err(error) => format!("{error:#}"),
    };
    assert!(error.contains("rate") || error.contains("RATE"), "{error}");
    fs::write(
        dir.path().join("constraints.tcl"),
        "set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets {left_end}]",
    )
    .unwrap();
    let result = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert_eq!(
        result.link_configurations()["cable"].rate_bps,
        Some(100000000000)
    );
    assert_eq!(result.constraints().obligations.len(), 1);
}

#[test]
fn shipped_minimal_fabric_builds_native_exact_connectivity() {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/minimal-leaf-spine/design.v");
    let result = crate::phys::build(&source).unwrap();
    assert_eq!(result.fabric.computes.len(), 8);
    assert_eq!(result.fabric.switches.len(), 3);
    assert_eq!(result.fabric.connections.len(), 16);
    let mut pairs = std::collections::BTreeSet::new();
    for cable in &result.fabric.connections {
        let mut ends = [cable.src_path.clone(), cable.dst_path.clone()];
        ends.sort();
        assert!(pairs.insert(ends));
    }
    for host in 0..8 {
        let leaf = if host < 4 { "leaf_a" } else { "leaf_b" };
        let mut pair = [
            format!("hosts[{host}]/server/nic0"),
            format!("{leaf}/p{}", host % 4),
        ];
        pair.sort();
        assert!(pairs.contains(&pair), "missing {pair:?}");
    }
    for leaf in 0..2 {
        for lane in 0..4 {
            let mut pair = [
                format!(
                    "{}/p{}",
                    if leaf == 0 { "leaf_a" } else { "leaf_b" },
                    8 + lane
                ),
                format!("spine/p{}", leaf * 4 + lane),
            ];
            pair.sort();
            assert!(pairs.contains(&pair), "missing {pair:?}");
        }
    }
}

#[test]
fn authored_cables_survive_materialization_with_exact_terminal_membership() {
    let dir = project();
    let model = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert_eq!(
        model.fabric.connectors.len(),
        2,
        "each explicitly modeled cable needs its real two connector records"
    );
    let view = fabric_engine::materialization::materialize(
        &model.fabric,
        fabric_model::MaterializeDefaults::default(),
    )
    .unwrap();
    assert_eq!(view.cables.len(), 1);
    let cable = &view.cables[0];
    assert_eq!(cable.id, "cable");
    assert_eq!(cable.length_m, Some(1.0));
    assert_eq!(cable.strand_count, 2);
    let mut endpoints = view
        .connectors
        .iter()
        .map(|c| c.bind_port.as_deref().unwrap())
        .collect::<Vec<_>>();
    endpoints.sort();
    assert_eq!(endpoints, ["left/nic0", "right/nic0"]);
    assert!(
        view.connectors
            .iter()
            .all(|connector| connector.position.is_none()),
        "missing geometry must remain unknown"
    );
    assert_eq!(view.strands.len(), 2);
}

#[test]
fn cable_strands_cannot_exceed_the_authored_connector_capacity() {
    let dir = project();
    let path = dir.path().join("devices.json");
    let mut specs: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    specs["components"][1]["cable"]["positions"] = serde_json::json!({"literal":12});
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("excessive strands must reject"),
        Err(error) => error,
    };
    assert!(
        format!("{error:#}").contains("connector capacity"),
        "{error:#}"
    );
}

/// RT-ARCH-120 box 3b: a top parameter override that changes no topology still
/// changes the persisted producer payload, through its evidence, and an
/// identical override reproduces the identical payload.
#[test]
fn parameter_override_changes_the_persisted_producer_digest() {
    let dir = project();
    let design = dir.path().join("design.v");
    let source = fs::read_to_string(&design).unwrap();
    assert_eq!(source.matches("module design;").count(), 1);
    fs::write(
        &design,
        source.replace("module design;", "module design #(parameter TAG=1);"),
    )
    .unwrap();
    let manifest_path = dir.path().join("design.json");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    let persisted = |tag: i64| {
        let mut changed = manifest.clone();
        changed["parameters"] = serde_json::json!({ "TAG": tag });
        fs::write(&manifest_path, serde_json::to_vec(&changed).unwrap()).unwrap();
        let compiled = crate::phys::build(&design)
            .unwrap_or_else(|error| panic!("TAG={tag} must compile: {error:#}"));
        let evidence = serde_json::to_value(compiled.evidence()).unwrap();
        let fabric = serde_json::to_value(&compiled.fabric).unwrap();
        (evidence, fabric, compiled.seal.model_id)
    };
    let (one_ev, one_fab, first) = persisted(1);
    let (two_ev, two_fab, second) = persisted(2);
    let (_, _, again) = persisted(1);
    assert_eq!(one_ev["parameters"], serde_json::json!({"TAG":1}));
    assert_eq!(two_ev["parameters"], serde_json::json!({"TAG":2}));
    assert_eq!(one_fab, two_fab, "the override changes no topology");
    assert_ne!(
        first, second,
        "the override must change the producer digest"
    );
    assert_eq!(first, again, "an identical override reproduces the digest");
}
