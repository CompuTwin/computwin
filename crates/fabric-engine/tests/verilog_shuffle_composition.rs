#![cfg(feature = "verilog")]

use crate::phys::{self, PhysicalTestBuild};
use fabric_engine::model_store::FlatView;
use fabric_model::{schema::WiringPattern, FabricDef};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const CYCLE: [usize; 3] = [1, 2, 0];

#[derive(Clone, Copy)]
struct RouteOracle {
    forward: [usize; 3],
    reverse: [usize; 3],
    trunk: [usize; 3],
    patch_b: [usize; 3],
}

fn project(
    first: Value,
    second: Value,
    reuse_part: bool,
    opposite_second: bool,
    forward: [usize; 3],
) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/panels");
    for file in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(source.join(file), directory.path().join(file)).unwrap();
    }

    let specifications = directory.path().join("devices.json");
    let mut specs: Value =
        serde_json::from_slice(&std::fs::read(&specifications).unwrap()).unwrap();
    specs["components"][2]["panel"]["wiring"] = first;
    specs["components"][4]["panel"]["wiring"] = second;
    if reuse_part {
        specs["components"][2]["part_number"] = json!("FIXED-CYCLE-PANEL");
    }
    std::fs::write(&specifications, serde_json::to_vec(&specs).unwrap()).unwrap();

    let hdl = directory.path().join("design.v");
    let mut text = std::fs::read_to_string(&hdl).unwrap();
    if reuse_part {
        text = replace_once(&text, "panel_plain panel_b", "panel panel_b");
    }
    if opposite_second {
        text = replace_once(
            &text,
            "panel panel_b(.front(bf),.back(bb));",
            "panel panel_b(.front(bb),.back(bf));",
        );
    }
    std::fs::write(hdl, text).unwrap();
    directory
}

fn replace_once(source: &str, from: &str, to: &str) -> String {
    assert_eq!(
        source.matches(from).count(),
        1,
        "fixture edit must be exact"
    );
    source.replacen(from, to, 1)
}

fn compile(directory: &tempfile::TempDir) -> PhysicalTestBuild {
    phys::build(&directory.path().join("design.v")).unwrap()
}

fn endpoints(a: String, b: String) -> BTreeSet<String> {
    [a, b].into_iter().collect()
}

fn expected_routes(oracle: RouteOracle) -> BTreeMap<BTreeSet<String>, BTreeSet<String>> {
    (0..3)
        .map(|left| {
            (
                endpoints(
                    format!("rack/pairs[{left}]/left/nic0"),
                    format!("rack/pairs[{}]/right/nic0", oracle.forward[left]),
                ),
                [
                    format!("rack/pairs[{left}]/patch_a"),
                    format!("rack/pairs[{}]/trunk", oracle.trunk[left]),
                    format!("rack/pairs[{}]/patch_b", oracle.patch_b[left]),
                ]
                .into_iter()
                .collect(),
            )
        })
        .collect()
}

/// RT-ARCH-180 (review 2026-10-19): compare routes as an exact multiset.
///
/// Each connection is keyed by its unordered endpoint pair, but the key must
/// occur exactly once and every route must carry exactly three segment owners
/// with no repeats, so a duplicated connection or a repeated segment cannot
/// collapse into a set and pass.
fn route_mismatches(fabric: &FabricDef, oracle: RouteOracle) -> Vec<String> {
    let mut mismatches = Vec::new();
    if fabric.connections.len() != 3 {
        mismatches.push(format!(
            "expected exactly 3 connections, found {}",
            fabric.connections.len()
        ));
    }
    let mut actual: BTreeMap<BTreeSet<String>, Vec<Vec<String>>> = BTreeMap::new();
    for connection in &fabric.connections {
        let mut segments = connection.segment_cable_ids.clone();
        if segments.len() != 3 {
            mismatches.push(format!(
                "{} -> {} carries {} segment owners, expected exactly 3: {segments:?}",
                connection.src_path,
                connection.dst_path,
                segments.len()
            ));
        }
        segments.sort();
        actual
            .entry(endpoints(
                connection.src_path.clone(),
                connection.dst_path.clone(),
            ))
            .or_default()
            .push(segments);
    }
    for (pair, routes) in &actual {
        if routes.len() != 1 {
            mismatches.push(format!(
                "endpoint pair {pair:?} occurs {} times, expected exactly once",
                routes.len()
            ));
        }
    }
    let expected: BTreeMap<BTreeSet<String>, Vec<Vec<String>>> = expected_routes(oracle)
        .into_iter()
        .map(|(pair, segments)| (pair, vec![segments.into_iter().collect()]))
        .collect();
    if actual != expected {
        mismatches.push(format!(
            "exact endpoints and segment owners: actual {actual:#?} expected {expected:#?}"
        ));
    }

    for right in 0..3 {
        let inverse = endpoints(
            format!("rack/pairs[{right}]/right/nic0"),
            format!("rack/pairs[{}]/left/nic0", oracle.reverse[right]),
        );
        if !actual.contains_key(&inverse) {
            mismatches.push(format!(
                "reverse traversal {right} must use the hand-enumerated inverse"
            ));
        }
    }
    mismatches
}

