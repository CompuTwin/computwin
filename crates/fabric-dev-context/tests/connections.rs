use crate::support;
use serde_json::{json, Value};
use std::{collections::BTreeMap, path::Path};

fn media(relations: &[Value], kind: &str) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for relation in relations.iter().filter(|r| r["kind"] == kind) {
        *counts
            .entry(relation["medium"].as_str().unwrap().to_owned())
            .or_default() += 1;
    }
    counts
}

#[test]
fn explicit_relations_cover_internal_links_bindings_cables_and_fabric_links() {
    let session = support::open_target(&support::fixture("explicit-relations"));
    let relations = support::session_export_records(&session, &["relation"]);
    assert!(!relations.is_empty());
    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    for rel in &relations {
        *by_kind
            .entry(rel["kind"].as_str().unwrap().to_owned())
            .or_default() += 1;
    }
    assert!(by_kind.get("physical_cable").copied().unwrap_or(0) > 0);
    assert!(by_kind.get("fabric_link").copied().unwrap_or(0) > 0);
    assert!(by_kind.get("internal_link").copied().unwrap_or(0) > 0);
    assert!(by_kind.get("fabric_binding").copied().unwrap_or(0) > 0);
}

#[test]
fn unknown_entities_and_wrong_banks_are_rejected_not_empty_success() {
    let session = support::open_target(&support::fixture("explicit-relations"));
    let bad_entities = [
        json!({"kind":"device","path":"does/not/exist"}),
        json!({"kind":"fabric_port","device_path":"spine_a","bank":"nvlink_ports","path":"spine_a/p0"}),
        json!({"kind":"cable","id":"missing-cable"}),
        json!({"kind":"internal_component","owner_path":"does/not/exist","component_id":"cpu"}),
    ];
    for entity in bad_entities {
        assert!(
            support::session_connections(&session, entity.clone(), "both").is_err(),
            "unknown entity must fail: {entity}"
        );
    }
}

#[test]
fn topology_absent_host_has_no_internal_relations() {
    let session = support::open_target(&support::fixture("topology-absent"));
    let devices = support::session_list_all(&session, &["device"], json!({}));
    assert_eq!(devices.len(), 1);
    let host = devices[0]["entity"].clone();
    let relations = support::session_connections(&session, host, "both").unwrap();
    assert!(relations.is_empty());
}

#[test]
fn copper_cables_and_links_project_as_contract_relations() {
    // C04 has 64 copper NVLink cables (GPU nvlink_ports to NVSwitch ports) and
    // 64 fiber cables. Native copper must reach agents as the contract medium.
    let scratch = tempfile::tempdir().unwrap();
    let model = support::compile_design_at(
        Path::new("tests/fixtures/verilog/progression/C04"),
        scratch.path(),
    );
    let session = support::open_target(&model);
    let relations = support::session_export_records(&session, &["relation"]);
    let copper = BTreeMap::from([("copper".to_owned(), 64)]);
    assert_eq!(media(&relations, "physical_cable").get("copper"), Some(&64));
    assert_eq!(media(&relations, "fabric_link").get("copper"), Some(&64));
    for kind in ["physical_cable", "fabric_link"] {
        let counts = media(&relations, kind);
        assert!(
            counts.keys().all(|m| m == "copper" || m == "fiber"),
            "{kind}: {counts:?}"
        );
        assert_ne!(counts, copper, "{kind}: fiber relations must keep fiber");
    }
    let cable = relations
        .iter()
        .find(|r| {
            r["kind"] == "physical_cable" && r["id"] == "DC/HALL/COMPUTE_ROW/COMPUTE_RACK0/nv_0_0"
        })
        .expect("copper NVLink cable nv_0_0");
    assert_eq!(cable["medium"], "copper");
    let ports: Vec<&Value> = ["connector_a", "connector_b"]
        .iter()
        .map(|end| &cable[*end]["port"])
        .collect();
    assert!(
        ports.iter().any(|p| p["bank"] == "nvlink_ports"
            && p["device_path"] == "DC/HALL/COMPUTE_ROW/COMPUTE_RACK0/node0"
            && p["path"].as_str().unwrap().ends_with("nv0")),
        "{ports:?}"
    );
    assert!(
        ports
            .iter()
            .any(|p| p["bank"] == "ports" && p["path"].as_str().unwrap().ends_with("p0")),
        "{ports:?}"
    );
}

#[test]
fn copper_ports_bank_cables_without_internal_topology_project() {
    // Copper cables on plain ports banks and no internal topology.
    let scratch = tempfile::tempdir().unwrap();
    let project = support::copy_design_with_specifications(
        "minimal-leaf-spine",
        &scratch.path().join("project"),
        |specification| {
            for component in specification["components"].as_array_mut().unwrap() {
                if let Some(cable) = component.get_mut("cable") {
                    cable["medium"] = json!("copper");
                    cable.as_object_mut().unwrap().remove("fiber_strands");
                }
            }
        },
    );
    let model = support::compile_design_at(&project, &scratch.path().join("model"));
    let session = support::open_target(&model);
    let relations = support::session_export_records(&session, &["relation"]);
    let cables: Vec<&Value> = relations
        .iter()
        .filter(|r| r["kind"] == "physical_cable")
        .collect();
    assert_eq!(cables.len(), 16);
    for cable in cables {
        assert_eq!(cable["medium"], "copper", "{cable}");
        for end in ["connector_a", "connector_b"] {
            assert_eq!(cable[end]["port"]["kind"], "fabric_port", "{cable}");
            assert_eq!(cable[end]["port"]["bank"], "ports", "{cable}");
        }
    }
    assert!(!relations.iter().any(|r| r["kind"] == "fabric_link"));
}

