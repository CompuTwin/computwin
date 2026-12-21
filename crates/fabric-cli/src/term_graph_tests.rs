//! In-process tests of the graph beside a sealed term model (RT-ARCH-833 piece R2).
use crate::cli::ValidateFormat;
use crate::cmd::{cmd_analyze, cmd_info, cmd_inspect, cmd_trace, cmd_validate, AuthorityPolicy};
use crate::term_graph::*;
use anyhow::Result;
use fabric_analysis::RoutingPolicy;
use fabric_engine::model_store::Seal;
use fabric_graph::{NodeType, GRAPH_FORMAT_FILES};
use fabric_model::normalized::Table;
use std::path::{Path, PathBuf};

#[allow(dead_code)]
#[path = "../../fabric-engine/tests/support/hyperscale_closed_form.rs"]
mod closed_form;
#[allow(dead_code)]
#[path = "../../fabric-engine/tests/support/hyperscale_inventory.rs"]
pub(crate) mod formulas;
#[path = "../../fabric-engine/tests/support/shared_placement_law.rs"]
mod shared_placement_law;

/// Small designs that build both ways.
pub(crate) const SMALL: [&str; 3] = [
    "lane-shuffle-800g",
    "striped-row-800g",
    "lane-shuffle-two-stage",
];

pub(crate) fn design(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs")
        .join(name)
        .join("design.v")
}

/// A term project of `design`: built via `cmd_build` in process.
pub(crate) fn term_project(design: &Path) -> (tempfile::TempDir, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let output = root.path().join("out.graph");
    crate::cmd::cmd_build(
        design,
        &output,
        false,
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
    )
    .unwrap();
    (root, output)
}

/// Derive a `FabricGraph` directly from a sealed `model.sqlite` archive.
pub(crate) fn query_graph(archive: &Path) -> (tempfile::TempDir, fabric_graph::FabricGraph) {
    let seal = seal_of(archive);
    let stored = fabric_engine::model_store::read_sealed(&archive.join(MODEL_FILE), &seal).unwrap();
    crate::term_query_graph::open(std::sync::Arc::new(stored)).unwrap()
}

fn validate(dir: &Path, sources: Option<&Path>) -> Result<()> {
    cmd_validate(
        dir,
        None,
        &[],
        ValidateFormat::Text,
        None,
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
        sources,
    )
}

pub(crate) fn seal_of(dir: &Path) -> Seal {
    Seal::from_json(&std::fs::read(dir.join(SEAL_FILE)).unwrap()).unwrap()
}

pub(crate) fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

pub(crate) fn words<T>(result: Result<T>) -> String {
    match result {
        Ok(_) => panic!("expected an error"),
        Err(error) => format!("{error:#}"),
    }
}

