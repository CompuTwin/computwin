//! Sealed physical model (`model.sqlite` with `trust/model.sqlite.json`) integration tests for
//! [`TermMachine`], [`TermSession`], and [`TargetSession`]: closed-form analytical entity counts,
//! paging consistency, O(depth) work laws, source-ref citations into `term.<table>`, and tamper
//! guards, with zero flat expansions.
use super::support;
use fabric_dev_context::{
    identity_order::compare_identities, resolve::resolve_machine, service::Cancellation,
    target_session::TargetSession,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

/// T891's staging of minimal copies, shared with the corpus checks of `fabric-verilog`.
#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/minimal.rs"]
mod minimal;

/// The repository root, as `minimal` asks for it.
fn root() -> PathBuf {
    super::support::workspace()
}

const SMALL: [&str; 3] = [
    "lane-shuffle-800g",
    "striped-row-800g",
    "lane-shuffle-two-stage",
];

const MINIMAL: [&str; 2] = ["hyperscale-200mw", "showcase-blue-gene-l"];

const KINDS: [&str; 11] = [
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
    "reachability_domain",
];

fn strip(value: &mut Value) {
    match value {
        Value::Object(object) => {
            object.remove("snapshot");
            if let Some(cursor) = object.get_mut("next_cursor") {
                if !cursor.is_null() {
                    *cursor = json!("<cursor>");
                }
            }
            object.remove("snapshot_fingerprint");
            if object.contains_key("roles") {
                for key in ["uri", "sha256", "bytes"] {
                    object.remove(key);
                }
            }
            if let Some(Value::Object(source)) = object.get_mut("source") {
                for key in ["uri", "sha256"] {
                    source.remove(key);
                }
            }
            if let Some(Value::Array(refs)) = object.get_mut("source_refs") {
                if !refs.is_empty() {
                    assert!(
                        refs.iter().all(|entry| entry["sha256"].is_string()
                            && entry["selector"]["collection"].is_string()),
                        "malformed source references: {refs:?}"
                    );
                    *refs = vec![json!({})];
                }
            }
            for inner in object.values_mut() {
                strip(inner);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(strip),
        _ => {}
    }
}

struct Project {
    _dir: tempfile::TempDir,
    model: PathBuf,
}

impl Project {
    fn root(&self) -> &Path {
        self.model.parent().unwrap()
    }
    fn open(&self) -> TargetSession {
        TargetSession::open(&self.model, &support::options(self.root())).unwrap()
    }
    fn open_frozen(&self) -> TargetSession {
        TargetSession::open_frozen(&self.model, &support::options(self.root())).unwrap()
    }
}

fn design(name: &str) -> PathBuf {
    support::workspace().join(format!("examples/designs/{name}/design.v"))
}

fn term(entry: &Path) -> Project {
    let dir = tempfile::tempdir().unwrap();
    let model = support::compile_term_project(entry, dir.path());
    Project { _dir: dir, model }
}

fn request(session: &TargetSession, mut body: Value) -> String {
    body["contract_version"] = json!(1);
    body["snapshot"] = serde_json::to_value(session.snapshot_handle().unwrap()).unwrap();
    body.to_string()
}

fn query(session: &TargetSession, operation: &str, body: Value) -> Result<Value, String> {
    session
        .query(operation, &request(session, body), Cancellation::default())
        .map(|reply| reply.value().clone())
        .map_err(|error| format!("{error:#}"))
}

fn answers(session: &TargetSession) -> BTreeMap<String, Result<Value, String>> {
    let mut out = BTreeMap::new();
    let cancel = Cancellation::default;
    out.insert(
        "describe".to_owned(),
        Ok(session.describe(cancel()).unwrap().value().clone()),
    );
    out.insert(
        "brief".to_owned(),
        Ok(session.programming_brief(cancel()).unwrap()),
    );
    for kind in KINDS {
        let mut cursor = Value::Null;
        let mut first: Vec<Value> = Vec::new();
        for page in 0..200 {
            let mut body = json!({"kinds": [kind], "page_size": 3});
            if !cursor.is_null() {
                body["cursor"] = cursor.clone();
            }
            let reply = query(session, "list", body);
            let next = reply
                .as_ref()
                .map(|reply| reply["next_cursor"].clone())
                .unwrap_or(Value::Null);
            if page == 0 {
                if let Ok(reply) = &reply {
                    first = reply["items"].as_array().unwrap().clone();
                }
            }
            out.insert(format!("list {kind} page {page}"), reply);
            if next.is_null() {
                break;
            }
            cursor = next;
        }
        for (at, item) in first.iter().enumerate().take(2) {
            out.insert(
                format!("inspect {kind} {at}"),
                query(session, "inspect", json!({"entity": item["entity"]})),
            );
            if kind == "device" || kind == "fabric_port" {
                out.insert(
                    format!("connections {kind} {at}"),
                    query(
                        session,
                        "connections",
                        json!({"entity": item["entity"], "direction": "both"}),
                    ),
                );
            }
        }
    }
    out.insert(
        "list properties".to_owned(),
        query(
            session,
            "list",
            json!({
                "kinds":["device"], "page_size":3, "include_properties":true,
                "properties":["node_kind","specification_id","hierarchy_ancestry"],
            }),
        ),
    );
    out.insert(
        "dependencies".to_owned(),
        query(session, "dependencies", json!({})),
    );
    out.insert(
        "not found".to_owned(),
        query(
            session,
            "inspect",
            json!({"entity": {"kind": "device", "path": "no/such/device"}}),
        ),
    );
    out
}

fn stripped(
    answers: BTreeMap<String, Result<Value, String>>,
) -> BTreeMap<String, Result<Value, String>> {
    answers
        .into_iter()
        .map(|(name, answer)| {
            let answer = answer.map(|mut value| {
                strip(&mut value);
                value
            });
            (name, answer)
        })
        .collect()
}

fn facts(mut relation: Value) -> Value {
    if let Some(map) = relation.as_object_mut() {
        map.remove("evidence");
    }
    relation
}

#[test]
fn a_term_model_that_stores_producer_facts_is_read_without_flattening() {
    use fabric_engine::model_store::physical;
    for name in SMALL {
        let entry = design(name);
        let project = term(&entry);
        let (_, db) = physical::open_archive(project.root()).unwrap();
        let stored = physical::load_primary(&db).unwrap();
        assert!(
            stored.producer.contains_key("optical_budgets"),
            "{name}: {:?}",
            stored.producer.keys().collect::<Vec<_>>()
        );
        let expected_disclosures = stored.disclosures().unwrap();
        drop(db);

        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let session = resolve_machine(
            &project.model,
            None,
            &support::options(project.root()),
            Cancellation::default(),
        )
        .unwrap();
        assert_eq!(
            session.machine().producer(),
            &expected_disclosures,
            "{name}"
        );
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
}

#[test]
fn a_term_session_flattens_nothing() {
    for name in SMALL.iter().chain(MINIMAL.iter()) {
        let entry = minimal::design_path(&format!("examples/designs/{name}/design.v"));
        let term = term(&entry);
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let session = if MINIMAL.contains(name) {
            term.open_frozen()
        } else {
            term.open()
        };
        let out = answers(&session);
        assert!(out["describe"].is_ok(), "{name}");
        assert!(out["brief"].is_ok(), "{name}");
        assert!(out["not found"].is_err(), "{name}");
        session.verify_current(Cancellation::default()).unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "{name}: a term session expanded the model flat"
        );
    }
}

#[test]
fn a_recorded_bound_below_the_design_refuses_nothing() {
    for name in SMALL {
        let entry = design(name);
        let (own, tiny) = (term(&entry), term(&entry));
        let (own, tiny) = (
            stripped(answers(&own.open())),
            stripped(answers(&tiny.open())),
        );
        assert_eq!(own, tiny, "{name}");
    }
}

#[test]
fn the_references_of_a_term_session_cite_the_sealed_model() {
    use fabric_engine::{model_store::physical, scoped_records::ScopedRecords};
    use fabric_model::normalized::{absolutize_str, RowKey, Table};

    let entry = design(SMALL[0]);
    let term = term(&entry);
    let session = term.open();
    let (_, db) = physical::open_archive(term.root()).unwrap();
    let stored = std::sync::Arc::new(physical::load_primary(&db).unwrap());
    let records = ScopedRecords::new(stored.clone()).unwrap();
    let model = &stored.model;
    let listed = query(
        &session,
        "list",
        json!({"kinds": ["device"], "page_size": 5}),
    )
    .unwrap();
    let brief = session.programming_brief(Cancellation::default()).unwrap();
    let check = |item: &Value, source: &Value| {
        assert_eq!(item["entity"]["kind"], "device");
        assert_eq!(item["source_refs"].as_array().unwrap().len(), 1);
        let reference = &item["source_refs"][0];
        assert_eq!(reference["uri"], source["uri"]);
        assert_eq!(reference["sha256"], source["sha256"]);
        let selector = &reference["selector"];
        let table = selector["collection"]
            .as_str()
            .unwrap()
            .strip_prefix("term.")
            .unwrap();
        let table = Table::ALL
            .iter()
            .copied()
            .find(|candidate| candidate.name() == table)
            .unwrap();
        assert!(matches!(table, Table::Computes | Table::Switches));
        let address = selector["path"].as_str().unwrap();
        let owner = records
            .placement(address)
            .unwrap_or_else(|e| panic!("{selector}: {e:#}"));
        let key = RowKey {
            term: owner.term,
            table,
            key: selector["index"].as_str().unwrap().to_owned(),
        };
        let row = model
            .rows
            .get(&key)
            .unwrap_or_else(|| panic!("no stored row for {selector}"));
        assert_eq!(
            absolutize_str(row["path"].as_str().unwrap(), address),
            item["entity"]["path"].as_str().unwrap(),
            "{selector}"
        );
    };
    let items = listed["items"].as_array().unwrap();
    let groups = brief["hardware_groups"].as_array().unwrap();
    assert!(!items.is_empty() && !groups.is_empty());
    for item in items {
        check(item, &listed["source"]);
    }
    for group in groups {
        check(&group["example"], &brief["source"]);
    }
    let connections = query(
        &session,
        "connections",
        json!({
            "entity": items[0]["entity"],
            "direction": "both",
            "page_size": 5,
        }),
    )
    .unwrap();
    let cable = connections["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["kind"] == "physical_cable")
        .unwrap();
    let reference = &cable["evidence"]["source_refs"][0];
    assert_eq!(reference["uri"], connections["source"]["uri"]);
    assert_eq!(reference["sha256"], connections["source"]["sha256"]);
    let selector = &reference["selector"];
    assert_eq!(selector["collection"], "term.cables");
    let owner = selector["path"].as_str().unwrap();
    let term = records.placement(owner).unwrap().term;
    let key = RowKey {
        term,
        table: Table::Cables,
        key: selector["index"].as_str().unwrap().to_owned(),
    };
    assert!(model.rows.contains_key(&key), "{selector}");
    assert_eq!(
        absolutize_str(
            &format!("{}/{key}", fabric_model::normalized::REL, key = key.key),
            owner
        ),
        cable["id"].as_str().unwrap()
    );
}

#[test]
fn the_fingerprint_binds_the_sqlite_pair_and_a_tampered_pair_is_refused() {
    let entry = design(SMALL[0]);
    let first = term(&entry);
    let fingerprint = |project: &Project| {
        project
            .open()
            .snapshot_handle()
            .unwrap()
            .fingerprint
            .to_string()
    };
    let before = fingerprint(&first);
    assert_eq!(before, fingerprint(&first));
    support::compile_term_project(&design("striped-row-800g"), first.root());
    let changed = fingerprint(&first);
    assert_ne!(before, changed);
    support::compile_term_project(&entry, first.root());
    assert_eq!(before, fingerprint(&first));

    let tampered = term(&entry);
    let mut bytes = std::fs::read(&tampered.model).unwrap();
    let at = bytes.len() / 2;
    bytes[at] ^= 1;
    std::fs::write(&tampered.model, bytes).unwrap();
    let error = TargetSession::open(&tampered.model, &support::options(tampered.root())).err();
    let words = format!("{:#}", error.expect("a tampered model opens"));
    assert!(words.contains("system model integrity mismatch"), "{words}");

    for field in ["sha256", "model_id"] {
        let project = term(&entry);
        let seal = project.root().join(fabric_engine::model_store::SEAL_FILE);
        let mut document: Value = serde_json::from_slice(&std::fs::read(&seal).unwrap()).unwrap();
        document[field] = json!(format!("sha256:{}", "0".repeat(64))
            .replace("sha256:", if field == "sha256" { "" } else { "sha256:" }));
        std::fs::write(&seal, serde_json::to_vec(&document).unwrap()).unwrap();
        let error = TargetSession::open(&project.model, &support::options(project.root())).err();
        let words = format!(
            "{:#}",
            error.unwrap_or_else(|| panic!("a tampered seal ({field}) opens"))
        );
        assert!(
            words.contains("system model integrity mismatch"),
            "{field}: {words}"
        );
    }

    let digest = support::file_digest(&first.model);
    let options = support::options(first.root());
    let resolve = |expected: &str| {
        resolve_machine(
            &first.model,
            Some(&expected.parse().unwrap()),
            &options,
            Cancellation::default(),
        )
    };
    let expansions = fabric_engine::model_store::flat_expansions_on_this_thread();
    let session = resolve(&digest).unwrap();
    assert!(session.machine().instances() > 0);
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        expansions
    );
    let wrong = format!("sha256:{}", "1".repeat(64));
    let words = format!(
        "{}",
        resolve(&wrong).err().expect("a wrong digest resolves")
    );
    assert!(
        words.contains("entry differs from expected_source_sha256"),
        "{words}"
    );
}

#[test]
fn a_term_model_has_no_query_index() {
    let entry = design(SMALL[0]);
    let project = term(&entry);
    let _session = TargetSession::open(&project.model, &support::options(project.root())).unwrap();
    assert!(!project.root().join("query-index").exists());
}

#[test]
fn a_frozen_session_on_a_term_project_keeps_its_snapshot_until_verification() {
    let entry = design(SMALL[0]);
    let project = term(&entry);
    let session =
        TargetSession::open_frozen(&project.model, &support::options(project.root())).unwrap();
    let before = session.describe(Cancellation::default()).unwrap();
    let list_req = request(&session, json!({"kinds": ["device"], "page_size": 1}));
    let before_list = session
        .query("list", &list_req, Cancellation::default())
        .unwrap()
        .value()
        .clone();
    let mut bytes = std::fs::read(&project.model).unwrap();
    let at = bytes.len() / 2;
    bytes[at] ^= 1;
    std::fs::write(&project.model, bytes).unwrap();
    let frozen = session.describe(Cancellation::default()).unwrap();
    assert_eq!(before.value(), frozen.value());
    assert_eq!(
        session
            .query("list", &list_req, Cancellation::default())
            .unwrap()
            .value(),
        &before_list
    );
    assert!(session.verify_current(Cancellation::default()).is_err());
    assert!(session.describe(Cancellation::default()).is_err());
    assert!(session
        .query("list", &list_req, Cancellation::default())
        .is_err());

    let project = term(&entry);
    let session =
        TargetSession::open_frozen(&project.model, &support::options(project.root())).unwrap();
    let seal = project.root().join(fabric_engine::model_store::SEAL_FILE);
    let mut bytes = std::fs::read(&seal).unwrap();
    bytes.push(b' ');
    std::fs::write(&seal, bytes).unwrap();
    assert!(session.verify_current(Cancellation::default()).is_err());
}

#[test]
fn cable_record_polarity_distinguishes_direct_and_passive_paths() {
    use fabric_dev_context::{native::ModelKind, term_machine::TermMachine};
    use fabric_model::{materialized::MaterializeDefaults, PolarityType};

    let entry = design("lane-shuffle-800g");
    let term = term(&entry);
    let bytes = std::fs::read(&term.model).unwrap();
    let seal = std::fs::read(ModelKind::seal_of(&term.model).unwrap()).unwrap();
    let machine = TermMachine::open(&term.model, &bytes, &seal).unwrap();

    for (cable, want) in [
        ("plane/leaves[0]/hosts[0]/fiber", Some(PolarityType::TypeA)),
        ("plane/eor/slots[0]/patches[0]/patch", None),
    ] {
        let record = machine
            .records()
            .cable_record(
                cable,
                MaterializeDefaults {
                    length_method: fabric_model::materialized::LengthMethod::Euclidean,
                    slack_pct: 0.0,
                    units: "m",
                    skip_strands: true,
                    skip_bom: true,
                    skip_connectors: false,
                },
            )
            .unwrap();
        assert_eq!(record.cable.polarity, want, "term polarity of {cable}");
    }
}

#[test]
fn reverse_cable_lookup_matches_forward_cable_endpoints_at_every_port() {
    use fabric_dev_context::{
        native::ModelKind, term_machine::TermMachine, term_session::TermSession,
    };
    for name in SMALL {
        let entry = minimal::design_path(&format!("examples/designs/{name}/design.v"));
        let term = term(&entry);
        let bytes = std::fs::read(&term.model).unwrap();
        let seal = std::fs::read(ModelKind::seal_of(&term.model).unwrap()).unwrap();
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let machine = TermMachine::open(&term.model, &bytes, &seal).unwrap();
        let session =
            TermSession::open(&term.model, &support::options(term.root()), false).unwrap();
        let target = term.open();

        // Build the forward port -> cables mapping from the sealed physical_cable relations.
        let mut by_port: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for cable_row in support::session_list_all(&target, &["cable"], json!({})) {
            let id = cable_row["entity"]["id"].as_str().unwrap();
            let rel = session.cable_relation(id).unwrap();
            for side in ["connector_a", "connector_b"] {
                if let Some(port) = rel[side]["port"]["path"].as_str() {
                    by_port
                        .entry(port.to_owned())
                        .or_default()
                        .push(id.to_owned());
                }
            }
        }
        for cables in by_port.values_mut() {
            cables.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
            cables.dedup();
        }

        let mut owner_ports: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for port_row in
            support::session_list_all(&target, &["fabric_port", "panel_port"], json!({}))
        {
            let entity = &port_row["entity"];
            let owner = entity["device_path"]
                .as_str()
                .or_else(|| entity["panel_path"].as_str())
                .unwrap();
            owner_ports
                .entry(owner.to_owned())
                .or_default()
                .push(entity["path"].as_str().unwrap().to_owned());
        }

        for (owner, ports) in &owner_ports {
            let prefix = format!("{owner}/");
            let want: BTreeMap<String, Vec<String>> = by_port
                .iter()
                .filter(|(port, _)| port.starts_with(&prefix))
                .map(|(port, cables)| (port.clone(), cables.clone()))
                .collect();
            for port in ports {
                assert_eq!(
                    machine.cables_at_port(port).unwrap().as_slice(),
                    want.get(port).map(Vec::as_slice).unwrap_or_default(),
                    "{name}: cables at {port}",
                );
            }
            assert_eq!(
                machine.cables_at_ports_under(owner).unwrap(),
                want,
                "{name}: cables under {owner}",
            );
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "{name}: reverse cable lookup expanded flat"
        );
    }
}

#[test]
fn the_term_machine_pages_and_locates_entities_consistently_across_page_sizes() {
    use fabric_dev_context::{
        native::ModelKind,
        term_machine::{EntityKind, TermMachine},
    };
    let all_kinds = [
        EntityKind::Device,
        EntityKind::Panel,
        EntityKind::Rack,
        EntityKind::RackEquipment,
        EntityKind::InternalComponent,
        EntityKind::InternalPort,
        EntityKind::FabricPort,
        EntityKind::Cable,
        EntityKind::PanelPort,
    ];
    for name in SMALL.iter().chain(MINIMAL.iter()) {
        let entry = minimal::design_path(&format!("examples/designs/{name}/design.v"));
        let term = term(&entry);
        let bytes = std::fs::read(&term.model).unwrap();
        let seal = std::fs::read(ModelKind::seal_of(&term.model).unwrap()).unwrap();
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let machine = TermMachine::open(&term.model, &bytes, &seal).unwrap();

        for kind in all_kinds {
            let collect = |limit: usize| {
                let mut cursor = None;
                let mut items = Vec::new();
                loop {
                    let page = machine.page(&[kind], cursor.as_ref(), limit).unwrap();
                    items.extend(page.items);
                    let Some(next) = page.next else {
                        return items;
                    };
                    cursor = Some(next);
                }
            };
            let full = collect(1000);
            let keys: Vec<&str> = full.iter().map(|l| l.key.as_str()).collect();
            fn group_of(kind: EntityKind, key: &str) -> &str {
                match kind {
                    EntityKind::FabricPort | EntityKind::InternalPort => {
                        key.rsplit_once('/').map_or(key, |(g, _)| g)
                    }
                    EntityKind::PanelPort => key
                        .rsplit_once('.')
                        .and_then(|(p, _)| p.rsplit_once('.'))
                        .map_or(key, |(g, _)| g),
                    _ => key,
                }
            }
            let port_grouped = matches!(
                kind,
                EntityKind::FabricPort | EntityKind::PanelPort | EntityKind::InternalPort
            );
            for pair in full.windows(2) {
                if port_grouped {
                    let g0 = group_of(kind, &pair[0].key);
                    let g1 = group_of(kind, &pair[1].key);
                    assert!(
                        fabric_model::path_order::compare_paths(g0, g1)
                            != std::cmp::Ordering::Greater,
                        "{name} {kind:?}: group out of natural order: {g0} vs {g1}",
                    );
                    assert_ne!(pair[0].key, pair[1].key, "{name} {kind:?}: duplicate key");
                } else {
                    assert!(
                        fabric_model::path_order::compare_paths(&pair[0].key, &pair[1].key).is_lt(),
                        "{name} {kind:?}: out of natural order: {} vs {}",
                        pair[0].key,
                        pair[1].key
                    );
                }
            }
            for size in [1usize, 3] {
                let paged = collect(size);
                let paged_keys: Vec<&str> = paged.iter().map(|l| l.key.as_str()).collect();
                assert_eq!(paged_keys, keys, "{name} {kind:?} page {size}");
            }
            let step = (full.len() / 8).max(1);
            for located in full.iter().step_by(step).take(12) {
                let found = machine.locate(kind, &located.key).unwrap().unwrap();
                assert_eq!(found.key, located.key);
                assert_eq!(found.owner, located.owner);
            }
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "{name}: TermMachine paging expanded flat"
        );
    }
}

#[test]
fn the_term_session_lists_served_kinds_consistently_across_page_sizes() {
    use fabric_dev_context::term_session::TermSession;
    let kind_sets: [&[&str]; 12] = [
        &["device"],
        &["rack"],
        &["rack_equipment"],
        &["panel"],
        &["internal_component"],
        &["internal_port"],
        &["fabric_port"],
        &["service_resource"],
        &["cable"],
        &["panel_port"],
        &["reachability_domain"],
        &[
            "rack",
            "device",
            "panel",
            "rack_equipment",
            "internal_component",
            "internal_port",
            "fabric_port",
            "service_resource",
            "cable",
            "panel_port",
            "reachability_domain",
        ],
    ];
    for name in SMALL.iter().chain(MINIMAL.iter()) {
        let entry = minimal::design_path(&format!("examples/designs/{name}/design.v"));
        let term = term(&entry);
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let session =
            TermSession::open(&term.model, &support::options(term.root()), false).unwrap();
        for kinds in kind_sets {
            let walk = |page_size: u64| -> Vec<(Value, Value)> {
                let mut got = Vec::new();
                let mut cursor = Value::Null;
                loop {
                    let mut body = json!({
                        "contract_version": 1,
                        "kinds": kinds,
                        "page_size": page_size,
                        "snapshot": serde_json::to_value(session.snapshot_handle()).unwrap(),
                    });
                    if !cursor.is_null() {
                        body["cursor"] = cursor.clone();
                    }
                    let reply = session
                        .list_entities(
                            &serde_json::from_value(body).unwrap(),
                            Cancellation::default(),
                        )
                        .unwrap()
                        .value()
                        .clone();
                    for item in reply["items"].as_array().unwrap() {
                        let selector = &item["source_refs"][0]["selector"];
                        assert!(
                            selector["collection"]
                                .as_str()
                                .unwrap()
                                .starts_with("term."),
                            "{name}: {selector}"
                        );
                        got.push((item["entity"].clone(), item["label"].clone()));
                    }
                    cursor = reply["next_cursor"].clone();
                    if cursor.is_null() {
                        return got;
                    }
                }
            };
            let baseline = walk(1000);
            for pair in baseline.windows(2) {
                let left = serde_json::to_string(&pair[0].0).unwrap();
                let right = serde_json::to_string(&pair[1].0).unwrap();
                assert!(
                    compare_identities(&left, &right).is_lt(),
                    "{name} {kinds:?}: {left} vs {right}"
                );
            }
            for page_size in [1u64, 3] {
                assert_eq!(
                    walk(page_size),
                    baseline,
                    "{name} {kinds:?} page {page_size}"
                );
            }
        }
        session.verify_current(Cancellation::default()).unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "{name}: the term session expanded the model flat"
        );
    }
}

#[test]
#[should_panic(expected = "malformed source references")]
fn brief_parity_rejects_a_nested_reference_without_its_collection() {
    let mut brief = json!({
        "hardware_groups": [{"example": {"source_refs": [{
            "sha256": format!("sha256:{}", "0".repeat(64)),
            "selector": {"index": "0000000000", "path": "rack/host"},
        }]}}]
    });
    strip(&mut brief);
}

#[test]
fn the_term_session_resolves_describes_and_briefs_consistently() {
    use fabric_dev_context::term_session::TermSession;
    for name in SMALL.iter().chain(MINIMAL.iter()) {
        let entry = minimal::design_path(&format!("examples/designs/{name}/design.v"));
        let term = term(&entry);
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let session =
            TermSession::open(&term.model, &support::options(term.root()), false).unwrap();
        let target = term.open();
        let cancel = Cancellation::default;

        let resolved = session.resolve_metadata(cancel()).unwrap().value().clone();
        let described = session.describe(cancel()).unwrap().value().clone();
        let brief = session.programming_brief(cancel()).unwrap();

        assert_eq!(resolved["source"], described["source"], "{name}");
        assert_eq!(described["snapshot"], brief["snapshot"], "{name}");
        assert_eq!(brief["format"], "computwin.target-programming-brief.v1");
        let groups = brief["hardware_groups"].as_array().unwrap();
        assert!(!groups.is_empty(), "{name}");
        let device_group_sum: u64 = groups
            .iter()
            .filter(|g| g["entity_kind"] == "device")
            .map(|g| g["count"].as_u64().unwrap())
            .sum();
        let listed_devices =
            support::session_list_all(&target, &["device"], json!({"page_size": 1000})).len()
                as u64;
        assert_eq!(device_group_sum, listed_devices, "{name}");

        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "{name}: the term session expanded the model flat"
        );
    }
}

#[test]
fn a_first_page_a_deep_page_and_a_lookup_do_the_same_work_at_two_sizes() {
    use fabric_dev_context::term_machine::{AddressCursor, EntityKind, TermMachine};
    let original = support::workspace().join("examples/designs/hyperscale-200mw");
    let measured = |rows: u32| -> Vec<(u64, u64)> {
        let recipe = minimal::Recipe::from_json(&json!({
            "parameters": {"ROWS": rows, "RACKS": 3, "LEAF_RACKS": 2, "UPLINKS": 2, "SPINES": 2}
        }));
        let staged = minimal::stage(&original, &recipe);
        let project = term(&staged.design);
        let open = || {
            let bytes = std::fs::read(&project.model).unwrap();
            let seal = std::fs::read(
                fabric_dev_context::native::ModelKind::seal_of(&project.model).unwrap(),
            )
            .unwrap();
            TermMachine::open(&project.model, &bytes, &seal).unwrap()
        };
        let all = open()
            .page(&[EntityKind::Device], None, usize::MAX - 1)
            .unwrap();
        assert!(all.items.len() > 8, "{} devices", all.items.len());
        let near_last = &all.items[all.items.len() - 2];
        let last = &all.items[all.items.len() - 1];
        let cursor = AddressCursor {
            address: near_last.owner.clone(),
            kind_rank: 3,
            key: near_last.key.clone(),
        };
        let work = |run: &dyn Fn(&TermMachine)| {
            let machine = open();
            run(&machine);
            machine.records().work()
        };
        vec![
            work(&|m| {
                m.page(&[EntityKind::Device], None, 3).unwrap();
            }),
            work(&|m| {
                m.page(&[EntityKind::Device], Some(&cursor), 3).unwrap();
            }),
            work(&|m| {
                assert!(m.locate(EntityKind::Device, &last.key).unwrap().is_some());
            }),
        ]
    };
    let (small, large) = (measured(2), measured(4));
    assert_eq!(
        small, large,
        "work (cables routed, slices expanded) by operation"
    );
}

#[test]
fn the_term_session_builds_the_physical_cable_relation_matching_connections() {
    use fabric_dev_context::term_session::TermSession;
    let mut compared = 0;
    for name in SMALL.iter().chain(MINIMAL.iter()) {
        let entry = minimal::design_path(&format!("examples/designs/{name}/design.v"));
        let term = term(&entry);
        let target = term.open();
        let session =
            TermSession::open(&term.model, &support::options(term.root()), false).unwrap();
        let cables = query(&target, "list", json!({"kinds": ["cable"], "page_size": 8})).unwrap();
        for item in cables["items"].as_array().unwrap() {
            let id = item["entity"]["id"].as_str().unwrap();
            let relations = query(
                &target,
                "connections",
                json!({"entity": item["entity"], "direction": "both"}),
            )
            .unwrap();
            let mut want = relations["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|relation| relation["kind"] == "physical_cable")
                .unwrap_or_else(|| panic!("{name}: no physical_cable relation of {id}"))
                .clone();
            want.as_object_mut().unwrap().remove("evidence");
            let got = session
                .cable_relation(id)
                .unwrap_or_else(|error| panic!("{name}: {id}: {error}"));
            assert_eq!(want, got, "{name}: {id}");
            compared += 1;
        }
    }
    assert!(compared >= 8, "{compared}");
}

#[test]
fn the_term_session_lists_within_a_scope_and_an_owner_consistently() {
    use fabric_dev_context::term_session::TermSession;
    for name in SMALL.iter().chain(MINIMAL.iter()) {
        let entry = minimal::design_path(&format!("examples/designs/{name}/design.v"));
        let term = term(&entry);
        let target = term.open();
        let session =
            TermSession::open(&term.model, &support::options(term.root()), false).unwrap();
        let first = |kind: &str, field: &str| -> String {
            let reply = query(&target, "list", json!({"kinds": [kind], "page_size": 1})).unwrap();
            reply["items"][0]["entity"][field]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let rack = first("rack", "path");
        let device = first("device", "path");
        let mut requests = vec![
            json!({"kinds": ["device"], "hierarchy_scope": rack}),
            json!({"kinds": ["fabric_port"], "owner_path": device}),
            json!({"no_connect": true}),
        ];
        if *name == "lane-shuffle-800g" {
            requests.push(json!({"kinds":["panel_port"],"owner_path":first("panel", "path")}));
        }
        for scope in ["no/such/scope", device.as_str()] {
            let body = json!({
                "contract_version": 1,
                "kinds": ["device"],
                "hierarchy_scope": scope,
                "snapshot": serde_json::to_value(session.snapshot_handle()).unwrap()
            });
            let got = session
                .list_entities(
                    &serde_json::from_value(body).unwrap(),
                    Cancellation::default(),
                )
                .err()
                .unwrap_or_else(|| panic!("{name}: term accepted scope {scope}"))
                .to_string();
            assert!(got.contains("hierarchy scope"), "{name}: {scope}: {got}");
        }
        for extra in requests {
            let walk = |page_size: u64| -> Vec<Value> {
                let mut got = Vec::new();
                let mut cursor = Value::Null;
                loop {
                    let mut body = extra.clone();
                    body["contract_version"] = json!(1);
                    body["page_size"] = json!(page_size);
                    body["snapshot"] = serde_json::to_value(session.snapshot_handle()).unwrap();
                    if !cursor.is_null() {
                        body["cursor"] = cursor.clone();
                    }
                    let reply = session
                        .list_entities(
                            &serde_json::from_value(body).unwrap(),
                            Cancellation::default(),
                        )
                        .unwrap()
                        .value()
                        .clone();
                    got.extend(
                        reply["items"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(|item| item["entity"].clone()),
                    );
                    cursor = reply["next_cursor"].clone();
                    if cursor.is_null() {
                        return got;
                    }
                }
            };
            let full = walk(1000);
            for page_size in [1u64, 4] {
                assert_eq!(walk(page_size), full, "{name} {extra} page {page_size}");
            }
        }
    }
}

#[test]
fn sealed_owner_pages_report_the_complete_component_and_port_count() {
    let entry = design("fill-in-cpu-node");
    let sealed = term(&entry);
    let sealed = sealed.open_frozen();
    let owner = "Lab/FillIn/machine/host";
    let request = |owner: &str, page_size| {
        json!({
            "owner_path": owner, "page_size": page_size,
            "kinds": ["fabric_port", "internal_component", "internal_port"],
        })
    };
    let full = query(&sealed, "list", request(owner, 100)).unwrap();
    assert_eq!(full["total_count"], 19);
    let identities = |page: &Value| {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["entity"].clone())
            .collect::<Vec<_>>()
    };
    let mut body = request(owner, 4);
    let mut actual = Vec::new();
    loop {
        let page = query(&sealed, "list", body.clone()).unwrap();
        assert_eq!(page["total_count"], 19);
        actual.extend(identities(&page));
        if page["next_cursor"].is_null() {
            break;
        }
        body["cursor"] = page["next_cursor"].clone();
    }
    assert_eq!(actual, identities(&full));
    let wrong_owner = format!("{owner}/missing");
    let got = query(&sealed, "list", request(&wrong_owner, 4)).unwrap();
    assert_eq!(got["total_count"], 0);
    assert_eq!(got["items"], json!([]));
}

#[test]
fn fabric_service_resource_connections_and_switch_transit_reopen() {
    use std::fs;

    let source = tempfile::tempdir().unwrap();
    let entry = design("c-layout-machine");
    let original = entry.parent().unwrap();
    fs::copy(&entry, source.path().join("design.v")).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!([]);
    manifest["sources"]
        .as_array_mut()
        .unwrap()
        .push(json!("services.v"));
    fs::write(source.path().join("design.json"), manifest.to_string()).unwrap();
    let library = fs::read_to_string(root().join("libraries/devices/service_machines.v")).unwrap();
    fs::write(
        source.path().join("services.v"),
        library.replace(
            "module rt_service_c_leaf(inout wire p0, inout wire p1);",
            "module rt_service_c_leaf(inout wire p0, inout wire p1, inout wire p2);",
        ),
    )
    .unwrap();
    let mut specs: Value =
        serde_json::from_slice(&fs::read(original.join("specifications.json")).unwrap()).unwrap();
    let leaf = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "configured.c-layout-machine.leaf.v1")
        .unwrap();
    let mut terminal = leaf["terminals"][1].clone();
    terminal["id"] = json!("p2");
    terminal["logical_index"] = json!(2);
    leaf["terminals"].as_array_mut().unwrap().push(terminal);
    let mut interface = leaf["interfaces"]["p1"].clone();
    interface["binding"]["terminals"] = json!(["p2"]);
    leaf["interfaces"]["p2"] = interface;
    fs::write(source.path().join("specifications.json"), specs.to_string()).unwrap();
    let mut constraints = fs::read_to_string(original.join("constraints.tcl")).unwrap();
    constraints.push_str(
        "\ncreate_network_domain fabric\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins Lab/A/machine/host/nic0] [get_pins Lab/B/machine/host/nic0]] [get_domains fabric]\n",
    );
    fs::write(source.path().join("constraints.tcl"), constraints).unwrap();
    let entry = source.path().join("design.v");
    let term = term(&entry);
    drop(source);

    let entity = json!({
        "kind": "service_resource", "scope": {"kind": "fabric"}, "id": "shared_fabric"
    });
    let flat_expansions = fabric_engine::model_store::flat_expansions_on_this_thread();
    let before = term.open();
    let resource_entities = |session: &TargetSession, page_size| {
        let mut cursor = Value::Null;
        let mut entities = Vec::new();
        loop {
            let mut request = json!({"kinds": ["service_resource"], "page_size": page_size});
            if !cursor.is_null() {
                request["cursor"] = cursor;
            }
            let reply = query(session, "list", request).unwrap();
            entities.extend(
                reply["items"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|item| item["entity"].clone()),
            );
            cursor = reply["next_cursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        entities
    };
    let listed = resource_entities(&before, 100);
    assert_eq!(listed[0], entity);
    assert!(listed[1..]
        .iter()
        .all(|item| item["scope"]["kind"] == "internal"));
    assert_eq!(resource_entities(&before, 1), listed);
    drop(before);

    let reopened = term.open();
    let exported_records = support::session_export_records(&reopened, &["relation"]);
    let exported: BTreeSet<&str> = exported_records
        .iter()
        .map(|r| r["kind"].as_str().unwrap())
        .collect();
    for kind in [
        "fabric_link",
        "fabric_transit",
        "physical_cable",
        "fabric_binding",
        "internal_link",
    ] {
        assert!(exported.contains(kind), "{exported:?}");
    }

    let request = json!({"entity": entity, "direction": "both", "page_size": 100});
    let actual = query(&reopened, "connections", request).unwrap();
    let actual_facts: Vec<Value> = actual["items"]
        .as_array()
        .unwrap()
        .iter()
        .cloned()
        .map(facts)
        .collect();
    assert_eq!(
        actual_facts
            .iter()
            .filter(|item| item["kind"] == "fabric_link")
            .count(),
        2
    );
    assert_eq!(
        actual_facts
            .iter()
            .filter(|item| item["kind"] == "fabric_transit")
            .count(),
        1
    );
    let transit = actual_facts
        .iter()
        .find(|item| item["kind"] == "fabric_transit")
        .unwrap();
    for endpoint in [&transit["from"], &transit["to"]] {
        let ep_conns = query(
            &reopened,
            "connections",
            json!({"entity": endpoint, "direction": "both", "page_size": 100}),
        )
        .unwrap();
        assert!(
            ep_conns["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["kind"] == "fabric_transit"),
            "{endpoint}"
        );
    }

    for kind in ["internal_component", "internal_port"] {
        let items = query(&reopened, "list", json!({"kinds":[kind],"page_size":100})).unwrap();
        let entity = items["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| &item["entity"])
            .find(|entity| entity["owner_path"] == "Lab/A/machine/host")
            .unwrap_or_else(|| panic!("no {kind} on the host: {items}"));
        let actual = query(&reopened, "inspect", json!({"entity": entity})).unwrap();
        assert!(!actual["detail"]["properties"]
            .as_object()
            .unwrap()
            .is_empty());
        assert!(
            actual["detail"]["related_counts"]["relations"]
                .as_u64()
                .unwrap()
                >= 1
        );
    }
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        flat_expansions
    );
}

#[test]
fn site_to_die_regulator_inspect_and_connections_reopen_above_budget() {
    let entry = design("site-to-die");
    let saved = term(&entry);
    let term = saved.open();
    let entity = json!({
        "kind":"internal_component",
        "owner_path":"SITE/hall/row/racks[0]/rack/nodes[0]/node",
        "component_id":"board/buck",
    });
    let scoped = fabric_dev_context::term_session::TermSession::open(
        &saved.model,
        &support::options(saved.root()),
        false,
    )
    .unwrap();
    let owner = entity["owner_path"].as_str().unwrap();
    let view = scoped.machine().view_at(owner).unwrap();
    let instances = &view.internal_topology.as_ref().unwrap().instances;
    assert_eq!(instances.len(), 1);
    assert_eq!(instances[0].owner_path, owner);

    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let actual = query(&term, "inspect", json!({"entity": entity})).unwrap();
    assert_eq!(
        actual["detail"]["properties"]["specification_id"]["value"],
        "site-to-die.buck.v1"
    );
    // The buck regulator connects p12v, vout, and gnd across 3 internal links.
    assert_eq!(actual["detail"]["related_counts"]["relations"], 3);
    let relations: Vec<Value> = query(
        &term,
        "connections",
        json!({"entity": entity, "direction": "both", "page_size": 100}),
    )
    .unwrap()["items"]
        .as_array()
        .unwrap()
        .iter()
        .cloned()
        .map(facts)
        .collect();
    assert_eq!(relations.len(), 3);
    assert!(relations.iter().all(|r| r["kind"] == "internal_link"));
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn site_to_die_variant_nodes_keep_their_shared_bound_specification() {
    use fabric_engine::{model_store::physical, scoped_records::ScopedRecords};

    let entry = design("site-to-die");
    let saved = term(&entry);
    let (_, db) = physical::open_archive(saved.root()).unwrap();
    let stored = std::sync::Arc::new(physical::load_primary(&db).unwrap());
    let records = ScopedRecords::new(stored).unwrap();
    let nodes: Vec<_> = (0..4)
        .map(|index| {
            format!(
                "SITE/hall/row/racks[{}]/rack/nodes[{}]/node",
                index / 2,
                index % 2
            )
        })
        .collect();
    let terms: BTreeSet<_> = nodes
        .iter()
        .map(|path| records.placement(path).unwrap().term)
        .collect();
    assert_eq!(terms.len(), 2, "the fixture must exercise a placed variant");

    let term = saved.open();
    let mut specs_seen = BTreeSet::new();
    let mut digests_seen = BTreeSet::new();
    for path in nodes {
        let actual = query(
            &term,
            "inspect",
            json!({"entity":{"kind":"device","path":path}}),
        )
        .unwrap();
        assert_eq!(
            actual["detail"]["properties"]["specification_id"]["value"],
            "site-to-die.node.v1"
        );
        for (field, set) in [
            ("specification", &mut specs_seen),
            ("specification_sha256", &mut digests_seen),
        ] {
            let prop = &actual["detail"]["properties"][field];
            assert_eq!(prop["state"], "known", "{path} {field}");
            set.insert(prop["value"].as_str().unwrap().to_owned());
        }
    }
    assert_eq!(
        specs_seen.len(),
        1,
        "all 4 variant nodes share one bound specification"
    );
    assert_eq!(digests_seen.len(), 1);

    let brief = term.programming_brief(Cancellation::default()).unwrap();
    let groups: Vec<_> = brief["hardware_groups"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|group| {
            group["entity_kind"] == "device"
                && group["specification"]["id"] == "site-to-die.node.v1"
        })
        .collect();
    assert_eq!(groups.len(), 1, "{groups:?}");
    assert_eq!(groups[0]["count"], 4);
    assert_eq!(groups[0]["specification"]["state"], "known");
}

fn assert_connections_require_canonical_entity(
    term: &TargetSession,
    canonical: Value,
    alias: Value,
) {
    assert!(query(term, "inspect", json!({"entity": canonical})).is_ok());
    assert!(query(
        term,
        "connections",
        json!({"entity": canonical, "direction": "both", "page_size": 100}),
    )
    .is_ok());
    let inspect = query(term, "inspect", json!({"entity": alias})).unwrap_err();
    assert!(inspect.contains("unknown projection entity"), "{inspect}");
    let connections = query(
        term,
        "connections",
        json!({"entity": alias, "direction": "both"}),
    )
    .unwrap_err();
    assert!(
        connections.contains("unknown relation entity"),
        "{connections}"
    );
}

#[test]
fn connections_require_the_panel_owner_and_face() {
    let entry = design("designer-shuffle");
    let saved = term(&entry);
    let term = saved.open();
    let listed = query(&term, "list", json!({"kinds":["panel_port"],"page_size":1})).unwrap();
    let front = listed["items"][0]["entity"].clone();
    assert_eq!(front["kind"], "panel_port");
    let mut wrong_owner = front.clone();
    wrong_owner["panel_path"] = json!("missing/panel");
    let mut wrong_bank = front.clone();
    wrong_bank["bank"] = json!(if front["bank"] == "front" {
        "back"
    } else {
        "front"
    });
    assert_connections_require_canonical_entity(&term, front.clone(), wrong_owner);
    assert_connections_require_canonical_entity(&term, front, wrong_bank);
}

#[test]
fn connections_require_the_exact_internal_owner_split() {
    let entry = design("site-to-die");
    let saved = term(&entry);
    let term = saved.open();
    for kind in ["internal_component", "internal_port"] {
        let listed = query(&term, "list", json!({"kinds":[kind],"page_size":100})).unwrap();
        let entity = listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| &item["entity"])
            .find(|entity| entity["owner_path"].as_str().unwrap().contains('/'))
            .unwrap();
        let (parent, local) = entity["owner_path"]
            .as_str()
            .unwrap()
            .rsplit_once('/')
            .unwrap();
        let mut alias = entity.clone();
        alias["owner_path"] = json!(parent);
        alias["component_id"] = json!(format!(
            "{local}/{}",
            entity["component_id"].as_str().unwrap()
        ));
        assert_connections_require_canonical_entity(&term, entity.clone(), alias);
    }
}

#[test]
fn connections_require_the_exact_internal_resource_scope() {
    let entry = design("c-layout-machine");
    let saved = term(&entry);
    let term = saved.open();
    let listed = query(
        &term,
        "list",
        json!({"kinds":["service_resource"],"page_size":100}),
    )
    .unwrap();
    let entity = listed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["entity"])
        .find(|entity| {
            entity["scope"]["owner_path"]
                .as_str()
                .is_some_and(|owner| owner.contains('/'))
        })
        .expect("the authored machine has a nested internal resource");
    let (parent, local) = entity["scope"]["owner_path"]
        .as_str()
        .unwrap()
        .rsplit_once('/')
        .unwrap();
    let mut alias = entity.clone();
    alias["scope"]["owner_path"] = json!(parent);
    alias["id"] = json!(format!("{local}/{}", entity["id"].as_str().unwrap()));
    assert_connections_require_canonical_entity(&term, entity.clone(), alias);
}

#[test]
fn inspect_declared_domain_cites_the_declaration() {
    use fabric_engine::{model_store::physical, scoped_records::ScopedRecords};
    use fabric_model::normalized::{RowKey, Table};

    let entry = design("lane-shuffle-800g");
    let saved = term(&entry);
    let term = saved.open();
    let (_, db) = physical::open_archive(saved.root()).unwrap();
    let stored = std::sync::Arc::new(physical::load_primary(&db).unwrap());
    let records = ScopedRecords::new(stored.clone()).unwrap();
    let rows = &stored.model.rows;
    let listing = query(&term, "list", json!({"kinds":["reachability_domain"]})).unwrap();
    assert_eq!(listing["items"].as_array().unwrap().len(), 1);
    let entity = &listing["items"][0]["entity"];
    let actual = query(&term, "inspect", json!({"entity": entity})).unwrap();
    assert_eq!(actual["detail"]["members"].as_array().unwrap().len(), 16);
    assert_eq!(actual["detail"]["properties"]["member_count"]["value"], 16);
    let reference = &actual["detail"]["evidence"][0]["source_refs"][0];
    assert_eq!(reference["uri"], actual["source"]["uri"]);
    assert_eq!(reference["sha256"], actual["source"]["sha256"]);
    let selector = &reference["selector"];
    assert_eq!(selector["collection"], "term.domain_decls");
    let owner = records
        .placement(selector["path"].as_str().unwrap())
        .unwrap();
    let key = RowKey {
        term: owner.term,
        table: Table::DomainDecls,
        key: selector["index"].as_str().unwrap().to_owned(),
    };
    assert!(rows.contains_key(&key), "{selector}");

    let term_relations = query(
        &term,
        "connections",
        json!({"entity": entity, "direction": "both"}),
    )
    .unwrap();
    assert!(term_relations["items"].as_array().unwrap().is_empty());
    assert_eq!(term_relations["total_count"], 0);

    let missing = json!({"kind":"reachability_domain","name":"domain:missing"});
    assert!(query(
        &term,
        "connections",
        json!({"entity": missing, "direction": "both"})
    )
    .is_err());
}

#[test]
fn inspect_properties_preserve_producer_origin_and_known_facts() {
    let entry = design("lane-shuffle-800g");
    let saved = term(&entry);
    let term = saved.open();
    let leaf = "plane/leaves[0]/leaf";
    for (entity, keys) in [
        (
            json!({"kind":"device","path":leaf}),
            &["node_kind", "specification", "rack_id"][..],
        ),
        (
            json!({"kind":"fabric_port","path":format!("{leaf}/u0_0"),"device_path":leaf,"bank":"ports"}),
            &["modes", "connector", "direction_hint"][..],
        ),
        (
            json!({"kind":"cable","id":"plane/eor/slots[0]/patches[0]/patch"}),
            &["connector_a", "connector_b", "medium", "length_m"][..],
        ),
    ] {
        let actual = query(&term, "inspect", json!({"entity": entity})).unwrap();
        assert!(
            actual["detail"]["producer_origin"]["span"].is_object(),
            "{entity}"
        );
        for key in keys {
            assert_eq!(
                actual["detail"]["properties"][key]["state"], "known",
                "{entity} {key}"
            );
        }
        assert!(
            actual["detail"]["related_counts"]["relations"]
                .as_u64()
                .unwrap()
                >= 1,
            "{entity}"
        );
    }
}

#[test]
fn term_fabric_links_connect_cable_and_endpoints() {
    let recipe = minimal::Recipe::from_json(&json!({
        "parameters": {"ROWS": 2, "RACKS": 3, "LEAF_RACKS": 2, "UPLINKS": 2, "SPINES": 2}
    }));
    let staged = minimal::stage(design("hyperscale-200mw").parent().unwrap(), &recipe);
    let term = term(&staged.design);
    let session = term.open();

    let spine = "DC/HALL/planes[0]/plane/spine_row/racks[0]/unit/spine";
    let cable = "DC/HALL/planes[0]/leaves[0]/uplinks[0]/cable";
    let port = format!("{spine}/p0");
    let mut expected_links: Option<Vec<Value>> = None;
    for entity in [
        json!({"kind": "device", "path": spine}),
        json!({"kind": "fabric_port", "device_path": spine, "bank": "ports", "path": port}),
        json!({"kind": "cable", "id": cable}),
    ] {
        let links: Vec<Value> = support::session_connections(&session, entity.clone(), "both")
            .unwrap()
            .into_iter()
            .filter(|item| item["kind"] == "fabric_link")
            .map(facts)
            .collect();
        let matching: Vec<Value> = links
            .into_iter()
            .filter(|item| item["segment_cable_ids"] == json!([cable]))
            .collect();
        assert!(
            matching
                .iter()
                .any(|item| item["to"]["path"] == port || item["from"]["path"] == port),
            "term session has no authored link at {entity}: {matching:?}"
        );
        if let Some(prev) = &expected_links {
            assert_eq!(&matching, prev, "{entity}");
        } else {
            expected_links = Some(matching);
        }
    }
}

#[test]
fn the_term_session_serves_connections_consistently_across_page_sizes() {
    use fabric_dev_context::term_session::TermSession;
    let mut compared: BTreeMap<String, usize> = BTreeMap::new();
    for name in SMALL.iter().chain(MINIMAL.iter()) {
        let entry = minimal::design_path(&format!("examples/designs/{name}/design.v"));
        let term = term(&entry);
        let target = term.open();
        let session =
            TermSession::open(&term.model, &support::options(term.root()), false).unwrap();

        let page_conns = |extra: &Value, page_size: u64| -> Result<Vec<Value>, String> {
            let mut cursor = Value::Null;
            let mut items = Vec::new();
            loop {
                let mut body = extra.clone();
                body["page_size"] = json!(page_size);
                if !cursor.is_null() {
                    body["cursor"] = cursor;
                }
                let reply = query(&target, "connections", body)?;
                items.extend(reply["items"].as_array().unwrap().iter().cloned());
                cursor = reply["next_cursor"].clone();
                if cursor.is_null() {
                    return Ok(items);
                }
            }
        };

        for kind in KINDS {
            let listed =
                query(&target, "list", json!({"kinds": [kind], "page_size": 400})).unwrap();
            let items = listed["items"].as_array().unwrap();
            let step = (items.len() / 6).max(1);
            for item in items.iter().step_by(step).take(8) {
                let mut variants = vec![json!({"entity": item["entity"], "direction": "both"})];
                if kind == "device" {
                    variants.push(json!({
                        "entity": item["entity"],
                        "direction": "both",
                        "include_internal_ports": true
                    }));
                    variants.push(json!({"entity": item["entity"], "direction": "outgoing"}));
                }
                for extra in variants {
                    let full: Vec<Value> = page_conns(&extra, 1000)
                        .unwrap()
                        .into_iter()
                        .map(facts)
                        .collect();
                    let small: Vec<Value> = page_conns(&extra, 3)
                        .unwrap()
                        .into_iter()
                        .map(facts)
                        .collect();
                    assert_eq!(small, full, "{name}: {extra}");
                    *compared.entry(kind.to_owned()).or_default() += full.len();

                    if extra["direction"] == "both" && extra.get("include_internal_ports").is_none()
                    {
                        let entity: fabric_dev_context::generated::RtEntityRef =
                            serde_json::from_value(item["entity"].clone()).unwrap();
                        let count = session.relation_count(&entity).unwrap();
                        let mut all_request = extra.clone();
                        all_request["include_internal_ports"] = json!(true);
                        let all: Vec<Value> = page_conns(&all_request, 1000)
                            .unwrap()
                            .into_iter()
                            .map(facts)
                            .collect();
                        assert_eq!(count, all.len(), "{name}: relation_count {extra}");
                        assert_eq!(
                            session.relations_of(&entity).unwrap(),
                            all,
                            "{name}: relations_of {extra}"
                        );
                    }
                }
            }
        }
        let extra =
            json!({"entity": {"kind": "device", "path": "no/such/device"}, "direction": "both"});
        assert!(page_conns(&extra, 3).is_err(), "{name}: unknown entity");
    }
    assert!(compared.values().sum::<usize>() > 100, "{compared:?}");
}

#[test]
fn relation_work_is_the_same_at_two_sizes_of_one_structure() {
    use fabric_dev_context::{generated::RtEntityRef, term_session::TermSession};
    let original = support::workspace().join("examples/designs/hyperscale-200mw");
    let measured = |rows: u32| -> Vec<(String, (u64, u64), usize)> {
        let recipe = minimal::Recipe::from_json(&json!({
            "parameters": {"ROWS": rows, "RACKS": 3, "LEAF_RACKS": 2, "UPLINKS": 2, "SPINES": 2}
        }));
        let staged = minimal::stage(&original, &recipe);
        let project = term(&staged.design);
        let mut out = Vec::new();
        for label in ["internal_component", "internal_port", "fabric_port"] {
            let session =
                TermSession::open(&project.model, &support::options(project.root()), false)
                    .unwrap();
            let listed = session
                .list_entities(
                    &serde_json::from_value(json!({
                        "contract_version": 1,
                        "kinds": [label],
                        "page_size": 1,
                        "snapshot": serde_json::to_value(session.snapshot_handle()).unwrap(),
                    }))
                    .unwrap(),
                    Cancellation::default(),
                )
                .unwrap();
            let entity: RtEntityRef =
                serde_json::from_value(listed.value()["items"][0]["entity"].clone()).unwrap();
            let before = session.machine().records().work();
            let count = session.relation_count(&entity).unwrap();
            let after = session.machine().records().work();
            out.push((
                label.to_owned(),
                (after.0 - before.0, after.1 - before.1),
                count,
            ));
        }
        out
    };
    let (small, large) = (measured(2), measured(4));
    let counts = |sizes: &[(String, (u64, u64), usize)]| -> Vec<usize> {
        sizes
            .iter()
            .filter(|s| s.0 != "fabric_port")
            .map(|s| s.2)
            .collect()
    };
    assert_eq!(counts(&small), counts(&large));
    let work = |sizes: &[(String, (u64, u64), usize)]| -> Vec<(String, (u64, u64))> {
        sizes.iter().map(|s| (s.0.clone(), s.1)).collect()
    };
    assert_eq!(
        work(&small),
        work(&large),
        "work (cables routed, slices expanded) by entity"
    );
}

#[test]
fn site_components_and_internal_ports_page_in_canonical_identity_order() {
    fn identities(session: &TargetSession, kind: &str, size: u64) -> Vec<Value> {
        let mut ids = Vec::new();
        let mut body = json!({"kinds":[kind], "page_size":size});
        loop {
            let page = query(session, "list", body.clone()).unwrap();
            let items = page["items"].as_array().unwrap();
            ids.extend(items.iter().map(|item| item["entity"].clone()));
            if page["next_cursor"].is_null() {
                return ids;
            }
            assert!(!items.is_empty());
            assert!(ids.len() <= page["total_count"].as_u64().unwrap() as usize);
            body["cursor"] = page["next_cursor"].clone();
        }
    }
    let entry = design("site-to-die");
    let native = term(&entry).open_frozen();
    for kind in ["internal_component", "internal_port"] {
        let full = identities(&native, kind, 1000);
        assert!(full.len() > 7);
        for pair in full.windows(2) {
            let left = serde_json::to_string(&pair[0]).unwrap();
            let right = serde_json::to_string(&pair[1]).unwrap();
            assert!(
                compare_identities(&left, &right).is_lt(),
                "{kind}: {left} vs {right}"
            );
        }
        assert_eq!(identities(&native, kind, 7), full, "{kind} page size 7");
    }
}

#[test]
fn reduced_hyperscale_ports_resume_in_contract_order() {
    let entry = minimal::design_path("examples/designs/hyperscale-200mw/design.v");
    let saved = term(&entry);
    let term = saved.open();
    let full = query(
        &term,
        "list",
        json!({"kinds":["fabric_port"],"page_size":1000}),
    )
    .unwrap();
    let expected_first_600: Vec<Value> = full["items"]
        .as_array()
        .unwrap()
        .iter()
        .take(600)
        .map(|item| item["entity"].clone())
        .collect();
    assert_eq!(expected_first_600.len(), 600);

    let mut term_cursor = Value::Null;
    let mut resumed = Vec::new();
    for page in 0..6 {
        let mut body = json!({"kinds":["fabric_port"],"page_size":100});
        if !term_cursor.is_null() {
            body["cursor"] = term_cursor;
        }
        let got =
            query(&term, "list", body).unwrap_or_else(|err| panic!("term page {page}: {err}"));
        resumed.extend(
            got["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["entity"].clone()),
        );
        assert_eq!(got["total_count"], full["total_count"]);
        term_cursor = got["next_cursor"].clone();
        assert!(!term_cursor.is_null());
    }
    assert_eq!(resumed, expected_first_600);
}

#[test]
fn saved_harness_connections_and_inspection_preserve_assembly_declaration() {
    let entry = design("designer-shuffle");
    let saved = term(&entry);
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let term = saved.open();
    let exported: BTreeSet<String> =
        support::session_export_records(&term, &["device", "relation"])
            .into_iter()
            .filter_map(|r| r.get("kind").and_then(Value::as_str).map(str::to_owned))
            .collect();
    assert!(exported.contains("cable_assembly"), "{exported:?}");

    let harness = json!({"kind":"cable","id":"rack/groups[0]/harness"});
    let connections = |session: &TargetSession, entity: &Value| {
        query(
            session,
            "connections",
            json!({"entity":entity,"direction":"both"}),
        )
        .unwrap_or_else(|error| panic!("{entity}: {error}"))
    };
    let got_conns = connections(&term, &harness);
    let assembly = &got_conns["items"][0];
    assert_eq!(assembly["kind"], "cable_assembly");
    let terminals = assembly["terminals"].as_array().unwrap();
    assert_eq!(terminals.len(), 5);
    assert!(terminals
        .iter()
        .any(|terminal| terminal["common_lane"].is_object()));
    let ports: BTreeSet<_> = terminals
        .iter()
        .flat_map(|terminal| {
            std::iter::once(&terminal["bind_port"])
                .chain(terminal["lane_ports"].as_array().into_iter().flatten())
        })
        .filter(|port| port.is_object())
        .map(Value::to_string)
        .collect();
    assert!(ports.len() >= 5);
    for entity in std::iter::once(harness.clone())
        .chain(ports.iter().map(|port| serde_json::from_str(port).unwrap()))
    {
        let got = connections(&term, &entity);
        assert!(
            got["items"]
                .as_array()
                .unwrap()
                .iter()
                .any(|relation| relation["id"] == harness["id"]),
            "{entity}"
        );
    }

    let got = query(&term, "inspect", json!({"entity":harness})).unwrap();
    assert_eq!(
        got["detail"]["properties"]["assembly_terminals"]["value"],
        json!(5.0)
    );
    let authored = std::fs::read_to_string(&entry).unwrap();
    let origin = &got["detail"]["producer_origin"];
    assert_eq!(origin["attribution"], "producer");
    assert_eq!(origin["document"]["path"], "design.v");
    assert_eq!(
        format!("sha256:{}", origin["document"]["sha256"].as_str().unwrap()),
        support::file_digest(&entry)
    );
    let span = &origin["span"];
    let line = span["start_line"].as_u64().unwrap() as usize;
    let column = span["start_column"].as_u64().unwrap() as usize;
    let declaration = authored.lines().nth(line - 1).unwrap();
    assert!(
        declaration[column - 1..].starts_with("harness("),
        "{span}: {declaration}"
    );
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );

    let (_, db) = fabric_engine::model_store::physical::open_archive(saved.root()).unwrap();
    let stored = fabric_engine::model_store::physical::load_for_graph(&db).unwrap();
    let origins = stored.fabric().unwrap().source_origins.unwrap();
    let location = &origins.locations[origins.cables[harness["id"].as_str().unwrap()] as usize];
    assert_eq!(
        json!(origins.documents[location.document as usize]),
        origin["document"]
    );
    assert_eq!(json!(location.span), origin["span"]);
}

#[test]
fn selected_export_keeps_sealed_logical_link_endpoints_and_natural_order() {
    use fabric_engine::model_store::{self, physical, MODEL_FILE, SEAL_FILE};
    use fabric_model::normalized::Table;
    use fabric_model::optical::ConstraintMode;
    use std::fs;

    let entry = design("site-to-die");
    let baseline = term(&entry);
    let session = baseline.open();
    let listed = query(
        &session,
        "list",
        json!({"kinds":["fabric_port"],"page_size":2}),
    )
    .unwrap();
    let from = listed["items"][0]["entity"].clone();
    let to = listed["items"][1]["entity"].clone();
    let owner = from["device_path"].as_str().unwrap().to_owned();

    let saved = tempfile::tempdir().unwrap();
    physical::build_archive(&entry, saved.path(), ConstraintMode::Strict, false).unwrap();
    let path = saved.path().join(MODEL_FILE);
    {
        let rw = rusqlite::Connection::open(&path).unwrap();
        let has_instances: bool = rw
            .query_row(
                "select present from collection where name=?1",
                [Table::TopoInstances.name()],
                |r| r.get(0),
            )
            .unwrap();
        assert!(has_instances);
        let root: u32 = rw
            .query_row(
                "select t.id from snapshot s join physical_term t on t.definition=s.top and t.base is null",
                [],
                |r| r.get(0),
            )
            .unwrap();
        let table = Table::TopoLogicalLinks.name();
        rw.execute(
            "insert or replace into collection values(?1, 1, null)",
            [table],
        )
        .unwrap();
        for (row, id) in ["probe-link[10]", "probe-link[2]"].iter().enumerate() {
            let value = json!({
                "id":id,"owner_path":owner,"from_port":from["path"],"to_port":to["path"],
                "mode":{"protocol":"nvlink","generation":5},"physical_realization":"unknown"
            });
            rw.execute(
                "insert into physical_fact values(?1, ?2, ?3, ?4)",
                rusqlite::params![root, table, format!("{row:010}"), value.to_string()],
            )
            .unwrap();
        }
    }
    let seal = physical::seal(&path).unwrap();
    fs::write(saved.path().join(SEAL_FILE), seal.to_json().unwrap()).unwrap();

    let output = saved.path().join("relations.jsonl");
    let before = model_store::flat_expansions_on_this_thread();
    let target = TargetSession::open_frozen(&path, &support::options(saved.path())).unwrap();
    let receipt = target
        .export(&["relation"], &output, Cancellation::default())
        .unwrap();
    let records = fs::read_to_string(output).unwrap();
    let logical: Vec<Value> = records
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|record| record["kind"] == "logical_internal_link")
        .collect();
    assert_eq!(logical.len(), 2);
    for (record, (id, row)) in logical.iter().zip([
        ("probe-link[2]", "0000000001"),
        ("probe-link[10]", "0000000000"),
    ]) {
        assert_eq!(record["id"], id);
        assert_eq!(record["owner_path"], owner);
        assert_eq!(record["from"], from);
        assert_eq!(record["to"], to);
        assert_eq!(record["mode"], json!({"protocol":"nvlink","generation":5}));
        assert_eq!(record["physical_realization"], "unknown");
        let reference = &record["evidence"]["source_refs"][0];
        assert_eq!(reference["sha256"], receipt.evidence.sha256);
        assert_eq!(reference["selector"]["index"], row);
        assert_eq!(reference["selector"]["path"], "");
        assert_eq!(
            reference["selector"]["collection"],
            "term.internal_topology.logical_links"
        );
    }
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
}

#[test]
fn internal_service_resources_order_before_child_cells_escape_ids_and_count_owner() {
    use fabric_engine::model_store::{physical, MODEL_FILE, SEAL_FILE};
    use fabric_model::normalized::{Table, REL};
    use std::fs;

    let saved = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", saved.path());
    let path = saved.path().join(MODEL_FILE);

    // Find the rack placement's term and a child placement's term (servers[0]/host or similar)
    // and attach internal service_resources to both so the parent resource `z.pool` and `a/escaped`
    // must sort ahead of the child cell's `a.child`.
    let (parent_owner, child_owner) = {
        let rw = rusqlite::Connection::open(&path).unwrap();
        let root_def: String = rw
            .query_row("select top from snapshot", [], |r| r.get(0))
            .unwrap();
        let (rack_def, rack_term): (String, u32) = rw
            .query_row(
                "select c.child, t.id from cell c join physical_term t on t.definition=c.child and t.base is null where c.owner=?1 and c.name='rack'",
                [root_def],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let (child_local, child_term): (String, u32) = rw
            .query_row(
                "select c.name, t.id from cell c join physical_term t on t.definition=c.child and t.base is null where c.owner=?1 and c.name='tor_a_switch'",
                [rack_def],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let table = Table::TopoInstances.name();
        rw.execute(
            "insert or replace into collection values(?1, 1, null)",
            [table],
        )
        .unwrap();
        let parent_value = json!({
            "owner_path": format!("{REL}"),
            "template": "parent_pool",
            "topology": {
                "components": [],
                "resources": [
                    {"id": "z.pool", "capacity_bytes_per_second": 1000},
                    {"id": "a/escaped", "capacity_bytes_per_second": 2000}
                ],
                "links": []
            },
            "bindings": []
        });
        rw.execute(
            "insert into physical_fact values(?1, ?2, ?3, ?4)",
            rusqlite::params![rack_term, table, "9999999990", parent_value.to_string()],
        )
        .unwrap();
        let existing_child: Option<(String, String)> = rw
            .query_row(
                "select key, value from physical_fact where term=?1 and collection=?2 limit 1",
                rusqlite::params![child_term, table],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok();
        if let Some((row_key, raw)) = existing_child {
            let mut val: Value = serde_json::from_str(&raw).unwrap();
            val["topology"]["resources"] = json!([
                {"id": "a.child", "capacity_bytes_per_second": 500}
            ]);
            rw.execute(
                "update physical_fact set value=?1 where term=?2 and collection=?3 and key=?4",
                rusqlite::params![val.to_string(), child_term, table, row_key],
            )
            .unwrap();
        } else {
            let child_value = json!({
                "owner_path": format!("{REL}"),
                "template": "child_pool",
                "topology": {
                    "components": [],
                    "resources": [
                        {"id": "a.child", "capacity_bytes_per_second": 500}
                    ],
                    "links": []
                },
                "bindings": []
            });
            rw.execute(
                "insert into physical_fact values(?1, ?2, ?3, ?4)",
                rusqlite::params![child_term, table, "9999999990", child_value.to_string()],
            )
            .unwrap();
        }
        ("rack".to_owned(), format!("rack/{child_local}"))
    };
    let seal = physical::seal(&path).unwrap();
    fs::write(saved.path().join(SEAL_FILE), seal.to_json().unwrap()).unwrap();

    let target = TargetSession::open(&source, &support::options(saved.path())).unwrap();
    let full = query(
        &target,
        "list",
        json!({"kinds": ["service_resource"], "page_size": 100}),
    )
    .unwrap();
    let full_entities: Vec<&Value> = full["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["entity"])
        .collect();
    let expected = vec![
        json!({"kind": "service_resource", "id": "a/escaped", "scope": {"kind": "internal", "owner_path": parent_owner}}),
        json!({"kind": "service_resource", "id": "z.pool", "scope": {"kind": "internal", "owner_path": parent_owner}}),
        json!({"kind": "service_resource", "id": "a.child", "scope": {"kind": "internal", "owner_path": child_owner}}),
    ];
    for want in &expected {
        assert!(
            full_entities.contains(&want),
            "missing {want} in {full_entities:?}"
        );
    }
    let positions: Vec<usize> = expected
        .iter()
        .map(|want| full_entities.iter().position(|e| *e == want).unwrap())
        .collect();
    assert!(
        positions.windows(2).all(|w| w[0] < w[1]),
        "expected parent internal resources before child cell's resource: {full_entities:?}"
    );

    // Cursor paging at page_size=1 must reproduce the exact same order.
    let mut cursor: Option<Value> = None;
    let mut paged = Vec::new();
    loop {
        let mut req = json!({"kinds": ["service_resource"], "page_size": 1});
        if let Some(c) = cursor {
            req["cursor"] = c;
        }
        let page = query(&target, "list", req).unwrap();
        paged.extend(
            page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item["entity"].clone()),
        );
        if page["next_cursor"].is_null() {
            break;
        }
        cursor = Some(page["next_cursor"].clone());
    }
    assert_eq!(
        paged,
        full_entities.into_iter().cloned().collect::<Vec<_>>()
    );

    // owner_path-filtered service_resource listing must populate exact total_count.
    let owned_page = query(
        &target,
        "list",
        json!({"kinds": ["service_resource"], "owner_path": parent_owner, "page_size": 1}),
    )
    .unwrap();
    assert_eq!(owned_page["total_count"], 2);

    // inspect and connections must locate escaped internal service_resource IDs consistently.
    let escaped_entity = &expected[0];
    let inspected = query(&target, "inspect", json!({"entity": escaped_entity})).unwrap();
    assert_eq!(inspected["detail"]["entity"], *escaped_entity);
    let conns = query(
        &target,
        "connections",
        json!({"entity": escaped_entity, "direction": "both", "page_size": 10}),
    )
    .unwrap();
    assert_eq!(conns["entity"], *escaped_entity);
}

#[test]
fn direct_term_session_queries_enforce_freshness_in_strict_mode() {
    use fabric_dev_context::{
        generated::{
            RtConnectionsRequest, RtInspectRequest, RtListComponentsRequest,
            RtListDependenciesRequest, RtValidateRequest,
        },
        term_session::{TermSession, TermSessionError},
    };
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", dir.path());
    let opts = support::options(dir.path());
    let setup = TermSession::open(&source, &opts, false).unwrap();
    let handle = setup.snapshot_handle();
    let list_req: RtListComponentsRequest = serde_json::from_value(json!({
        "contract_version": 1,
        "snapshot": handle,
        "kinds": ["device"],
        "page_size": 10,
    }))
    .unwrap();
    let devices = setup
        .list_entities(&list_req, Cancellation::default())
        .unwrap();
    let device_entity = devices.value()["items"][0]["entity"].clone();
    let cable_req: RtListComponentsRequest = serde_json::from_value(json!({
        "contract_version": 1,
        "snapshot": handle,
        "kinds": ["cable"],
        "page_size": 10,
    }))
    .unwrap();
    let cables = setup
        .list_entities(&cable_req, Cancellation::default())
        .unwrap();
    let cable_id = cables.value()["items"][0]["entity"]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let entity_ref: fabric_dev_context::generated::RtEntityRef =
        serde_json::from_value(device_entity.clone()).unwrap();

    let open_mutated = || {
        let dir = tempfile::tempdir().unwrap();
        let src = support::copy_fixture("scoped-entities", dir.path());
        let opts = support::options(dir.path());
        let session = TermSession::open(&src, &opts, false).unwrap();
        let mut bytes = fs::read(&src).unwrap();
        bytes[5] ^= 1;
        fs::write(&src, bytes).unwrap();
        (dir, session)
    };

    let (_d, s) = open_mutated();
    let req: RtListComponentsRequest = serde_json::from_value(json!({
        "contract_version": 1, "snapshot": s.snapshot_handle(), "kinds": ["device"], "page_size": 10
    }))
    .unwrap();
    assert!(matches!(
        s.list_entities(&req, Cancellation::default()),
        Err(TermSessionError::Changed(_))
    ));

    let (_d, s) = open_mutated();
    let req: RtInspectRequest = serde_json::from_value(json!({
        "contract_version": 1, "snapshot": s.snapshot_handle(), "entity": device_entity
    }))
    .unwrap();
    assert!(matches!(
        s.inspect(&req, Cancellation::default()),
        Err(TermSessionError::Changed(_))
    ));

    let (_d, s) = open_mutated();
    let req: RtValidateRequest = serde_json::from_value(json!({
        "contract_version": 1, "snapshot": s.snapshot_handle(), "policy": "diagnostic_review"
    }))
    .unwrap();
    assert!(matches!(
        s.validate(&req, Cancellation::default()),
        Err(TermSessionError::Changed(_))
    ));

    let (_d, s) = open_mutated();
    let req: RtListDependenciesRequest = serde_json::from_value(json!({
        "contract_version": 1, "snapshot": s.snapshot_handle(), "page_size": 10
    }))
    .unwrap();
    assert!(matches!(
        s.list_dependencies(&req, Cancellation::default()),
        Err(TermSessionError::Changed(_))
    ));

    let (_d, s) = open_mutated();
    let req: RtConnectionsRequest = serde_json::from_value(json!({
        "contract_version": 1, "snapshot": s.snapshot_handle(), "entity": device_entity, "direction": "both", "page_size": 10
    }))
    .unwrap();
    assert!(matches!(
        s.list_connections(&req, Cancellation::default()),
        Err(TermSessionError::Changed(_))
    ));

    let (_d, s) = open_mutated();
    assert!(matches!(
        s.cable_relation(&cable_id),
        Err(TermSessionError::Changed(_))
    ));

    let (_d, s) = open_mutated();
    assert!(matches!(
        s.relations_of(&entity_ref),
        Err(TermSessionError::Changed(_))
    ));
}

#[test]
fn term_session_preserves_store_errors_separately_from_cursor_errors() {
    use fabric_dev_context::{
        generated::RtListComponentsRequest,
        pagination::PageError,
        term_session::{TermSession, TermSessionError},
    };
    use fabric_engine::model_store::{physical, SEAL_FILE};
    use fabric_model::normalized::{Table, REL};
    use std::fs;

    let dir = tempfile::tempdir().unwrap();
    let source = support::copy_fixture("scoped-entities", dir.path());
    {
        let rw = rusqlite::Connection::open(&source).unwrap();
        let root_def: String = rw
            .query_row("select top from snapshot", [], |r| r.get(0))
            .unwrap();
        let (rack_def, rack_term): (String, u32) = rw
            .query_row(
                "select c.child, t.id from cell c join physical_term t on t.definition=c.child and t.base is null where c.owner=?1 and c.name='rack'",
                [&root_def],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        let tor_a: u32 = rw
            .query_row(
                "select t.id from cell c join physical_term t on t.definition=c.child and t.base is null where c.owner=?1 and c.name='tor_a_switch'",
                [&rack_def],
                |r| r.get(0),
            )
            .unwrap();
        let topo_table = Table::TopoInstances.name();
        rw.execute(
            "insert or replace into collection values(?1, 1, null)",
            [topo_table],
        )
        .unwrap();
        // Put a valid empty internal topology on `rack` (whose term precedes `tor_a_switch`) so
        // `has_internal_topology()` stops before reading `tor_a_switch`.
        let rack_topo = json!({
            "owner_path": format!("{REL}"),
            "template": "rack_topo",
            "topology": {"components": [], "resources": [], "links": []},
            "bindings": []
        });
        rw.execute(
            "insert into physical_fact values(?1, ?2, ?3, ?4)",
            rusqlite::params![rack_term, topo_table, "0000000000", rack_topo.to_string()],
        )
        .unwrap();
        let table = Table::Switches.name();
        rw.execute(
            "insert or replace into collection values(?1, 1, null)",
            [table],
        )
        .unwrap();
        // Insert an invalid switch payload (valid JSON, missing required Switch fields)
        // on `rack/tor_a_switch` so `metadata()` succeeds at `rack`, `check_hierarchy_scope("rack")`
        // succeeds, and `parts_at` fails with TermError::Store inside `machine.page_scoped` with cursor: None.
        rw.execute(
            "insert into physical_fact values(?1, ?2, ?3, ?4)",
            rusqlite::params![tor_a, table, "corrupt_switch", "{}"],
        )
        .unwrap();
    }
    let seal = physical::seal(&source).unwrap();
    fs::write(dir.path().join(SEAL_FILE), seal.to_json().unwrap()).unwrap();

    let session = TermSession::open(&source, &support::options(dir.path()), false).unwrap();
    // Use `hierarchy_scope: "rack"` so `listing_total` is skipped and `page_scoped` runs inside
    // `page_walk` (where `TermError::Store` was previously turned into `PageError::InvalidCursor`).
    let req: RtListComponentsRequest = serde_json::from_value(json!({
        "contract_version": 1,
        "snapshot": session.snapshot_handle(),
        "kinds": ["device"],
        "hierarchy_scope": "rack",
        "page_size": 10,
    }))
    .unwrap();
    let err = session
        .list_entities(&req, Cancellation::default())
        .unwrap_err();
    assert!(
        matches!(err, TermSessionError::Page(_))
            && !matches!(err, TermSessionError::Page(PageError::InvalidCursor)),
        "store error with cursor=None must be a non-cursor Page error, got {err:?}"
    );
}
