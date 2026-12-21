//! Logical NVLink incidence survives physical snapshot capture without physical cable facts.
use crate::support;
use fabric_engine::model_store::{physical, SEAL_FILE};
use fabric_model::normalized::Table;
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs};

#[test]
fn persisted_logical_nvlink_incidence_projects_exact_endpoints_and_native_evidence() {
    for (project, racks) in [("nvl72-gb200", 1usize), ("nvl72-gb300-two-racks", 2usize)] {
        let dir = tempfile::tempdir().unwrap();
        let source = support::compile_design(project, dir.path());
        let (_, db) = physical::open_archive(dir.path()).unwrap();
        let fabric = physical::load_primary(&db).unwrap().fabric().unwrap();
        drop(db);

        let expected: BTreeMap<String, (String, String)> = fabric
            .internal_topology
            .as_ref()
            .unwrap()
            .logical_links
            .iter()
            .map(|l| {
                (
                    l.id.to_string(),
                    (l.from_port.to_string(), l.to_port.to_string()),
                )
            })
            .collect();
        // Closed-form analytical NVL72 count: 72 GPUs * 18 NVLink ports = 1,296 logical links per rack.
        assert_eq!(expected.len(), 1296 * racks, "{project}");

        let session = support::open_target(&source);
        let deps = support::session_query(&session, "dependencies", json!({})).unwrap();
        assert_eq!(deps["items"].as_array().unwrap().len(), 2);
        assert!(support::session_list_all(&session, &["cable"], json!({})).is_empty());

        let devices = support::session_list_all(&session, &["device"], json!({}));
        // 18 compute trays + 9 NVLink switch trays = 27 devices per rack.
        assert_eq!(devices.len(), 27 * racks, "{project}");
        let native_hierarchy = &fabric.internal_topology.as_ref().unwrap().hierarchy;
        for row in &devices {
            let device_path = row["entity"]["path"].as_str().unwrap();
            let detail = support::session_inspect(&session, row["entity"].clone());
            let ancestry = &detail["properties"]["hierarchy_ancestry"];
            assert_eq!(ancestry["state"], "known");
            let actual = ancestry["value"].as_array().unwrap();
            let mut parent = Some(device_path);
            for node in actual {
                let exact = native_hierarchy
                    .iter()
                    .find(|r| Some(r.path.as_str()) == parent)
                    .unwrap();
                assert_eq!(
                    *node,
                    json!({"path": exact.path, "parent_path": exact.parent_path, "kind": exact.kind})
                );
                parent = exact.parent_path.as_deref();
            }
            assert!(parent.is_none());
            assert_eq!(
                detail["evidence"][ancestry["evidence_index"].as_u64().unwrap() as usize]
                    ["source_refs"]
                    .as_array()
                    .unwrap()
                    .len(),
                actual.len()
            );
        }

        for instance in &fabric.internal_topology.as_ref().unwrap().instances {
            for component in &instance.topology.components {
                let detail = support::session_inspect(
                    &session,
                    json!({
                        "kind": "internal_component",
                        "owner_path": instance.owner_path,
                        "component_id": component.id,
                    }),
                );
                let forwarding = &detail["properties"]["logical_forwarding"];
                if component.forwarding.is_some() {
                    assert_eq!(
                        forwarding["state"], "known",
                        "explicit component forwarding must survive source-free inspection"
                    );
                    assert_eq!(forwarding["value"], "all_ports");
                    assert!(!detail["evidence"]
                        [forwarding["evidence_index"].as_u64().unwrap() as usize]["source_refs"]
                        .as_array()
                        .unwrap()
                        .is_empty());
                } else {
                    assert_eq!(
                        forwarding["state"], "unknown",
                        "absent forwarding must not be inferred from component kind"
                    );
                    assert!(forwarding.get("value").is_none());
                }
            }
        }

        let relations = support::session_export_records(&session, &["relation"]);
        let logical: Vec<&Value> = relations
            .iter()
            .filter(|r| r["kind"] == "logical_internal_link")
            .collect();
        assert_eq!(logical.len(), expected.len());
        for value in logical {
            let (from, to) = &expected[value["id"].as_str().unwrap()];
            assert_eq!(value["from"]["path"], *from);
            assert_eq!(value["to"]["path"], *to);
            assert_eq!(value["physical_realization"], "unknown");
            assert_eq!(value["mode"]["protocol"], "nvlink");
            for absent in ["cable_id", "length_nm", "segment_cable_ids"] {
                assert!(value.get(absent).is_none());
            }
            assert!(value["evidence"]
                .to_string()
                .contains("term.internal_topology.logical_links"));
        }
    }
}

