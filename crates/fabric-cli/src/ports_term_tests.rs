//! `ports` and its hints on a sealed term model equal the flat project's, on the minimal copy of
//! every corpus design the term entry builds (RT-ARCH-1033; the staging is RT-ARCH-891's
//! `corpus_checks/minimal.rs`, included here, with the recipes of
//! `tests/verilog/oracles/corpus-minimal.json`). Nothing here expands a full-size design. Every
//! part of every design is compared: the flat model is decoded once per design.
use std::path::PathBuf;

#[path = "../../fabric-verilog/tests/corpus_checks/minimal.rs"]
pub(crate) mod minimal;

use crate::ports::{port_line, term::TermModel, term_hint_of, FlatReader, PartPorts};
use crate::term_graph_tests::term_project;
use std::sync::Arc;

fn derived_oracle(
    term: &std::path::Path,
) -> (
    tempfile::TempDir,
    fabric_graph::FabricGraph,
    fabric_engine::model_store::StoredModel,
) {
    let (stored, _) = crate::term_analyze::load_verified_with_seal(term).unwrap();
    let (dir, graph) = crate::term_query_graph::open(Arc::new(stored.clone())).unwrap();
    (dir, graph, stored)
}

/// The repository root, for the staging helper.
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn lines(held: &PartPorts) -> Vec<String> {
    held.ports.iter().map(port_line).collect()
}

/// The texts a user types for a part that is not found, for every part: its whole path, its last
/// segment, a wrong prefix before it, and (for every fourth part) a middle piece.
fn typed_for(parts: &[String]) -> Vec<String> {
    let mut typed = vec!["zzzz-no-such-part".to_owned()];
    for (at, part) in parts.iter().enumerate() {
        typed.push(part.clone());
        if let Some((_, last)) = part.rsplit_once('/') {
            typed.push(last.to_owned());
            typed.push(format!("wrong/{last}"));
        }
        if at % 4 == 0 && part.len() > 6 && part.is_char_boundary(2) {
            let (start, end) = (2, part.len() - 2);
            if part.is_char_boundary(end) {
                typed.push(part[start..end].to_owned());
            }
        }
    }
    typed.sort();
    typed.dedup();
    typed
}

/// Compare all sealed `info` blocks with the independent flat graph. Returns the sealed report
/// and its read counter.
fn check_info(
    design: &str,
    term: &std::path::Path,
    flat_graph: &fabric_graph::FabricGraph,
) -> crate::info::Served {
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let served = crate::info::served(term).unwrap();
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before,
        "{design}: info expanded the model"
    );
    assert!(served.refused.is_empty(), "{design}: {:?}", served.refused);
    let mut expected = crate::cmd::info_header(
        flat_graph.name(),
        flat_graph.num_vertices() as u64,
        Some(flat_graph.num_edges() as u64),
    );
    // `Vertex kinds`: served from the class and tier flags of tg_vertex, equal to flat's.
    expected.push(String::new());
    expected.push("Vertex kinds:".to_owned());
    expected.extend(crate::cmd::flat_kind_lines(&flat_graph));
    // `Switch tiers`: served and equal to flat's lines (the tier flags of leaf, spine, core
    // and generic roles), never refused.
    expected.push(String::new());
    expected.push("Switch tiers:".to_owned());
    expected.extend(crate::cmd::flat_tier_lines(&flat_graph).unwrap());
    // `Reachability`: the domain count and the compute endpoints, equal to flat's scope.
    let scope = flat_graph.reachability_scope().unwrap();
    let endpoints = flat_graph
        .vertices()
        .filter(|vertex| scope.domain_of(vertex.index()).is_some())
        .count();
    expected.push(String::new());
    expected.push(crate::cmd::reachability_line(
        scope.domain_count() as u64,
        endpoints as u64,
    ));
    expected.push(String::new());
    expected.push("Degree statistics (exact):".to_owned());
    expected.extend(crate::cmd::flat_degree_lines(&flat_graph).unwrap());
    assert_eq!(served.lines, expected, "{design}: info");
    served
}

