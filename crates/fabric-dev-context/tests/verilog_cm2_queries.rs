//! Full configured 12D corpus sketch over `model.sqlite`, using enforced native-client launch budgets.
//! The expected topology is an independent XOR oracle, never sampled from output.
use crate::support;
use fabric_engine::model_store::SEAL_FILE;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    time::Instant,
};

const BYTES: usize = 134_217_728;
const NODES: usize = 4096;

#[derive(Debug)]
struct Cable {
    endpoints: BTreeSet<String>,
    length_m: f64,
}

fn oracle() -> BTreeMap<String, Cable> {
    let mut expected = BTreeMap::new();
    for node in 0..NODES {
        expected.insert(
            format!("nodes[{node}]/endpoint_cable"),
            Cable {
                endpoints: [
                    format!("nodes[{node}]/endpoint/nic0"),
                    format!("nodes[{node}]/router/p0"),
                ]
                .into(),
                length_m: 1.0,
            },
        );
        for dimension in 0..12 {
            if node & (1 << dimension) == 0 {
                let peer = node ^ (1 << dimension);
                expected.insert(
                    format!(
                        "topology/genblk1/valid/nodes[{node}]/dimensions[{dimension}]/forward/cable"
                    ),
                    Cable {
                        endpoints: [
                            format!("nodes[{node}]/router/p{}", dimension + 2),
                            format!("nodes[{peer}]/router/p{}", dimension + 2),
                        ]
                        .into(),
                        length_m: 2.0,
                    },
                );
            }
        }
    }
    assert_eq!(expected.len(), 28_672);
    expected
}

const DESIGN_DOC: &str = "design.v";
const CUBE_DOC: &str = "../../../libraries/topologies/hypercube.v";

