//! Author once in the engine; clients consume captured physical snapshots without HDL.
use crate::support;
use fabric_dev_context::target_session::TargetSession;
use fabric_engine::model_store::{physical, MODEL_FILE, SEAL_FILE};
use fabric_model::normalized::Table;
use serde_json::{json, Value};
use std::{collections::BTreeSet, fs};

#[test]
fn rack_hdl_output_projects_real_gpu_memory_and_numa_facts_to_clients() {
    let dir = tempfile::tempdir().unwrap();
    let source = support::compile_design("rack-to-chip", dir.path());
    let session = support::open_target(&source);
    let deps = support::session_query(&session, "dependencies", json!({})).unwrap();
    assert_eq!(deps["items"].as_array().unwrap().len(), 2);

    let cables = support::session_list_all(&session, &["cable"], json!({}));
    assert_eq!(cables.len(), 24);

    for (server, count) in [(0, 0), (4, 2)] {
        let value = support::session_inspect(
            &session,
            json!({"kind":"device","path":format!("rack/servers[{server}]/host")}),
        );
        assert_eq!(value["properties"]["configured_gpu_count"]["value"], count);
        assert_eq!(value["properties"]["capacity_bytes"]["state"], "unknown");
    }
    for (component, kind, capacity) in [
        (
            "hardware/sockets[0]/socket/dimms[0]/dimm",
            "memory_module",
            Some("8589934592"),
        ),
        (
            "hardware/sockets[0]/socket/cpu/die/cores[0]/core",
            "core",
            None,
        ),
        ("hardware/sockets[0]/socket/nic", "nic_controller", None),
    ] {
        let value = support::session_inspect(
            &session,
            json!({
                "kind":"internal_component",
                "owner_path":"rack/servers[0]/host",
                "component_id":component
            }),
        );
        assert_eq!(value["properties"]["component_kind"]["value"], kind);
        assert_eq!(
            value["properties"]["configured_numa_domain_id"]["value"],
            "domain0"
        );
        if let Some(capacity) = capacity {
            assert_eq!(value["properties"]["capacity_bytes"]["value"], capacity);
        } else {
            assert_eq!(value["properties"]["capacity_bytes"]["state"], "unknown");
        }
    }
}

#[test]
fn full_cm2_system_model_fits_default_capture_and_retains_physical_inventory() {
    let dir = tempfile::tempdir().unwrap();
    let source = support::compile_design("cm2-hypercube", dir.path());
    let model_len = fs::metadata(&source).unwrap().len() as usize;
    let seal_len = fs::metadata(dir.path().join(SEAL_FILE)).unwrap().len() as usize;
    let transfer_limits = fabric_dev_context::input::TransferLimits::default();
    eprintln!(
        "CM-2 model.sqlite={} seal={} total={} transfer_limit={}",
        model_len,
        seal_len,
        model_len + seal_len,
        transfer_limits.max_bytes
    );
    assert!(model_len + seal_len <= transfer_limits.max_bytes);

    let session = support::open_target(&source);
    let deps = support::session_query(&session, "dependencies", json!({})).unwrap();
    assert_eq!(deps["items"].as_array().unwrap().len(), 2);

    let cables = support::session_list_all(&session, &["cable"], json!({"page_size": 1000}));
    assert_eq!(cables.len(), 28_672);
    for (cable_id, expected_m) in [
        ("nodes[0]/endpoint_cable", 1.0),
        (
            "topology/genblk1/valid/nodes[0]/dimensions[0]/forward/cable",
            2.0,
        ),
    ] {
        let detail = support::session_inspect(&session, json!({"kind": "cable", "id": cable_id}));
        assert_eq!(
            detail["properties"]["length_m"]["value"].as_f64(),
            Some(expected_m)
        );
    }
}

type Facts = std::collections::BTreeMap<String, Value>;

struct Scope {
    component_kinds: &'static [&'static str],
    membership: bool,
    cable_ports: bool,
    relation_kinds: &'static [&'static str],
}

fn known(property: &Value) -> Value {
    match property.get("value") {
        Some(value) => value.clone(),
        None => {
            assert_eq!(property["state"], "unknown", "{property}");
            json!("unknown")
        }
    }
}

