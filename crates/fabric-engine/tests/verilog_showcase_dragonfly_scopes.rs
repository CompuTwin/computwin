#![cfg(feature = "verilog")]
//! Exact authored showcase roles, independently compared with source topology.
use fabric_model::{schema::NodeKind, topology_scope::TopologyScopeRole};
use serde_json::{json, Value};

use std::{collections::BTreeMap, fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn configured_showcase_groups_keep_authored_roles_and_physical_rows_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = root().join("tests/fixtures/verilog/direct");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    let records = specs["components"].as_array_mut().unwrap();
    let mut source = fs::read_to_string(fixture.join("design.v"))
        .unwrap()
        .replace(
            "module design;",
            "(* rt_spec=\"test.rack\" *) module payload;",
        );
    records.push(json!({"id":"test.rack","revision":"1","kind":"rack","source":{"title":"Physical control","reference":"fixture","revision":"1"}}));
    records.push(json!({"id":"test.row","revision":"1","kind":"row","source":{"title":"Physical control","reference":"fixture","revision":"1"}}));
    let mut instances = String::new();
    let mut expected = BTreeMap::new();
    // Explicit reviewed identities, not classification inferred from names.
    for (index, file, id) in [
        (0, "showcase-alps.json", "configured.showcase.alps.group.v1"),
        (
            1,
            "showcase-aurora.json",
            "configured.showcase.aurora.group.v1",
        ),
        (
            2,
            "showcase-el-capitan.json",
            "configured.showcase.el_capitan.group.v1",
        ),
        (
            3,
            "showcase-frontier.json",
            "configured.showcase.frontier.group.v1",
        ),
        (4, "showcase-lumi.json", "configured.showcase.lumi.group.v1"),
    ] {
        let document: Value = serde_json::from_slice(
            &fs::read(root().join("specifications/configured").join(file)).unwrap(),
        )
        .unwrap();
        let record = document["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|record| record["id"] == id)
            .unwrap();
        records.push(record.clone());
        source.push_str(&format!(
            "\n(* rt_spec=\"{id}\" *) module scope_{index}; payload rack(); endmodule\n"
        ));
        instances.push_str(&format!("scope_{index} ROW_{index}(); "));
        expected.insert(format!("ROW_{index}"), TopologyScopeRole::DragonflyGroup);
    }
    source.push_str(&format!(
        "\n(* rt_spec=\"test.row\" *) module physical; payload rack(); endmodule\nmodule design; {instances} physical GROUP_99(); endmodule\n"
    ));
    fs::write(dir.path().join("design.v"), source).unwrap();
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.json"),json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],"specifications":["devices.json"]}).to_string()).unwrap();
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let archive = tempfile::tempdir().unwrap();
    physical::build_archive_with(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )
    .unwrap();
    drop(dir);
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let reopened = physical::load_primary(&db).unwrap();
    let reopened_fabric = reopened.fabric().unwrap();
    assert_eq!(
        reopened_fabric.topology_scopes, expected,
        "exact configured group roles"
    );
    for fabric in [&reopened_fabric] {
        assert_eq!(fabric.topology_scopes, expected);
        for path in expected.keys() {
            let node = fabric
                .graph_hierarchy
                .iter()
                .find(|n| &n.path == path)
                .unwrap();
            assert_eq!(node.kind, NodeKind::TopologyScope);
        }
        let row = fabric
            .graph_hierarchy
            .iter()
            .find(|n| n.path == "GROUP_99")
            .unwrap();
        assert_eq!(row.kind, NodeKind::Row);
        for rack in &fabric.racks {
            assert_eq!(
                rack.row.as_deref(),
                (rack.id == "GROUP_99/rack").then_some("GROUP_99")
            );
        }
    }
}