#[test]
fn full_cm2_indexes_projects_and_pages_every_native_fact_under_default_budgets() {
    let begin = Instant::now();
    let root = support::workspace();
    let design_source = root
        .join("examples/designs/cm2-hypercube/design.v")
        .canonicalize()
        .unwrap();
    let cube_source = root
        .join("libraries/topologies/hypercube.v")
        .canonicalize()
        .unwrap();
    let source_documents: BTreeMap<_, _> = [(DESIGN_DOC, &design_source), (CUBE_DOC, &cube_source)]
        .into_iter()
        .map(|(relative, path)| {
            let bytes = fs::read(path).unwrap();
            (
                relative.to_owned(),
                (
                    format!("{:x}", Sha256::digest(&bytes)),
                    String::from_utf8(bytes).unwrap(),
                ),
            )
        })
        .collect();
    let expected = oracle();
    let expected_devices: BTreeSet<_> = (0..NODES)
        .flat_map(|node| {
            [
                format!("nodes[{node}]/router"),
                format!("nodes[{node}]/endpoint"),
            ]
        })
        .collect();
    let expected_ports: BTreeSet<_> = (0..NODES)
        .flat_map(|node| {
            (0..14)
                .map(move |port| format!("nodes[{node}]/router/p{port}"))
                .chain(std::iter::once(format!("nodes[{node}]/endpoint/nic0")))
        })
        .collect();

    let dir = tempfile::tempdir().unwrap();
    let source = support::compile_design("cm2-hypercube", dir.path());
    let model_bytes = fs::metadata(&source).unwrap().len() as usize;
    let seal_bytes = fs::metadata(dir.path().join(SEAL_FILE)).unwrap().len() as usize;
    eprintln!(
        "CM2 model.sqlite={} seal={} {:?}",
        model_bytes,
        seal_bytes,
        begin.elapsed()
    );
    assert!(model_bytes + seal_bytes <= BYTES);

    let model_digest = support::file_digest(&source);
    let before_expansions = fabric_engine::model_store::flat_expansions_on_this_thread();
    let session = support::open_target(&source);
    let deps = support::session_query(&session, "dependencies", json!({})).unwrap();
    assert_eq!(deps["items"].as_array().unwrap().len(), 2);

    // Exhaustively list all 8,192 devices and 61,440 ports, matching the closed-form oracle.
    let device_items = support::session_list_all(&session, &["device"], json!({"page_size": 1000}));
    assert_eq!(device_items.len(), 8192);
    let device_paths: BTreeSet<String> = device_items
        .iter()
        .map(|i| i["entity"]["path"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(device_paths, expected_devices);

    let port_items =
        support::session_list_all(&session, &["fabric_port"], json!({"page_size": 1000}));
    assert_eq!(port_items.len(), 61_440);
    let port_paths: BTreeSet<String> = port_items
        .iter()
        .map(|i| i["entity"]["path"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(port_paths, expected_ports);

    // Page all 28,672 cables at default page_size 100 (287 pages) and verify cursors & order.
    let mut request = json!({"kinds": ["cable"]});
    let mut listed = BTreeSet::new();
    let mut cursors = BTreeSet::new();
    let mut pages = 0;
    loop {
        let body = support::session_query(&session, "list", request.clone()).unwrap();
        assert_eq!(body["authority"]["evidence_level"], "diagnostic_only");
        let items = body["items"].as_array().unwrap();
        assert!(items.len() <= 100);
        for item in items {
            assert!(listed.insert(item["entity"]["id"].as_str().unwrap().to_string()));
        }
        pages += 1;
        if body["next_cursor"].is_null() {
            break;
        }
        assert!(cursors.insert(body["next_cursor"].as_str().unwrap().to_owned()));
        request["cursor"] = body["next_cursor"].clone();
    }
    assert_eq!(listed, expected.keys().cloned().collect());
    assert_eq!(pages, 287);
    assert_eq!(device_items.len() + port_items.len() + listed.len(), 98_304);

    // Inspect and verify connections + producer origins across a representative spread of nodes
    // and all 12 hypercube dimensions (including node 0, interior nodes, and node 4095).
    let sample_nodes = [0usize, 1, 7, 64, 511, 1024, 2048, 4095];
    for node in sample_nodes {
        for suffix in ["router", "endpoint"] {
            let path = format!("nodes[{node}]/{suffix}");
            let detail =
                support::session_inspect(&session, json!({"kind": "device", "path": path}));
            assert_eq!(
                detail["evidence"][0]["source_refs"][0]["sha256"],
                model_digest
            );
            assert_eq!(
                detail["properties"]["height_u"]["value"].as_f64(),
                Some(if suffix == "router" { 1.0 } else { 2.0 })
            );
            assert_eq!(detail["properties"]["rack_id"]["state"], "unknown");
            assert_eq!(detail["properties"]["capacity_bytes"]["state"], "unknown");
            let origin = &detail["producer_origin"];
            assert_eq!(origin["attribution"], "producer");
            assert_eq!(origin["document"]["path"], DESIGN_DOC);
            let (hash, text) = &source_documents[DESIGN_DOC];
            assert_eq!(origin["document"]["sha256"], hash.as_str());
            let decl = if suffix == "router" {
                "cm2_sketch_router router("
            } else {
                "cm2_sketch_endpoint endpoint("
            };
            let line = text.lines().position(|l| l.contains(decl)).unwrap() + 1;
            assert_eq!(origin["span"]["start_line"].as_u64(), Some(line as u64));
        }

        let port_path = format!("nodes[{node}]/router/p0");
        let port_detail = support::session_inspect(
            &session,
            json!({
                "kind": "fabric_port",
                "device_path": format!("nodes[{node}]/router"),
                "bank": "ports",
                "path": port_path
            }),
        );
        assert_eq!(
            port_detail["properties"]["capacity_bytes_per_second"]["state"],
            "unknown"
        );

        let mut sample_cables = vec![format!("nodes[{node}]/endpoint_cable")];
        for dimension in 0..12 {
            let low = node & !(1 << dimension);
            sample_cables.push(format!(
                "topology/genblk1/valid/nodes[{low}]/dimensions[{dimension}]/forward/cable"
            ));
        }
        for cable_id in sample_cables {
            let wanted = &expected[&cable_id];
            let detail =
                support::session_inspect(&session, json!({"kind": "cable", "id": cable_id}));
            assert_eq!(
                detail["properties"]["length_m"]["value"].as_f64(),
                Some(wanted.length_m)
            );
            assert_eq!(
                detail["properties"]["strand_count"]["value"].as_f64(),
                Some(2.0)
            );
            assert_eq!(detail["properties"]["medium"]["value"], "fiber");

            let origin = &detail["producer_origin"];
            let (doc, decl) = if cable_id.starts_with("nodes[") {
                (DESIGN_DOC, " endpoint_cable(")
            } else {
                (CUBE_DOC, " cable(")
            };
            assert_eq!(origin["document"]["path"], doc);
            let (hash, text) = &source_documents[doc];
            assert_eq!(origin["document"]["sha256"], hash.as_str());
            let line = text.lines().position(|l| l.contains(decl)).unwrap() + 1;
            assert_eq!(origin["span"]["start_line"].as_u64(), Some(line as u64));

            let conns = support::session_connections(
                &session,
                json!({"kind": "cable", "id": cable_id}),
                "both",
            )
            .unwrap();
            assert_eq!(conns.len(), 1);
            assert_eq!(conns[0]["kind"], "physical_cable");
            let actual: BTreeSet<String> = ["connector_a", "connector_b"]
                .into_iter()
                .map(|side| {
                    assert_eq!(conns[0][side]["port"]["kind"], "fabric_port");
                    conns[0][side]["port"]["path"].as_str().unwrap().to_owned()
                })
                .collect();
            assert_eq!(actual, wanted.endpoints, "{cable_id}");
        }
    }

    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before_expansions,
        "CM-2 query sweep must never flatten the normalized model"
    );
    eprintln!(
        "CM2 complete default-budget qualification pages={pages} elapsed={:?}",
        begin.elapsed()
    );
}