pub(crate) fn assert_saved_reachability_matches_graphir(
    archive: &Path,
    graph: &fabric_graph::FabricGraph,
    expected_pairs: [(u64, u64); 2],
) {
    let (stored, seal) = crate::term_analyze::load_verified_with_seal(archive).unwrap();
    assert!(seal.graph.is_none());
    let no_failures = fabric_graph::FailureSet::new();
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    for (routing, expected_pairs) in [RoutingPolicy::Any, RoutingPolicy::ValleyFree]
        .into_iter()
        .zip(expected_pairs)
    {
        let oracle = fabric_analysis::FailureSimulator::with_routing(graph, routing).unwrap();
        let pairs = oracle.required_pair_counts(&no_failures).unwrap();
        assert_eq!(pairs, expected_pairs, "{routing:?}");
        let census = oracle.compute_tier_reachability(&no_failures).unwrap();
        let witness = crate::cmd::longest_required_path(graph, routing).unwrap();
        let actual = crate::term_analyze::reachability_from_model(&stored, false, routing)
            .unwrap()
            .unwrap_or_else(|| panic!("saved {routing:?} omitted pairs {pairs:?} and {witness:?}"));
        assert_eq!((actual.reachable_pairs, actual.required_pairs), pairs);
        assert_eq!(actual.report, census);
        assert_eq!(actual.longest, witness);
        for input in [archive.to_path_buf(), archive.join(MODEL_FILE)] {
            cmd_analyze(&input, true, false, false, None, routing).unwrap();
        }
    }
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

fn assert_info_matches_flat(term: &Path, graph: &fabric_graph::FabricGraph) {
    use crate::cmd::{
        flat_degree_lines, flat_kind_lines, flat_tier_lines, info_header, reachability_line,
    };

    let scope = graph.reachability_scope().unwrap();
    let endpoints = graph
        .vertices()
        .filter(|vertex| scope.domain_of(vertex.index()).is_some())
        .count() as u64;
    let mut expect = info_header(graph.name(), graph.num_vertices(), Some(graph.num_edges()));
    expect.extend([String::new(), "Vertex kinds:".to_owned()]);
    expect.extend(flat_kind_lines(graph));
    expect.extend([String::new(), "Switch tiers:".to_owned()]);
    expect.extend(flat_tier_lines(graph).unwrap());
    expect.extend([
        String::new(),
        reachability_line(scope.domain_count() as u64, endpoints),
    ]);
    expect.extend([String::new(), "Degree statistics (exact):".to_owned()]);
    expect.extend(flat_degree_lines(graph).unwrap());
    let info = crate::info::served(term).unwrap();
    assert!(info.refused.is_empty(), "{:?}", info.refused);
    assert_eq!(info.lines, expect);
}

#[test]
fn sealed_info_matches_each_inferred_reachability_contract() {
    let stage = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for shared in ["specifications", "libraries"] {
        std::os::unix::fs::symlink(repo.join(shared), stage.path().join(shared)).unwrap();
    }
    for (case, rtl, expected) in [
        ("attached", None, (1, 8)),
        (
            "isolated",
            Some(
                "module design; rt_server left(.uplink()); rt_server right(.uplink()); endmodule\n",
            ),
            (2, 2),
        ),
        (
            "empty",
            Some(
                "module design;\n\
                 wire [15:0] a, b; rt_leaf16 leaf(.p(a)); rt_spine16 spine(.p(b));\n\
                 rt_fiber #(.LENGTH_MM(1000)) cable(.a(a[0]), .b(b[0]));\n\
                 endmodule\n",
            ),
            (1, 0),
        ),
    ] {
        let source = stage.path().join("examples/designs").join(case);
        copy_dir(design("minimal-leaf-spine").parent().unwrap(), &source);
        let input = source.join("design.v");
        if let Some(rtl) = rtl {
            std::fs::write(&input, rtl).unwrap();
            std::fs::write(source.join("constraints.tcl"), "").unwrap();
        }
        let (_sealed_root, sealed) = term_project(&input);
        let (_graph_root, graph) = query_graph(&sealed);
        let scope = graph.reachability_scope().unwrap();
        let members = graph
            .vertices()
            .filter(|v| scope.domain_of(v.index()).is_some())
            .count();
        assert_eq!((scope.domain_count(), members), expected, "{case}");
        std::fs::remove_dir_all(source).unwrap();
        assert!(!sealed.join("meta.json").exists());
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        assert_info_matches_flat(&sealed, &graph);
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
}

#[test]
fn a_term_project_within_its_bound_has_the_graph_of_the_flat_project() {
    for name in SMALL {
        let (_term_root, term) = term_project(&design(name));
        let seal = seal_of(&term);
        assert!(seal.graph.is_none(), "{name}");
        let stored =
            fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
        let (_graph_root, flat_graph) =
            crate::term_query_graph::open(std::sync::Arc::new(stored.clone())).unwrap();
        assert_info_matches_flat(&term, &flat_graph);
        cmd_info(&term).unwrap();
        cmd_analyze(&term, true, false, false, None, RoutingPolicy::Any).unwrap();
        let nics: Vec<String> = flat_graph
            .vertices()
            .filter(|v| v.node_type() == NodeType::ComputeNic)
            .map(|v| v.path().to_owned())
            .collect();
        assert!(nics.len() >= 2, "{name}");
        let traced = (1..nics.len()).find(|j| {
            fabric_analysis::trace_between_paths(
                &flat_graph,
                &nics[0],
                &nics[*j],
                &fabric_graph::FailureSet::new(),
            )
            .is_ok()
        });
        let j = traced.unwrap_or_else(|| panic!("{name}: no traceable pair"));
        cmd_trace(&term, &nics[0], &nics[j], &[], RoutingPolicy::Any, false).unwrap();
        cmd_trace(
            &term.join(MODEL_FILE),
            &nics[0],
            &nics[j],
            &[],
            RoutingPolicy::Any,
            false,
        )
        .unwrap();
        // `ports` equals the derived oracle, part by part, and a command line succeeds.
        let term_ports = crate::ports::term::TermModel::open(&term).unwrap();
        let oracle = crate::ports::FlatReader::from_stored(&flat_graph, &stored);
        let tables = oracle.component_paths();
        assert!(!tables.is_empty(), "{name}");
        let parts: Vec<&String> = tables.iter().collect();
        let step = (parts.len() / 25).max(1);
        for part in parts.iter().step_by(step) {
            let (got, want) = (term_ports.ports_of(part).unwrap(), oracle.ports_of(part));
            let rows = |held: &crate::ports::PartPorts| {
                held.ports
                    .iter()
                    .map(crate::ports::port_line)
                    .collect::<Vec<_>>()
            };
            assert_eq!(rows(&got), rows(&want), "{name} {part}");
            assert_eq!(got.children, want.children, "{name} {part}");
            assert_eq!(got.listed, want.listed, "{name} {part}");
        }
        crate::ports::cmd_ports(&term, parts[0], 5).unwrap();
        crate::ports::cmd_ports(&term.join(MODEL_FILE), parts[0], 5).unwrap();
    }
}

#[test]
fn inspect_reports_saved_cable_mode_rate_and_length_counts() {
    use std::collections::BTreeMap;

    let path = design("lane-shuffle-800g");
    let (_root, term) = term_project(&path);
    let seal = seal_of(&term);
    assert!(seal.graph.is_none());
    let stored = fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
    let document = inspect_document(&stored, &seal).unwrap();
    let classes = document["producer_facts"]["link_configurations"]
        .as_array()
        .expect("inspect reports the cable class inventory");
    let mut actual = BTreeMap::new();
    for class in classes {
        let mode = class["mode"].as_str().unwrap().to_owned();
        let rate_bps = class["rate_bps"].as_u64();
        let length_nm = class["length_nm"].as_u64();
        assert!(!mode.is_empty());
        assert!(rate_bps.is_some());
        assert!(length_nm.is_some());
        let key = (mode, rate_bps, length_nm);
        let count = class["count"].as_str().unwrap().parse::<u128>().unwrap();
        assert!(actual.insert(key, count).is_none());
    }
    assert_eq!(actual.values().sum::<u128>(), 64);
    assert_eq!(document["inventory"]["cables"].as_u64(), Some(64));
}

#[test]
fn inspect_accounts_for_the_flat_native_producer_facts() {
    let source = design("lane-shuffle-800g");
    let (_root, term) = term_project(&source);
    let evidence_dir = tempfile::tempdir().unwrap();
    crate::snapshot_compiler::build_archive(&source, evidence_dir.path(), Default::default(), true)
        .unwrap();
    let expected_evidence: serde_json::Value = serde_json::from_slice(
        &std::fs::read(evidence_dir.path().join("elaboration-evidence.json")).unwrap(),
    )
    .unwrap();
    let seal = seal_of(&term);
    assert!(seal.graph.is_none());
    let stored = fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
    let inspected = inspect_document(&stored, &seal).unwrap();
    let supplied = inspected["producer_facts"].as_object().unwrap();
    let unavailable = inspected["producer_facts_unavailable"].as_object().unwrap();
    for &name in fabric_trust::NATIVE_PRODUCER_FACT_KEYS {
        assert!(
            !(supplied.contains_key(name) && unavailable.contains_key(name)),
            "inspect cannot both supply and declare unavailable {name}"
        );
    }
    assert!(supplied.contains_key("bandwidth_constraints"));
    assert_eq!(supplied.get("evidence"), Some(&expected_evidence));
    assert!(supplied.contains_key("link_configurations"));
    assert!(supplied.contains_key("hierarchy_context"));
    validate(&term, Some(&source)).unwrap();

    let mut legacy = stored;
    let order = legacy.producer.remove("elaboration_input_order").unwrap();
    let inspected = inspect_document(&legacy, &seal).unwrap();
    assert!(inspected["producer_facts"].get("evidence").is_none());
    assert!(inspected["producer_facts_unavailable"]["evidence"]
        .as_str()
        .unwrap()
        .contains("original input order"));

    legacy
        .producer
        .insert("elaboration_input_order".into(), order);
    legacy.producer.remove("resolution");
    let inspected = inspect_document(&legacy, &seal).unwrap();
    assert!(inspected["producer_facts"].get("evidence").is_none());
    assert!(inspected["producer_facts_unavailable"]["evidence"]
        .as_str()
        .unwrap()
        .contains("selected parameters"));
}

#[test]
fn inspect_reports_shared_hierarchy_definitions_with_distinct_child_addresses() {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct/design.v");
    let (_root, dir) = term_project(&source);
    let (stored, seal) = load_for_inspect(&dir).unwrap();
    let mut bytes = Vec::new();
    write_inspect(&stored, &seal, None, &mut bytes).unwrap();
    let report: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let terms = &report["terms"];
    let defs = terms["definitions"]
        .as_object()
        .expect("shared hierarchy definitions");
    assert_eq!(defs.len(), stored.model.terms.len());
    let root = &defs[&terms["root_term"].as_u64().unwrap().to_string()];
    let child = |name: &str| {
        root["cells"]
            .as_array()
            .unwrap()
            .iter()
            .find(|cell| cell["name"] == name)
            .unwrap()["term"]
            .as_u64()
            .unwrap()
    };
    assert_eq!(child("left"), child("right"));
    assert_eq!(defs[&child("left").to_string()]["placements"], "2");
    assert_eq!(
        report["producer_facts"]["hierarchy_context"],
        serde_json::json!({"$ref":"#/terms"})
    );
    assert!(report["producer_facts_unavailable"]
        .get("hierarchy_context")
        .is_none());
}

fn inspection_hierarchy_disclosure(
    stored: &fabric_engine::model_store::StoredModel,
    seal: &Seal,
) -> String {
    inspect_document(stored, seal).unwrap()["producer_facts_unavailable"]["hierarchy_context"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Reconstruct the historical native format solely as an independent small-fixture oracle.
fn native_hierarchy(
    stored: &fabric_engine::model_store::StoredModel,
) -> Result<Option<serde_json::Value>> {
    if let Some(hierarchy) = fabric_engine::term_graph::prepare_hierarchy_context(stored)? {
        return Ok(Some(serde_json::to_value(hierarchy)?));
    }
    fabric_engine::term_graph::producer_fact(stored, "hierarchy_context")
}

#[test]
fn detached_hierarchy_classes_reconstruct_the_complete_native_context() {
    let project = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for shared in ["specifications", "libraries"] {
        std::os::unix::fs::symlink(repo.join(shared), project.path().join(shared)).unwrap();
    }
    let source = project.path().join("examples/designs/oriented-frames");
    copy_dir(design("oriented-frames").parent().unwrap(), &source);
    let input = source.join("design.v");
    let (_output, sealed) = term_project(&input);
    let seal = seal_of(&sealed);
    assert!(seal.graph.is_none());
    std::fs::remove_dir_all(&source).unwrap();
    let (stored, admitted) = load_for_inspect(&sealed).unwrap();
    assert_eq!(admitted, seal);
    let expected = native_hierarchy(&stored).unwrap().unwrap();
    assert_eq!(expected["modeled_scopes"].as_array().unwrap().len(), 98);
    assert_eq!(expected["sibling_order"].as_object().unwrap().len(), 98);
    assert_eq!(expected["hierarchy"].as_object().unwrap().len(), 32);
    assert!(expected["row_scopes"].as_object().unwrap().is_empty());
    assert_eq!(expected["hierarchy"]["shell/faces[10]/pod"][1]["index"], 10);
    let summary = inspect_document(&stored, &admitted).unwrap();
    let definitions = summary["terms"]["definitions"].as_object().unwrap();
    let records: usize = definitions
        .values()
        .filter_map(|d| d["rows"][Table::GraphHierarchy.name()].as_object())
        .map(|rows| rows.len())
        .sum();
    assert!(records > 0 && records < 98);
    let modeled_scopes: u128 = definitions
        .values()
        .map(|d| {
            let local = d["rows"][Table::GraphHierarchy.name()]
                .as_object()
                .map_or(0, |rows| rows.len());
            local as u128 * d["placements"].as_str().unwrap().parse::<u128>().unwrap()
        })
        .sum();
    assert_eq!(modeled_scopes, 98);
    let mut bytes = Vec::new();
    write_inspect(&stored, &admitted, None, &mut bytes).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&bytes).unwrap(),
        summary
    );

    let damaged_dir = tempfile::tempdir().unwrap();
    let damaged_dir = damaged_dir.path();
    copy_dir(&sealed, damaged_dir);
    let sqlite = damaged_dir.join(MODEL_FILE);
    let db = rusqlite::Connection::open(&sqlite).unwrap();
    assert_eq!(
        db.execute(
            "update physical_fact set value = json_set(value, '$.local_id', 'unknown_local_id')
             where collection = 'graph_hierarchy' and json_extract(value, '$.path') = 'shell/core'",
            [],
        )
        .unwrap(),
        1
    );
    drop(db);
    let new_seal = fabric_engine::model_store::physical::seal(&sqlite).unwrap();
    std::fs::write(damaged_dir.join(SEAL_FILE), new_seal.to_json().unwrap()).unwrap();
    assert_ne!(new_seal.model_id, seal.model_id);
    let (damaged, admitted) = load_for_inspect(damaged_dir).unwrap();
    assert_eq!(
        inspection_hierarchy_disclosure(&damaged, &admitted),
        "saved hierarchy local identity differs at shell/core"
    );
    assert_eq!(
        native_hierarchy(&damaged).unwrap_err().to_string(),
        "saved hierarchy local identity differs at shell/core"
    );
}

#[test]
fn normalized_hierarchy_keeps_authored_rows_and_generated_sibling_obligations() {
    use fabric_engine::{model_store, term_graph::Val};
    use fabric_verilog::constraints::{ConstraintObligation, ConstraintProperty};
    use serde_json::{json, Value};
    const FACT: &str = "authored_hierarchy_clauses";

    for name in ["oriented-frames", "onboarding-leaf-spine"] {
        let project = tempfile::tempdir().unwrap();
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for shared in ["specifications", "libraries"] {
            std::os::unix::fs::symlink(repo.join(shared), project.path().join(shared)).unwrap();
        }
        let source = project.path().join("examples/designs").join(name);
        copy_dir(design(name).parent().unwrap(), &source);
        let input = source.join("design.v");
        if name == "oriented-frames" {
            let script = source.join("constraints.tcl");
            let tcl = std::fs::read_to_string(&script).unwrap();
            std::fs::write(
                script,
                tcl + "\ncurrent_block od_pod {\n    set_property RT_SIBLING_ORDER 0 [get_cells node]\n}\n",
            )
            .unwrap();
        }
        let (_output, sealed) = term_project(&input);
        let (stored, seal) = load_for_inspect(&sealed).unwrap();
        assert!(seal.graph.is_none());
        let expected = native_hierarchy(&stored).unwrap().unwrap();
        let affected = if name == "oriented-frames" {
            let target = "shell/faces[10]/pod/node";
            let pin = expected["sibling_order"][target]["provenance"]["obligation_id"]
                .as_str()
                .unwrap();
            assert!(!pin.is_empty());
            ConstraintProperty::SiblingOrder
        } else {
            assert_eq!(expected["row_scopes"].as_object().unwrap().len(), 3);
            assert_eq!(expected["hierarchy"].as_object().unwrap().len(), 5);
            ConstraintProperty::Row
        };

        validate(&sealed, Some(&input)).unwrap();
        let archived = tempfile::tempdir().unwrap();
        let legacy_dir = archived.path().join("legacy");
        copy_dir(&sealed, &legacy_dir);
        let legacy_sqlite = legacy_dir.join(MODEL_FILE);
        let db = rusqlite::Connection::open(&legacy_sqlite).unwrap();
        db.execute("delete from definition_assessment where name = ?1", [FACT])
            .unwrap();
        drop(db);
        let old = model_store::physical::seal(&legacy_sqlite).unwrap();
        std::fs::write(legacy_dir.join(SEAL_FILE), old.to_json().unwrap()).unwrap();
        let (mut legacy, _) = load_for_inspect(&legacy_dir).unwrap();

        std::fs::remove_dir_all(&source).unwrap();
        assert_eq!(native_hierarchy(&stored).unwrap().unwrap(), expected);
        let summary = inspect_document(&stored, &seal).unwrap();
        assert_eq!(
            summary["producer_facts"]["hierarchy_context"],
            json!({"$ref":"#/terms"}),
            "{name}: {}",
            summary["producer_facts_unavailable"]["hierarchy_context"]
        );
        assert!(summary["terms"]["definitions"]
            .as_object()
            .unwrap()
            .values()
            .any(|d| d[FACT]
                .as_array()
                .is_some_and(|entries| !entries.is_empty())));
        assert_ne!(old.sha256, seal.sha256);
        // The evaluated Tcl supplies the original targets when their separate
        // hierarchy receipt is missing. Removing both witnesses must refuse them.
        assert_eq!(native_hierarchy(&legacy).unwrap().unwrap(), expected);
        assert!(legacy.producer.remove("constraint_evaluation").is_some());
        assert!(!matches!(native_hierarchy(&legacy), Ok(Some(_))));

        let (target, wrong_target) = if affected == ConstraintProperty::SiblingOrder {
            ("node", "leaf")
        } else {
            ("racks[0]/rack", "racks[0]/rack/nodes[0]/node")
        };
        let (declaring_term, mut obligations, position) = stored
            .graph
            .rows("term_fact")
            .iter()
            .filter(|row| row[1] == Val::text(FACT))
            .find_map(|row| {
                let (Val::Int(term), Val::Text(text)) = (&row[0], &row[2]) else {
                    panic!("missing authored hierarchy text")
                };
                let entries: Vec<Value> = serde_json::from_str(text).unwrap();
                let position = entries.iter().position(|entry| {
                    let clause = &entry["clause"];
                    clause["property"] == json!(affected) && clause["target"] == target
                })?;
                Some((*term, entries, position))
            })
            .expect("expected the authored local target in its declaring term");
        let entry = &mut obligations[position];
        let mut clause: ConstraintObligation =
            serde_json::from_value(entry["clause"].take()).unwrap();
        assert_eq!(clause.scope.as_deref(), Some(""));
        clause.target = wrong_target.into();
        entry["clause"] = json!(clause);
        let damaged_dir = archived.path().join("altered-target");
        copy_dir(&sealed, &damaged_dir);
        let damaged_sqlite = damaged_dir.join(MODEL_FILE);
        let db = rusqlite::Connection::open(&damaged_sqlite).unwrap();
        assert_eq!(
            db.execute(
                "update definition_assessment set result = ?1 where term = ?2 and name = ?3",
                rusqlite::params![
                    serde_json::to_string(&obligations).unwrap(),
                    declaring_term,
                    FACT
                ],
            )
            .unwrap(),
            1
        );
        drop(db);
        let damaged_seal = fabric_engine::model_store::physical::seal(&damaged_sqlite).unwrap();
        std::fs::write(damaged_dir.join(SEAL_FILE), damaged_seal.to_json().unwrap()).unwrap();
        assert_ne!(damaged_seal.sha256, seal.sha256);
        let (damaged, admitted) = load_for_inspect(&damaged_dir).unwrap();
        let reason = native_hierarchy(&damaged).unwrap_err().to_string();
        let disclosed = inspection_hierarchy_disclosure(&damaged, &admitted);
        assert!(
            disclosed.contains(if affected == ConstraintProperty::Row {
                "saved rack row"
            } else {
                "saved sibling slots"
            }),
            "{name}: {disclosed}"
        );
        assert!(
            reason.contains(if affected == ConstraintProperty::Row {
                "saved rack row"
            } else {
                "saved sibling slots"
            }),
            "{name}: {reason}"
        );
    }
}

#[test]
fn inspect_keeps_projected_chips_and_authored_local_names_distinct() {
    let project = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for shared in ["specifications", "libraries"] {
        std::os::unix::fs::symlink(repo.join(shared), project.path().join(shared)).unwrap();
    }
    let designs = project.path().join("examples/designs");
    let source = designs.join("nvl72-two-racks");
    copy_dir(design("nvl72-two-racks").parent().unwrap(), &source);
    copy_dir(
        design("nvl72-one-rack").parent().unwrap(),
        &designs.join("nvl72-one-rack"),
    );
    let input = source.join("design.v");
    let (_output, sealed) = term_project(&input);
    assert!(seal_of(&sealed).graph.is_none());
    std::fs::remove_dir_all(&designs).unwrap();
    let (stored, seal) = load_for_inspect(&sealed).unwrap();
    let expanded = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    let chip = expanded
        .graph_hierarchy
        .iter()
        .find(|node| node.local_id == "gpus[0]/chip")
        .unwrap();
    let hierarchy: fabric_engine::verilog_placement::HierarchyContext =
        serde_json::from_value(native_hierarchy(&stored).unwrap().unwrap()).unwrap();
    assert!(hierarchy
        .modeled_scopes
        .iter()
        .any(|scope| scope.path.canonical() == chip.path && scope.local_id == "gpus[0].chip"));
    let damaged = tempfile::tempdir().unwrap();
    let dir = damaged.path();
    copy_dir(&sealed, dir);
    let sqlite = dir.join(MODEL_FILE);
    let db = rusqlite::Connection::open(&sqlite).unwrap();
    assert_eq!(
        db.execute(
            "update physical_fact set value = json_set(value, '$.local_id', 'gpus[1]/chip')
             where collection = 'graph_hierarchy' and json_extract(value, '$.local_id') = 'gpus[0]/chip'",
            [],
        )
        .unwrap(),
        1
    );
    drop(db);
    let changed_seal = fabric_engine::model_store::physical::seal(&sqlite).unwrap();
    std::fs::write(dir.join(SEAL_FILE), changed_seal.to_json().unwrap()).unwrap();
    assert_ne!(changed_seal.model_id, seal.model_id);
    let (changed, admitted) = load_for_inspect(dir).unwrap();
    assert!(inspection_hierarchy_disclosure(&changed, &admitted)
        .contains("saved projected component identity differs"));
    assert!(native_hierarchy(&changed)
        .unwrap_err()
        .to_string()
        .contains("saved projected component identity differs"));
}

#[test]
fn normalized_implicit_typed_rows_retain_their_authoring_coverage() {
    let project = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for shared in ["specifications", "libraries"] {
        std::os::unix::fs::symlink(repo.join(shared), project.path().join(shared)).unwrap();
    }
    let source = project
        .path()
        .join("examples/designs/onboarding-leaf-spine");
    copy_dir(design("onboarding-leaf-spine").parent().unwrap(), &source);
    let script = source.join("constraints.tcl");
    let implicit = std::fs::read_to_string(&script)
        .unwrap()
        .lines()
        .filter(|line| !line.contains("set_property RT_ROW "))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(script, implicit).unwrap();
    let input = source.join("design.v");
    let (_output, sealed) = term_project(&input);
    let (stored, seal) = load_for_inspect(&sealed).unwrap();
    assert!(seal.graph.is_none());
    let expanded = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    assert!(expanded
        .graph_hierarchy
        .iter()
        .any(|node| node.kind == fabric_model::schema::NodeKind::Row));
    let expected = native_hierarchy(&stored).unwrap().unwrap();
    assert!(expected["row_scopes"].as_object().unwrap().is_empty());
    assert_eq!(
        stored
            .graph
            .term_fact(i64::from(stored.model.root.0), "authored_hierarchy_clauses"),
        Some("[]")
    );
    validate(&sealed, Some(&input)).unwrap();
    let temporary = tempfile::tempdir().unwrap();
    let dir = temporary.path();
    copy_dir(&sealed, dir);
    let sqlite = dir.join(MODEL_FILE);
    let db = rusqlite::Connection::open(&sqlite).unwrap();
    db.execute(
        "delete from definition_assessment where name = 'authored_hierarchy_clauses'",
        [],
    )
    .unwrap();
    drop(db);
    let legacy_seal = fabric_engine::model_store::physical::seal(&sqlite).unwrap();
    std::fs::write(dir.join(SEAL_FILE), legacy_seal.to_json().unwrap()).unwrap();
    assert_ne!(legacy_seal.sha256, seal.sha256);
    let (legacy, _) = load_for_inspect(dir).unwrap();
    std::fs::remove_dir_all(&source).unwrap();
    assert_eq!(native_hierarchy(&stored).unwrap().unwrap(), expected);
    let summary = inspect_document(&stored, &seal).unwrap();
    let root_key = stored.model.root.0.to_string();
    assert_eq!(
        summary["terms"]["definitions"][&root_key]["authored_hierarchy_clauses"],
        serde_json::json!([])
    );
    assert_eq!(
        native_hierarchy(&legacy).unwrap_err().to_string(),
        "This seal has physical rows without the authored RT_ROW target identities."
    );
    assert_eq!(
        inspection_hierarchy_disclosure(&legacy, &legacy_seal),
        "This seal has physical rows without the authored RT_ROW target identities."
    );
    let legacy_summary = inspect_document(&legacy, &legacy_seal).unwrap();
    assert!(legacy_summary["terms"]["definitions"][&root_key]
        .get("authored_hierarchy_clauses")
        .is_none());

    let mut wrong_count = stored.clone();
    let owner = wrong_count
        .model
        .rows
        .keys()
        .find(|key| key.table == Table::GraphHierarchy && key.term != wrong_count.model.root)
        .unwrap()
        .term;
    *wrong_count.model.placement_counts.get_mut(&owner).unwrap() += 1;
    assert_eq!(
        native_hierarchy(&wrong_count).unwrap_err().to_string(),
        "saved hierarchy placement census differs"
    );
    assert_eq!(
        inspect_document(&wrong_count, &seal)
            .unwrap_err()
            .to_string(),
        "saved hierarchy placement census differs"
    );

    let mut duplicated = stored;
    let (mut key, row) = duplicated
        .model
        .rows
        .iter()
        .find(|(k, _)| k.table == Table::GraphHierarchy)
        .map(|(k, row)| (k.clone(), row.clone()))
        .unwrap();
    key.key.push_str("-duplicate");
    duplicated.model.rows.insert(key, row);
    assert!(inspection_hierarchy_disclosure(&duplicated, &seal)
        .contains("duplicate saved hierarchy target"));
    assert!(native_hierarchy(&duplicated)
        .unwrap_err()
        .to_string()
        .contains("duplicate saved hierarchy target"));
}

#[test]
fn inspect_recovers_local_elaboration_order_across_directories() {
    let original = design("lane-shuffle-two-stage");
    let scratch = tempfile::tempdir().unwrap();
    let local = scratch.path();
    copy_dir(original.parent().unwrap(), local);
    std::fs::create_dir(local.join("components")).unwrap();
    std::fs::rename(local.join("components.v"), local.join("components/parts.v")).unwrap();
    let manifest = local.join("design.json");
    let mut authoring: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    let specification = authoring["specifications"][0].as_str().unwrap();
    std::fs::copy(
        original.parent().unwrap().join(specification),
        local.join("components.hardware.json"),
    )
    .unwrap();
    authoring["sources"][1] = "components/parts.v".into();
    authoring["specifications"][0] = "components.hardware.json".into();
    std::fs::write(manifest, serde_json::to_vec(&authoring).unwrap()).unwrap();

    let source = local.join("design.v");
    let evidence_dir = tempfile::tempdir().unwrap();
    crate::snapshot_compiler::build_archive(&source, evidence_dir.path(), Default::default(), true)
        .unwrap();
    let expected_evidence: serde_json::Value = serde_json::from_slice(
        &std::fs::read(evidence_dir.path().join("elaboration-evidence.json")).unwrap(),
    )
    .unwrap();
    let (_root, term) = term_project(&source);
    let seal = seal_of(&term);
    let stored = fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
    assert!(!stored.producer.contains_key("elaboration_input_order"));
    assert_eq!(stored.sources[0].path, "components.hardware.json");
    assert_eq!(expected_evidence["inputs"][0]["path"], "components/parts.v");
    let inspected = inspect_document(&stored, &seal).unwrap();
    assert_eq!(inspected["producer_facts"]["evidence"], expected_evidence);
}

#[test]
fn inspect_preserves_the_original_order_when_sources_move_across_a_sibling() {
    let original = design("lane-shuffle-two-stage");
    let scratch = tempfile::tempdir().unwrap();
    let staging = scratch.path();
    let shared = staging.join("m-specs");
    std::fs::create_dir(&shared).unwrap();
    let manifest = original.with_file_name("design.json");
    let mut authoring: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    let specification = manifest
        .parent()
        .unwrap()
        .join(authoring["specifications"][0].as_str().unwrap());
    std::fs::copy(specification, shared.join("lane-shuffle.json")).unwrap();
    authoring["specifications"][0] = "../m-specs/lane-shuffle.json".into();
    let before = staging.join("a-project");
    let after = staging.join("z-project");
    for project in [&before, &after] {
        copy_dir(original.parent().unwrap(), project);
        std::fs::write(
            project.join("design.json"),
            serde_json::to_vec(&authoring).unwrap(),
        )
        .unwrap();
    }
    let before = before.join("design.v");
    let after = after.join("design.v");
    let compile = |path: &Path| -> serde_json::Value {
        let out = tempfile::tempdir().unwrap();
        crate::snapshot_compiler::build_archive(path, out.path(), Default::default(), true)
            .unwrap();
        serde_json::from_slice(
            &std::fs::read(out.path().join("elaboration-evidence.json")).unwrap(),
        )
        .unwrap()
    };
    let original_evidence = compile(&before);
    let moved_evidence = compile(&after);
    assert_ne!(original_evidence["inputs"], moved_evidence["inputs"]);
    let digests = |inputs: &serde_json::Value| {
        inputs
            .as_array()
            .unwrap()
            .iter()
            .map(|input| {
                (
                    input["path"].as_str().unwrap().to_owned(),
                    input["sha256"].as_str().unwrap().to_owned(),
                )
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    assert_eq!(
        digests(&original_evidence["inputs"]),
        digests(&moved_evidence["inputs"])
    );

    let (_root, term) = term_project(&before);
    let seal = seal_of(&term);
    assert!(seal.graph.is_none());
    let mut stored =
        fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
    std::fs::remove_dir_all(before.parent().unwrap()).unwrap();
    validate(&term, Some(&after)).unwrap();
    let inspected = inspect_document(&stored, &seal).unwrap();
    assert_eq!(
        inspected["producer_facts"]["evidence"],
        serde_json::to_value(original_evidence).unwrap()
    );

    let order = stored
        .producer
        .get_mut("elaboration_input_order")
        .unwrap()
        .as_array_mut()
        .unwrap();
    let outside = order.pop().unwrap();
    assert_eq!(outside, "../m-specs/lane-shuffle.json");
    order.insert(1, outside);
    let reordered = serde_json::to_string(&order).unwrap();
    let altered = staging.join("altered.graph");
    copy_dir(&term, &altered);
    let altered_sqlite = altered.join(MODEL_FILE);
    let db = rusqlite::Connection::open(&altered_sqlite).unwrap();
    assert_eq!(
        db.execute(
            "update assessment set result = ?1 where name = 'elaboration_input_order'",
            [reordered],
        )
        .unwrap(),
        1
    );
    drop(db);
    let altered_seal = fabric_engine::model_store::physical::seal(&altered_sqlite).unwrap();
    std::fs::write(altered.join(SEAL_FILE), altered_seal.to_json().unwrap()).unwrap();
    let validate_error = words(validate(&altered, Some(&after)));
    assert!(
        validate_error.contains("splits the inputs inside a directory")
            || validate_error.contains("not built from these sources"),
        "{validate_error}"
    );
    let inspected = inspect_document(&stored, &altered_seal).unwrap();
    assert!(inspected["producer_facts_unavailable"]["evidence"]
        .as_str()
        .unwrap()
        .contains("splits the inputs inside a directory"));

    let mut changed = std::fs::read_to_string(&after).unwrap();
    changed.push_str("\n// changed after relocation\n");
    std::fs::write(&after, changed).unwrap();
    let changed_error = words(validate(&term, Some(&after)));
    assert!(
        changed_error.contains("captured input digests or roles differ")
            || changed_error.contains("not built from these sources"),
        "{changed_error}"
    );
}

#[test]
fn inspect_compares_authored_bandwidth_scopes_pins_and_origins_with_flat() {
    use fabric_verilog::constraints::ConstraintProperty as P;
    use serde_json::to_value;

    for (name, scope_count, pin_count) in [
        ("lane-shuffle-800g", 8, 144),
        ("lane-shuffle-two-stage", 4, 40),
    ] {
        let source = design(name);
        let (_root, term) = term_project(&source);
        let seal = seal_of(&term);
        assert!(seal.graph.is_none());
        let stored =
            fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
        let plane = stored
            .model
            .cells_of(stored.model.root)
            .iter()
            .find(|cell| cell.name == "plane")
            .unwrap()
            .child;
        let fact: fabric_engine::build::bandwidth::Capture = serde_json::from_str(
            stored
                .graph
                .term_fact(i64::from(plane.0), "bandwidth_constraints")
                .unwrap(),
        )
        .unwrap();
        assert_eq!(fact.membership.scopes.len(), scope_count, "{name}");
        assert_eq!(fact.membership.pins.len(), pin_count, "{name}");
        assert!(fact.membership.cells.is_empty(), "{name}");
        assert_eq!(fact.clauses.len(), scope_count * 3, "{name}");
        assert!(
            fact.clauses.iter().all(|clause| {
                matches!(
                    clause.property,
                    P::BandwidthDownlinks | P::BandwidthUplinks | P::MaxOversubscription
                ) && clause.scope.as_deref() == Some("")
                    && clause.origins[0].file == "constraints.tcl"
            }),
            "{name}"
        );
        let expected = to_value(&fact).unwrap();
        let inspected = inspect_document(&stored, &seal).unwrap();
        assert_eq!(
            inspected["producer_facts"]["bandwidth_constraints"],
            serde_json::json!([
                {"term": plane.0, "count": "1", "fact": expected}
            ])
        );
        validate(&term, Some(&source)).unwrap();

        let archived = tempfile::tempdir().unwrap();
        let archived = archived.path();
        copy_dir(&term, archived);
        let archived_sqlite = archived.join(MODEL_FILE);
        let db = rusqlite::Connection::open(&archived_sqlite).unwrap();
        db.execute(
            "delete from definition_assessment where name = 'bandwidth_constraints'",
            [],
        )
        .unwrap();
        drop(db);
        let old = fabric_engine::model_store::physical::seal(&archived_sqlite).unwrap();
        std::fs::write(archived.join(SEAL_FILE), old.to_json().unwrap()).unwrap();
        assert_ne!(old.sha256, seal.sha256);
        let (legacy, _) = load_for_inspect(archived).unwrap();
        let error = validate(archived, Some(&source))
            .expect_err("captured bandwidth scopes require their stored membership");
        assert!(
            format!("{error:#}").contains("differ from authored bandwidth scopes")
                || format!("{error:#}").contains("not built from these sources"),
            "{error:#}"
        );
        assert!(
            inspect_document(&legacy, &old).unwrap()["producer_facts_unavailable"]
                ["bandwidth_constraints"]
                .as_str()
                .unwrap()
                .contains("scope and pin")
        );
    }
}

#[test]
fn inspect_retains_ordered_named_hop_bindings_and_origins() {
    use fabric_engine::build::domains::named_capture::Claim;

    fn compare(source: &Path, members: usize, placements: usize, scope: &str, included: bool) {
        let target = format!("{scope}:fabric");
        let (_root, term) = term_project(source);
        let seal = seal_of(&term);
        assert!(seal.graph.is_none());
        let stored =
            fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
        let plane = stored
            .model
            .cells_of(stored.model.root)
            .iter()
            .find(|cell| cell.name == "plane")
            .unwrap()
            .child;
        let capture: fabric_engine::build::domains::named_capture::Capture = serde_json::from_str(
            stored
                .graph
                .term_fact(i64::from(plane.0), "named_hop_capture")
                .unwrap(),
        )
        .unwrap();
        let decl = &capture.declarations["fabric"];
        assert!(!decl.origins.is_empty());
        assert_eq!(capture.claims.len(), 1);
        let Claim::Scoped {
            first_target,
            instances,
            effective,
            ..
        } = &capture.claims[0]
        else {
            panic!("expected the plane's scoped class")
        };
        assert!(effective.is_none());
        assert_eq!(first_target, &target);
        assert_eq!(instances, &placements.to_string());
        if placements > 1 {
            let cap = decl
                .clauses
                .iter()
                .find(|clause| {
                    clause.property == fabric_verilog::constraints::ConstraintProperty::MaxHopCount
                })
                .unwrap();
            assert_eq!(cap.origins.len(), 2);
            assert!(cap.origins[0] < cap.origins[1]);
        }
        if included {
            assert!(decl.own_pins.is_empty());
            assert_eq!(decl.includes.len(), members);
            let first = &decl.includes[0];
            let term = fabric_model::normalized::TermKey(first.term);
            assert!(decl
                .includes
                .iter()
                .all(|include| include.term == first.term));
            let pieces: fabric_engine::build::domains::named_capture::Capture =
                serde_json::from_str(
                    stored
                        .graph
                        .term_fact(i64::from(term.0), "named_hop_capture")
                        .unwrap(),
                )
                .unwrap();
            assert!(pieces.claims.is_empty());
            assert_eq!(pieces.declarations["host"].own_pins.len(), 1);
            assert_eq!(
                stored.placements(term).unwrap(),
                (members * placements) as u128
            );
        } else {
            assert_eq!(decl.own_pins.len(), members);
        }
        let document = inspect_document(&stored, &seal).unwrap();
        let hop = &document["producer_facts"]["hop_constraints"];
        assert_eq!(hop["coverage"], "named_domains");
        let term_fact = hop["terms"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["term"] == plane.0)
            .unwrap();
        assert_eq!(term_fact["fact"], serde_json::to_value(capture).unwrap());
        validate(&term, Some(source)).unwrap();

        let before = tempfile::tempdir().unwrap();
        copy_dir(&term, before.path());
        let before_sqlite = before.path().join(MODEL_FILE);
        let db = rusqlite::Connection::open(&before_sqlite).unwrap();
        db.execute(
            "delete from definition_assessment where name = 'named_hop_capture'",
            [],
        )
        .unwrap();
        drop(db);
        let old = fabric_engine::model_store::physical::seal(&before_sqlite).unwrap();
        std::fs::write(before.path().join(SEAL_FILE), old.to_json().unwrap()).unwrap();
        assert_ne!(old.sha256, seal.sha256);
        let (legacy, _) = load_for_inspect(before.path()).unwrap();
        assert!(
            inspect_document(&legacy, &old).unwrap()["producer_facts"]["hop_constraints"].is_null()
        );
    }

    compare(&design("lane-shuffle-800g"), 16, 1, "plane", false);
    let original = design("lane-shuffle-two-stage");
    let parent = original.parent().unwrap();
    let staged = tempfile::tempdir().unwrap();
    copy_dir(parent, staged.path());
    let manifest_path = staged.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    let specification = parent.join(manifest["specifications"][0].as_str().unwrap());
    std::fs::copy(specification, staged.path().join("specifications.json")).unwrap();
    manifest["specifications"][0] = "specifications.json".into();
    std::fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let source = staged.path().join("design.v");
    let hdl = std::fs::read_to_string(&source).unwrap();
    let host = "ls_computer node(.nic(nic));";
    assert!(hdl.contains(host));
    let hdl = hdl.replace(host, "ls_host_face node(.nic(nic));");
    std::fs::write(&source, format!("{hdl}\nmodule ls_host_face(inout wire nic); ls_computer device(.nic(nic)); endmodule\n")).unwrap();
    let tcl = staged.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&tcl).unwrap();
    let pin = "[get_pins [format {leaves[%d]/hosts[%d]/node/nic} $l $d]]";
    assert!(script.contains(pin));
    let script = script.replace(
        pin,
        "[get_domains [format {leaves[%d]/hosts[%d]/node:host} $l $d]]",
    );
    let script = format!("{script}\ncurrent_block ls_host_face {{\ncreate_network_domain host\nset_property RT_REACHABILITY_TERMINALS [get_pins device/nic] [get_domains host]\n}}\n");
    std::fs::write(&tcl, &script).unwrap();
    compare(&source, 8, 1, "plane", true);

    let hdl = std::fs::read_to_string(&source).unwrap();
    assert!(hdl.contains("ls_plane plane();"));
    std::fs::write(
        &source,
        hdl.replace("ls_plane plane();", "ls_plane plane(); ls_plane other();"),
    )
    .unwrap();
    let cap = "set_property RT_MAX_HOP_COUNT 10 [get_domains fabric]";
    assert!(script.contains(cap));
    let script = script.replace(cap, &format!("{cap}\n    {cap}"));
    std::fs::write(tcl, script).unwrap();
    compare(&source, 8, 2, "other", true);
}

#[test]
fn inspect_counts_every_table_by_multiplication_as_the_flat_build_lists_it() {
    for name in SMALL {
        let (_root, term) = term_project(&design(name));
        let seal = seal_of(&term);
        let stored =
            fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
        let document = inspect_document(&stored, &seal).unwrap();
        let expanded = fabric_engine::build::expand::expand_stored(&stored).unwrap();
        let inventory = document["inventory"].as_object().unwrap();
        assert_eq!(inventory.len(), Table::ALL.len(), "{name}");
        let mut counted = 0;
        for table in Table::ALL.iter().filter(|table| !table.is_term_only()) {
            let Some(have) = inventory[table.name()].as_u64() else {
                // Not counted: the document says why.
                assert!(
                    document["inventory_not_counted"][table.name()].is_string(),
                    "{name} {}",
                    table.name()
                );
                continue;
            };
            counted += 1;
            let want = fabric_engine::normalize::flat_table_len(&expanded, *table);
            assert_eq!(have as usize, want, "{name} {}", table.name());
        }
        assert!(counted >= 30, "{name}: {counted}");
        assert_eq!(document["format"], "computwin.model.v1");
        assert_eq!(document["model_id"], seal.model_id.as_str());
        assert!(document["graph"].is_null());
        assert_eq!(document["instances"], stored.instances as u64);
        assert_eq!(
            document["terms"]["count"].as_u64().unwrap() as usize,
            stored.model.terms.len()
        );
        assert!(document["terms"]["root"].is_string());
        assert!(!document["checks"].as_array().unwrap().is_empty());
        assert!(!document["sources"].as_array().unwrap().is_empty());
        // Piece 5d: `optical_budgets`, as stored in producer disclosures.
        assert_eq!(
            document["optical_budgets"], stored.producer["optical_budgets"],
            "{name}"
        );
        assert!(
            !document["optical_budgets"]["classes"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{name}"
        );
        cmd_inspect(&term).unwrap();
    }
}

#[test]
fn validate_holds_the_graph_files_to_the_hash_in_the_seal() {
    let design = design("lane-shuffle-800g");
    // A graph beside a model whose seal records none.
    let (_over_root, over) = term_project(&design);
    assert_eq!(seal_of(&over).graph, None);
    validate(&over, None).unwrap();
    let (graph_dir, _) = query_graph(&over);
    for file in GRAPH_FORMAT_FILES {
        if !graph_dir.path().join(file).exists() {
            continue;
        }
        let target = over.join(file);
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        std::fs::copy(graph_dir.path().join(file), target).unwrap();
    }
    let said = words(validate(&over, None));
    assert!(
        said.starts_with("a graph is beside a model whose seal records none:"),
        "{said}"
    );
}

#[test]
fn validate_with_sources_lowers_the_graph_again_and_fails_when_a_source_changes() {
    let name = "lane-shuffle-800g";
    let (root, term) = term_project(&design(name));
    validate(&term, Some(&design(name))).unwrap();
    // The same project with one changed source.
    // The project sits where its relative library paths still reach the repository's.
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for shared in ["specifications", "libraries"] {
        std::os::unix::fs::symlink(repo.join(shared), root.path().join(shared)).unwrap();
    }
    let project = root.path().join("examples/designs/changed");
    copy_dir(design(name).parent().unwrap(), &project);
    let mut text = std::fs::read_to_string(project.join("design.v")).unwrap();
    text.push_str("\n// a changed source\n");
    std::fs::write(project.join("design.v"), text).unwrap();
    let said = words(validate(&term, Some(&project.join("design.v"))));
    assert!(
        said.starts_with("the model was not built from these sources:"),
        "{said}"
    );
}

#[test]
fn an_over_budget_term_project_serves_native_readers_without_graph_files() {
    use crate::term_trace;
    use fabric_analysis::{trace_between, TraceEndpoint};

    let input = design("lane-shuffle-800g");
    let (_root, term) = term_project(&input);
    let seal = seal_of(&term);
    assert_eq!(seal.graph, None);
    for file in GRAPH_FORMAT_FILES
        .iter()
        .copied()
        .chain(["lower.receipt.json"])
    {
        assert!(!term.join(file).exists(), "{file}");
    }
    let stored = fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
    assert_eq!(stored.instances, 110);

    let (_graph_root, graph) =
        crate::term_query_graph::open(std::sync::Arc::new(stored.clone())).unwrap();
    assert_eq!((graph.num_vertices(), graph.num_edges()), (312, 784));
    let scope = graph.reachability_scope().unwrap();
    let endpoints = graph
        .vertices()
        .filter(|vertex| scope.domain_of(vertex.index()).is_some())
        .count();
    assert_eq!((scope.domain_count(), endpoints), (1, 16));

    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    assert_info_matches_flat(&term, &graph);
    cmd_info(&term).unwrap();

    let from = "plane/leaves[0]/hosts[0]/node/nic0";
    let to = "plane/leaves[1]/hosts[0]/node/nic0";
    let flat_trace = trace_between(
        &graph,
        TraceEndpoint::Path(from),
        TraceEndpoint::Path(to),
        &fabric_graph::FailureSet::new(),
    )
    .unwrap();
    assert_eq!(
        (flat_trace.hop_count(), flat_trace.cable_segment_count()),
        (10, 4)
    );
    assert_eq!(flat_trace.cable_length_nm, Some(466_000_000_000));
    let (graphs, _) = term_trace::open_graphs_and_model(&term).unwrap().unwrap();
    let a = term_trace::resolve_port(&graphs, from).unwrap();
    let b = term_trace::resolve_port(&graphs, to).unwrap();
    assert!(term_trace::nearby_endpoint_route(&graphs, &a, &b, 2).is_none());
    let native_trace = term_trace::nearby_endpoint_route(&graphs, &a, &b, 5)
        .expect("the spine is in both five-hop frontiers");
    // The near-end term walk spells an unnamed forwarding vertex as `/x`; the
    // flat graph spells an explicitly classified crossbar as `#crossbar`.
    let same_vertex = |name: &str, flat: &fabric_analysis::TraceVertex| {
        name == flat.path
            || (flat.node_type == NodeType::CrossbarPort
                && flat
                    .path
                    .strip_suffix("#crossbar")
                    .is_some_and(|owner| name.strip_suffix("/x") == Some(owner)))
    };
    let same_trace = |route: &[term_trace::Hop]| {
        route.len() == flat_trace.hop_count()
            && route
                .iter()
                .zip(&flat_trace.segments)
                .all(|(native, flat)| {
                    same_vertex(&native.from, &flat.from)
                        && same_vertex(&native.to, &flat.to)
                        && native.cable
                            == (flat.relation == fabric_graph::EdgeRelation::PhysicalCable)
                })
    };
    assert!(same_trace(&native_trace), "{native_trace:#?}");
    // The same spine tie must use GraphIR's public cable ordering in both directions.
    // Removing the winning transit cable leaves an independently selected alternate.
    let valley =
        fabric_analysis::RoutingView::new(&graph, fabric_analysis::RoutingPolicy::ValleyFree)
            .unwrap();
    let transit = &flat_trace
        .segments
        .iter()
        .filter(|s| !s.public_cable_ids.is_empty())
        .nth(1)
        .unwrap()
        .public_cable_ids[0];
    for cuts in [vec![], vec![transit.clone()]] {
        let flat_cuts = cuts
            .first()
            .map(|cable| graph.fail_connection_by_name(cable).unwrap())
            .unwrap_or_default();
        let mut saved_cuts = fabric_engine::term_graph::physical_hops::RouteFailures::default();
        saved_cuts
            .add_named_cables(&graphs, &stored.model, &cuts)
            .unwrap();
        for names in [[from, to], [to, from]] {
            let expected = fabric_analysis::trace_between_with_routing(
                &valley,
                TraceEndpoint::Path(names[0]),
                TraceEndpoint::Path(names[1]),
                &flat_cuts,
            )
            .unwrap();
            let result = term_trace::canonical_nearby_route(
                &graphs,
                &stored,
                names,
                term_trace::Policy::ValleyFree,
                &cuts,
                &saved_cuts,
            )
            .unwrap();
            let traversal = crate::cmd::traversal_orders(&term, &expected.segments);
            let mut evidence = fabric_engine::term_graph::trace_evidence::TraceEvidence::new(
                &graphs,
                &stored.model,
            );
            assert_eq!(result.len(), expected.segments.len());
            for (actual, reference) in result.iter().zip(&expected.segments) {
                assert!(
                    same_vertex(&actual.from, &reference.from)
                        && same_vertex(&actual.to, &reference.to)
                );
                let cable = evidence
                    .cable(
                        (actual.term, actual.edge),
                        &actual.scope,
                        &actual.from,
                        &actual.to,
                    )
                    .unwrap();
                let expected_segments = if reference.public_cable_ids.len() > 1 {
                    &traversal[&reference.edge_id]
                } else {
                    &reference.public_cable_ids
                };
                assert_eq!(
                    &cable.map(|c| c.segments).unwrap_or_default(),
                    expected_segments
                );
            }
        }
    }

    // Remove the winning spine to establish an independent, equal-length
    // alternative. The healthy shortcut must return the same tie winner as flat.
    let spine = graph
        .vertex_by_path(&flat_trace.segments[4].to.path)
        .unwrap();
    let alternative = trace_between(
        &graph,
        TraceEndpoint::Path(from),
        TraceEndpoint::Path(to),
        &graph.fail_vertices([spine.id()]),
    )
    .unwrap();
    assert_eq!(alternative.hop_count(), flat_trace.hop_count());
    assert_ne!(
        alternative.segments[4].to.path,
        flat_trace.segments[4].to.path
    );

    let mut altered = native_trace;
    altered[0].cable = false;
    assert!(
        !same_trace(&altered),
        "a mislabeled physical leg must fail parity"
    );
    cmd_trace(&term, from, to, &[], RoutingPolicy::Any, false).unwrap();

    let missing = "plane/leaves[1]/hosts[0]/node/unknown-nic";
    let said = words(cmd_trace(
        &term,
        from,
        missing,
        &[],
        RoutingPolicy::Any,
        false,
    ));
    assert!(
        said.starts_with(&format!(
        "trace endpoint not found: '{missing}' is not a port of 'plane/leaves[1]/hosts[0]/node';"
    )),
        "{said}"
    );
    assert!(said.contains(to), "{said}");

    let answer = crate::term_analyze::reachability_answer(&term)
        .unwrap()
        .expect("the saved model answers the declared domain");
    let reference =
        fabric_analysis::FailureSimulator::with_routing(&graph, RoutingPolicy::Any).unwrap();
    let healthy = fabric_graph::FailureSet::new();
    assert_eq!(
        (answer.reachable_pairs, answer.required_pairs),
        reference.required_pair_counts(&healthy).unwrap()
    );
    assert_eq!(
        answer.report,
        reference.compute_tier_reachability(&healthy).unwrap()
    );
    assert_eq!(
        answer.longest,
        crate::cmd::longest_required_path(&graph, RoutingPolicy::Any).unwrap()
    );
    cmd_analyze(&term, true, false, false, None, RoutingPolicy::Any).unwrap();
    cmd_analyze(&term, false, true, false, None, RoutingPolicy::Any).unwrap();

    let part = "plane/leaves[0]/hosts[0]/node";
    let oracle = crate::ports::FlatReader::from_stored(&graph, &stored).ports_of(part);
    let native = crate::ports::term::TermModel::open(&term)
        .unwrap()
        .ports_of(part)
        .unwrap();
    assert_eq!(native.listed, oracle.listed);
    assert_eq!(native.children, oracle.children);
    let ports = |rows: &crate::ports::PartPorts| {
        rows.ports
            .iter()
            .map(crate::ports::port_line)
            .collect::<Vec<_>>()
    };
    assert_eq!(ports(&native), ports(&oracle));
    crate::ports::cmd_ports(&term, part, 1).unwrap();
    validate(&term, None).unwrap();
    cmd_inspect(&term).unwrap();
    assert!(inspect_document(&stored, &seal).unwrap()["graph"].is_null());
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

/// The default of a parameter of the 200MW `design` module, or of the `.NAME(n)` its datacenter
/// is instantiated with: the dimensions are read from the design, never copied.
pub(crate) fn dimension(text: &str, name: &str) -> u128 {
    let at = text
        .find(&format!("{name}="))
        .map(|at| at + name.len() + 1)
        .or_else(|| {
            text.find(&format!(".{name}("))
                .map(|at| at + name.len() + 2)
        })
        .unwrap_or_else(|| panic!("no {name} in the design"));
    text[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap()
}

pub(crate) fn peak_mib() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                line.strip_prefix("VmHWM:")?
                    .trim()
                    .strip_suffix("kB")?
                    .trim()
                    .parse::<u64>()
                    .ok()
            })
        })
        .map_or(0, |kb| kb / 1024)
}

/// The 200MW design: a term project with its graph, `validate` (and `--sources`), `inspect` and
/// `ports`, with the wall time and the peak memory of each stage printed. It needs about 10 GB: it
/// runs on the cluster, never on the workstation.
#[test]
fn the_200mw_term_project_has_its_graph_validates_and_inspects_by_formula() {
    let design = design("hyperscale-200mw");
    let text = std::fs::read_to_string(&design).unwrap();
    let (rows, racks, leaf_racks, uplinks, spines, nics) = (
        dimension(&text, "ROWS"),
        dimension(&text, "RACKS"),
        dimension(&text, "LEAF_RACKS"),
        dimension(&text, "UPLINKS"),
        dimension(&text, "SPINES"),
        dimension(&text, "NICS"),
    );
    let stage = |label: &str, started: std::time::Instant| {
        eprintln!(
            "stage_cost {label} seconds={:.1} peak_mib={}",
            started.elapsed().as_secs_f64(),
            peak_mib()
        );
    };
    let root = tempfile::tempdir().unwrap();
    let output = root.path().join("out.graph");
    let started = std::time::Instant::now();
    crate::cmd::cmd_build(
        &design,
        &output,
        false,
        AuthorityPolicy::DiagnosticReview,
        Default::default(),
    )
    .unwrap();
    stage("publish_normalized_model", started);
    let seal = seal_of(&output);
    assert!(seal.graph.is_none());
    assert!(!output.join("meta.json").exists());
    let started = std::time::Instant::now();
    validate(&output, None).unwrap();
    stage("validate", started);
    let started = std::time::Instant::now();
    let stored = fabric_engine::model_store::read_sealed(&output.join(MODEL_FILE), &seal).unwrap();
    let document = inspect_document(&stored, &seal).unwrap();
    stage("inspect", started);
    // The inventory by formula of the design's dimensions.
    let dimensions = formulas::Mw200 {
        rows,
        racks,
        leaf_racks,
        uplinks,
        spines,
        nics,
    };
    for (table, want) in formulas::mw200(&dimensions) {
        assert_eq!(
            document["inventory"][table].as_u64().map(u128::from),
            Some(want),
            "{table}"
        );
    }
    // The route tables of a design with panels are not counted by multiplication.
    assert!(document["inventory_not_counted"]["connections"].is_string());
    assert!(document["inventory"]["connections"].is_null());
    let compute_racks = rows * racks;
    assert_eq!(
        document["instances"].as_u64().unwrap() as u128,
        stored.instances
    );
    // `info` serves the vertex count by per-term counts times placements (RT-ARCH-1034): the
    // same number, summed independently from the own vertices of each term times its placements.
    let served = crate::info::served(&output).unwrap();
    let (rows_read, served) = (served.rows_read, served.lines);
    let independent: u128 = stored
        .graph
        .rows("tg_vertex")
        .iter()
        .map(|row| match row.first() {
            Some(fabric_engine::term_graph::Val::Int(term)) => stored
                .model
                .placement_counts
                .get(&fabric_model::normalized::TermKey(*term as u32))
                .copied()
                .unwrap_or(0),
            _ => 0,
        })
        .sum();
    assert_eq!(served[1], format!("  Vertices: {independent}"));
    assert!(rows_read < 2000, "{rows_read} stored rows read");
    drop(stored);
    // `ports` hints read the stored model per term, without expanding it (RT-ARCH-1033).
    let started = std::time::Instant::now();
    let model = crate::ports::term::TermModel::open(&output).unwrap();
    let found = model.candidates("rack", 8).unwrap();
    assert!(found.total as u128 >= compute_racks, "{}", found.total);
    stage("ports_hint", started);
    drop(model);
    // `--sources` builds the model again and lowers the graph again from its flat view.
    let started = std::time::Instant::now();
    validate(&output, Some(&design)).unwrap();
    stage("validate_sources", started);
}

/// RT-ARCH-1023: `analyze --find-ap` on a term project reads the stored graph tables through the
/// connectivity engine and prints what the flat project's graph prints: the count and the first
/// ten paths, in the same order.
#[test]
fn analyze_find_ap_on_a_term_project_equals_the_flat_answer() {
    for name in SMALL {
        let (_term_root, term) = term_project(&design(name));
        assert!(!term.join("meta.json").exists());
        let (_graph_root, flat_graph) = query_graph(&term);
        let want = crate::cmd::articulation_answer(&flat_graph);
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let got = crate::term_analyze::cut_answers(&term, true, false)
            .unwrap()
            .unwrap()
            .articulation
            .unwrap();
        assert_eq!(got, want, "{name}");
        cmd_analyze(&term, false, true, false, None, RoutingPolicy::Any).unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
}

#[test]
fn detached_repeated_pods_analyze_without_listing_placements() {
    use fabric_engine::term_graph::connectivity::materialized_context_cells;
    use shared_placement_law::{stage_repeated_pods, without_placement_listing};

    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let authored = stage_repeated_pods(&repo, 128);
    let (_owner, sealed) = term_project(&authored.path().join("design.v"));
    drop(authored);
    let (stored, seal) = crate::term_analyze::load_verified_with_seal(&sealed).unwrap();
    assert!(seal.graph.is_none());
    let first_ten = |suffixes: &[&str]| {
        let mut names: Vec<_> = (0..128)
            .flat_map(|pod| {
                suffixes
                    .iter()
                    .map(move |suffix| format!("site/pods[{pod}]/pod/rack/{suffix}"))
            })
            .collect();
        names.sort();
        names.truncate(10);
        names
    };
    let before_context = materialized_context_cells();
    without_placement_listing(|| {
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            let answer = crate::term_analyze::reachability_from_model(&stored, false, policy)
                .unwrap()
                .unwrap();
            assert_eq!((answer.required_pairs, answer.reachable_pairs), (128, 128));
        }
        let cuts = crate::term_analyze::cuts_from_model(&stored, true, true)
            .unwrap()
            .unwrap();
        let (count, first) = cuts.articulation.unwrap();
        assert_eq!(count, 384);
        assert_eq!(first, first_ten(&["leaf#crossbar", "leaf/p0", "leaf/p1"]));
        let bridges = cuts.bridges.unwrap();
        assert_eq!(
            (bridges.attachment, bridges.fabric, bridges.shared),
            (256, 0, 0)
        );
        let expected_bridges: Vec<_> = first_ten(&["host_wire", "peer_wire"])
            .into_iter()
            .map(|name| {
                (
                    name,
                    fabric_analysis::CableBridgeKind::EndpointAttachment,
                    1,
                )
            })
            .collect();
        assert_eq!(bridges.first, expected_bridges);
        let names = [
            "site/pods[127]/pod/rack/host/nic0",
            "site/pods[127]/pod/rack/peer/nic0",
        ];
        let (cut, _) = crate::term_analyze::edge_connectivity_from_model(&stored, names)
            .unwrap()
            .unwrap();
        assert_eq!(cut.count, 1);
    })
    .unwrap();
    assert_eq!(materialized_context_cells(), before_context);
}

#[test]
fn shared_nested_analysis_matches_the_enumerated_placement_law() {
    use fabric_engine::term_graph::{connectivity::materialized_context_cells, Val};
    use shared_placement_law::{
        assert_shared_child, calibrate_placement_listing, stage, without_placement_listing, Layout,
        LAYOUTS,
    };

    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for layout in LAYOUTS {
        let authored = stage(&repo, layout);
        let source = authored.path().join("design.v");
        let pods = layout.pods();
        let count = pods.len() as u64;
        let (_term_owner, sealed) = term_project(&source);
        let (stored, seal) = crate::term_analyze::load_verified_with_seal(&sealed).unwrap();
        assert!(seal.graph.is_none());
        drop(authored);
        assert!(!source.exists());
        let (_graph_owner, graph) =
            crate::term_query_graph::open(std::sync::Arc::new(stored.clone())).unwrap();

        if matches!(layout, Layout::SharedParents) {
            assert_shared_child(&stored.model);
        }
        calibrate_placement_listing(&stored.model);
        if matches!(layout, Layout::Single) {
            let before = crate::term_query_graph::adjacency_builds_on_this_thread();
            let (_directory, listed) =
                crate::term_query_graph::open(std::sync::Arc::new(stored.clone())).unwrap();
            assert_eq!(listed.num_vertices(), graph.num_vertices());
            assert_eq!(listed.num_edges(), graph.num_edges());
            assert_eq!(
                crate::term_query_graph::adjacency_builds_on_this_thread() - before,
                1
            );
        }
        let oracle_scope = graph.reachability_scope().unwrap();
        assert_eq!(oracle_scope.domain_count(), pods.len());
        let mut members: Vec<_> = (0..pods.len())
            .map(|domain| {
                let mut names: Vec<_> = oracle_scope
                    .domain(domain as u32)
                    .unwrap()
                    .iter()
                    .map(|&index| graph.vertex(index).unwrap().path().to_owned())
                    .collect();
                names.sort();
                names
            })
            .collect();
        members.sort();
        let expected_members: Vec<_> = pods
            .iter()
            .map(|pod| {
                vec![
                    format!("{pod}/rack/host/nic0"),
                    format!("{pod}/rack/peer/nic0"),
                ]
            })
            .collect();
        assert_eq!(members, expected_members, "{layout:?}");
        let bridges = crate::cmd::bridge_answer(&graph).unwrap();
        assert_eq!(
            (bridges.fabric, bridges.attachment, bridges.shared),
            (0, u128::from(2 * count), 0)
        );
        let cable_names: Vec<_> = bridges.first.iter().map(|row| row.0.as_str()).collect();
        for pod in &pods {
            for cable in ["host_wire", "peer_wire"] {
                assert!(cable_names.contains(&format!("{pod}/rack/{cable}").as_str()));
            }
        }
        let articulation = crate::cmd::articulation_answer(&graph);
        assert_eq!(articulation.0, u128::from(3 * count));
        let cables = fabric_analysis::CableGraph::new(&graph).unwrap();
        let mut queries: Vec<_> = expected_members
            .iter()
            .map(|pair| [pair[0].as_str(), pair[1].as_str()])
            .collect();
        if matches!(layout, Layout::SharedParents) {
            let across = [queries[0][0], queries[3][1]];
            let [a, b] = across.map(|name| graph.vertex_by_path(name).unwrap().index());
            let cut = fabric_analysis::cable_connectivity(&cables, a, b).unwrap();
            assert_eq!((cut.count, cut.cut.as_slice()), (0, &[][..]));
            queries.push(across);
        }

        let before_context_cells = materialized_context_cells();
        let before_expansions = fabric_engine::model_store::flat_expansions_on_this_thread();
        let before_adjacency = crate::term_query_graph::adjacency_builds_on_this_thread();
        without_placement_listing(|| {
            assert_saved_reachability_matches_graphir(&sealed, &graph, [(count, count); 2]);
            for input in [&sealed, &sealed.join(MODEL_FILE)] {
                let directory = crate::cmd::term_model_input_dir(input).unwrap().unwrap();
                let cuts = crate::term_analyze::cut_answers(directory, true, true)
                    .unwrap()
                    .unwrap();
                assert_eq!(
                    cuts.articulation.as_ref(),
                    Some(&articulation),
                    "{layout:?}"
                );
                assert_eq!(cuts.bridges.as_ref(), Some(&bridges), "{layout:?}");
                cmd_analyze(input, true, true, true, None, RoutingPolicy::Any).unwrap();
                for &[a, b] in &queries {
                    assert!(compare_named_cable_cut(&stored, &cables, &graph, [a, b]));
                    cmd_analyze(
                        input,
                        false,
                        false,
                        false,
                        Some(format!("{a},{b}")),
                        RoutingPolicy::Any,
                    )
                    .unwrap();
                }
            }
            let placement = fabric_engine::build::design_rows::saved_placement_row(&stored)
                .unwrap()
                .unwrap();
            assert_eq!(
                placement.unplaced_total,
                usize::from(layout.unplaced().is_some())
            );
            assert_eq!(
                placement
                    .unplaced_sample
                    .iter()
                    .map(|row| row.path.clone())
                    .collect::<Vec<_>>(),
                layout.unplaced().into_iter().collect::<Vec<_>>(),
            );
        })
        .unwrap_or_else(|listed| {
            panic!("{layout:?}: saved analysis listed placements {listed} times")
        });
        assert_eq!(
            materialized_context_cells() - before_context_cells,
            0,
            "{layout:?}: closed composition should share its run contexts"
        );
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before_expansions,
            "{layout:?}: analysis should stay on the normalized model"
        );
        assert_eq!(
            crate::term_query_graph::adjacency_builds_on_this_thread() - before_adjacency,
            0,
            "{layout:?}: analysis should share term topology without listing a query adjacency"
        );
        if matches!(layout, Layout::Exceptional) {
            let mut changed = stored.clone();
            let (&variant, _) = changed.model.variant_contexts.first_key_value().unwrap();
            let base = changed.model.terms[&variant].variant_of.unwrap();
            let chains = changed.graph.tamper_rows_mut("tg_chain");
            let base_term = Val::Int(i64::from(base.0));
            assert_eq!(chains.iter().filter(|row| row[0] == base_term).count(), 2);
            let mut incomplete = chains
                .iter()
                .find(|row| row[0] == base_term)
                .unwrap()
                .clone();
            incomplete[0] = Val::Int(i64::from(variant.0));
            // Give one effective rack only one of its two authored links.
            // Its saved physical rows cannot stand for all four domains.
            chains.push(incomplete);
            for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
                assert!(
                    crate::term_analyze::reachability_from_model(&changed, false, policy)
                        .unwrap()
                        .is_none()
                );
            }
            let error = crate::term_query_graph::open(std::sync::Arc::new(changed))
                .err()
                .expect("tampered tg_chain must be rejected");
            assert_eq!(
                format!("{error:#}"),
                "the stored graph table tg_chain differs from the derivation from the rows (3 stored, 2 derived)",
            );
        }
        if matches!(layout, Layout::SharedParents) {
            let mut changed = stored.clone();
            let domains = changed.graph.tamper_rows_mut("tg_domain");
            let choice = domains
                .iter()
                .position(|row| row[1] == Val::Int(1))
                .unwrap();
            domains.remove(choice);
            assert!(crate::term_analyze::cuts_from_model(&changed, false, true)
                .unwrap()
                .is_none());
            let error = crate::term_query_graph::open(std::sync::Arc::new(changed))
                .err()
                .expect("tampered tg_domain must be rejected");
            assert_eq!(
                format!("{error:#}"),
                "the stored graph table tg_domain differs from the derivation from the rows (3 stored, 4 derived)"
            );
        }
        eprintln!("SHARED_ANALYZE {layout:?} pairs={count} attachment={} articulations={} listings=0 context_rows=0 calibrated=1", bridges.attachment, articulation.0);
    }
}

