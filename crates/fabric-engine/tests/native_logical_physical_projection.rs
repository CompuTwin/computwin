#![cfg(feature = "verilog")]
//! Logical incidence is not a missing physical cable realization.
use fabric_engine::model_store::{physical, MODEL_FILE};
use fabric_engine::physical_routes::diagnose_physical_routes;
use fabric_model::optical::ConstraintMode;
use std::{path::Path, sync::Arc};

#[test]
fn exact_logical_nvlink_coverage_needs_no_connectors_but_cannot_hide_physical_obligations() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let fabric = crate::phys::build(&root.join("examples/designs/nvl72-gb200/design.v"))
        .unwrap()
        .fabric;
    assert!(fabric.connections.is_empty());
    assert!(fabric.connectors.is_empty());
    diagnose_physical_routes(Arc::new(fabric.clone())).expect(
        "validated logical incidence with unknown realization has no physical connector obligation",
    );

    let mut missing = fabric.clone();
    missing
        .internal_topology
        .as_mut()
        .unwrap()
        .logical_links
        .remove(0);
    let error = diagnose_physical_routes(Arc::new(missing)).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("has no exact physical connector"),
        "{error}"
    );

    let mut invalid = fabric.clone();
    invalid
        .internal_topology
        .as_mut()
        .unwrap()
        .logical_links
        .get_mut(0)
        .unwrap()
        .to_port = "missing/port".into();
    let error = diagnose_physical_routes(Arc::new(invalid)).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("logical internal link references unknown boundary port"),
        "{error}"
    );

    let mut physical_fabric =
        crate::phys::build(&root.join("tests/fixtures/verilog/direct/design.v"))
            .unwrap()
            .fabric;
    let mut mixed = fabric.clone();
    let link = &mixed
        .internal_topology
        .as_ref()
        .unwrap()
        .logical_links
        .get(0)
        .unwrap();
    physical_fabric.connectors[0].bind_port = Some(link.from_port.to_string());
    physical_fabric.connectors[1].bind_port = Some(link.to_port.to_string());
    mixed.connectors = physical_fabric.connectors;

    let mut topology_and_physical_faults = mixed.clone();
    topology_and_physical_faults
        .internal_topology
        .as_mut()
        .unwrap()
        .instances[0]
        .template
        .clear();
    let error = diagnose_physical_routes(Arc::new(topology_and_physical_faults)).unwrap_err();
    assert!(
        error.to_string().contains("empty template provenance"),
        "topology validation must still precede physical conflicts: {error}"
    );

    let mut projection_and_physical_faults = mixed.clone();
    let switch = projection_and_physical_faults
        .switches
        .iter_mut()
        .chain(
            projection_and_physical_faults
                .groups
                .iter_mut()
                .flat_map(|group| &mut group.switches),
        )
        .find(|switch| switch.tier == "nvlink")
        .expect("fixture has native NVLink switch exports");
    switch.ports.push(fabric_model::PortDef {
        index: switch.num_ports,
        path: format!("{}/unbound-nvlink-terminal", switch.path),
        direction: fabric_model::PortDirection::Fabric,
    });
    switch.num_ports += 1;
    projection_and_physical_faults
        .validate_internal_topology()
        .unwrap();
    assert_eq!(
        projection_and_physical_faults
            .nvlink_projection()
            .unwrap_err(),
        "NVLink boundary has missing chip ownership bindings"
    );
    let error = diagnose_physical_routes(Arc::new(projection_and_physical_faults)).unwrap_err();
    assert!(
        error.to_string().contains("logical-only NVLink terminal"),
        "physical conflicts must still precede projection-specific faults: {error}"
    );

    let error = diagnose_physical_routes(Arc::new(mixed)).unwrap_err();
    assert!(
        error.to_string().contains("logical-only NVLink terminal"),
        "{error}"
    );

    let mut connection_overlap = fabric.clone();
    let link = &connection_overlap
        .internal_topology
        .as_ref()
        .unwrap()
        .logical_links
        .get(0)
        .unwrap();
    let mut connection = physical_fabric.connections.remove(0);
    connection.src_path = link.from_port.to_string();
    connection.dst_path = link.to_port.to_string();
    connection_overlap.connections.push(connection);
    let error = diagnose_physical_routes(Arc::new(connection_overlap)).unwrap_err();
    assert!(
        error.to_string().contains("logical-only NVLink terminal"),
        "{error}"
    );

    let mut untyped = fabric;
    untyped.internal_topology = None;
    diagnose_physical_routes(Arc::new(untyped))
        .expect_err("absence of topology is not an exemption for physical connector coverage");
}