#[test]
fn ports_on_a_term_model_equal_the_flat_projects_on_every_minimal_copy() {
    // `PORTS_LAW_ONLY=<substring>` narrows the designs while iterating (the whole set runs
    // without it).
    let only = std::env::var("PORTS_LAW_ONLY").unwrap_or_default();
    let mut compared = 0;
    // The designs that repeat run on their minimal copy; these are minimal as they are.
    // The four hyperscale copies share the reader paths and the racks: the richest one stands for
    // them (the gate's time, RT-ARCH-1033).
    let mut designs: Vec<String> = minimal::reduced_designs()
        .into_iter()
        .filter(|design| {
            ![
                "hyperscale-200mw/",
                "hyperscale-200mw-planar/",
                "hyperscale-200mw-structure/",
            ]
            .iter()
            .any(|skipped| design.ends_with(&format!("{skipped}design.v")))
        })
        .collect();
    for small in [
        "lane-shuffle-800g",
        "lane-shuffle-two-stage",
        "striped-row-800g",
    ] {
        designs.push(format!("examples/designs/{small}/design.v"));
    }
    for design in designs {
        if !design.contains(&only) {
            continue;
        }
        let started = std::time::Instant::now();
        let original = root().join(&design);
        let staged =
            minimal::of(&design).map(|recipe| minimal::stage(original.parent().unwrap(), &recipe));
        let source = staged
            .as_ref()
            .map_or(original.clone(), |staged| staged.design.clone());
        let staging_out = tempfile::tempdir().unwrap();
        if crate::snapshot_compiler::build_archive(
            &source,
            staging_out.path(),
            Default::default(),
            false,
        )
        .is_err()
        {
            continue;
        }
        let (_term_root, term) = term_project(&source);
        let (_graph_root, flat_graph, stored) = derived_oracle(&term);
        let oracle = FlatReader::from_stored(&flat_graph, &stored);
        let model = TermModel::open(&term).unwrap();
        let parts = oracle.component_paths();
        assert!(!parts.is_empty(), "{design}");
        // Law 1: `ports` and its hints never expand the stored model.
        let expansions = fabric_engine::model_store::flat_expansions_on_this_thread();
        let compared_from = std::time::Instant::now();
        // Seconds in: term ports, flat ports, term hints, flat hints.
        let mut spent = [std::time::Duration::ZERO; 4];
        for part in &parts {
            let at = std::time::Instant::now();
            let got = model.ports_of(part).unwrap();
            spent[0] += at.elapsed();
            let at = std::time::Instant::now();
            let want = oracle.ports_of(part);
            spent[1] += at.elapsed();
            assert_eq!(lines(&got), lines(&want), "{design}: ports of {part}");
            assert_eq!(got.children, want.children, "{design}: children of {part}");
            assert_eq!(got.listed, want.listed, "{design}: listed {part}");
        }
        // The hints follow the structure: one representative part of each distinct term, and
        // the counter law bounds the work of every hint by the terms, never by the parts.
        let mut seen = std::collections::BTreeSet::new();
        let representatives: Vec<String> = parts
            .iter()
            .filter(|part| model.term_of(part).is_some_and(|term| seen.insert(term)))
            .cloned()
            .collect();
        let terms = seen.len() as u64;
        let typed = typed_for(&representatives);
        for text in &typed {
            let at = std::time::Instant::now();
            let got = term_hint_of(&model, text);
            spent[2] += at.elapsed();
            let at = std::time::Instant::now();
            let want = oracle.candidate_hint(text);
            spent[3] += at.elapsed();
            // (term, state) counts per hint: at most two entry kinds per automaton state, two
            // rankings (the whole text, then its last segment) over the distinct terms.
            let evaluations = model.take_evaluations();
            assert!(
                evaluations <= terms * 2 * (text.len() as u64 + 1) * 2,
                "{design}: {evaluations} counts for one hint over {terms} terms"
            );
            assert_eq!(got, want, "{design}: hint for {text}");
        }
        // RT-ARCH-1034: the served blocks of `info` equal the flat graph's words and numbers.
        let served = check_info(&design, &term, &flat_graph);
        assert!(
            served.rows_read < 2000,
            "{design}: info read {} rows",
            served.rows_read
        );
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            expansions,
            "{design}: ports and info expanded the stored model"
        );
        eprintln!(
            "ports law {design}: {} parts, {} hints, compared in {:?} (term ports/flat ports/term hints/flat hints {:?}; whole design {:?})",
            parts.len(),
            typed.len(),
            compared_from.elapsed(),
            spent,
            started.elapsed()
        );
        compared += 1;
    }
    if only.is_empty() {
        assert!(compared >= 9, "only {compared} designs compared");
    } else {
        assert!(compared >= 1, "no design matches {only}");
    }
}

