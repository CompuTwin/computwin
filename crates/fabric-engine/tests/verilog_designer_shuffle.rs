#![cfg(feature = "verilog")]

use crate::phys::PhysicalTestBuild;
use fabric_verilog::specification::ComponentKind;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn copied_project() -> tempfile::TempDir {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let copy = tempfile::tempdir().unwrap();
    // Copy the complete declared build closure. Admission hashes the generator
    // and lock bytes but never executes Python.
    for name in [
        "examples/designs/designer-shuffle/design.v",
        "examples/designs/designer-shuffle/design.json",
        "examples/designs/designer-shuffle/generation.lock.json",
        "examples/designs/designer-shuffle/mapping.json",
        "examples/designs/designer-shuffle/mapping.py",
        "scripts/generate_shuffle_parts.py",
        "libraries/devices/designer_shuffle_parts.v",
        "libraries/devices/designer_shuffle_support.v",
        "specifications/configured/designer-shuffle-parts.json",
        "specifications/configured/designer-shuffle-support.json",
    ] {
        let target = copy.path().join(name);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(root.join(name), target).unwrap();
    }
    copy
}

fn pair(a: String, b: String) -> BTreeSet<String> {
    [a, b].into_iter().collect()
}

fn exact_oracle(
    fabric: &fabric_model::FabricDef,
    components: &crate::phys::BoundMap,
    specs: &BTreeMap<String, Value>,
) {
    let actual: BTreeMap<_, _> = fabric
        .connections
        .iter()
        .map(|c| {
            (
                pair(c.src_path.clone(), c.dst_path.clone()),
                c.segment_cable_ids.iter().cloned().collect::<BTreeSet<_>>(),
            )
        })
        .collect();
    let mut expected = BTreeMap::new();
    // Two copies of fixed P=[1,2,0] yield P²=[2,0,1]. These
    // endpoints and the middle/final segment owners are hand-enumerated.
    for (left, middle, right) in [(0, 1, 2), (1, 2, 0), (2, 0, 1)] {
        expected.insert(
            pair(
                format!("rack/pairs[{left}]/left/panel"),
                format!("rack/pairs[{right}]/right/panel"),
            ),
            [
                format!("rack/pairs[{left}]/patch_in"),
                format!("rack/pairs[{middle}]/trunk"),
                format!("rack/pairs[{right}]/patch_out"),
            ]
            .into_iter()
            .collect(),
        );
    }
    for instance in 0..2 {
        for (lane, host) in [(0, 1), (1, 2), (2, 0), (3, 3)] {
            expected.insert(
                pair(
                    format!("rack/groups[{instance}]/leaf/l{lane}"),
                    format!("rack/groups[{instance}]/hosts[{host}]/server/nic0"),
                ),
                [format!("rack/groups[{instance}]/harness")]
                    .into_iter()
                    .collect(),
            );
        }
    }
    for index in 0..3 {
        for side in ["left", "right"] {
            expected.insert(
                pair(
                    format!("rack/pairs[{index}]/{side}/backbone"),
                    format!("rack/{side}_fabric/p{index}"),
                ),
                [format!("rack/pairs[{index}]/{side}_backbone")]
                    .into_iter()
                    .collect(),
            );
        }
    }
    for (group, side) in [(0, "left"), (1, "right")] {
        expected.insert(
            pair(
                format!("rack/groups[{group}]/leaf/uplink"),
                format!("rack/{side}_fabric/p3"),
            ),
            [format!("rack/{side}_leaf_uplink")].into_iter().collect(),
        );
    }
    assert_eq!(fabric.connections.len(), 19);
    assert_eq!(
        actual, expected,
        "exact endpoint/segment relation, no cross-instance leakage"
    );
    // RT-ARCH-188: the owner sets above cannot see segment order or a repeated
    // owner. Each composed panel path is exactly patch_in, middle trunk,
    // patch_out read from its left panel, and every other connection has
    // exactly one owning segment.
    for connection in &fabric.connections {
        let path = |connection_end: &str| {
            [(0, 1, 2), (1, 2, 0), (2, 0, 1)]
                .into_iter()
                .find(|(left, _, right)| {
                    connection_end == format!("rack/pairs[{left}]/left/panel")
                        || connection_end == format!("rack/pairs[{right}]/right/panel")
                })
        };
        match (path(&connection.src_path), path(&connection.dst_path)) {
            (Some(triple), Some(other)) => {
                assert_eq!(triple, other, "{connection:?}");
                let (left, middle, right) = triple;
                let mut ordered = vec![
                    format!("rack/pairs[{left}]/patch_in"),
                    format!("rack/pairs[{middle}]/trunk"),
                    format!("rack/pairs[{right}]/patch_out"),
                ];
                if connection.src_path.ends_with("/right/panel") {
                    ordered.reverse();
                }
                assert_eq!(connection.segment_cable_ids, ordered, "{connection:?}");
            }
            (None, None) => assert_eq!(connection.segment_cable_ids.len(), 1, "{connection:?}"),
            _ => panic!("panel path with one unexpected endpoint: {connection:?}"),
        }
    }
    for paths in [
        ["rack/panel_a", "rack/panel_b"],
        ["rack/groups[0]/harness", "rack/groups[1]/harness"],
    ] {
        let a = &components[paths[0]].specification;
        let b = &components[paths[1]].specification;
        assert_eq!(a, b, "instances reuse one complete fixed part");
        assert_eq!(a.revision, "1");
    }
    let computers: Vec<_> = components
        .iter()
        .filter(|(_, component)| component.specification.kind == ComponentKind::Computer)
        .map(|(path, _)| path.as_str())
        .collect();
    assert_eq!(computers.len(), 8);
    assert!(computers
        .iter()
        .all(|path| path.starts_with("rack/groups[") && path.contains("/hosts[")));
    let switch_spec_counts = components
        .values()
        .filter(|component| component.specification.kind == ComponentKind::Switch)
        .fold(BTreeMap::<_, usize>::new(), |mut counts, component| {
            *counts
                .entry(component.specification.id.as_str())
                .or_default() += 1;
            counts
        });
    assert_eq!(
        switch_spec_counts,
        BTreeMap::from([
            ("configured.designer-shuffle-backbone.v1", 2),
            ("configured.designer-shuffle-edge.v1", 6),
            ("configured.designer-shuffle-leaf.v1", 2),
        ])
    );
    assert_eq!(
        specs["configured.designer-shuffle-panel.v1"]["panel"]["wiring"],
        json!({"type":"shuffle", "mapping":[1,2,0]})
    );
    let harness = &specs["configured.designer-shuffle-harness.v1"];
    assert_eq!(harness["revision"], "1");
    assert_eq!(harness["part_number"], "CONFIGURED-MPO8-LC4-CYCLE");
    let exact_strands: Vec<Value> = [
        (0, "b1", 0),
        (1, "b2", 0),
        (2, "b0", 0),
        (3, "b3", 0),
        (4, "b1", 1),
        (5, "b2", 1),
        (6, "b0", 1),
        (7, "b3", 1),
    ]
    .into_iter()
    .map(|(position, branch, branch_position)| {
        json!({
            "a":{"terminal":"a", "position":position},
            "b":{"terminal":branch, "position":branch_position}
        })
    })
    .collect();
    assert_eq!(
        harness["cable"]["assembly"]["strands"],
        json!(exact_strands)
    );
    let fabric_json = serde_json::to_value(fabric).unwrap();
    let assemblies = fabric_json["cable_assemblies"].as_array().unwrap();
    assert_eq!(
        assemblies.len(),
        2,
        "two manufactured assemblies, not eight patch leads"
    );
    for assembly in assemblies {
        assert_eq!(assembly["strands"], json!(exact_strands));
        assert_eq!(assembly["part"]["part_number"], "CONFIGURED-MPO8-LC4-CYCLE");
    }
}