fn exact_routes(fabric: &FabricDef, oracle: RouteOracle) {
    let mismatches = route_mismatches(fabric, oracle);
    assert!(mismatches.is_empty(), "{mismatches:#?}");
}

fn exact_materialized_cables(fabric: &FabricDef) {
    let view = fabric_engine::materialization::materialize(fabric, Default::default()).unwrap();
    let unmet = fabric_trust::validate_materialized(fabric, &view);
    assert!(unmet.is_empty(), "materialized trust failures: {unmet:?}");

    let actual: BTreeMap<_, _> = view
        .cables
        .iter()
        .map(|cable| {
            (
                cable.id.clone(),
                endpoints(cable.connector_a.to_string(), cable.connector_b.to_string()),
            )
        })
        .collect();
    let expected: BTreeMap<_, _> = (0..3)
        .flat_map(|index| {
            ["patch_a", "trunk", "patch_b"].map(move |cable| {
                let id = format!("rack/pairs[{index}]/{cable}");
                (id.clone(), endpoints(format!("{id}/a"), format!("{id}/b")))
            })
        })
        .collect();
    assert_eq!(actual, expected, "all authored physical cable endpoints");
}

fn exact_panel_wiring(fabric: &FabricDef, first: &Value, second: &Value) {
    let panels: BTreeMap<_, _> = fabric
        .panels
        .iter()
        .map(|panel| (panel.id.as_str(), panel))
        .collect();
    assert_eq!(
        panels.keys().copied().collect::<Vec<_>>(),
        ["rack/panel_a", "rack/panel_b"]
    );
    for (id, expected) in [("rack/panel_a", first), ("rack/panel_b", second)] {
        let panel = panels[id];
        assert_eq!(
            serde_json::to_value(panel.wiring.as_ref().unwrap()).unwrap(),
            *expected,
            "{id} internal front-to-back mapping"
        );
        assert_eq!(
            panel.front_ports.as_ref().unwrap(),
            &(0..3).map(|i| format!("{id}/f{i}")).collect::<Vec<_>>()
        );
        assert_eq!(
            panel.back_ports.as_ref().unwrap(),
            &(0..3).map(|i| format!("{id}/b{i}")).collect::<Vec<_>>()
        );
    }
}

fn exact_bindings(fabric: &FabricDef, opposite_second: bool) {
    for index in 0..3 {
        let expected = [
            ("patch_a", "a", format!("rack/pairs[{index}]/left/nic0")),
            ("patch_a", "b", format!("rack/panel_a/f{index}")),
            ("trunk", "a", format!("rack/panel_a/b{index}")),
            (
                "trunk",
                "b",
                format!(
                    "rack/panel_b/{}{}",
                    if opposite_second { "b" } else { "f" },
                    index
                ),
            ),
            (
                "patch_b",
                "a",
                format!(
                    "rack/panel_b/{}{}",
                    if opposite_second { "f" } else { "b" },
                    index
                ),
            ),
            ("patch_b", "b", format!("rack/pairs[{index}]/right/nic0")),
        ];
        for (cable, terminal, endpoint) in expected {
            let id = format!("rack/pairs[{index}]/{cable}/{terminal}");
            let connector = fabric
                .connectors
                .iter()
                .find(|connector| connector.id.to_string() == id)
                .unwrap();
            assert_eq!(
                connector.bind_port.as_deref(),
                Some(endpoint.as_str()),
                "{id}"
            );
        }
    }
}