fn stage_info_corpus_source(design: &str, original: &std::path::Path) -> Option<minimal::Staged> {
    if let Some(recipe) = minimal::of(design) {
        return Some(minimal::stage(original.parent().unwrap(), &recipe));
    }
    if design != "examples/designs/riscv-hall/design.v" {
        return None;
    }
    // Keep the documented two-row developer profile in the independent flat comparison.
    let recipe = minimal::Recipe::from_json(&serde_json::json!({
        "parameters": {"ROWS": 2, "LEAVES": 1, "SPINES": 1, "TRAYS": 1, "BOARDS": 1, "CHIPS": 1}
    }));
    let dir = original.parent().unwrap();
    let staged = minimal::stage(dir, &recipe);
    let relative = "../riscv-datacenter/specifications.json";
    let sibling = staged.design.parent().unwrap().join(relative);
    std::fs::create_dir_all(sibling.parent().unwrap()).unwrap();
    std::fs::copy(dir.join(relative), sibling).unwrap();
    Some(staged)
}

/// RT-ARCH-1034: `info` equals flat on EVERY corpus design that builds as terms and as a flat
/// project (a minimal copy where the design repeats): a block `info` refuses where flat builds is
/// a defect (law 4). The run is a one-off over the whole corpus, so it runs only when
/// `ENGINE_INFO_LAW_ALL` is set.
#[test]
fn info_equals_flat_on_every_corpus_design_that_builds_as_terms() {
    if std::env::var("ENGINE_INFO_LAW_ALL").is_err() {
        return;
    }
    let manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root().join("tests/verilog/oracles/corpus-native-manifest.json"))
            .unwrap(),
    )
    .unwrap();
    let only = std::env::var("ENGINE_INFO_LAW_ONLY").unwrap_or_default();
    let designs: Vec<&str> = manifest["examples"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| value.as_str().unwrap())
        .filter(|design| design.contains(&only))
        .collect();
    assert!(!designs.is_empty(), "no design matches {only}");
    let (mut compared, mut skipped_term) = (0, Vec::new());
    for design in designs {
        let original = root().join(design);
        let staged = stage_info_corpus_source(design, &original);
        let source = staged
            .as_ref()
            .map_or(original.as_path(), |staged| staged.design.as_path());
        let started = std::time::Instant::now();
        let term = tempfile::tempdir().unwrap();
        let seal = match crate::snapshot_compiler::build_archive(
            source,
            term.path(),
            Default::default(),
            false,
        ) {
            Ok(built) => built.seal,
            Err(error) => {
                eprintln!("info law {design}: term source refused: {error:#}");
                skipped_term.push(design);
                continue;
            }
        };
        assert!(
            seal.graph.is_none() && !term.path().join("meta.json").exists(),
            "{design}"
        );
        drop(staged);
        let (_graph_root, flat_graph, _) = derived_oracle(term.path());
        let served = check_info(design, term.path(), &flat_graph);
        eprintln!(
            "info law {design}: ok in {:?}, {} stored rows",
            started.elapsed(),
            served.rows_read
        );
        compared += 1;
    }
    if only.is_empty() {
        assert!(compared > 0, "no corpus designs compared");
    }
    eprintln!("info law: {compared} designs compared; term did not build: {skipped_term:?}");
}

