//! RT-ARCH-079 box 7: exact physical-route diagnostics are deterministic.
//!
//! Every single-defect case derived from a valid panel-routed native design
//! (`tests/fixtures/verilog/panel-racks`: four chains of switch port, patch, panel, trunk, panel,
//! patch, compute NIC) must yield the same typed diagnostic (reason, connection, connector, panel
//! and lane) and the same rendered text across two runs and across
//! permutations of connector, cable and panel input order.

use std::sync::Arc;

use fabric_engine::physical_routes::{
    diagnose_physical_route_for_connection, diagnose_physical_routes, PhysicalCableRole,
    PhysicalRouteError, PhysicalRouteSegment,
};
use fabric_model::{CableMedium, FabricDef};

/// The native panel-rack fixture, built from its source. Every logical connection is a
/// patch, trunk, patch route over two passive panels, so every case below starts from a design the
/// diagnostics accept.
fn valid_fabric() -> FabricDef {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/panel-racks/design.v");
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &path,
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap_or_else(|error| panic!("panel-racks must compile: {error:#}"));
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap()
}

fn through_panel_connection(fabric: &FabricDef) -> usize {
    let index = diagnose_physical_routes(Arc::new(fabric.clone())).expect("valid base");
    (0..fabric.connections.len())
        .find(|&ordinal| {
            diagnose_physical_route_for_connection(&index, ordinal)
                .expect("trace")
                .into_route_for_diagnostic_rendering()
                .segments
                .iter()
                .any(|segment| {
                    matches!(
                        segment,
                        PhysicalRouteSegment::Cable {
                            role: PhysicalCableRole::Trunk,
                            ..
                        }
                    )
                })
        })
        .expect("a through-panel connection")
}

/// Single-defect corpus. Each case names the defect it plants.
fn malformed_corpus() -> Vec<(&'static str, FabricDef)> {
    let base = valid_fabric();
    let routed = through_panel_connection(&base);
    let mut cases = Vec::new();

    let mut orphan = base.clone();
    orphan.connections.remove(routed);
    cases.push(("orphan cable", orphan));

    let mut duplicate = base.clone();
    let copy = duplicate.connectors[0].clone();
    duplicate.connectors.push(copy);
    cases.push(("duplicate connector id", duplicate));

    let mut strands = base.clone();
    strands.connections[routed].positions += 2;
    cases.push(("strand mismatch", strands));

    let mut medium = base.clone();
    medium.connections[routed].medium = CableMedium::Copper;
    cases.push(("medium mismatch", medium));

    let mut endpoint = base.clone();
    let other = (0..endpoint.connections.len())
        .find(|&ordinal| {
            ordinal != routed
                && endpoint.connections[ordinal].dst_path != endpoint.connections[routed].dst_path
        })
        .expect("a second connection");
    let swapped = endpoint.connections[other].dst_path.clone();
    endpoint.connections[routed].dst_path = swapped;
    cases.push(("unexpected endpoint", endpoint));

    let mut mate_group = base.clone();
    let mut third = mate_group
        .connectors
        .iter()
        .find(|connector| connector.mate_key.is_some())
        .expect("a mated connector")
        .clone();
    third.id =
        fabric_model::connector_id::ConnectorId::direct_for_pair("rt079-extra-a", "rt079-extra-b");
    third.bind_port = None;
    mate_group.connectors.push(third);
    cases.push(("non-pair mate group", mate_group));

    cases
}

fn diagnose(fabric: &FabricDef) -> PhysicalRouteError {
    match diagnose_physical_routes(Arc::new(fabric.clone())) {
        Ok(_) => panic!("malformed fabric was accepted"),
        Err(error) => error,
    }
}

fn permutations(fabric: &FabricDef) -> Vec<(&'static str, FabricDef)> {
    let mut reversed = fabric.clone();
    reversed.connectors.reverse();
    reversed.connections.reverse();
    reversed.panels.reverse();

    let mut rotated = fabric.clone();
    let connectors = rotated.connectors.len();
    rotated.connectors.rotate_left(connectors / 3);
    let connections = rotated.connections.len();
    rotated.connections.rotate_left(connections / 2);

    let mut connectors_only = fabric.clone();
    connectors_only.connectors.reverse();

    vec![
        ("reversed", reversed),
        ("rotated", rotated),
        ("connectors reversed", connectors_only),
    ]
}

/// The full typed diagnostic (reason, connection paths, connector, panel,
/// lane) and its rendered text. No field is an input ordinal.
fn observed(error: &PhysicalRouteError) -> (String, String) {
    (format!("{error:?}"), error.to_string())
}

#[test]
fn malformed_corpus_diagnostics_are_byte_identical_across_two_runs_and_input_orders() {
    assert!(
        diagnose_physical_routes(Arc::new(valid_fabric())).is_ok(),
        "the base fabric must be valid"
    );
    let mut mismatches = Vec::new();
    for (case, fabric) in malformed_corpus() {
        let first = observed(&diagnose(&fabric));
        let second = observed(&diagnose(&fabric));
        assert_eq!(first, second, "{case}: two runs differ");
        for (order, permuted) in permutations(&fabric) {
            let permuted = observed(&diagnose(&permuted));
            if permuted != first {
                mismatches.push(format!(
                    "{case} / {order}:\n  base:     {}\n  permuted: {}",
                    first.1, permuted.1
                ));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "diagnostics depend on input order:\n{}",
        mismatches.join("\n")
    );
}