fn fixed_part_identity(compiled: &PhysicalTestBuild) {
    let first = &compiled.components["rack/panel_a"];
    let second = &compiled.components["rack/panel_b"];
    assert_eq!(first.specification, second.specification);
    assert_eq!(first.specification.id, "fixture.panel.v1");
    assert_eq!(first.specification.revision, "1");
    assert_eq!(
        first.specification.part_number.as_deref(),
        Some("FIXED-CYCLE-PANEL")
    );
    for id in ["rack/panel_a", "rack/panel_b"] {
        let panel = compiled
            .fabric
            .panels
            .iter()
            .find(|panel| panel.id == id)
            .unwrap();
        assert_eq!(
            panel.part.as_ref().unwrap().part_number,
            "FIXED-CYCLE-PANEL"
        );
    }
}

fn fixed_part_persistence(flat: &FlatView) {
    let first = &flat.components["rack/panel_a"];
    let second = &flat.components["rack/panel_b"];
    assert_eq!(
        first, second,
        "both instances must reference one immutable binding"
    );
    assert_eq!(
        flat.component_bindings[first]["specification_id"],
        json!("fixture.panel.v1")
    );
    assert_eq!(
        flat.component_specifications["fixture.panel.v1"]["revision"],
        json!("1")
    );
    assert_eq!(
        flat.component_specifications["fixture.panel.v1"]["part_number"],
        json!("FIXED-CYCLE-PANEL")
    );
    for id in ["rack/panel_a", "rack/panel_b"] {
        let panel = flat
            .fabric
            .panels
            .iter()
            .find(|panel| panel.id == id)
            .unwrap();
        assert_eq!(
            panel.part.as_ref().unwrap().part_number,
            "FIXED-CYCLE-PANEL"
        );
    }
}

fn run_case(
    first: Value,
    second: Value,
    reuse_part: bool,
    opposite_second: bool,
    oracle: RouteOracle,
) {
    let directory = project(
        first.clone(),
        second.clone(),
        reuse_part,
        opposite_second,
        oracle.forward,
    );
    let compiled = compile(&directory);
    exact_panel_wiring(&compiled.fabric, &first, &second);
    exact_bindings(&compiled.fabric, opposite_second);
    exact_routes(&compiled.fabric, oracle);
    exact_materialized_cables(&compiled.fabric);
    if reuse_part {
        fixed_part_identity(&compiled);
    }

    let source_root = directory.path().to_owned();
    drop(directory);
    assert!(
        !source_root.exists(),
        "temporary native sources must be gone"
    );
    let (_stored, restored) = compiled.reopen().expect("source-free reopen");
    assert_eq!(
        serde_json::to_value(&restored.fabric).unwrap(),
        serde_json::to_value(&compiled.fabric).unwrap(),
        "source-free reopen is lossless"
    );
    exact_panel_wiring(&restored.fabric, &first, &second);
    exact_bindings(&restored.fabric, opposite_second);
    exact_routes(&restored.fabric, oracle);
    exact_materialized_cables(&restored.fabric);
    if reuse_part {
        fixed_part_persistence(&restored);
    }
}

#[test]
fn identity_reverse_and_cycle_have_exact_forward_and_inverse_routes() {
    for (first, oracle) in [
        (
            json!("straight_through"),
            RouteOracle {
                forward: [0, 1, 2],
                reverse: [0, 1, 2],
                trunk: [0, 1, 2],
                patch_b: [0, 1, 2],
            },
        ),
        (
            json!("reverse"),
            RouteOracle {
                forward: [2, 1, 0],
                reverse: [2, 1, 0],
                trunk: [2, 1, 0],
                patch_b: [2, 1, 0],
            },
        ),
        (
            json!({"type":"shuffle","mapping":CYCLE}),
            RouteOracle {
                forward: [1, 2, 0],
                reverse: [2, 0, 1],
                trunk: [1, 2, 0],
                patch_b: [1, 2, 0],
            },
        ),
    ] {
        run_case(first, json!("straight_through"), false, false, oracle);
    }
}