fn assert_source_free_part_ports(input: &std::path::Path, parts: &[&str]) {
    let source = minimal::stage(input.parent().unwrap(), &minimal::Recipe::default());
    let (_term_dir, model) = term_project(&source.design);
    drop(source);
    let (_graph_dir, flat_graph, stored) = derived_oracle(&model);
    let oracle = FlatReader::from_stored(&flat_graph, &stored);
    assert_eq!(crate::term_graph_tests::seal_of(&model).graph, None);
    assert!(!model.join("meta.json").exists());
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let term = TermModel::open(&model).unwrap();
    for path in parts {
        let expected = oracle.ports_of(path);
        assert!(!expected.ports.is_empty(), "{path}");
        let actual = term.ports_of(path).unwrap();
        assert_eq!(lines(&actual), lines(&expected), "{path}");
        assert_eq!(actual.children, expected.children, "{path}");
        assert_eq!(actual.listed, expected.listed, "{path}");
        crate::ports::cmd_ports(&model, path, usize::MAX).unwrap();
    }
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn source_free_board_package_die_and_bridge_ports_match_flat() {
    let input = crate::term_graph_tests::design("site-to-die");
    let part = "SITE/hall/row/racks[0]/rack/nodes[0]/node/board";
    let paths: Vec<_> = ["", "/bridge", "/pkg", "/pkg/die"]
        .iter()
        .map(|suffix| format!("{part}{suffix}"))
        .collect();
    let paths: Vec<_> = paths.iter().map(String::as_str).collect();
    assert_source_free_part_ports(&input, &paths);
}

#[test]
fn saved_ports_admits_an_advertised_term_model_before_opening_a_graph() {
    use crate::term_graph::{MODEL_FILE, SEAL_FILE};
    use fabric_graph::{EdgeSink, GraphBuilder, TopologyMetadata};

    let input = crate::term_graph_tests::design("site-to-die");
    let source = minimal::stage(input.parent().unwrap(), &minimal::Recipe::default());
    let authored = source.design.clone();
    let (_detached_root, detached) = term_project(&authored);
    drop(source);
    assert!(!authored.exists());
    assert!(crate::term_graph_tests::seal_of(&detached).graph.is_none());

    let path = "SITE/hall/row/racks[0]/rack/nodes[0]/node/board";
    let (_graph_dir, graph, stored) = derived_oracle(&detached);
    let expected = FlatReader::from_stored(&graph, &stored).ports_of(path);
    assert_eq!(expected.ports.len(), 17);
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let model = TermModel::open(&detached).unwrap();
    let got = model.ports_of(path).unwrap();
    assert_eq!(lines(&got), lines(&expected));
    assert_eq!(got.children, expected.children);
    assert_eq!(got.listed, expected.listed);
    crate::ports::cmd_ports(&detached, path, usize::MAX).unwrap();
    crate::ports::cmd_ports(&detached.join(MODEL_FILE), path, usize::MAX).unwrap();
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );

    let advertised_root = tempfile::tempdir().unwrap();
    let advertised = advertised_root.path().join("advertised");
    let mut builder = GraphBuilder::new(
        &advertised,
        TopologyMetadata {
            name: "advertised".into(),
            num_vertices: 0,
            estimated_edges: 0,
        },
    )
    .unwrap();
    builder
        .set_typed_identity(
            vec![fabric_graph::HierarchyNodeSpec::new(
                fabric_graph::HierarchyNodeId::from_stable_name("root"),
                None,
                fabric_graph::HierarchyKind::Datacenter,
                0,
                0,
                "root",
            )],
            fabric_graph::ReachabilityScopeContract::Global,
        )
        .unwrap();
    builder.vertices_complete().unwrap();
    builder.finish().unwrap();
    std::fs::create_dir_all(advertised.join("trust")).unwrap();
    std::fs::copy(
        detached.join("trust/authority.json"),
        advertised.join("trust/authority.json"),
    )
    .unwrap();
    std::fs::copy(detached.join(SEAL_FILE), advertised.join(SEAL_FILE)).unwrap();
    assert!(advertised.join(SEAL_FILE).is_file());
    assert!(fabric_graph::FabricGraph::open(&advertised).is_ok());
    for input in [&advertised, &advertised.join(MODEL_FILE)] {
        let error = crate::ports::cmd_ports(input, path, usize::MAX).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("ports input has no sealed term model"),
            "{error:#}"
        );
    }
}

#[test]
fn source_free_composite_switch_chip_ports_match_flat() {
    let input = root().join("tests/fixtures/verilog/composite-switch/design.v");
    assert_source_free_part_ports(&input, &["t", "t/h0", "t/h1"]);
}