fn client_facts(project: &str, scope: &Scope) -> Facts {
    let dir = tempfile::tempdir().unwrap();
    let source = support::compile_design(project, dir.path());
    let session = support::open_target(&source);
    let mut facts = Facts::new();
    let bump = |facts: &mut Facts, key: String, by: Value| {
        let entry = facts.entry(key).or_insert(json!({}));
        let slot = entry
            .as_object_mut()
            .unwrap()
            .entry(by.as_str().map_or_else(|| by.to_string(), str::to_owned))
            .or_insert(json!(0));
        *slot = json!(slot.as_u64().unwrap() + 1);
    };

    let all_kinds = [
        "device",
        "fabric_port",
        "internal_component",
        "internal_port",
        "cable",
        "service_resource",
        "panel",
        "panel_port",
        "rack_equipment",
        "rack",
    ];
    for item in support::session_list_all(&session, &all_kinds, json!({})) {
        let identity = item["entity"].clone();
        let detail = support::session_inspect(&session, identity.clone());
        let p = &detail["properties"];
        match identity["kind"].as_str().unwrap() {
            "device" => {
                facts.insert(
                    format!("device {}", identity["path"].as_str().unwrap()),
                    json!({
                        "node_kind": known(&p["node_kind"]),
                        "height_u": known(&p["height_u"]),
                        "configured_gpu_count": known(&p["configured_gpu_count"]),
                        "rack_id": known(&p["rack_id"]),
                        "capacity_bytes": known(&p["capacity_bytes"]),
                    }),
                );
            }
            "cable" => {
                facts.insert(
                    format!("cable {}", identity["id"].as_str().unwrap()),
                    json!({
                        "length_m": known(&p["length_m"]),
                        "medium": known(&p["medium"]),
                        "strand_count": known(&p["strand_count"]),
                    }),
                );
            }
            "internal_component" => {
                let kind = known(&p["component_kind"]);
                let kind = kind.as_str().unwrap();
                if scope.component_kinds.contains(&kind) {
                    bump(
                        &mut facts,
                        format!("capacity {kind}"),
                        known(&p["capacity_bytes"]),
                    );
                }
                if scope.membership {
                    facts.insert(
                        format!(
                            "membership {}/{}",
                            identity["owner_path"].as_str().unwrap(),
                            identity["component_id"].as_str().unwrap()
                        ),
                        json!({
                            "kind": kind,
                            "domain": known(&p["configured_numa_domain_id"]),
                            "socket": known(&p["configured_numa_socket_id"]),
                        }),
                    );
                }
            }
            other => bump(&mut facts, "entities".into(), json!(other)),
        }
    }
    for facts_value in support::session_export_records(&session, &["relation"]) {
        let kind = facts_value["kind"].as_str().unwrap();
        if !scope.relation_kinds.contains(&kind) {
            continue;
        }
        bump(&mut facts, "relations".into(), json!(kind));
        match kind {
            "physical_cable" => {
                let field = if scope.cable_ports {
                    "path"
                } else {
                    "device_path"
                };
                let mut ends: Vec<_> = ["connector_a", "connector_b"]
                    .iter()
                    .map(|end| facts_value[end]["port"][field].clone())
                    .collect();
                ends.sort_by_key(|end| end.to_string());
                facts.insert(
                    format!("link {}", facts_value["id"].as_str().unwrap()),
                    json!(ends),
                );
            }
            "fabric_binding" => {
                facts.insert(
                    format!(
                        "binding {}",
                        facts_value["fabric_port"]["path"].as_str().unwrap()
                    ),
                    json!(format!(
                        "{}/{}",
                        facts_value["internal"]["component_id"].as_str().unwrap(),
                        facts_value["internal"]["port"].as_str().unwrap()
                    )),
                );
            }
            _ => {}
        }
    }
    facts
}

fn device(node_kind: &str, height_u: Value, gpus: Value, rack: Value) -> Value {
    json!({"node_kind": node_kind, "height_u": height_u, "configured_gpu_count": gpus,
           "rack_id": rack, "capacity_bytes": "unknown"})
}

fn duplex_fiber(length_m: f64) -> Value {
    json!({"length_m": length_m, "medium": "fiber", "strand_count": 2.0})
}

const MINIMAL: Scope = Scope {
    component_kinds: &[],
    membership: false,
    cable_ports: true,
    relation_kinds: &["physical_cable", "fabric_binding", "internal_link"],
};

