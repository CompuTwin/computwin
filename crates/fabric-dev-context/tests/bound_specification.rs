//! RT-ARCH-1002: `inspect` and the hardware groups serve the specification an instance was bound
//! to, found by its binding's persisted key, not by the authored id. A specification expanded
//! from terminal templates (`id@NAME=value`) or given a per-instance switch tier
//! (`id#switch_tier=spine`) is stored under a key that is not its authored id.
use crate::support;
use fabric_dev_context::{service::Cancellation, target_session::TargetSession};
use fabric_engine::model_store::{physical, ComponentTables, MODEL_FILE, SEAL_FILE};
use fabric_model::normalized::Table;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, fs};

struct Built {
    tables: ComponentTables,
    devices: BTreeSet<String>,
    target: TargetSession,
    _dir: tempfile::TempDir,
}

fn build(design: &str, stand_in_where: impl Fn(&str, &str) -> bool) -> Built {
    let dir = tempfile::tempdir().unwrap();
    let source = support::compile_project(&support::workspace().join(design), dir.path());
    let (_, db) = physical::open_archive(dir.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let tables = stored.component_tables().unwrap();

    // Collect any spine/rebound terms that need test stand-in rows in model.sqlite.
    let mut stand_in_paths = BTreeSet::new();
    for (path, binding) in &tables.components {
        let key = tables.component_bindings[binding]["specification_id"]
            .as_str()
            .unwrap();
        if stand_in_where(path, key) {
            stand_in_paths.insert(path.clone());
        }
    }
    drop(db);

    if !stand_in_paths.is_empty() {
        let stand_in_json = json!([{
            "specification_id": "fixture.whole",
            "selector": "",
            "fact": "",
            "display": "whole component",
            "authored": null,
            "actual": "fixture part",
            "reason": "fixture"
        }])
        .to_string();
        let rw = rusqlite::Connection::open(dir.path().join(MODEL_FILE)).unwrap();
        rw.execute(
            "insert or replace into collection values(?1, 1, 'sorted')",
            [Table::ComponentStandIns.name()],
        )
        .unwrap();
        let records =
            fabric_engine::scoped_records::ScopedRecords::new(std::sync::Arc::new(stored)).unwrap();
        let mut inserted = BTreeSet::new();
        let root_term: u32 = rw
            .query_row(
                "select t.id from snapshot s join physical_term t on t.definition=s.top and t.base is null",
                [],
                |r| r.get(0),
            )
            .unwrap();
        for path in &stand_in_paths {
            if let Ok(at) = records.placement(path) {
                let key = fabric_model::normalized::REL.to_string();
                if inserted.insert((at.term.0, key.clone())) {
                    rw.execute(
                        "insert or replace into physical_fact values(?1, ?2, ?3, ?4)",
                        rusqlite::params![
                            at.term.0,
                            Table::ComponentStandIns.name(),
                            key,
                            stand_in_json
                        ],
                    )
                    .unwrap();
                }
            }
            for (split_idx, _) in path.match_indices('/') {
                let (prefix, rest) = (&path[..split_idx], &path[split_idx + 1..]);
                if let Ok(parent_at) = records.placement(prefix) {
                    let pkey = format!("{}/{rest}", fabric_model::normalized::REL);
                    if inserted.insert((parent_at.term.0, pkey.clone())) {
                        rw.execute(
                            "insert or replace into physical_fact values(?1, ?2, ?3, ?4)",
                            rusqlite::params![
                                parent_at.term.0,
                                Table::ComponentStandIns.name(),
                                pkey,
                                stand_in_json
                            ],
                        )
                        .unwrap();
                    }
                }
            }
            let rkey = path.clone();
            if inserted.insert((root_term, rkey.clone())) {
                rw.execute(
                    "insert or replace into physical_fact values(?1, ?2, ?3, ?4)",
                    rusqlite::params![
                        root_term,
                        Table::ComponentStandIns.name(),
                        rkey,
                        stand_in_json
                    ],
                )
                .unwrap();
            }
        }
        drop(rw);
        let seal = physical::seal(&source).unwrap();
        fs::write(dir.path().join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
    }

    let target = support::open_target(&source);
    let devices: BTreeSet<String> = support::session_list_all(&target, &["device"], json!({}))
        .into_iter()
        .map(|row| row["entity"]["path"].as_str().unwrap().to_owned())
        .collect();
    Built {
        tables,
        devices,
        target,
        _dir: dir,
    }
}

fn digest(value: &Value) -> String {
    format!(
        "sha256:{:x}",
        Sha256::digest(serde_json::to_vec(value).unwrap())
    )
}

/// (instance path, authored id, stored key, stored definition) of every instance whose binding
/// key is not its authored id.
fn rebound(built: &Built) -> Vec<(String, String, String, Value)> {
    let mut found = Vec::new();
    for (path, binding) in &built.tables.components {
        let reference = &built.tables.component_bindings[binding];
        let key = reference["specification_id"].as_str().unwrap();
        let definition = built.tables.component_specifications[key].clone();
        let authored = definition["id"].as_str().unwrap();
        if key != authored {
            found.push((
                path.clone(),
                authored.to_owned(),
                key.to_owned(),
                definition,
            ));
        }
    }
    found
}

/// Every rebound instance that is a device serves its stored definition, known, with the
/// authored id as `specification_id`. Returns how many devices were checked.
fn assert_devices_serve_bound(built: &Built) -> usize {
    let mut checked = 0;
    for (path, authored, key, definition) in rebound(built) {
        if !built.devices.contains(&path) {
            continue;
        }
        let detail =
            support::session_inspect(&built.target, json!({"kind": "device", "path": path}));
        let properties = &detail["properties"];
        assert_eq!(
            properties["specification_id"]["value"], authored,
            "{path} ({key})"
        );
        assert_eq!(
            properties["specification"]["state"], "known",
            "{path} ({key})"
        );
        let served: Value =
            serde_json::from_str(properties["specification"]["value"].as_str().unwrap()).unwrap();
        assert_eq!(served, definition, "{path} ({key})");
        assert_eq!(
            properties["specification_sha256"]["value"],
            digest(&definition),
            "{path} ({key})"
        );
        checked += 1;
    }
    checked
}

/// A device bound to a specification expanded from terminal templates under a parameter count.
#[test]
fn a_templated_device_serves_the_specification_it_was_bound_to() {
    let built = build("examples/designs/striped-row-800g/design.v", |_, _| false);
    let rebound = rebound(&built);
    assert!(
        rebound.iter().any(|(_, _, key, _)| key.contains('@')),
        "the fixture has a templated binding: {rebound:?}"
    );
    assert!(assert_devices_serve_bound(&built) > 0);
}

/// A switch whose `RT_SWITCH_TIER` constraint overrides the authored tier.
#[test]
fn a_switch_with_a_per_instance_tier_serves_the_specification_it_was_bound_to() {
    let built = build(
        "tests/fixtures/verilog/switch-tier-instances/design.v",
        |_, _| false,
    );
    let rebound = rebound(&built);
    assert!(
        rebound
            .iter()
            .any(|(_, _, key, _)| key.contains("#switch_tier=spine")),
        "{rebound:?}"
    );
    assert!(assert_devices_serve_bound(&built) >= 2);
}

/// Hardware groups: the tier-overridden spines are their own group with their own definition;
/// stand-ins on them report `stand_in` there and `known` for the leaves of the same authored id.
#[test]
fn hardware_groups_follow_the_bound_specification_and_its_stand_ins() {
    let built = build(
        "tests/fixtures/verilog/switch-tier-instances/design.v",
        |_, key| key.contains("#switch_tier=spine"),
    );
    let brief = built
        .target
        .programming_brief(Cancellation::default())
        .unwrap();
    let groups = brief["hardware_groups"].as_array().unwrap();
    let rebound = rebound(&built);
    let (_, authored, _, spine) = rebound
        .iter()
        .find(|(_, _, key, _)| key.contains("#switch_tier=spine"))
        .unwrap();
    let ours: Vec<&Value> = groups
        .iter()
        .filter(|group| group["specification"]["id"] == *authored)
        .collect();
    let spines: Vec<&&Value> = ours
        .iter()
        .filter(|group| group["specification"]["definition"] == *spine)
        .collect();
    assert_eq!(spines.len(), 1, "{ours:?}");
    assert_eq!(spines[0]["specification"]["state"], "stand_in");
    assert_eq!(spines[0]["specification"]["sha256"], digest(spine));
    assert_eq!(spines[0]["count"], 2);
    let leaves: Vec<_> = ours
        .iter()
        .filter(|group| group["specification"]["definition"] != *spine)
        .collect();
    assert_eq!(leaves.len(), 1, "{ours:?}");
    assert_eq!(leaves[0]["specification"]["state"], "known");
    assert_eq!(leaves[0]["count"], 2);
    assert!(groups
        .iter()
        .all(|group| group["specification"]["state"] != "unknown"));
}