fn check_build_oracle(model: &PhysicalTestBuild) {
    exact_oracle(
        &model.fabric,
        &model.components,
        &model.component_specifications,
    );
}

#[test]
fn explicit_parameterized_shuffle_matches_generated_endpoint_oracle() {
    let project = copied_project();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for name in ["explicit.v", "explicit.json"] {
        let relative = Path::new("examples/designs/designer-shuffle").join(name);
        assert!(
            root.join(&relative).is_file(),
            "missing runnable explicit shuffle: {name}"
        );
        std::fs::copy(root.join(&relative), project.path().join(relative)).unwrap();
    }
    let generated = crate::phys::build(
        &project
            .path()
            .join("examples/designs/designer-shuffle/design.v"),
    )
    .unwrap();
    check_build_oracle(&generated);
    let explicit = crate::phys::build(
        &project
            .path()
            .join("examples/designs/designer-shuffle/explicit.json"),
    )
    .unwrap();
    let endpoints = |fabric: &fabric_model::FabricDef| {
        let mut routes: Vec<_> = fabric
            .connections
            .iter()
            .map(|c| pair(c.src_path.clone(), c.dst_path.clone()))
            .collect();
        routes.sort();
        routes
    };
    assert_eq!(endpoints(&explicit.fabric), endpoints(&generated.fabric));
    // Hand-enumerated P². A reversed
    // cycle, omitted shuffle, double application or extra route cannot pass.
    for (left, right) in [(0, 2), (1, 0), (2, 1)] {
        let start = format!("rack/pairs[{left}]/left/panel");
        let end = format!("rack/pairs[{right}]/right/panel");
        for (from, to) in [(&start, &end), (&end, &start)] {
            let matches: Vec<_> = explicit
                .fabric
                .connections
                .iter()
                .filter(|c| &c.src_path == from || &c.dst_path == from)
                .collect();
            assert_eq!(matches.len(), 1);
            let c = matches[0];
            assert!(&c.src_path == to || &c.dst_path == to);
            let mut actual = c.segment_cable_ids.clone();
            actual.sort();
            let mut expected = vec![format!("rack/pairs[{left}]/patch_in")];
            expected.sort();
            assert_eq!(actual, expected);
        }
    }
    assert!(
        explicit.fabric.panels.is_empty(),
        "structural wiring is not a manufactured panel"
    );
    let source_path = project
        .path()
        .join("examples/designs/designer-shuffle/explicit.v");
    let source = std::fs::read_to_string(&source_path).unwrap();
    let inverse = source.replace(".TO0(1), .TO1(2), .TO2(0)", ".TO0(2), .TO1(0), .TO2(1)");
    assert_ne!(
        inverse, source,
        "example must demonstrate parameterized instance wiring"
    );
    std::fs::write(&source_path, inverse).unwrap();
    let inverse_model = crate::phys::build(
        &project
            .path()
            .join("examples/designs/designer-shuffle/explicit.json"),
    )
    .unwrap();
    // P followed by P^-1 cancels. Literal oracle, not the HDL expression.
    for (left, right) in [(0, 0), (1, 1), (2, 2)] {
        let wanted = pair(
            format!("rack/pairs[{left}]/left/panel"),
            format!("rack/pairs[{right}]/right/panel"),
        );
        assert_eq!(
            endpoints(&inverse_model.fabric)
                .iter()
                .filter(|p| **p == wanted)
                .count(),
            1
        );
    }
    assert_eq!(inverse_model.fabric.connections.len(), 19);
    for invalid in [".TO0(1), .TO1(1), .TO2(0)", ".TO0(3), .TO1(2), .TO2(0)"] {
        std::fs::write(
            &source_path,
            source.replace(".TO0(1), .TO1(2), .TO2(0)", invalid),
        )
        .unwrap();
        let result = crate::phys::build(
            &project
                .path()
                .join("examples/designs/designer-shuffle/explicit.json"),
        );
        assert!(
            result.is_err(),
            "invalid structural permutation admitted: {invalid}"
        );
    }
    project.close().unwrap();
    let (_stored, reopened) = explicit.reopen().unwrap();
    assert_eq!(endpoints(&reopened.fabric), endpoints(&generated.fabric));
    explicit.assert_round_trip();
}

#[test]
fn generated_fixed_parts_reuse_exact_maps_and_reopen_without_sources_or_code() {
    let project = copied_project();
    let model = crate::phys::build(
        &project
            .path()
            .join("examples/designs/designer-shuffle/design.v"),
    )
    .unwrap();
    check_build_oracle(&model);
    project.close().unwrap();
    let (_stored, reopened) = model.reopen().unwrap();
    let mut by_id = BTreeMap::new();
    for id in reopened.component_bindings.keys() {
        by_id.insert(
            id.clone(),
            std::sync::Arc::new(
                fabric_engine::verilog_persistence::bound_from_tables(
                    &reopened.component_specifications,
                    &reopened.component_bindings,
                    id,
                )
                .unwrap(),
            ),
        );
    }
    let components: crate::phys::BoundMap = reopened
        .components
        .iter()
        .map(|(path, id)| (path.clone(), std::sync::Arc::clone(&by_id[id])))
        .collect();
    exact_oracle(
        &reopened.fabric,
        &components,
        &reopened.component_specifications,
    );
    model.assert_round_trip();
}