fn minimal_reference() -> Facts {
    let mut facts = Facts::new();
    for host in 0..8 {
        facts.insert(
            format!("device hosts[{host}]/server"),
            device("compute", json!(2.0), json!(0), json!("unknown")),
        );
        let (block, leaf) = if host < 4 {
            ("first_leaf", "leaf_a")
        } else {
            ("second_leaf", "leaf_b")
        };
        let id = format!("hosts[{host}]/{block}/cable");
        facts.insert(format!("cable {id}"), duplex_fiber(2.0));
        let mut ends = vec![
            format!("hosts[{host}]/server/nic0"),
            format!("{leaf}/p{}", host % 4),
        ];
        ends.sort_by_key(|end| json!(end).to_string());
        facts.insert(format!("link {id}"), json!(ends));
    }
    for switch in ["leaf_a", "leaf_b", "spine"] {
        facts.insert(
            format!("device {switch}"),
            device("switch", json!(1.0), json!("unknown"), json!("unknown")),
        );
    }
    for (leaf_index, leaf) in ["leaf_a", "leaf_b"].iter().enumerate() {
        for link in 0..4 {
            let id = format!("fabric/valid/leaves[{leaf_index}]/spines[0]/links[{link}]/cable");
            facts.insert(format!("cable {id}"), duplex_fiber(8.0));
            let mut ends = vec![
                format!("{leaf}/p{}", 8 + link),
                format!("spine/p{}", 4 * leaf_index + link),
            ];
            ends.sort_by_key(|end| json!(end).to_string());
            facts.insert(format!("link {id}"), json!(ends));
        }
    }
    facts.insert("entities".into(), json!({"fabric_port": 8 + 3 * 16}));
    facts.insert("relations".into(), json!({"physical_cable": 16}));
    facts
}

const NUMA: Scope = Scope {
    component_kinds: &["cpu", "memory", "nic"],
    membership: true,
    cable_ports: true,
    relation_kinds: &["physical_cable", "fabric_binding", "internal_link"],
};

fn numa_reference() -> Facts {
    let mut facts = Facts::new();
    facts.insert(
        "device host".into(),
        device(
            "compute",
            json!("unknown"),
            json!("unknown"),
            json!("unknown"),
        ),
    );
    for letter in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        let socket = if letter < "e" { "socket_a" } else { "socket_b" };
        for kind in ["cpu", "memory"] {
            facts.insert(
                format!("membership host/hardware/{kind}_{letter}"),
                json!({"kind": kind, "domain": format!("domain_{letter}"), "socket": socket}),
            );
        }
    }
    facts.insert(
        "membership host/hardware/nic".into(),
        json!({"kind": "nic", "domain": "unknown", "socket": "unknown"}),
    );
    facts.insert("capacity cpu".into(), json!({"unknown": 8}));
    facts.insert("capacity memory".into(), json!({"unknown": 8}));
    facts.insert("capacity nic".into(), json!({"unknown": 1}));
    facts.insert(
        "entities".into(),
        json!({"fabric_port": 1, "internal_port": 1}),
    );
    facts.insert("relations".into(), json!({"fabric_binding": 1}));
    facts.insert("binding host/nic0".into(), json!("hardware/nic/fabric"));
    facts
}

const RACK_TO_CHIP: Scope = Scope {
    component_kinds: &[
        "cpu_package",
        "die",
        "core",
        "memory_module",
        "memory_chip",
        "gpu_package",
        "pcie_switch",
        "nic_controller",
        "network_asic",
    ],
    membership: false,
    cable_ports: false,
    relation_kinds: &["physical_cable"],
};