#[test]
fn cable_assembly_terminals_are_incident_on_ports_owners_and_the_assembly() {
    let scratch = tempfile::tempdir().unwrap();
    let model = support::compile_design("designer-shuffle", scratch.path());
    let session = support::open_target(&model);
    let relations = support::session_export_records(&session, &["relation"]);
    let harness = "rack/groups[0]/harness";
    let ids: Vec<&Value> = relations
        .iter()
        .filter(|r| r["kind"] == "cable_assembly")
        .map(|r| &r["id"])
        .collect();
    assert_eq!(ids, ["rack/groups[0]/harness", "rack/groups[1]/harness"]);
    let assembly = relations
        .iter()
        .find(|r| r["kind"] == "cable_assembly" && r["id"] == harness)
        .unwrap();
    assert_eq!(assembly["direction"], "association");
    let terminals = assembly["terminals"].as_array().unwrap();
    assert_eq!(terminals.len(), 5);
    let leaf = "rack/groups[0]/leaf";
    let port = |device: &str, path: String| json!({"kind":"fabric_port","device_path":device,"bank":"ports","path":path});
    assert_eq!(terminals[0]["id"], "a");
    assert_eq!(terminals[0]["role"], "common");
    assert_eq!(terminals[0]["state"], "mated");
    assert_eq!(terminals[0]["bind_port"], port(leaf, format!("{leaf}/l0")));
    assert_eq!(terminals[0]["bind_port_path"], format!("{leaf}/l0"));
    assert_eq!(
        terminals[0]["lane_port_paths"],
        json!((0..4).map(|i| format!("{leaf}/l{i}")).collect::<Vec<_>>())
    );
    assert_eq!(
        terminals[0]["lane_ports"],
        json!((0..4)
            .map(|i| port(leaf, format!("{leaf}/l{i}")))
            .collect::<Vec<_>>())
    );
    for (i, terminal) in terminals[1..].iter().enumerate() {
        let host = format!("rack/groups[0]/hosts[{i}]/server");
        assert_eq!(terminal["id"], format!("b{i}"));
        assert_eq!(terminal["role"], "branch");
        assert_eq!(terminal["state"], "mated");
        assert_eq!(terminal["bind_port"], port(&host, format!("{host}/nic0")));
        let lane = [2, 0, 1, 3][i];
        assert_eq!(
            terminal["common_lane"],
            json!({"index": lane, "lane_port_path": format!("{leaf}/l{lane}")}),
            "{terminal}"
        );
    }
    assert!(
        terminals[0].get("common_lane").is_none(),
        "{}",
        terminals[0]
    );
    let mut subjects = vec![
        json!({"kind":"cable","id":harness}),
        json!({"kind":"device","path":leaf}),
    ];
    subjects.extend((0..4).map(|i| port(leaf, format!("{leaf}/l{i}"))));
    for i in 0..4 {
        let host = format!("rack/groups[0]/hosts[{i}]/server");
        subjects.push(json!({"kind":"device","path":host}));
        subjects.push(port(&host, format!("{host}/nic0")));
    }
    for subject in subjects {
        let incident = support::session_connections(&session, subject.clone(), "both").unwrap();
        assert!(
            incident
                .iter()
                .any(|r| r["kind"] == "cable_assembly" && r["id"] == harness),
            "{subject}: {incident:?}"
        );
    }
    let harness_incident =
        support::session_connections(&session, json!({"kind":"cable","id":harness}), "both")
            .unwrap();
    assert_eq!(harness_incident.len(), 1);
}

#[test]
fn trunk_assembly_landing_on_switches_is_visible_from_every_switch() {
    let scratch = tempfile::tempdir().unwrap();
    let project = support::copy_design_with_specifications(
        "designer-shuffle",
        &scratch.path().join("project"),
        |specification| {
            for component in specification["components"].as_array_mut().unwrap() {
                if component["id"] == "configured.designer-shuffle-server.v1" {
                    component["kind"] = json!("switch");
                    component["switch_tier"] = json!("spine");
                }
            }
        },
    );
    let model = support::compile_design_at(&project, &scratch.path().join("model"));
    let session = support::open_target(&model);
    let trunk = "rack/groups[0]/harness";
    let count = |subject: Value| {
        support::session_connections(&session, subject, "both")
            .unwrap()
            .into_iter()
            .filter(|r| r["kind"] == "cable_assembly" && r["id"] == trunk)
            .count()
    };
    assert_eq!(count(json!({"kind":"cable","id":trunk})), 1);
    for i in 0..4 {
        let switch = format!("rack/groups[0]/hosts[{i}]/server");
        assert_eq!(count(json!({"kind":"device","path":switch})), 1, "{switch}");
        let port = json!({"kind":"fabric_port","device_path":switch,"bank":"ports","path":format!("{switch}/nic0")});
        assert_eq!(count(port), 1, "{switch}/nic0");
    }
    let detail = support::session_export_records(&session, &["relation"]);
    assert_eq!(
        detail
            .iter()
            .filter(|r| r["kind"] == "cable_assembly")
            .count(),
        2
    );
}