fn build_checked_nvl72(dir: &std::path::Path) -> std::path::PathBuf {
    let model = support::compile_design("nvl72-gb200", dir);
    let rebuild_dir = tempfile::tempdir().unwrap();
    support::compile_design("nvl72-gb200", rebuild_dir.path());
    let (seal, db) = physical::open_archive(dir).unwrap();
    let stored = physical::load_for_graph(&db).unwrap();
    let (_, rebuild_db) = physical::open_archive(rebuild_dir.path()).unwrap();
    let rebuilt = physical::load_for_graph(&rebuild_db).unwrap();
    let cert =
        fabric_dev_context::term_certificate::mint(&stored, &seal.model_id, &rebuilt).unwrap();
    fabric_trust::native_certificate::write_native_certificate(dir, &cert).unwrap();
    fs::write(
        dir.join(fabric_dev_context::term_certificate::AUTHORITY_MARKER),
        serde_json::to_vec_pretty(&json!({
            "schema_version": 1,
            "system_model_format": seal.model_format,
            "policy": "require_checked",
            "evidence_level": "checked",
            "policy_satisfied": true,
        }))
        .unwrap(),
    )
    .unwrap();
    model
}

#[test]
fn internal_forwarding_cannot_diverge_from_captured_specification() {
    let valid_dir = tempfile::tempdir().unwrap();
    let valid_model = build_checked_nvl72(valid_dir.path());
    let valid_session = support::open_target(&valid_model);
    let baseline = support::session_query(
        &valid_session,
        "validate",
        json!({"policy": "require_checked", "page_size": 10}),
    )
    .unwrap();
    assert_eq!(baseline["verdict"], "valid");
    assert_eq!(baseline["authority"]["evidence_level"], "checked");

    // Case 1: Forging device_forwarding ("all_ports") on a GPU compute tray in model.sqlite
    // diverges from the bound specification and fails checked certificate verification at open,
    // and fails require_checked if downgraded to diagnostic authority.
    let forged_dir = tempfile::tempdir().unwrap();
    let forged_model = build_checked_nvl72(forged_dir.path());
    {
        let rw = rusqlite::Connection::open(&forged_model).unwrap();
        let (compute_term, compute_val): (u32, String) = rw
            .query_row(
                "select term, value from physical_fact where collection = ?1 limit 1",
                [Table::Computes.name()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let compute: Value = serde_json::from_str(&compute_val).unwrap();
        let owner_path = compute["path"].as_str().unwrap();
        let forged_row = json!({
            "owner_path": owner_path,
            "forwarding": "all_ports",
            "port_modes": {}
        });
        rw.execute(
            "insert into physical_fact values(?1, ?2, ?3, ?4)",
            rusqlite::params![
                compute_term,
                Table::TopoDeviceForwarding.name(),
                "forged_gpu_forwarding",
                forged_row.to_string()
            ],
        )
        .unwrap();
    }
    let seal = physical::seal(&forged_model).unwrap();
    fs::write(forged_dir.path().join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
    assert!(
        fabric_dev_context::target_session::TargetSession::open(
            &forged_model,
            &support::options(forged_dir.path()),
        )
        .is_err(),
        "forged GPU forwarding must fail checked certificate verification on open"
    );
    fs::remove_file(
        forged_dir
            .path()
            .join(fabric_dev_context::term_certificate::AUTHORITY_MARKER),
    )
    .unwrap();
    let forged_session = support::open_target(&forged_model);
    let forged_verdict = support::session_query(
        &forged_session,
        "validate",
        json!({"policy": "require_checked", "page_size": 10}),
    )
    .unwrap();
    assert_eq!(
        forged_verdict["verdict"], "unsupported",
        "forged GPU forwarding without checked authority cannot satisfy require_checked: {forged_verdict}"
    );
    assert_eq!(forged_verdict["authority"]["policy_satisfied"], false);

    // Case 2: Stripping persisted NVSwitch ASIC forwarding in model.sqlite disagrees with the
    // captured NVSwitch specification and likewise fails checked certificate replay.
    let stripped_dir = tempfile::tempdir().unwrap();
    let stripped_model = build_checked_nvl72(stripped_dir.path());
    {
        let rw = rusqlite::Connection::open(&stripped_model).unwrap();
        let updated = rw
            .execute(
                "update physical_fact set value = replace(value, '\"forwarding\":\"all_ports\"', '\"forwarding\":null') where collection = ?1 and value like '%\"forwarding\":\"all_ports\"%'",
                [Table::TopoInstances.name()],
            )
            .unwrap();
        assert!(updated > 0);
    }
    let seal = physical::seal(&stripped_model).unwrap();
    fs::write(stripped_dir.path().join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
    assert!(
        fabric_dev_context::target_session::TargetSession::open(
            &stripped_model,
            &support::options(stripped_dir.path()),
        )
        .is_err(),
        "removed ASIC forwarding must fail checked certificate verification on open"
    );
    fs::remove_file(
        stripped_dir
            .path()
            .join(fabric_dev_context::term_certificate::AUTHORITY_MARKER),
    )
    .unwrap();
    let stripped_session = support::open_target(&stripped_model);
    let stripped_verdict = support::session_query(
        &stripped_session,
        "validate",
        json!({"policy": "require_checked", "page_size": 10}),
    )
    .unwrap();
    assert_eq!(
        stripped_verdict["verdict"], "unsupported",
        "removed ASIC forwarding cannot satisfy require_checked: {stripped_verdict}"
    );
    assert_eq!(stripped_verdict["authority"]["policy_satisfied"], false);
}