fn rack_to_chip_reference(dimm_bytes: u64) -> Facts {
    let mut facts = Facts::new();
    for server in 0..8 {
        let host = format!("rack/servers[{server}]/host");
        let gpus = if server < 4 { 0 } else { 2 };
        facts.insert(
            format!("device {host}"),
            device("compute", json!(2.0), json!(gpus), json!("rack")),
        );
        for (nic, tor) in [("nic0", "rack/tor_a_switch"), ("nic1", "rack/tor_b_switch")] {
            let id = format!("rack/servers[{server}]/{nic}_cable");
            facts.insert(format!("cable {id}"), duplex_fiber(2.0));
            let mut ends = vec![host.clone(), tor.to_owned()];
            ends.sort_by_key(|end| json!(end).to_string());
            facts.insert(format!("link {id}"), json!(ends));
        }
    }
    for tor in ["rack/tor_a_switch", "rack/tor_b_switch"] {
        facts.insert(
            format!("device {tor}"),
            device("switch", json!(1.0), json!("unknown"), json!("rack")),
        );
    }
    for spine in ["spine_a", "spine_b"] {
        facts.insert(
            format!("device {spine}"),
            device("switch", json!(1.0), json!("unknown"), json!("unknown")),
        );
    }
    for (leaf_index, tor) in ["rack/tor_a_switch", "rack/tor_b_switch"]
        .iter()
        .enumerate()
    {
        for (spine_index, spine) in ["spine_a", "spine_b"].iter().enumerate() {
            for link in 0..2 {
                let id = format!(
                    "fabric/valid/leaves[{leaf_index}]/spines[{spine_index}]/links[{link}]/cable"
                );
                facts.insert(format!("cable {id}"), duplex_fiber(8.0));
                let mut ends = vec![tor.to_string(), spine.to_string()];
                ends.sort_by_key(|end| json!(end).to_string());
                facts.insert(format!("link {id}"), json!(ends));
            }
        }
    }
    let sockets = 16;
    for (kind, count) in [
        ("cpu_package", sockets),
        ("die", sockets),
        ("core", sockets * 8),
        ("pcie_switch", sockets),
        ("nic_controller", sockets),
        ("memory_chip", sockets * 4 * 8),
        ("gpu_package", 8),
        ("network_asic", 4),
    ] {
        facts.insert(format!("capacity {kind}"), json!({"unknown": count}));
    }
    facts.insert(
        "capacity memory_module".into(),
        json!({dimm_bytes.to_string(): sockets * 4}),
    );
    facts.insert("relations".into(), json!({"physical_cable": 24}));
    facts
}

#[test]
fn client_facts_match_the_independent_reference_model() {
    let minimal = client_facts("minimal-leaf-spine", &MINIMAL);
    assert_eq!(minimal, minimal_reference());
    let numa = client_facts("numa", &NUMA);
    assert_eq!(numa, numa_reference());
    let mut rack = client_facts("rack-to-chip", &RACK_TO_CHIP);
    rack.remove("entities");
    const GIB: u64 = 1 << 30;
    let reference = rack_to_chip_reference(8 * GIB);
    assert_eq!(rack, reference);
    assert_eq!(64 * 8 * GIB, 512 * GIB);

    let mutated = rack_to_chip_reference(16 * GIB);
    assert_ne!(rack, mutated);
    let differing: Vec<_> = reference
        .keys()
        .filter(|key| reference.get(*key) != mutated.get(*key))
        .collect();
    assert_eq!(differing, ["capacity memory_module"]);
}

const RECORD_IDENTITY: [&str; 11] = [
    "configured_numa_domain_id",
    "configured_numa_socket_id",
    "rack_id",
    "hierarchy_ancestry",
    "start_u",
    "row",
    "position",
    "parent_component",
    "specification_id",
    "specification",
    "specification_sha256",
];