#[test]
fn source_free_generated_vertex_owners_are_port_candidates() {
    let input = root().join("examples/designs/xiao-uart-cluster/design.v");
    let source = minimal::stage(input.parent().unwrap(), &minimal::Recipe::default());
    let (_term_dir, model) = term_project(&source.design);
    assert!(crate::term_graph_tests::seal_of(&model).graph.is_none());
    let original = source.design.clone();
    drop(source);
    assert!(!original.exists());

    let (_graph_dir, graph, stored) = derived_oracle(&model);
    let oracle = FlatReader::from_stored(&graph, &stored);
    let model_reader = TermModel::open(&model).unwrap();
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let owner = "carrier/sockets[0]";
    let expected_ports = lines(&oracle.ports_of(owner));
    assert_eq!(
        expected_ports,
        [
            "carrier/sockets[0]/ground_trace#net",
            "carrier/sockets[0]/rx_trace#net",
            "carrier/sockets[0]/tx_trace#net",
        ]
    );
    assert_eq!(
        lines(&model_reader.ports_of(owner).unwrap()),
        expected_ports
    );
    let exact = "bad/sockets[0]";
    let expected_hint = oracle.candidate_hint(exact);
    assert_eq!(expected_hint.lines().nth(2), Some("  carrier/sockets[0]"));
    for typed in [exact, "wrong/sockets", "bad/rx_trace", "absent"] {
        let expected = oracle.candidate_hint(typed);
        assert_eq!(term_hint_of(&model_reader, typed), expected, "{typed}");
        for input in [&model, &model.join(crate::term_graph::MODEL_FILE)] {
            let before = crate::ports::term::MODEL_OPENS.get();
            let error = crate::ports::cmd_ports(input, typed, usize::MAX).unwrap_err();
            assert!(error.to_string().ends_with(&expected), "{error}");
            assert_eq!(
                crate::ports::term::MODEL_OPENS.get() - before,
                1,
                "ports must read the missing part and its suggestions from one verified model"
            );
        }
    }
    assert!(oracle
        .candidate_hint("wrong/sockets")
        .ends_with("  ... and 2 more; type more of the path to narrow them"));
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

/// The external fixtures are read-only copies from esp32_cube under F1_EXTERNAL_ROOT.
#[test]
#[ignore = "requires the pinned esp32_cube scratch fixtures"]
fn source_free_esp32_scratch_ports_match_flat() {
    let only = std::env::var("PORTS_EXTERNAL_ONLY").unwrap_or_default();
    let mut checked = 0;
    for project in ["xiao-v2", "xiao-v1-pico", "nanodc"] {
        if !project.contains(&only) {
            continue;
        }
        let source = minimal::external(project);
        let (_term_dir, model) = term_project(&source.design);
        drop(source);
        assert_eq!(crate::term_graph_tests::seal_of(&model).graph, None);
        let (_graph_dir, flat_graph, stored) = derived_oracle(&model);
        let oracle = FlatReader::from_stored(&flat_graph, &stored);
        let mut parts: std::collections::BTreeSet<_> =
            oracle.component_paths().into_iter().collect();
        parts.extend(flat_graph.vertices().filter_map(|vertex| {
            (vertex.node_type() != fabric_graph::NodeType::CrossbarPort)
                .then(|| vertex.path().rsplit_once('/'))
                .flatten()
                .map(|(part, _)| part.to_owned())
        }));
        assert!(!parts.is_empty(), "{project}");
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let term = TermModel::open(&model).unwrap();
        let mut public_queries = 0;
        for path in &parts {
            let expected = oracle.ports_of(path);
            let actual = term.ports_of(path).unwrap();
            assert_eq!(lines(&actual), lines(&expected), "{project}: {path}");
            assert_eq!(actual.children, expected.children, "{project}: {path}");
            assert_eq!(actual.listed, expected.listed, "{project}: {path}");
            if public_queries < 3 && !expected.ports.is_empty() {
                crate::ports::cmd_ports(&model, path, usize::MAX).unwrap();
                public_queries += 1;
            }
        }
        assert_eq!(public_queries, 3, "{project}");
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
        eprintln!(
            "{project}: compared port records, children and bindings for {} parts",
            parts.len()
        );
        checked += 1;
    }
    assert!(checked > 0, "no installed scratch fixture selected");
}