/// Vendor-required NVLink terminals persist as exact coverage obligations, so
/// FabricDef-only consumers stay fail-closed and the set itself cannot be
/// narrowed where bound specifications and source seals are available.
#[test]
fn required_nvlink_coverage_obligations_are_persisted_exact_and_unforgeable() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let entry = root.join("examples/designs/nvl72-gb200/design.v");
    let model = crate::phys::build(&entry).unwrap();
    let topology = model.fabric.internal_topology.as_ref().unwrap();
    // Every GPU and ASIC terminal of the complete illustrative rack is required.
    assert_eq!(topology.required_nvlink_ports.len(), 2 * 1296);
    for link in &topology.logical_links {
        assert!(topology
            .required_nvlink_ports
            .contains(link.from_port.as_cow().as_ref()));
        assert!(topology
            .required_nvlink_ports
            .contains(link.to_port.as_cow().as_ref()));
    }
    model
        .fabric
        .nvlink_projection()
        .expect("intact native fabric is admitted");

    // FabricDef-only projection rejects a listed port that lost coverage.
    let mut uncovered = model.fabric.clone();
    uncovered
        .internal_topology
        .as_mut()
        .unwrap()
        .logical_links
        .remove(0);
    let error = uncovered.nvlink_projection().unwrap_err();
    assert!(
        format!("{error:#}").contains("has no exact physical connector"),
        "{error:#}"
    );

    // A forged obligation naming an unknown port is rejected without components.
    let mut forged = model.fabric.clone();
    forged
        .internal_topology
        .as_mut()
        .unwrap()
        .required_nvlink_ports
        .insert("missing/port".into());
    let error = forged.nvlink_projection().unwrap_err();
    assert!(
        format!("{error:#}").contains("unknown boundary port"),
        "{error:#}"
    );

    // Emptying the persisted required_nvlink_ports table in model.sqlite breaks
    // seal verification without resealing and fails source-anchored rebuild_matching
    // even when resealed.
    let copy = model.clone_archive();
    {
        let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        db.execute(
            "DELETE FROM physical_fact WHERE collection = 'internal_topology.required_nvlink_ports'",
            [],
        )
        .unwrap();
    }
    let unsealed_err = match physical::open_archive(copy.path()) {
        Ok(_) => panic!("unsealed mutation must not open"),
        Err(err) => format!("{err:#}"),
    };
    assert!(
        unsealed_err.contains("system model integrity mismatch"),
        "{unsealed_err}"
    );
    let forged_seal = crate::phys::reseal(copy.path());
    let rebuild_out = tempfile::tempdir().unwrap();
    let error = physical::rebuild_matching_with(
        &entry,
        rebuild_out.path(),
        ConstraintMode::Strict,
        &forged_seal,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
    .unwrap_err();
    assert!(
        format!("{error:#}").contains("the model was not built from these sources"),
        "{error:#}"
    );
}

#[test]
fn saved_model_reuse_keeps_service_checks_and_fresh_topology_validation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let entry = root.join("examples/designs/nvl72-gb200/design.v");
    let compiled = crate::phys::build(&entry).unwrap();
    compiled.assert_round_trip();
    compiled.fabric.validate_internal_topology().unwrap();
    let svc_entry = root.join("examples/designs/c-layout-machine/design.v");
    let svc_compiled = crate::phys::build(&svc_entry).unwrap();
    let services = svc_compiled
        .stored
        .graph
        .rows("term_fact")
        .iter()
        .find_map(|row| {
            (row[1] == fabric_engine::term_graph::Val::text("service_bindings")).then(|| match &row
                [2]
            {
                fabric_engine::term_graph::Val::Text(s) => {
                    serde_json::from_str::<serde_json::Value>(s).unwrap()
                }
                _ => unreachable!(),
            })
        })
        .expect("c-layout-machine exposes service_bindings term fact");
    assert!(services["parameters"].is_object());

    // Tampering service_bindings in definition_assessment with an unknown key fails decoding,
    // and coherent tampering fails source-anchored rebuild_matching.
    let copy = svc_compiled.clone_archive();
    {
        let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        let changed = db
            .execute(
                "UPDATE definition_assessment SET result = json_set(result, '$.zz_unknown', 1) WHERE name = 'service_bindings'",
                [],
            )
            .unwrap();
        assert!(changed > 0);
    }
    assert!(physical::open_archive(copy.path()).is_err());
    let forged_seal = crate::phys::reseal(copy.path());
    assert!(crate::phys::reopen_archive(copy.path()).is_err());
    let rebuild_out = tempfile::tempdir().unwrap();
    assert!(physical::rebuild_matching_with(
        &svc_entry,
        rebuild_out.path(),
        ConstraintMode::Strict,
        &forged_seal,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
    .is_err());

    let mut broken_topology = compiled.fabric.clone();
    broken_topology
        .internal_topology
        .as_mut()
        .unwrap()
        .instances[0]
        .template
        .clear();
    let topo_error = broken_topology.validate_internal_topology().unwrap_err();
    assert!(
        topo_error.contains("empty template provenance"),
        "{topo_error}"
    );
    let route_error = format!(
        "{:#}",
        diagnose_physical_routes(Arc::new(broken_topology)).unwrap_err()
    );
    assert!(
        route_error.contains("empty template provenance"),
        "{route_error}"
    );
}