/// Build `design` into `model.sqlite`, inject `stand_ins` into `physical_fact`
/// (`component_stand_ins`) at each target path's owning term, reseal, and open `TargetSession`.
fn stand_in_session(
    design: &str,
    stand_ins: serde_json::Map<String, Value>,
) -> (TargetSession, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let source = support::compile_project(&support::workspace().join(design), dir.path());
    let (_, db) = physical::open_archive(dir.path()).unwrap();
    let stored = std::sync::Arc::new(physical::load_primary(&db).unwrap());
    drop(db);
    let records = fabric_engine::scoped_records::ScopedRecords::new(stored).unwrap();

    {
        let rw = rusqlite::Connection::open(dir.path().join(MODEL_FILE)).unwrap();
        rw.execute(
            "insert or replace into collection values(?1, 1, 'sorted')",
            [Table::ComponentStandIns.name()],
        )
        .unwrap();
        let root_term: u32 = rw
            .query_row(
                "select t.id from snapshot s join physical_term t on t.definition=s.top and t.base is null",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let mut inserted = BTreeSet::new();
        for (path, facts) in &stand_ins {
            let text = facts.to_string();
            if let Ok(at) = records.placement(path) {
                let key = fabric_model::normalized::REL.to_string();
                if inserted.insert((at.term.0, key.clone())) {
                    rw.execute(
                        "insert or replace into physical_fact values(?1, ?2, ?3, ?4)",
                        rusqlite::params![at.term.0, Table::ComponentStandIns.name(), key, text],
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
                                text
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
                    rusqlite::params![root_term, Table::ComponentStandIns.name(), rkey, text],
                )
                .unwrap();
            }
        }
    }
    let seal = physical::seal(&source).unwrap();
    fs::write(dir.path().join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
    let session = support::open_target(&source);
    (session, dir)
}

fn whole_stand_ins<'a>(paths: impl IntoIterator<Item = &'a str>) -> serde_json::Map<String, Value> {
    paths
        .into_iter()
        .map(|path| {
            (
                path.to_owned(),
                json!([{"specification_id":"fixture.whole","selector":"","fact":"",
                    "display":"whole component","authored":null,
                    "actual":"fixture part","reason":"fixture"}]),
            )
        })
        .collect()
}

fn assert_no_spec_property_known(session: &TargetSession, subject: &Value, allow_none: bool) {
    let detail = support::session_inspect(session, subject.clone());
    let properties = detail["properties"].as_object().unwrap();
    let mut stood_in = 0;
    for (name, property) in properties {
        if RECORD_IDENTITY.contains(&name.as_str()) {
            continue;
        }
        assert_ne!(property["state"], "known", "{subject} {name}: {property}");
        if property["state"] == "stand_in" {
            stood_in += 1;
            assert_eq!(property["stand_in"]["actual"], "fixture part");
        }
    }
    assert!(stood_in > 0 || allow_none, "{subject}: {properties:?}");
    if subject["kind"] != "fabric_port" {
        assert_eq!(
            detail["stand_ins"][0]["actual"], "fixture part",
            "{subject}: {detail}"
        );
    }
}

#[test]
fn whole_component_stand_in_leaves_no_spec_derived_property_known() {
    let device = "rack/groups[0]/leaf";
    let subjects = [
        json!({"kind":"device","path":device}),
        json!({"kind":"panel","path":"rack/panel_a"}),
        json!({"kind":"rack","path":"rack"}),
        json!({"kind":"cable","id":"rack/groups[0]/harness"}),
        json!({"kind":"cable","id":"rack/left_leaf_uplink"}),
    ];
    let (session, _dir) = stand_in_session(
        "examples/designs/designer-shuffle/design.v",
        whole_stand_ins(subjects.iter().map(|subject| {
            subject
                .get("path")
                .or_else(|| subject.get("id"))
                .unwrap()
                .as_str()
                .unwrap()
        })),
    );
    let mut subjects = subjects.to_vec();
    subjects.push(
        json!({"kind":"fabric_port","device_path":device,"bank":"ports","path":format!("{device}/l0")}),
    );
    for subject in subjects {
        let rack = subject["kind"] == "rack";
        assert_no_spec_property_known(&session, &subject, rack);
    }
}

#[test]
fn internal_component_stand_in_leaves_no_spec_derived_property_known() {
    let design = "examples/designs/rack-to-chip/design.v";
    let base_dir = tempfile::tempdir().unwrap();
    support::compile_project(&support::workspace().join(design), base_dir.path());
    let (_, db) = physical::open_archive(base_dir.path()).unwrap();
    let fabric = physical::load_primary(&db).unwrap().fabric().unwrap();
    drop(db);

    let instance = &fabric
        .internal_topology
        .as_ref()
        .expect("rack-to-chip has internal topology")
        .instances[0];
    let components: Vec<_> = instance
        .topology
        .components
        .iter()
        .map(|component| (instance.owner_path.clone(), component.id.clone()))
        .collect();
    let kinds: BTreeSet<_> = instance
        .topology
        .components
        .iter()
        .map(|component| json!(component.kind).to_string())
        .collect();
    assert!(kinds.len() >= 4, "{kinds:?}");
    let paths: Vec<String> = components
        .iter()
        .map(|(owner, id)| format!("{owner}/{id}"))
        .collect();
    let (session, _dir) =
        stand_in_session(design, whole_stand_ins(paths.iter().map(String::as_str)));
    for (owner_path, component_id) in &components {
        assert_no_spec_property_known(
            &session,
            &json!({"kind":"internal_component","owner_path":owner_path,
                "component_id":component_id}),
            false,
        );
    }
}

#[test]
fn service_resource_capacity_follows_its_owner_stand_ins() {
    let design = "examples/designs/hdd-stream/design.v";
    let base_dir = tempfile::tempdir().unwrap();
    support::compile_project(&support::workspace().join(design), base_dir.path());
    let (_, db) = physical::open_archive(base_dir.path()).unwrap();
    let fabric = physical::load_primary(&db).unwrap().fabric().unwrap();
    drop(db);

    let instance = fabric
        .internal_topology
        .as_ref()
        .expect("hdd-stream has internal topology")
        .instances
        .iter()
        .find(|instance| {
            instance
                .topology
                .resources
                .iter()
                .filter(|resource| resource.capacity_bytes_per_second.is_some())
                .count()
                >= 2
        })
        .expect("an owner with two known service capacities");
    let owner = instance.owner_path.clone();
    let resources: Vec<String> = instance
        .topology
        .resources
        .iter()
        .map(|resource| resource.id.clone())
        .collect();
    let capacity = |session: &TargetSession, id: &str| {
        let detail = support::session_inspect(
            session,
            json!({
                "kind":"service_resource",
                "scope":{"kind":"internal","owner_path":owner},
                "id":id
            }),
        );
        detail["properties"]["capacity_bytes_per_second"].clone()
    };

    let mut stand_ins = serde_json::Map::new();
    stand_ins.insert(
        owner.clone(),
        json!([{"specification_id":"fixture.part","selector":"/service_resources/0/capacity",
            "fact":"/service_resources/0/capacity","display":"service capacity",
            "authored":null,"actual":"fixture part","reason":"fixture"}]),
    );
    let (session, _dir) = stand_in_session(design, stand_ins);
    let stood = capacity(&session, &resources[0]);
    assert_eq!(stood["state"], "stand_in", "{stood}");
    assert_eq!(stood["stand_in"]["actual"], "fixture part");
    assert_eq!(stood["unit"], "bytes_per_second", "{stood}");
    let sibling = capacity(&session, &resources[1]);
    assert_eq!(sibling["state"], "known", "{sibling}");

    let (session, _dir) = stand_in_session(design, whole_stand_ins([owner.as_str()]));
    for id in &resources {
        let property = capacity(&session, id);
        assert_ne!(property["state"], "known", "{id}: {property}");
    }
}

#[test]
fn configured_cache_geometry_follows_the_owning_computers_evidence() {
    let design = "examples/designs/hpc-node-comparison/design.v";
    let mut stand_ins = serde_json::Map::new();
    stand_ins.insert(
        "lumi_g".into(),
        json!([{"specification_id":"hpc.lumig.node.v1","selector":"/numa/caches/0/capacity_bytes",
            "fact":"/numa/caches/0/capacity_bytes","display":"L3 capacity",
            "authored":null,"actual":"fixture cache","reason":"fixture"}]),
    );
    let (session, _dir) = stand_in_session(design, stand_ins);
    let inspect = |owner: &str, index: usize| {
        let detail = support::session_inspect(
            &session,
            json!({"kind":"internal_component","owner_path":owner,
                   "component_id":format!("cpu/l3[{index}]/cpus")}),
        );
        detail["properties"].clone()
    };
    let first = inspect("lumi_g", 0);
    let capacity = &first["configured_cache_0_capacity_bytes"];
    assert_eq!(capacity["state"], "stand_in", "{capacity}");
    assert_eq!(capacity["stand_in"]["actual"], "fixture cache");
    assert_eq!(capacity["unit"], "bytes");
    assert_eq!(first["configured_cache_0_kind"]["state"], "known");
    assert_eq!(
        inspect("lumi_g", 1)["configured_cache_0_capacity_bytes"]["state"],
        "known"
    );
    let other = inspect("frontier", 0);
    assert_eq!(other["configured_cache_0_id"]["value"], "l3_0");
    assert_eq!(
        other["configured_cache_0_capacity_bytes"]["state"],
        "unknown"
    );
}