#[test]
fn analyze_bridges_on_a_sealed_term_project_equals_the_flat_answer() {
    let source_root = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for shared in ["specifications", "libraries"] {
        std::os::unix::fs::symlink(repo.join(shared), source_root.path().join(shared)).unwrap();
    }
    let mut witnessed_bridge = false;
    for (name, members) in [
        (
            "minimal-leaf-spine",
            r#"
for {set i 0} {$i<8} {incr i} {
    lappend pins {*}[get_pins [format {hosts[%d]/server/uplink} $i]]
}"#,
        ),
        (
            "fat-tree-k4",
            r#"
for {set r 0} {$r<2} {incr r} {
    for {set k 0} {$k<4} {incr k} {
        for {set n 0} {$n<2} {incr n} {
            lappend pins {*}[get_pins [format {DC/HALL/rows[%d]/row/racks[%d]/rack/nodes[%d]/node/p} $r $k $n]]
        }
    }
}"#,
        ),
    ] {
        let project = source_root.path().join("examples/designs").join(name);
        copy_dir(design(name).parent().unwrap(), &project);
        let constraints = project.join("constraints.tcl");
        let original = std::fs::read_to_string(&constraints).unwrap();
        std::fs::write(
            &constraints,
            format!(
                "{original}\nset pins {{}}\n{members}\ncreate_network_domain fabric\n\
                 set_property RT_REACHABILITY_TERMINALS $pins [get_domains fabric]\n"
            ),
        )
        .unwrap();
        let source = project.join("design.v");
        let (_term_root, term) = term_project(&source);
        let (_graph_root, flat_graph) = query_graph(&term);
        let want = crate::cmd::bridge_answer(&flat_graph).unwrap();
        let want_articulation = crate::cmd::articulation_answer(&flat_graph);
        witnessed_bridge |= !want.first.is_empty();
        std::fs::remove_dir_all(&project).unwrap();
        assert!(!source.exists());
        assert!(!term.join("meta.json").exists());
        let scope = flat_graph.reachability_scope().unwrap();
        let members = scope.domain(0).unwrap();
        let from = flat_graph.vertex(members[0]).unwrap();
        let to = flat_graph.vertex(*members.last().unwrap()).unwrap();
        let hubs: Vec<_> = flat_graph
            .vertices()
            .filter(|vertex| vertex.path().ends_with("#crossbar"))
            .take(2)
            .collect();
        assert_eq!(hubs.len(), 2);
        assert_saved_edge_cuts(
            &term,
            &flat_graph,
            &[(from.path(), to.path()), (hubs[0].path(), hubs[1].path())],
        );
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        cmd_analyze(&term, false, false, true, None, RoutingPolicy::Any)
            .unwrap_or_else(|error| panic!("{name}: {error:#}"));
        cmd_analyze(&term, false, true, true, None, RoutingPolicy::Any)
            .unwrap_or_else(|error| panic!("{name}, combined cuts: {error:#}"));
        let combined = crate::term_analyze::cut_answers(&term, true, true)
            .unwrap()
            .unwrap();
        assert_eq!(combined.articulation, Some(want_articulation), "{name}");
        assert_eq!(combined.bridges, Some(want), "{name}");
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
    assert!(
        witnessed_bridge,
        "the flat oracle must exercise a named bridge"
    );
}

/// Verify the entire cable cut or the diagnostic for an inadmissible pair.
/// The caller runs the successful cases through the public CLI as well.
fn compare_named_cable_cut(
    stored: &fabric_engine::model_store::StoredModel,
    cables: &fabric_analysis::CableGraph,
    graph: &fabric_graph::FabricGraph,
    names: [&str; 2],
) -> bool {
    let [a, b] = names;
    let vertex = |name| graph.vertex_by_path(name).unwrap().index();
    let expected = fabric_analysis::cable_connectivity(cables, vertex(a), vertex(b));
    let held = crate::term_analyze::edge_connectivity_from_model(stored, names);
    match expected {
        Ok(cut) => {
            assert_eq!(
                held.unwrap().unwrap(),
                (cut, cables.shared_segment_count() as u128),
                "{a} to {b}"
            );
            true
        }
        Err(error) => {
            assert_eq!(
                held.unwrap_err().root_cause().to_string(),
                error.to_string(),
                "{a} to {b}"
            );
            false
        }
    }
}

#[test]
fn every_named_cable_cut_matches_on_small_systems() {
    for name in [
        "nanodc-mixed-media",
        "binary-cable-shuffle",
        "minimal-leaf-spine",
        "xiao-uart-cluster",
        "board-pads",
        "c-layout-machine",
        "fill-in-gpu-node",
    ] {
        let source = design(name);
        let (_sealed_dir, sealed) = term_project(&source);
        let (_graph_dir, graph) = query_graph(&sealed);
        let (stored, seal) = crate::term_analyze::load_verified_with_seal(&sealed).unwrap();
        assert!(seal.graph.is_none());
        let cables = fabric_analysis::CableGraph::new(&graph).unwrap();
        let count = u32::try_from(graph.num_vertices()).unwrap();
        assert!(count >= 2, "{name} must exercise a cable cut");
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for a in 0..count {
            for b in 0..count {
                if a != b {
                    compare_named_cable_cut(
                        &stored,
                        &cables,
                        &graph,
                        [
                            graph.vertex(a).unwrap().path(),
                            graph.vertex(b).unwrap().path(),
                        ],
                    );
                }
            }
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "{name}"
        );
    }
}

pub(crate) fn assert_saved_edge_cuts(
    sealed: &Path,
    graph: &fabric_graph::FabricGraph,
    queries: &[(&str, &str)],
) {
    let (stored, seal) = crate::term_analyze::load_verified_with_seal(sealed).unwrap();
    assert!(seal.graph.is_none());
    let cables = fabric_analysis::CableGraph::new(graph).unwrap();
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    for &(a, b) in queries {
        if compare_named_cable_cut(&stored, &cables, graph, [a, b]) {
            cmd_analyze(
                &sealed.join("model.sqlite"),
                false,
                false,
                false,
                Some(format!("{a},{b}")),
                RoutingPolicy::Any,
            )
            .unwrap();
        }
    }
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn saved_reduced_200mw_reachability_matches_every_flat_answer() {
    use crate::ports_term_tests::minimal;
    use fabric_analysis::FailureSimulator;
    for name in [
        "hyperscale-200mw",
        "hyperscale-200mw-structure",
        "hyperscale-200mw-planar",
        "hyperscale-200mw-planar-structure",
    ] {
        let original = design(name);
        let recipe = minimal::of(&format!("examples/designs/{name}/design.v")).unwrap();
        let source = minimal::stage(original.parent().unwrap(), &recipe);
        let (_term_owner, sealed) = term_project(&source.design);
        let input = source.design.clone();
        drop(source);
        assert!(!input.exists());
        let (_graph_owner, oracle) = query_graph(&sealed);
        let (stored, seal) = crate::term_analyze::load_verified_with_seal(&sealed).unwrap();
        assert!(seal.graph.is_none());
        let failed = fabric_graph::FailureSet::new();
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            let flat = FailureSimulator::with_routing(&oracle, policy).unwrap();
            let saved = crate::term_analyze::reachability_from_model(&stored, false, policy)
                .unwrap()
                .unwrap_or_else(|| panic!("{name}: no {policy:?} answer"));
            assert_eq!(
                (saved.reachable_pairs, saved.required_pairs),
                flat.required_pair_counts(&failed).unwrap(),
                "{name} {policy:?}"
            );
            assert_eq!(
                saved.report,
                flat.compute_tier_reachability(&failed).unwrap(),
                "{name} {policy:?}"
            );
            assert_eq!(
                saved.longest,
                crate::cmd::longest_required_path(&oracle, policy).unwrap(),
                "{name} {policy:?}"
            );
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
}

#[test]
fn sealed_reduced_200mw_cuts_match_independent_flat_graphs() {
    use crate::ports_term_tests::minimal;
    for name in [
        "hyperscale-200mw",
        "hyperscale-200mw-structure",
        "hyperscale-200mw-planar",
        "hyperscale-200mw-planar-structure",
    ] {
        let original = design(name);
        let recipe = minimal::of(&format!("examples/designs/{name}/design.v")).unwrap();
        let source = minimal::stage(original.parent().unwrap(), &recipe);
        let (_sealed_root, sealed) = term_project(&source.design);
        let input = source.design.clone();
        drop(source);
        assert!(!input.exists());
        let (_graph_root, oracle) = query_graph(&sealed);
        let scope = oracle.reachability_scope().unwrap();
        let members = scope.domain(0).unwrap();
        assert!(members.len() >= 2, "{name}");
        let first = oracle.vertex(members[0]).unwrap();
        let last = oracle.vertex(*members.last().unwrap()).unwrap();
        let switches: Vec<_> = oracle
            .vertices()
            .filter(|v| v.path().ends_with("#crossbar"))
            .take(2)
            .collect();
        assert_eq!(switches.len(), 2, "{name}");
        assert_saved_edge_cuts(
            &sealed,
            &oracle,
            &[
                (first.path(), last.path()),
                (switches[0].path(), switches[1].path()),
            ],
        );
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let cuts = crate::term_analyze::cut_answers(&sealed, true, true)
            .unwrap()
            .unwrap_or_else(|| panic!("{name}: no saved cut answer"));
        assert_eq!(
            cuts.articulation,
            Some(crate::cmd::articulation_answer(&oracle)),
            "{name}"
        );
        assert_eq!(
            cuts.bridges,
            Some(crate::cmd::bridge_answer(&oracle).unwrap()),
            "{name}"
        );
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "{name}"
        );
    }
}

#[test]
fn analyze_bridges_counts_the_routes_of_shared_cables() {
    let stage = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::os::unix::fs::symlink(
        repo.join("specifications"),
        stage.path().join("specifications"),
    )
    .unwrap();
    let authored = stage.path().join("examples/designs/lane-shuffle-800g");
    copy_dir(design("lane-shuffle-800g").parent().unwrap(), &authored);
    let source = authored.join("design.v");
    let (_term_root, term) = term_project(&source);
    let (_graph_root, graph) = query_graph(&term);
    let want = crate::cmd::bridge_answer(&graph).unwrap();
    let want_articulation = crate::cmd::articulation_answer(&graph);
    assert_eq!((want.fabric, want.attachment, want.shared), (0, 16, 48));
    std::fs::remove_dir_all(authored).unwrap();
    assert!(seal_of(&term).graph.is_none());
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let combined = crate::term_analyze::cut_answers(&term, true, true)
        .unwrap()
        .expect("the saved model holds each segment and the authored route incidence");
    assert_eq!(combined.bridges, Some(want));
    let leaf = "plane/leaves[0]/leaf#crossbar";
    let other = "plane/leaves[1]/leaf#crossbar";
    let host = "plane/leaves[0]/hosts[0]/node/nic0";
    assert_saved_edge_cuts(
        &term,
        &graph,
        &[(leaf, other), (other, leaf), (host, other), (leaf, leaf)],
    );

    assert_eq!(combined.articulation, Some(want_articulation));
    cmd_analyze(&term, false, false, true, None, RoutingPolicy::Any).unwrap();
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn analyze_bridges_uses_the_inferred_contract_of_an_ordinary_fabric() {
    let source_root = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for shared in ["specifications", "libraries"] {
        std::os::unix::fs::symlink(repo.join(shared), source_root.path().join(shared)).unwrap();
    }
    let project = source_root
        .path()
        .join("examples/designs/minimal-leaf-spine");
    copy_dir(design("minimal-leaf-spine").parent().unwrap(), &project);
    let source = project.join("design.v");
    let (_term_root, term) = term_project(&source);
    let (_graph_root, graph) = query_graph(&term);
    assert_eq!(graph.reachability_scope().unwrap().domain_count(), 1);
    let want = crate::cmd::bridge_answer(&graph).unwrap();
    let want_articulation = crate::cmd::articulation_answer(&graph);
    assert_eq!((want.fabric, want.attachment, want.shared), (0, 8, 0));
    assert!(want.first.iter().all(|(_, _, lost)| *lost == 7));
    std::fs::remove_dir_all(&project).unwrap();
    assert!(!term.join("meta.json").exists());
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let combined = crate::term_analyze::cut_answers(&term, true, true)
        .unwrap()
        .unwrap();
    assert_eq!(combined.articulation, Some(want_articulation));
    assert_eq!(combined.bridges, Some(want));
    cmd_analyze(&term, false, false, true, None, RoutingPolicy::Any).unwrap();
    cmd_analyze(&term, false, true, true, None, RoutingPolicy::Any).unwrap();
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn analyze_bridges_reproves_inferred_panel_routes_from_the_detached_archive() {
    let authoring = tempfile::tempdir().unwrap();
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for shared in ["specifications", "libraries"] {
        std::os::unix::fs::symlink(repo.join(shared), authoring.path().join(shared)).unwrap();
    }
    let project = authoring
        .path()
        .join("examples/designs/cutsheet-sample-infer");
    copy_dir(design("cutsheet-sample-infer").parent().unwrap(), &project);
    let source = project.join("design.v");
    let (_term_owner, term) = term_project(&source);
    let (_graph_owner, graph) = query_graph(&term);
    let expected = crate::cmd::bridge_answer(&graph).unwrap();
    let articulation = crate::cmd::articulation_answer(&graph);
    assert_eq!(graph.reachability_scope().unwrap().domain_count(), 1);
    assert_eq!(
        (expected.fabric, expected.attachment, expected.shared),
        (0, 8, 0)
    );
    assert!(expected
        .first
        .iter()
        .any(|(label, _, lost)| label.matches(" -> ").count() == 2 && *lost == 7));
    authoring.close().unwrap();
    assert!(!source.exists());
    let seal = seal_of(&term);
    assert!(seal.graph.is_none());
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    for path in [&term, &term.join(MODEL_FILE)] {
        cmd_analyze(path, false, true, true, None, RoutingPolicy::Any).unwrap();
    }
    let both = crate::term_analyze::cut_answers(&term, true, true)
        .unwrap()
        .expect("the archived panel routes cover both bridge and articulation analyses");
    assert_eq!(both.bridges.as_ref(), Some(&expected));
    assert_eq!(both.articulation, Some(articulation));

    let altered = tempfile::tempdir().unwrap();
    let mut stored =
        fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
    assert_eq!(stored.graph.row_count("tg_domain"), 0);

    let wrong_finding = altered.path().join("wrong-finding.graph");
    copy_dir(&term, &wrong_finding);
    let wrong_sqlite = wrong_finding.join(MODEL_FILE);
    let db = rusqlite::Connection::open(&wrong_sqlite).unwrap();
    assert_eq!(
        db.execute(
            "update validation set result = json_set(result, '$.details.endpoint_attachment_cable_bridges', 1)
             where json_extract(result, '$.check_name') = 'graph.no_bridges'",
            [],
        )
        .unwrap(),
        1
    );
    drop(db);
    let wrong_seal = fabric_engine::model_store::physical::seal(&wrong_sqlite).unwrap();
    std::fs::write(wrong_finding.join(SEAL_FILE), wrong_seal.to_json().unwrap()).unwrap();
    assert_eq!(
        crate::term_analyze::cut_answers(&wrong_finding, false, true)
            .unwrap()
            .unwrap()
            .bridges,
        Some(expected)
    );

    let chains = stored.graph.tamper_rows_mut("tg_chain");
    assert!(chains.len() > 1);
    chains.remove(0);
    assert!(crate::term_analyze::cuts_from_model(&stored, false, true)
        .unwrap()
        .is_none());
    let error = format!(
        "{:#}",
        crate::term_query_graph::open(std::sync::Arc::new(stored))
            .err()
            .expect("missing chain must be rejected")
    );
    assert!(
        error.contains("the stored graph table tg_chain differs from the derivation"),
        "{error}"
    );
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn saved_packet_reachability_keeps_separate_nvlink_incidence() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, domains, members, pairs) in [
        ("onboarding-rack-elevation", 4, 32, 1_984),
        ("datacenter", 2, 1_448, 2_095_256),
    ] {
        let authoring = tempfile::tempdir().unwrap();
        for shared in ["specifications", "libraries"] {
            std::os::unix::fs::symlink(repo.join(shared), authoring.path().join(shared)).unwrap();
        }
        let project = authoring.path().join("examples/designs").join(name);
        copy_dir(design(name).parent().unwrap(), &project);
        let source = project.join("design.v");
        let (_model_owner, archive) = term_project(&source);
        let (_graph_owner, graph) = query_graph(&archive);
        let scope = graph.reachability_scope().unwrap();
        assert_eq!(scope.domain_count(), domains);
        for domain in 0..domains as u32 {
            assert_eq!(scope.domain(domain).unwrap().len(), members);
        }
        authoring.close().unwrap();
        assert!(!source.exists());
        let (mut stored, seal) = crate::term_analyze::load_verified_with_seal(&archive).unwrap();
        assert!(seal.graph.is_none());
        assert!(stored
            .model
            .rows
            .keys()
            .any(|key| key.table == Table::TopoLogicalLinks));
        assert_saved_reachability_matches_graphir(&archive, &graph, [(pairs, pairs); 2]);
        if name == "onboarding-rack-elevation" {
            let (_, listed) = stored
                .model
                .rows
                .iter_mut()
                .find(|(key, _)| key.table == Table::DomainDecls && key.key.starts_with("listed:"))
                .unwrap();
            listed["members"].as_array_mut().unwrap().swap(0, 1);
            for routing in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
                assert!(
                    crate::term_analyze::reachability_from_model(&stored, false, routing)
                        .unwrap()
                        .is_none()
                );
            }
        }
    }
}

#[test]
fn saved_analyze_reports_the_first_unranked_switch_tier_without_expansion() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, first_tier) in [
        ("showcase-cm-2", "processor"),
        ("minimal-leaf-spine", "endpoint"),
    ] {
        let authoring = tempfile::tempdir().unwrap();
        for shared in ["specifications", "libraries"] {
            std::os::unix::fs::symlink(repo.join(shared), authoring.path().join(shared)).unwrap();
        }
        let project = authoring.path().join("examples/designs").join(name);
        copy_dir(design(name).parent().unwrap(), &project);
        if name == "showcase-cm-2" {
            let manifest = project.join("design.json");
            let mut document: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
            document["parameters"]["DIMENSIONS"] = serde_json::json!(4);
            std::fs::write(manifest, serde_json::to_vec(&document).unwrap()).unwrap();
        } else {
            std::fs::write(
                project.join("constraints.tcl"),
                "set_property RT_SWITCH_TIER access [get_cells {spine}]\n\
                 set_property RT_SWITCH_TIER endpoint [get_cells {leaf_a}]\n\
                 set_property RT_SWITCH_TIER endpoint [get_cells {leaf_b}]\n",
            )
            .unwrap();
        }

        let source = project.join("design.v");
        let (_model_owner, archive) = term_project(&source);
        assert!(seal_of(&archive).graph.is_none());
        authoring.close().unwrap();
        assert!(!source.exists());

        let (_graph_dir, oracle) = query_graph(&archive);
        let Err(routing_err) =
            fabric_analysis::RoutingView::new(&oracle, RoutingPolicy::ValleyFree)
        else {
            panic!("{name}: expected unranked tier error");
        };
        assert!(
            matches!(
                &routing_err,
                fabric_analysis::RoutingError::UnrankedTier { tier } if tier == first_tier
            ),
            "{name}: {routing_err:#}"
        );
        let expected =
            anyhow::Error::from(routing_err).context("cannot analyze under valley-free routing");
        let analyze = |path| {
            cmd_analyze(path, true, false, false, None, RoutingPolicy::ValleyFree).unwrap_err()
        };
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for input in [&archive, &archive.join("model.sqlite")] {
            let actual = analyze(input);
            assert_eq!(format!("{actual:#}"), format!("{expected:#}"), "{name}");
            assert!(matches!(
                actual.downcast_ref::<fabric_analysis::RoutingError>(),
                Some(fabric_analysis::RoutingError::UnrankedTier { tier }) if tier == first_tier
            ));
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
}

#[test]
fn saved_facility_diameter_witness_matches_graphir() {
    use std::{cmp::Reverse, collections::BTreeSet};

    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for name in [
        "facility-evolution-01_ideal",
        "facility-evolution-05_segment_limited_split",
    ] {
        let authoring = tempfile::tempdir().unwrap();
        for shared in ["specifications", "libraries"] {
            std::os::unix::fs::symlink(repo.join(shared), authoring.path().join(shared)).unwrap();
        }
        let project = authoring.path().join("examples/designs").join(name);
        copy_dir(design(name).parent().unwrap(), &project);
        let source = project.join("design.v");
        let (_model_owner, archive) = term_project(&source);
        let (_graph_owner, graph) = query_graph(&archive);
        let scope = graph.reachability_scope().unwrap();
        assert_eq!(scope.domain_count(), 1);
        let members = scope.domain(0).unwrap();
        assert_eq!(members.len(), 32);
        let view = fabric_analysis::RoutingView::new(&graph, RoutingPolicy::Any).unwrap();
        let distances = view.distances_from(members[0], &fabric_graph::FailureSet::new());
        let (_, &farthest) = members
            .iter()
            .enumerate()
            .max_by_key(|&(ordinal, &vertex)| (distances[vertex as usize], Reverse(ordinal)))
            .unwrap();
        let radius = distances[farthest as usize];
        assert_eq!(radius, 10);
        let mut layer = BTreeSet::from([farthest]);
        let mut widths = Vec::new();
        for distance in (radius / 2..radius).rev() {
            layer = layer
                .into_iter()
                .flat_map(|vertex| graph.neighbors_with_edges(vertex))
                .filter_map(|(vertex, _)| {
                    (distances[vertex as usize] == distance).then_some(vertex)
                })
                .collect();
            widths.push(layer.len());
        }
        assert_eq!(widths, [1, 1, 8, 8, 1], "{name}");
        let center = graph.vertex(layer.pop_first().unwrap()).unwrap();
        assert_eq!(center.path(), "DC/HALL/SPINE_ROW/rack/spine#crossbar");
        authoring.close().unwrap();
        assert!(!source.exists());
        assert_saved_reachability_matches_graphir(&archive, &graph, [(496, 496); 2]);
    }
}

/// RT-ARCH-1008: the tier and class flags of the stored vertices, summed over the placements of
/// their terms, equal the flat graph's tiers and node types: the vertices of each switch tier, and
/// the compute NIC ports.
#[test]
fn the_stored_tier_and_class_flags_equal_the_flat_graphs_tiers() {
    use fabric_engine::term_graph::Val;
    for name in SMALL {
        let (_term_root, term) = term_project(&design(name));
        let (_graph_root, graph) = query_graph(&term);
        let (mut leaf, mut spine, mut core, mut nics) = (0u128, 0u128, 0u128, 0u128);
        for v in graph.vertices() {
            match v.tier() {
                Some(fabric_graph::Tier::Leaf) => leaf += 1,
                Some(fabric_graph::Tier::Spine) => spine += 1,
                Some(fabric_graph::Tier::Core) => core += 1,
                _ => {}
            }
            if v.node_type() == NodeType::ComputeNic {
                nics += 1;
            }
        }
        let seal = seal_of(&term);
        let stored =
            fabric_engine::model_store::read_sealed(&term.join(MODEL_FILE), &seal).unwrap();
        let graph_rows = &stored.graph;
        let (mut sleaf, mut sspine, mut score, mut snics) = (0u128, 0u128, 0u128, 0u128);
        for row in graph_rows.rows("tg_vertex") {
            let (Val::Int(term_id), Val::Int(flags)) = (&row[0], &row[6]) else {
                continue;
            };
            let placements = stored
                .model
                .placement_counts
                .iter()
                .find(|(key, _)| i64::from(key.0) == *term_id)
                .map_or(0, |(_, n)| *n);
            if flags & fabric_engine::term_graph::classes::TIER_LEAF != 0 {
                sleaf += placements;
            }
            if flags & fabric_engine::term_graph::classes::TIER_SPINE != 0 {
                sspine += placements;
            }
            if flags & fabric_engine::term_graph::classes::TIER_CORE != 0 {
                score += placements;
            }
            if flags & fabric_engine::term_graph::classes::CLASS_ENDPOINT != 0 {
                snics += placements;
            }
        }
        println!("TIERS {name}: flat {leaf}/{spine}/{core} nics {nics}; stored {sleaf}/{sspine}/{score} nics {snics}");
        assert_eq!(
            (sleaf, sspine, score, snics),
            (leaf, spine, core, nics),
            "{name}"
        );
    }
}

/// The exact full-size cross-rack query shape must finish in the shallow
/// physical frontier before constructing any fabric-wide route summary.
#[test]
fn saved_reduced_hall_cross_rack_trace_finishes_in_four_physical_hops() {
    let (staging, input) = crate::term_view_tests::small_2gw_with_halls(1);
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&input).unwrap()).unwrap();
    manifest["parameters"]["FLOORS"] = serde_json::json!(1);
    manifest["parameters"]["SPINE_HALLS"] = serde_json::json!(1);
    std::fs::write(&input, manifest.to_string()).unwrap();
    let (_saved_owner, saved) = term_project(&input);
    assert!(seal_of(&saved).graph.is_none());
    std::fs::rename(input.parent().unwrap(), staging.path().join("hidden")).unwrap();
    assert!(!input.exists());

    let row = "DC/single_floor/halls[0]/hall/rows[0]/row";
    let from = format!("{row}/node_racks[0]/rack/computers[0]/unit/n0_0");
    let to = format!("{row}/node_racks[1]/rack/computers[0]/unit/n0_2");
    let (_graph_owner, reference) = query_graph(&saved);
    let flat_route = fabric_analysis::trace_between(
        &reference,
        fabric_analysis::TraceEndpoint::Path(&from),
        fabric_analysis::TraceEndpoint::Path(&to),
        &fabric_graph::FailureSet::new(),
    )
    .unwrap();
    assert_eq!(flat_route.hop_count(), 4);
    assert_eq!(flat_route.cable_length_nm, Some(33_000_000_000));
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let (graphs, stored) = crate::term_trace::open_graphs_and_model(&saved)
        .unwrap()
        .unwrap();
    let origin = crate::term_trace::resolve_port(&graphs, &from).unwrap();
    let destination = crate::term_trace::resolve_port(&graphs, &to).unwrap();
    assert!(crate::term_trace::nearby_endpoint_route(&graphs, &origin, &destination, 1).is_none());
    let hops = crate::term_trace::nearby_endpoint_route(&graphs, &origin, &destination, 2)
        .expect("the cross-rack witness is entirely contained in the two-hop frontiers");
    assert_eq!(hops.len(), 4);
    let flat_hops = flat_route
        .segments
        .iter()
        .map(|hop| (hop.from.path.as_str(), hop.to.path.as_str()))
        .collect::<Vec<_>>();
    let native_hops = hops
        .iter()
        .map(|hop| (hop.from.as_str(), hop.to.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(native_hops, flat_hops);
    let mut evidence =
        fabric_engine::term_graph::trace_evidence::TraceEvidence::new(&graphs, &stored.model);
    let cables = hops
        .iter()
        .filter(|hop| hop.cable)
        .map(|hop| {
            evidence
                .cable((hop.term, hop.edge), &hop.scope, &hop.from, &hop.to)
                .unwrap()
                .unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(
        cables
            .iter()
            .map(|cable| cable.length_nm)
            .sum::<Option<u64>>(),
        flat_route.cable_length_nm
    );
    let segments = cables
        .iter()
        .map(|cable| &cable.segments)
        .collect::<Vec<_>>();
    assert_eq!(segments.len(), 2);
    assert_eq!(
        segments[0],
        &[
            format!("{row}/node_racks[0]/rack/trunks[0]/trunk/cables[0]/cable"),
            format!(
                "{row}/leaf_racks[0]/rack/groups[0]/group/panels[0]/tray/slots[0]/legs[0]/patch"
            ),
        ]
    );
    assert_eq!(
        segments[1],
        &[
            format!(
                "{row}/leaf_racks[0]/rack/groups[0]/group/panels[0]/tray/slots[4]/legs[0]/patch"
            ),
            format!("{row}/node_racks[1]/rack/trunks[0]/trunk/cables[0]/cable"),
        ]
    );
    cmd_trace(&saved, &from, &to, &[], RoutingPolicy::Any, false).unwrap();
    let wrong = format!("{row}/node_racks[1]/rack/computers[0]/unit/n0_0");
    use fabric_engine::term_graph::physical_hops::{
        connected, connected_with_logical_incidence, Terminal,
    };
    let labels = fabric_analysis::connectivity::connected_components(
        &reference,
        &fabric_graph::FailureSet::new(),
    );
    let rack = format!("{row}/node_racks[0]/rack");
    let nvlink_from = format!("{rack}/computers[0]/unit/nvlink0");
    let nvlink_to = format!("{rack}/switches[0]/unit/nvlink0");
    for (start, end, expected, physical) in [
        (&from, &to, true, true),
        (&from, &wrong, false, false),
        (&nvlink_from, &nvlink_to, true, false),
    ] {
        let a = reference.vertex_by_path(start).unwrap().index();
        let b = reference.vertex_by_path(end).unwrap().index();
        assert_eq!(
            labels
                .iter()
                .any(|part| part.contains(a) && part.contains(b)),
            expected
        );
        let term = |name| {
            let (path, _, vertex) = graphs.resolve_terminal(name).unwrap();
            Terminal { path, vertex }
        };
        let (start, end) = (term(start), term(end));
        assert_eq!(connected(&graphs, &start, &end), physical);
        assert_eq!(
            connected_with_logical_incidence(&graphs, &stored.model, &start, &end),
            Some(expected)
        );
    }
    let link = format!("{rack}/gpus[0]/trays[0]/ordinals[0]/link");
    let terminals = [&nvlink_from, &nvlink_to]
        .map(|name| crate::term_trace::resolve_port(&graphs, name).unwrap());
    let unrelated = vec![segments[0][0].clone()];
    for (policy, ends, cuts) in [
        (RoutingPolicy::Any, [&nvlink_from, &nvlink_to], &[][..]),
        (
            RoutingPolicy::ValleyFree,
            [&nvlink_to, &nvlink_from],
            unrelated.as_slice(),
        ),
    ] {
        let routing = fabric_analysis::RoutingView::new(&reference, policy).unwrap();
        let mut failures = fabric_graph::FailureSet::new();
        for cable in cuts {
            failures.merge(&reference.fail_connection_by_name(cable).unwrap());
        }
        let expected = fabric_analysis::trace_between_with_routing(
            &routing,
            fabric_analysis::TraceEndpoint::Path(ends[0]),
            fabric_analysis::TraceEndpoint::Path(ends[1]),
            &failures,
        )
        .unwrap();
        assert_eq!(expected.hop_count(), 1);
        assert_eq!(expected.cable_segment_count(), 0);
        assert_eq!(expected.cable_length_nm, Some(0));
        let fabric_graph::EdgeRelation::InternalLink { owner, identity } =
            &expected.segments[0].relation
        else {
            panic!("GraphIR must preserve the authored logical relation");
        };
        assert_eq!(
            reference
                .hierarchy_node_by_path(&rack)
                .unwrap()
                .unwrap()
                .id(),
            *owner
        );
        assert_eq!(identity, &link);
        cmd_trace(&saved, ends[0], ends[1], cuts, policy, true).unwrap();
    }
    assert_eq!(
        crate::term_trace::direct_logical_link(
            &graphs,
            &stored,
            [&terminals[0], &terminals[1]],
            [&nvlink_from, &nvlink_to],
        ),
        Some((rack.clone(), link.clone()))
    );
    for dir in [&saved, &saved.join(MODEL_FILE)] {
        let error = cmd_trace(
            dir,
            &nvlink_from,
            &nvlink_to,
            &[link.clone()],
            RoutingPolicy::Any,
            false,
        )
        .unwrap_err();
        assert_eq!(
            error.root_cause().to_string(),
            format!("Cable not found: {link}")
        );
    }
    let switch_peer = format!("{rack}/switches[0]/unit/nvlink2");
    let compute_peer = format!("{rack}/computers[1]/unit/nvlink0");
    let different_chip = format!("{rack}/switches[0]/unit/nvlink1");
    let term_port = |name: &str| crate::term_trace::resolve_port(&graphs, name).unwrap();
    let held_path = |start: &str, end: &str| {
        crate::term_trace::nvlink_switch_path(
            &graphs,
            &stored,
            [&term_port(start), &term_port(end)],
            [start, end],
        )
    };
    let physical_failures = reference.fail_connection_by_name(&unrelated[0]).unwrap();
    let flat_path = |start, end| {
        fabric_analysis::trace_between(
            &reference,
            fabric_analysis::TraceEndpoint::Path(start),
            fabric_analysis::TraceEndpoint::Path(end),
            &physical_failures,
        )
    };
    let chip = format!("{rack}/switches[0]/unit/asics[0]/chip");
    let valley = fabric_analysis::RoutingView::new(&reference, RoutingPolicy::ValleyFree).unwrap();
    let physical = fabric_engine::term_graph::physical_hops::Distances::new(&graphs);
    for port in [&nvlink_to, &switch_peer] {
        let at = term_port(port);
        let terminal = Terminal {
            path: at.path,
            vertex: at.vertex,
        };
        let incidences = physical.complete_incidents(&terminal).unwrap();
        assert_eq!(incidences.len(), 1, "{port}: {incidences:?}");
        assert_eq!(graphs.name_of(&incidences[0].terminal.path), chip);
    }
    for (start, end, count) in [
        (&nvlink_to, &switch_peer, 2),
        (&nvlink_from, &switch_peer, 3),
        (&nvlink_from, &compute_peer, 4),
    ] {
        let oracle = flat_path(start, end).unwrap();
        assert_eq!(oracle.hop_count(), count);
        assert_eq!(oracle.cable_segment_count(), 0);
        let actual = held_path(start, end).expect("the addressed ports share the authored ASIC");
        assert_eq!(actual.unranked_owner.as_deref(), Some(chip.as_str()));
        let actual = actual.hops;
        assert_eq!(actual.len(), count);
        for (actual, oracle) in actual.iter().zip(&oracle.segments) {
            assert_eq!(
                (&actual.from, &actual.to),
                (&oracle.from.path, &oracle.to.path)
            );
            let expected = match &oracle.relation {
                fabric_graph::EdgeRelation::InternalLink { owner, identity } => {
                    assert_eq!(
                        *owner,
                        reference
                            .hierarchy_node_by_path(&rack)
                            .unwrap()
                            .unwrap()
                            .id()
                    );
                    format!("internal-link owner={rack} link={identity}")
                }
                fabric_graph::EdgeRelation::InternalForwarding { owner } => {
                    assert_eq!(
                        *owner,
                        reference
                            .hierarchy_node_by_path(&chip)
                            .unwrap()
                            .unwrap()
                            .id()
                    );
                    format!("internal-forwarding owner={chip}")
                }
                other => panic!("unexpected NVLink route relation {other:?}"),
            };
            assert_eq!(actual.relation_label(), expected);
        }
        cmd_trace(&saved, start, end, &unrelated, RoutingPolicy::Any, true).unwrap();
        let oracle = fabric_analysis::trace_between_explained(
            &valley,
            start,
            end,
            &physical_failures,
            &unrelated,
            "cable",
        )
        .unwrap_err();
        assert_eq!(
            oracle.to_string(),
            format!("no valley-free path between '{start}' and '{end}': '{chip}' forwards but has no persisted tier, so valley-free routing cannot rank it")
        );
        let actual = cmd_trace(
            &saved,
            start,
            end,
            &unrelated,
            RoutingPolicy::ValleyFree,
            true,
        )
        .unwrap_err();
        assert_eq!(actual.root_cause().to_string(), oracle.to_string());
    }
    // Tier evidence disables the denial certificate without hiding the star.
    let (mut ranked, _) = crate::term_trace::open_graphs_and_model(&saved)
        .unwrap()
        .unwrap();
    let scope = ranked.resolve_scope(&chip).unwrap();
    let bar = ranked.info[scope.term]
        .iter_mut()
        .find(|info| {
            info.physical_kind == fabric_engine::term_graph::local_graph::PhysicalKind::Crossbar
                && !info.proxy
        })
        .unwrap();
    bar.tier = Some(fabric_engine::term_graph::local_graph::TierRole::Leaf);
    let ranked_path = crate::term_trace::nvlink_switch_path(
        &ranked,
        &stored,
        [&term_port(&nvlink_to), &term_port(&switch_peer)],
        [&nvlink_to, &switch_peer],
    )
    .unwrap();
    assert_eq!(ranked_path.hops.len(), 2);
    assert!(ranked_path.unranked_owner.is_none());
    let disconnected = flat_path(&nvlink_to, &different_chip).unwrap_err();
    assert!(matches!(
        disconnected,
        fabric_analysis::TraceError::NoPath { .. }
    ));
    assert!(held_path(&nvlink_to, &different_chip).is_none());
    let saved_error = cmd_trace(
        &saved,
        &nvlink_to,
        &different_chip,
        &unrelated,
        RoutingPolicy::Any,
        false,
    )
    .unwrap_err();
    assert_eq!(
        saved_error.root_cause().to_string(),
        disconnected.to_string()
    );
    let failed = segments[0][0].clone();
    for (target, cables, expected) in [
        (wrong, Vec::new(), "no path between"),
        (to, vec![failed], "uses a failed cable"),
    ] {
        let dir_error =
            cmd_trace(&saved, &from, &target, &cables, RoutingPolicy::Any, false).unwrap_err();
        let file_error = cmd_trace(
            &saved.join(MODEL_FILE),
            &from,
            &target,
            &cables,
            RoutingPolicy::Any,
            false,
        )
        .unwrap_err();
        assert!(format!("{dir_error:#}").contains(expected), "{dir_error:#}");
        assert_eq!(format!("{file_error:#}"), format!("{dir_error:#}"));
    }
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn saved_closed_domain_probe_matches_graphir_component_weights() {
    use fabric_engine::term_graph::connectivity::KIND_ENDPOINT;
    use fabric_engine::term_graph::local_graph::{rows_with_logical_incidence, LocalGraphs};
    use fabric_engine::term_graph::physical_hops::{scoped_component_weights, Terminal};

    let (staging, input) = crate::term_view_tests::small_2gw_with_halls(2);
    let (_saved_owner, saved) = term_project(&input);
    assert!(seal_of(&saved).graph.is_none());
    std::fs::rename(input.parent().unwrap(), staging.path().join("hidden")).unwrap();
    assert!(!input.exists());
    let (_graph_owner, reference) = query_graph(&saved);
    let labels = fabric_analysis::connectivity::connected_components(
        &reference,
        &fabric_graph::FailureSet::new(),
    );
    let (_, stored) = crate::term_trace::open_graphs_and_model(&saved)
        .unwrap()
        .unwrap();
    let rows = rows_with_logical_incidence(&stored.model, &stored.graph).unwrap();
    let graphs = LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0)).unwrap();
    let row = "DC/multi_floor/floors[0]/level/halls[0]/hall/rows[0]/row";
    let from = format!("{row}/node_racks[0]/rack/computers[0]/unit/n0_0");
    let to = format!("{row}/node_racks[1]/rack/computers[0]/unit/n0_2");
    let wrong = format!("{row}/node_racks[1]/rack/computers[0]/unit/n0_0");
    // The domain weights live at the closed datacenter term. For three
    // individual probes compare that scope's sparse weighted projection to
    // membership and connectivity derived independently from bounded GraphIR.
    let scope = graphs.resolve_scope("DC").unwrap();
    let domains = reference.reachability_scope().unwrap();
    let marks = [&from, &to, &wrong].map(|name| {
        let (path, _, vertex) = graphs.resolve_terminal(name).unwrap();
        Terminal { path, vertex }
    });
    let local = &graphs.terms[scope.term];
    let requested = local
        .weight_runs
        .iter()
        .map(|run| (run.kind, run.domain))
        .chain(
            local
                .weights
                .iter()
                .map(|&(_, kind, domain, _)| (kind, domain)),
        )
        .filter(|&(kind, _)| kind == KIND_ENDPOINT)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(requested.len(), 32);
    assert_eq!(
        scoped_component_weights(&graphs, &[], &marks, &requested),
        None
    );
    let census = scoped_component_weights(&graphs, &scope.path, &marks, &requested)
        .expect("the closed datacenter scope holds all requested endpoint weights");
    assert_eq!(census.classes[0], census.classes[1]);
    assert_ne!(census.classes[0], census.classes[2]);
    for ((name, class), addressed) in [&from, &to, &wrong]
        .into_iter()
        .zip(census.classes)
        .zip(census.addressed_weights)
    {
        let vertex = reference.vertex_by_path(name).unwrap().index();
        let component = labels.iter().find(|part| part.contains(vertex)).unwrap();
        let domain = domains.domain_of(vertex).unwrap();
        let expected = domains
            .domain(domain)
            .unwrap()
            .iter()
            .filter(|&&member| component.contains(member))
            .count() as u128;
        assert_eq!(expected, 144);
        let weights = &census.weights[&class];
        assert_eq!(weights.len(), 1);
        assert_eq!(weights.values().next(), Some(&expected));
        assert_eq!(addressed.len(), 1);
        assert_eq!(addressed.values().next(), Some(&1));
    }
}

#[test]
fn detached_valley_free_board_pads_matches_graphir() {
    let source = design("board-pads");
    let (_archive_dir, archive) = term_project(&source);
    let (_graph_dir, graph) = query_graph(&archive);
    assert_saved_reachability_matches_graphir(&archive, &graph, [(12, 12), (0, 12)]);
}

#[test]
fn detached_declared_valley_free_domain_names_the_unranked_site_tier() {
    for name in ["site-to-die", "site-to-die-fursoy"] {
        let source = design(name);
        let (_archive_dir, archive) = term_project(&source);
        let (_graph_dir, oracle) = query_graph(&archive);
        let Err(routing_err) =
            fabric_analysis::RoutingView::new(&oracle, RoutingPolicy::ValleyFree)
        else {
            panic!("{name}: expected unranked tier error");
        };
        assert!(matches!(
            &routing_err,
            fabric_analysis::RoutingError::UnrankedTier { tier } if tier == "access"
        ));
        let expected =
            anyhow::Error::from(routing_err).context("cannot analyze under valley-free routing");
        let analyze = |p: &Path| -> anyhow::Error {
            cmd_analyze(
                &p.to_path_buf(),
                true,
                false,
                false,
                None,
                RoutingPolicy::ValleyFree,
            )
            .expect_err("a generic switch tier cannot be ranked")
        };
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for input in [&archive, &archive.join(MODEL_FILE)] {
            let actual = analyze(input);
            assert_eq!(format!("{actual:#}"), format!("{expected:#}"));
            assert!(matches!(
                actual.downcast_ref::<fabric_analysis::RoutingError>(),
                Some(fabric_analysis::RoutingError::UnrankedTier { tier }) if tier == "access"
            ));
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
}