#[test]
fn noncommuting_panels_pin_composition_order_and_oracle_sensitivity() {
    let oracle = RouteOracle {
        forward: [0, 2, 1], // cycle first, then swap: swap[cycle[i]]
        reverse: [0, 2, 1],
        trunk: [1, 2, 0],
        patch_b: [0, 2, 1],
    };
    let exact = expected_routes(oracle);
    for (mutation, wrong) in [
        (
            "reversed composition: cycle[swap[i]]",
            RouteOracle {
                forward: [2, 1, 0],
                reverse: [2, 1, 0],
                trunk: [1, 2, 0],
                patch_b: [2, 1, 0],
            },
        ),
        (
            "second application omitted",
            RouteOracle {
                forward: [1, 2, 0],
                reverse: [2, 0, 1],
                trunk: [1, 2, 0],
                patch_b: [1, 2, 0],
            },
        ),
        (
            "cycle applied twice",
            RouteOracle {
                forward: [2, 0, 1],
                reverse: [1, 2, 0],
                trunk: [1, 2, 0],
                patch_b: [2, 0, 1],
            },
        ),
    ] {
        assert_ne!(exact, expected_routes(wrong), "oracle missed {mutation}");
    }

    run_case(
        json!({"type":"shuffle","mapping":CYCLE}),
        json!({"type":"shuffle","mapping":[1,0,2]}),
        false,
        false,
        oracle,
    );
}

#[test]
fn reused_fixed_cycle_part_is_instance_local_and_orientation_sensitive() {
    let cycle = json!({"type":"shuffle","mapping":CYCLE});
    run_case(
        cycle.clone(),
        cycle.clone(),
        true,
        false,
        RouteOracle {
            forward: [2, 0, 1],
            reverse: [1, 2, 0],
            trunk: [1, 2, 0],
            patch_b: [2, 0, 1],
        },
    );
    run_case(
        cycle.clone(),
        cycle,
        true,
        true,
        RouteOracle {
            forward: [0, 1, 2],
            reverse: [0, 1, 2],
            trunk: [1, 2, 0],
            patch_b: [0, 1, 2],
        },
    );
}

#[test]
fn wiring_json_used_by_the_oracle_matches_the_public_schema() {
    for value in [
        json!("straight_through"),
        json!("reverse"),
        json!({"type":"shuffle","mapping":CYCLE}),
    ] {
        let wiring: WiringPattern = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(wiring).unwrap(), value);
    }
}

#[test]
fn route_oracle_rejects_duplicated_connection_and_repeated_segment() {
    let oracle = RouteOracle {
        forward: [0, 1, 2],
        reverse: [0, 1, 2],
        trunk: [0, 1, 2],
        patch_b: [0, 1, 2],
    };
    let directory = project(
        json!("straight_through"),
        json!("straight_through"),
        false,
        false,
        oracle.forward,
    );
    let compiled = compile(&directory);
    assert!(
        route_mismatches(&compiled.fabric, oracle).is_empty(),
        "unmutated control must match the oracle"
    );

    // Negative control 1: a duplicated connection keeps the same set of
    // endpoint pairs and segment owners, so a set-keyed oracle collapses it.
    let mut duplicated = compiled.fabric.clone();
    duplicated
        .connections
        .push(duplicated.connections[0].clone());
    // The pre-2026-10-19 set-keyed projection could not see the duplicate.
    let legacy_projection: BTreeMap<_, _> = duplicated
        .connections
        .iter()
        .map(|connection| {
            (
                endpoints(connection.src_path.clone(), connection.dst_path.clone()),
                connection
                    .segment_cable_ids
                    .iter()
                    .cloned()
                    .collect::<BTreeSet<_>>(),
            )
        })
        .collect();
    assert_eq!(
        legacy_projection,
        expected_routes(oracle),
        "baseline: the set-keyed oracle collapses a duplicated connection"
    );
    let mismatches = route_mismatches(&duplicated, oracle);
    assert!(
        mismatches
            .iter()
            .any(|message| message.contains("expected exactly 3 connections, found 4")),
        "{mismatches:#?}"
    );
    assert!(
        mismatches
            .iter()
            .any(|message| message.contains("occurs 2 times, expected exactly once")),
        "{mismatches:#?}"
    );

    // Negative control 2: a repeated segment owner on one route has the same
    // segment set but the wrong multiplicity.
    let mut repeated = compiled.fabric.clone();
    let first = repeated.connections[0].segment_cable_ids[0].clone();
    repeated.connections[0].segment_cable_ids.push(first);
    let mismatches = route_mismatches(&repeated, oracle);
    assert!(
        mismatches
            .iter()
            .any(|message| message.contains("carries 4 segment owners, expected exactly 3")),
        "{mismatches:#?}"
    );
}
