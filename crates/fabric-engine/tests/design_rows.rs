#![cfg(feature = "verilog")]
//! RT-ARCH-814 step 7m parts A and C: the design rows of a design too large to expand
//! (`build::design_rows`), worded by the flat functions, against the rows of the flat design:
//! all seven rows on the reduced 2GW (also with a rack rewired and with a longer first spine
//! frame) and the four small 200MW designs, the whole report (`composed_design_report`) on a
//! small leaf and spine design with the mutations that reach each form of a row and 200 random
//! designs, and the full 2GW and the four full 200MW designs by formula.
#[path = "support/hyperscale_closed_form.rs"]
#[allow(dead_code)]
mod closed_form;
#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/mod.rs"]
mod corpus_checks;
#[path = "support/hyperscale_200mw_design_rows.rs"]
mod full_200mw_rows_by_formula;
#[path = "support/hyperscale_2gw_design_rows.rs"]
mod full_2gw_rows_by_formula;
#[path = "support/isolated.rs"]
#[allow(dead_code)]
mod isolated;
#[path = "support/small_fabric.rs"]
mod small_fabric;

use closed_form::Cfg;
use corpus_checks::root;
use fabric_engine::build::{
    composed_bounds,
    constraints::Whole,
    design_rows::{design_rows, partitions_row, DesignRows},
    domains::Domains,
    expand,
    graph_fabric::fabric_components,
    scoped, term_lower, uncomposed, BuildCx,
};
use fabric_engine::model_store::physical;
use fabric_model::{optical::ConstraintMode, FabricDef};
use fabric_validate::CheckResult;
use fabric_verilog::{elaborate::Elaborator, project::Project};
use full_2gw_rows_by_formula::{assert_full_2gw_report, assert_full_2gw_summaries};
use small_fabric::Small;
use std::{collections::BTreeMap, path::Path, time::Duration};

fn flat_report(flat: &FabricDef) -> Result<Vec<CheckResult>, String> {
    let lowered = |fabric: &FabricDef| {
        fabric_verify::generators::build_graph_from_def_with_scope(
            fabric,
            fabric_engine::native_reachability_scope_contract(fabric)
                .map_err(|e| anyhow::anyhow!("scope: {e}"))?,
        )
    };
    let (graph, _dir) = lowered(flat)
        .or_else(|first| {
            if !format!("{first:#}").contains("references unknown parent") {
                return Err(first);
            }
            let mut bare = flat.clone();
            bare.graph_hierarchy.clear();
            lowered(&bare).map_err(|second| {
                anyhow::anyhow!("{first:#}; with the hierarchy cleared: {second:#}")
            })
        })
        .map_err(|e| format!("graph: {e:#}"))?;
    let producer = fabric_model::disclosures::ProducerDisclosures::default();
    let (checks, _) = fabric_verify::design_validation::with_design_validation(
        fabric_verify::design_validation::DesignCheckInputs {
            fabric: flat,
            producer: &producer,
        },
        graph,
        Default::default(),
        |mut report| {
            let total = (report.summary().total as usize).max(1);
            let page = report.page(None, total)?;
            Ok(page.items.into_iter().map(|i| i.check).collect::<Vec<_>>())
        },
    )
    .map_err(|e| format!("design validation: {e:#}"))?;
    Ok(checks)
}

fn flat_rows(flat: &FabricDef) -> Result<BTreeMap<String, CheckResult>, String> {
    Ok(flat_report(flat)?
        .into_iter()
        .map(|c| (c.check_name().to_owned(), c))
        .collect())
}

fn word_rows(rows: &DesignRows) -> Vec<(&'static str, Result<Option<CheckResult>, String>)> {
    use fabric_validate::graph::{
        word_no_bridges, word_no_partitions, word_reachability, word_uniform_degree,
    };
    let ids = fabric_engine::build::design_rows::ROW_IDS;
    vec![
        (
            ids[0],
            rows.full_mesh
                .as_ref()
                .map(|s| Some(word_reachability(s)))
                .map_err(Clone::clone),
        ),
        (
            ids[1],
            rows.fabric_only
                .as_ref()
                .map(|s| Some(word_reachability(s)))
                .map_err(Clone::clone),
        ),
        (
            ids[2],
            rows.partitions
                .as_ref()
                .map(|s| Some(word_no_partitions(s)))
                .map_err(Clone::clone),
        ),
        (
            ids[3],
            rows.bridges
                .as_ref()
                .map(|s| Some(word_no_bridges(s)))
                .map_err(Clone::clone),
        ),
        (
            ids[4],
            rows.degree
                .as_ref()
                .map(|s| Some(word_uniform_degree(s)))
                .map_err(Clone::clone),
        ),
        (
            ids[5],
            rows.cable_reach
                .as_ref()
                .map(|r| {
                    Some(
                        fabric_verify::structure_cable_diagnostics::word_cable_length_feasibility(
                            &fabric_verify::structure_cable_diagnostics::summarize_composed_cable_reach(
                                r,
                            ),
                        ),
                    )
                })
                .map_err(Clone::clone),
        ),
        (
            ids[6],
            rows.placement
                .as_ref()
                .map(fabric_verify::placement_diagnostics::word_rack_placement_coverage)
                .map_err(Clone::clone),
        ),
    ]
}

fn row_differences(flat: Option<&CheckResult>, composed: Option<&CheckResult>) -> Vec<String> {
    let (flat, composed) = match (flat, composed) {
        (None, None) => return Vec::new(),
        (Some(_), None) => {
            return vec!["the graph design has the row, the composed one has none".into()]
        }
        (None, Some(_)) => {
            return vec!["the composed design has the row, the graph one has none".into()]
        }
        (Some(f), Some(c)) => (f, c),
    };
    let mut wrong = Vec::new();
    if flat.passed != composed.passed {
        wrong.push(format!(
            "passed: graph {}, composed {}",
            flat.passed, composed.passed
        ));
    }
    if flat.severity != composed.severity {
        wrong.push(format!(
            "severity: graph {:?}, composed {:?}",
            flat.severity, composed.severity
        ));
    }
    if flat.message != composed.message {
        wrong.push(format!(
            "message:\n  graph    {}\n  composed {}",
            flat.message, composed.message
        ));
    }
    if flat.details != composed.details {
        wrong.push(format!(
            "details:\n  graph    {}\n  composed {}",
            serde_json::to_string(&flat.details).unwrap_or_default(),
            serde_json::to_string(&composed.details).unwrap_or_default()
        ));
    }
    let recommendation =
        |c: &CheckResult| serde_json::to_string(&c.recommendation).unwrap_or_default();
    if recommendation(flat) != recommendation(composed) {
        wrong.push(format!(
            "recommendation: graph {}, composed {}",
            recommendation(flat),
            recommendation(composed)
        ));
    }
    wrong
}

fn archive_source_report(design: &Path) -> Result<physical::compiler::SourceReport, anyhow::Error> {
    let out = tempfile::tempdir().unwrap();
    match physical::build_archive(design, out.path(), Default::default(), false) {
        Ok(built) => Ok(built.checks),
        Err(err) => match err.downcast::<physical::compiler::FailedChecks>() {
            Ok(failed) => Ok(failed.checks),
            Err(other) => Err(other),
        },
    }
}

struct PreparedDesign {
    flat: FabricDef,
    blocks: fabric_verilog::elaborate::BlockDesign,
    registry: fabric_verilog::specification::SpecificationRegistry,
    scoped: fabric_verilog::constraints::Evaluated,
}

impl PreparedDesign {
    fn cx(&self) -> BuildCx<'_> {
        BuildCx::for_compilation(&self.blocks, &self.registry)
            .unwrap()
            .with_scoped(&self.scoped)
    }
}

#[test]
fn repeated_logical_domains_keep_the_independent_packet_bridge_evidence() {
    use std::fs;

    let fixture = root().join("examples/designs/vera-rubin-nvl72");
    let stage = tempfile::tempdir().unwrap();
    for input in [
        "design.v",
        "rack.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        fs::copy(fixture.join(input), stage.path().join(input)).unwrap();
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
    manifest["parameters"]["RACKS"] = 2.into();
    let path = stage.path().join("design.json");
    fs::write(&path, manifest.to_string()).unwrap();

    let independent = build(&path).unwrap();
    let expected = flat_rows(&independent.flat).unwrap();
    let actual = archive_source_report(&path).unwrap();
    for id in ["graph.no_partitions", "graph.no_bridges"] {
        let composed = actual.report.checks().iter().find(|c| c.check_name() == id);
        let differences = row_differences(Some(&expected[id]), composed);
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }
}

#[test]
fn c04_packet_domains_and_physical_nvlink_match_independent_graph_rows() {
    use serde_json::{json, Value};
    use std::fs;

    let repo = root();
    let fixture = repo.join("tests/fixtures/verilog/progression/C04");
    let stage = tempfile::tempdir().unwrap();
    for input in ["design.v", "specifications.json", "constraints.tcl"] {
        fs::copy(fixture.join(input), stage.path().join(input)).unwrap();
    }
    fs::copy(
        repo.join("libraries/topologies/full_bipartite.v"),
        stage.path().join("full_bipartite.v"),
    )
    .unwrap();
    let manifest_at = stage.path().join("design.json");
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
    manifest["sources"][0] = "full_bipartite.v".into();
    fs::write(&manifest_at, manifest.to_string()).unwrap();
    let independent = build(&manifest_at).unwrap();
    let expected = flat_rows(&independent.flat).unwrap();
    let row = serde_json::to_value(&expected["graph.no_partitions"]).unwrap();
    assert_eq!(
        row["details"]["component_sizes"],
        json!([65, 65, 42, 42, 42, 42])
    );
    assert_eq!(row["details"]["cut"]["components"], 4);

    let checks = archive_source_report(&manifest_at).unwrap();
    assert_eq!(checks.instances, 304);
    for id in fabric_engine::build::design_rows::ROW_IDS {
        let actual = checks
            .report
            .checks()
            .iter()
            .find(|check| check.check_name() == id);
        let differences = row_differences(expected.get(id), actual);
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }

    // Swap one actual NIC between the two declarations, keeping both counts.
    let constraints = stage.path().join("constraints.tcl");
    let mut crossed = fs::read_to_string(&constraints).unwrap();
    for domain in 0..2 {
        let target = format!("[get_domains plane{domain}]");
        let original = crossed
            .lines()
            .find(|line| line.ends_with(&target))
            .unwrap()
            .to_owned();
        let mut selectors = Vec::new();
        for rack in 0..2 {
            for node in 0..4 {
                let pin = if (rack, node) == (1, 3) {
                    1 - domain
                } else {
                    domain
                };
                selectors.push(format!(
                    "[get_pins {{DC/HALL/COMPUTE_ROW/COMPUTE_RACK{rack}/node{node}/p[{pin}]}}]"
                ));
            }
        }
        crossed = crossed.replace(
            &original,
            &format!(
                "set_property RT_REACHABILITY_TERMINALS [concat {}] {target}",
                selectors.join(" ")
            ),
        );
    }
    fs::write(&constraints, crossed).unwrap();
    let term_failure = archive_source_report(&manifest_at).unwrap_err();
    assert!(
        format!("{term_failure:#}").contains("node3/nic1 are unreachable"),
        "{term_failure:#}"
    );
}

fn elaborator() -> Elaborator {
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    elaborator
}

fn build(design: &Path) -> Result<PreparedDesign, String> {
    let project = Project::load(design).map_err(|e| format!("load: {e:#}"))?;
    let (registry, _) = fabric_engine::verilog::read_specifications(&project)
        .map_err(|e| format!("specifications: {e:#}"))?;
    let mut blocks = elaborator()
        .elaborate_blocks(&project, &BTreeMap::new())
        .map_err(|e| format!("elaborate_blocks: {e:#}"))?;
    blocks
        .order_term_cells()
        .map_err(|e| format!("order_term_cells: {e:#}"))?;
    let evaluated = scoped::evaluate(&project, &blocks).map_err(|e| format!("scoped: {e:#}"))?;
    let prepared = PreparedDesign {
        flat: FabricDef::new(&blocks.top),
        blocks,
        registry,
        scoped: evaluated,
    };
    let cx = prepared.cx();
    let model = term_lower(&cx).map_err(|e| format!("term_lower: {e:#}"))?;
    let flat = expand::expand_derived(&model, &cx).map_err(|e| format!("expand: {e:#}"))?;
    if let Err(err) =
        composed_bounds::decide(&cx, Some(&model), &prepared.scoped, ConstraintMode::Strict)
    {
        if !uncomposed::is_uncomposed(&err) {
            return Err(format!("bounds: {err:#}"));
        }
        let domains = cx.get::<Domains>(Whole).map_err(|e| format!("{e:#}"))?;
        let claims = domains
            .claims_taking(&cx, &|class| domains.classes[class].count)
            .map_err(|e| format!("{e:#}"))?;
        if let Some((_, failure)) =
            fabric_engine::verilog_hops::flat_hop_failure(&flat, &claims.bounds)
                .map_err(|e| format!("{e:#}"))?
        {
            return Err(failure);
        }
    }
    fabric_engine::build::whole_model_checks::required_domains(&cx, &model)
        .map_err(|e| format!("domains: {e:#}"))?;
    Ok(PreparedDesign { flat, ..prepared })
}

/// Run `body` on the term track of `design` alone (no flat model).
fn with_term_cx<T>(design: &Path, body: impl FnOnce(&BuildCx<'_>) -> T) -> T {
    let project = Project::load(design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut blocks = elaborator()
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    blocks.order_term_cells().unwrap();
    let evaluated = scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::for_compilation(&blocks, &registry)
        .unwrap()
        .with_scoped(&evaluated);
    body(&cx)
}

/// Stage the 2GW fixture with the given dimensions.
fn stage_2gw(cfg: &Cfg) -> tempfile::TempDir {
    stage_2gw_edited(cfg, |_, text| text)
}

/// [`stage_2gw`] with `edit` rewriting the sources.
fn stage_2gw_edited(cfg: &Cfg, edit: impl Fn(&str, String) -> String) -> tempfile::TempDir {
    let source = root().join("tests/fixtures/verilog/hyperscale-2gw");
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        let text = std::fs::read_to_string(source.join(name)).unwrap();
        std::fs::write(dir.path().join(name), edit(name, text)).unwrap();
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({"HALLS":cfg.halls,"FLOORS":cfg.floors,
        "SPINE_HALLS":cfg.spine_halls,"ROWS_PER_HALL":cfg.rows,"RACKS_PER_ROW":cfg.racks,
        "FLOOR_SCOPE":cfg.floor_scope,"SPINE_FACES":cfg.spine_faces});
    manifest["resource_budgets"] = serde_json::json!({
        "constraint_seconds": 1800,
        "constraint_commands": 50000000,
        "constraint_memory_bytes": 34359738368u64
    });
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

fn reduced(halls: usize, floors: usize, spine_halls: usize, rows: usize, racks: usize) -> Cfg {
    Cfg {
        halls,
        floors,
        spine_halls,
        rows,
        racks,
        ..closed_form::FULL
    }
}

/// A 200MW project at small authored dimensions (`verilog_hyperscale_source.rs`: 2 rows of 3 racks,
/// 2 leaf racks, 4 spines, 30 uplinks), its libraries and specifications copied beside it.
fn stage_200mw(project: &str) -> tempfile::TempDir {
    stage_200mw_sized(project, 2, 3)
}

/// [`stage_200mw`] with `rows` rows of `racks` compute racks.
fn stage_200mw_sized(project: &str, rows: usize, racks: usize) -> tempfile::TempDir {
    let original = root().join("examples/designs").join(project);
    let dir = tempfile::tempdir().unwrap();
    for file in ["design.v", "constraints.tcl"] {
        std::fs::copy(original.join(file), dir.path().join(file)).unwrap();
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(original.join("design.json")).unwrap()).unwrap();
    std::fs::create_dir(dir.path().join("lib")).unwrap();
    let mut sources = vec![serde_json::Value::from("design.v")];
    for source in manifest["sources"].as_array().unwrap().iter().skip(1) {
        let path = original.join(source.as_str().unwrap());
        let name = format!(
            "{}_{}",
            path.parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap(),
            path.file_name().unwrap().to_str().unwrap()
        );
        std::fs::copy(&path, dir.path().join("lib").join(&name)).unwrap();
        sources.push(format!("lib/{name}").into());
    }
    manifest["sources"] = sources.into();
    let mut specifications = Vec::new();
    for (index, specification) in manifest["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let name = format!("specifications{index}.json");
        std::fs::copy(
            original.join(specification.as_str().unwrap()),
            dir.path().join(&name),
        )
        .unwrap();
        specifications.push(serde_json::Value::from(name));
    }
    manifest["specifications"] = specifications.into();
    manifest["parameters"] = serde_json::json!({"ROWS": rows, "RACKS": racks, "LEAF_RACKS": if racks * 8 > 60 { 6 } else { 2 },
        "UPLINKS": 30, "SPINES": if racks * 8 > 60 { 16 } else { 4 }});
    std::fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    dir
}

// ---------------------------------------------------------------------------------------------
// The seven rows, on the reduced 2GW and the small 200MW designs

/// The rows of `design`, composed and flat: every row is composed and equal to the flat row.
fn compare_rows(label: &str, design: &Path) -> DesignRows {
    let built = build(design).unwrap_or_else(|e| panic!("{label}: {e}"));
    let cx = built.cx();
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let rows = design_rows(&cx, &model).unwrap();
    let flat = flat_rows(&built.flat).unwrap_or_else(|e| panic!("{label}: {e}"));
    for (id, composed) in word_rows(&rows) {
        let row = match composed {
            Ok(row) => row,
            Err(why) => panic!("{label}: {id} is unsupported: {why}"),
        };
        let differences = row_differences(flat.get(id), row.as_ref());
        assert!(
            differences.is_empty(),
            "{label}: {id}: {}",
            differences.join("; ")
        );
        eprintln!(
            "design_rows {label}: {id} equal ({})",
            if row.is_some() { "row" } else { "no row" }
        );
    }
    rows
}

#[test]
fn direct_and_forwarded_pod_links_give_the_flat_report() {
    use fabric_engine::build::{
        constraints::Whole,
        domains::{Domains, HopBound},
    };
    use fabric_engine::verilog_hops::flat_hop_failure;
    use fabric_model::optical::ConstraintMode;

    let dir = tempfile::tempdir().unwrap();
    let stage = dir.path();
    std::fs::copy(
        root().join("examples/designs/lane-shuffle-two-stage/components.v"),
        stage.join("components.v"),
    )
    .unwrap();
    std::fs::copy(
        root().join("specifications/configured/lane-shuffle-two-stage.json"),
        stage.join("specifications.json"),
    )
    .unwrap();
    std::fs::write(
        stage.join("design.json"),
        r#"{"format":"computwin.design.v1","top":"design","sources":["design.v","components.v"],"specifications":["specifications.json"],"constraints":["constraints.tcl"]}"#,
    )
    .unwrap();
    let constraints = stage.join("constraints.tcl");
    let four_hops = r#"current_block pod {
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS [list {*}[get_pins a/nic] {*}[get_pins b/nic]] [get_domains fabric]
    set_property RT_MAX_HOP_COUNT 4 [get_domains fabric]
    set_property RT_MAX_LATENCY_PS 10000000 [get_domains fabric]
}
"#;
    std::fs::write(&constraints, four_hops).unwrap();
    let design = stage.join("design.v");
    let source = r#"module pod(inout wire [1:0] up);
    ls_computer a(.nic(up[0]));
    ls_computer b(.nic(up[1]));
endmodule
module design;
    wire [1:0] direct, via_leaf;
    wire [7:0] unused_uplinks;
    wire [1:0] down;
    pod short_pod(.up(direct));
    pod long_pod(.up(via_leaf));
    ls_fiber #(.LENGTH_MM(3000)) direct_fiber(.a(direct[0]), .b(direct[1]));
    ls_fiber #(.LENGTH_MM(3000)) leaf_fiber_a(.a(via_leaf[0]), .b(down[0]));
    ls_fiber #(.LENGTH_MM(3000)) leaf_fiber_b(.a(via_leaf[1]), .b(down[1]));
    ls_leaf leaf(.down(down), .up(unused_uplinks));
endmodule
"#;
    std::fs::write(&design, source).unwrap();

    let built = build(&design).expect("the independent flat build accepts both pod placements");
    assert_eq!(built.flat.connections.len(), 3);
    assert!(built
        .flat
        .connections
        .iter()
        .all(|cable| cable.positions == 12));
    assert_eq!(built.flat.required_reachability_domains.len(), 2);
    assert!(whole_report_of("direct and forwarded pods", &built));
    let cx = built.cx();
    let domains = cx.get::<Domains>(Whole).unwrap();
    let claims = domains
        .claims_taking(&cx, &|class| domains.classes[class].count)
        .unwrap();
    assert_eq!(claims.bounds.len(), 2);
    for bound in &claims.bounds {
        let tighter = HopBound {
            max: 3,
            ..bound.clone()
        };
        assert_eq!(
            flat_hop_failure(&built.flat, &[tighter]).unwrap().is_some(),
            bound.scope == "domain:long_pod%3Afabric",
            "{} at three hops",
            bound.scope
        );
    }

    let out = tempfile::tempdir().unwrap();
    physical::build_archive(&design, out.path(), ConstraintMode::Strict, false).unwrap();
    let (_, db) = physical::open_archive(out.path()).unwrap();
    let production = physical::load_primary(&db).unwrap();
    assert!(production.model.terms.contains_key(&production.model.root));

    std::fs::write(
        &constraints,
        r#"current_block pod {
    create_network_domain left
    create_network_domain right
    set_property RT_REACHABILITY_TERMINALS [get_pins a/nic] [get_domains left]
    set_property RT_REACHABILITY_TERMINALS [get_pins b/nic] [get_domains right]
}
"#,
    )
    .unwrap();
    let split = build(&design).expect("the flat graph keeps the direct link across domains");
    assert_eq!(split.flat.connections.len(), 3);
    assert_eq!(split.flat.required_reachability_domains.len(), 4);
    let refusal = fabric_components(&split.cx()).unwrap().unsupported.unwrap();
    assert!(
        refusal.contains("domain:short_pod%3A")
            && refusal
                .ends_with("does not hold a unique pair of terminals at each direct link anchor"),
        "{refusal}"
    );

    let rejected_by_both = |expected: &str| {
        let out = tempfile::tempdir().unwrap();
        let term = physical::build_archive(&design, out.path(), ConstraintMode::Strict, false)
            .err()
            .expect("physical archive build rejects the control");
        let text = format!("{term:#}");
        assert!(text.contains(expected), "expected {expected:?}, got {text}");
    };
    std::fs::write(
        &constraints,
        four_hops.replace("RT_MAX_HOP_COUNT 4", "RT_MAX_HOP_COUNT 3"),
    )
    .unwrap();
    rejected_by_both("hop domain domain:long_pod%3Afabric: path long_pod/a/nic0 -> long_pod/b/nic0 is 4 graph-edge hops, exceeding 3");
    std::fs::write(&constraints, four_hops).unwrap();

    let direct = "    ls_fiber #(.LENGTH_MM(3000)) direct_fiber(.a(direct[0]), .b(direct[1]));\n";
    assert_eq!(source.matches(direct).count(), 1);
    std::fs::write(&design, source.replace(direct, "")).unwrap();
    rejected_by_both("required physical endpoint short_pod/a/nic0 is unconnected");
    let duplicate = direct.replace("direct_fiber", "duplicated_fiber");
    std::fs::write(
        &design,
        source.replace(direct, &format!("{direct}{duplicate}")),
    )
    .unwrap();
    rejected_by_both("cable direct_fiber/a0 requires exactly one physical endpoint, got 2");
}

/// Every authored plane in these designs has one NIC behind a two-port forwarding switch.
/// All report rows, including singleton member names and the exact partition sizes, agree.
#[test]
fn explicit_lane_domains_through_two_port_switches_match_flat() {
    for design in [
        "lane-diversity-800g-1xmpo16",
        "lane-diversity-800g-2xmpo8",
        "lane-diversity-800g-2xmpo8-two-leaf-rows",
        "lane-diversity-800g-8xlc",
    ] {
        compare_rows(
            design,
            &root()
                .join("examples/designs")
                .join(design)
                .join("design.v"),
        );
    }
}

fn stage_composite_switch(chained: bool) -> tempfile::TempDir {
    let source = root().join("tests/fixtures/verilog/composite-switch");
    let dir = tempfile::tempdir().unwrap();
    let design = dir.path().join("design.v");
    let mut verilog = std::fs::read_to_string(source.join("design.v")).unwrap();
    if chained {
        let last_lead = "    lead lead_b(.a(b_end), .b(tray_port[1]));";
        assert!(verilog.contains(last_lead));
        verilog = verilog.replace(
            last_lead,
            "    wire [1:0] next_port;\n    tray next_tray(.port(next_port));\n    lead mid(.a(tray_port[1]), .b(next_port[0]));\n    lead lead_b(.a(b_end), .b(next_port[1]));",
        );
    }
    std::fs::write(design, verilog).unwrap();
    std::fs::copy(source.join("devices.json"), dir.path().join("devices.json")).unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    std::fs::write(
        dir.path().join("constraints.tcl"),
        "create_network_domain fabric\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins a/nic] [get_pins b/nic]] [get_domains fabric]\n",
    )
    .unwrap();
    dir
}

fn stage_computer_forwarding() -> tempfile::TempDir {
    use serde_json::{json, Value};

    let source = stage_composite_switch(false);
    let design = source.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&design).unwrap()).unwrap();
    manifest["constraints"] = json!([]);
    std::fs::write(&design, manifest.to_string()).unwrap();
    let specs = source.path().join("devices.json");
    let mut document: Value = serde_json::from_slice(&std::fs::read(&specs).unwrap()).unwrap();
    for part in document["components"].as_array_mut().unwrap() {
        if part["id"] == "composite.tray.v1" {
            part["kind"] = json!("computer");
            part.as_object_mut().unwrap().remove("switch_tier");
        }
        if part["id"] == "composite.chip.v1" {
            part["forwarding"] = json!("all_ports");
        }
        for mode in part["modes"].as_array_mut().unwrap() {
            if mode["protocol"] == "uart" {
                mode["protocol"] = json!("ethernet");
            }
        }
    }
    std::fs::write(specs, document.to_string()).unwrap();
    source
}

#[test]
fn switch_backbone_declines_an_authored_path_through_a_computer() {
    use fabric_engine::{
        model_store::{StoredModel, ELABORATION_FACT},
        term_graph::{
            connectivity::{Engine, KIND_ENDPOINT},
            local_graph::{rows_for_physical_cuts, LocalGraphs},
            physical_hops::proves_fabric_only_components,
        },
    };
    use serde_json::json;

    let source = stage_computer_forwarding();
    let design = source.path().join("design.json");
    let built = build(&design).unwrap();
    let flat = flat_rows(&built.flat).unwrap();
    assert!(flat["graph.full_mesh_reachability"].passed);
    assert!(!flat["graph.fabric_only_reachability"].passed);

    let cx = built.cx();
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let mut stored = StoredModel::new(model).unwrap();
    stored.bindings = fabric_engine::build::term_build::term_bindings(&cx).unwrap();
    let evidence = &cx.design().evidence;
    stored.producer.insert(
        ELABORATION_FACT.to_owned(),
        json!({
            "profile": evidence.profile,
            "tool_version": evidence.tool_version,
            "constraints_profile": fabric_verilog::tcl_tool::TCL_PROFILE,
        }),
    );
    stored.graph = fabric_engine::term_graph::derive(&stored).unwrap();
    let (mut rows, inferred) = rows_for_physical_cuts(&stored.model, &stored.graph).unwrap();
    assert!(inferred);
    // Express the same inferred contract in its one root placement, with the ordinary saved
    // shape that can admit the switch proof. Each fixture NIC is on a direct child of the root.
    let root = rows
        .iter()
        .position(|row| row.id == i64::from(stored.model.root.0))
        .unwrap();
    let mut members = Vec::new();
    for (cell, &child) in rows[root].cells.iter().enumerate() {
        for domain in &rows.iter().find(|row| row.id == child).unwrap().domains {
            assert!(domain.first.is_empty() && domain.last.is_empty());
            let mut member = domain.clone();
            member.first.push(cell as u32);
            member.last.push(cell as u32);
            members.push(member);
        }
    }
    assert_eq!(members.len(), 4);
    for row in &mut rows {
        row.domains.clear();
    }
    rows[root].domains = members;
    let graph = LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0)).unwrap();
    let mut terms = graph.physical_terms();
    terms[graph.root].ports.clear();
    let physical = Engine::default().summarize(&terms, graph.root, &[]);
    assert_eq!(
        physical
            .closed_by_counts
            .iter()
            .filter_map(|(counts, &copies)| {
                counts.get(&(KIND_ENDPOINT, 0)).map(|&nics| (nics, copies))
            })
            .collect::<Vec<_>>(),
        [(4, 1)]
    );
    assert!(!proves_fabric_only_components(&stored.model, &rows, &physical).unwrap());
}

#[test]
fn an_inferred_composite_failure_preserves_the_host_transit_refusal() {
    let source = stage_computer_forwarding();
    let design = source.path().join("design.v");
    let hdl = std::fs::read_to_string(&design).unwrap();
    let hdl = hdl.replacen("module design;", "module pair;", 1);
    std::fs::write(
        &design,
        hdl + "\nmodule design; pair left(); pair right(); endmodule\n",
    )
    .unwrap();

    let built = build(&design).unwrap();
    let flat = flat_rows(&built.flat).unwrap();
    let full = serde_json::to_value(&flat["graph.full_mesh_reachability"]).unwrap();
    let usable = serde_json::to_value(&flat["graph.fabric_only_reachability"]).unwrap();
    assert_eq!(full["passed"], false);
    assert_eq!(full["details"]["cut"]["components"], 2);
    assert_eq!(usable["passed"], false);
    let same_placement = |row: &serde_json::Value| {
        let scope = |key| row[key].as_str().unwrap().split_once('/').unwrap().0;
        scope("source_path") == scope("unreachable_path")
    };
    assert!(!full["details"]["sample_unreachable"]
        .as_array()
        .unwrap()
        .iter()
        .any(same_placement));
    assert!(usable["details"]["sample_unreachable"]
        .as_array()
        .unwrap()
        .iter()
        .any(same_placement));

    let out = tempfile::tempdir().unwrap();
    let native = physical::build_archive(&design, out.path(), Default::default(), false);
    let error = format!(
        "{:#}",
        native.err().expect("the topology has blocked host transit")
    );
    assert!(error.contains("graph.fabric_only_reachability"), "{error}");
}

#[test]
fn the_composite_switch_bridge_report_equals_flat() {
    for chained in [false, true] {
        let dir = stage_composite_switch(chained);
        let built = build(&dir.path().join("design.v")).unwrap();
        let cx = built.cx();
        let model = fabric_engine::build::term_lower(&cx).unwrap();
        let parts = fabric_engine::build::unit_graph::unit_parts(&cx, &model)
            .unwrap()
            .unwrap();
        let summary = fabric_engine::build::design_rows::bridges_row_of(&cx, &model, &parts)
            .unwrap()
            .unwrap();
        let composed = fabric_validate::graph::word_no_bridges(&summary);
        let flat = flat_rows(&built.flat).unwrap();
        let differences = row_differences(flat.get("graph.no_bridges"), Some(&composed));
        assert!(
            differences.is_empty(),
            "chained={chained}: {}",
            differences.join("; ")
        );
    }
}

#[test]
fn the_composite_switch_partition_report_equals_flat() {
    for chained in [false, true] {
        let dir = stage_composite_switch(chained);
        let built = build(&dir.path().join("design.v")).unwrap();
        let cx = built.cx();
        let model = fabric_engine::build::term_lower(&cx).unwrap();
        let rows = design_rows(&cx, &model).unwrap();
        let composed = fabric_validate::graph::word_no_partitions(&rows.partitions.unwrap());
        let flat = flat_rows(&built.flat).unwrap();
        let differences = row_differences(flat.get("graph.no_partitions"), Some(&composed));
        assert!(
            differences.is_empty(),
            "chained={chained}: {}",
            differences.join("; ")
        );
    }
}

#[test]
fn wiring_rules_on_composite_ports_build_and_reopen_as_terms() {
    use fabric_engine::model_store;
    use std::io::Write;

    for (map, severity, expected_findings, plane) in [
        ("p; d", "warning", 0, false),
        ("p; nd - 1 - d", "warning", 2, false),
        ("p; nd - 1 - d", "error", 2, false),
        ("p; nd - 1 - d", "error", 2, true),
    ] {
        let dir = stage_composite_switch(false);
        let constraints = dir.path().join("constraints.tcl");
        let mut script = std::fs::OpenOptions::new()
            .append(true)
            .open(constraints)
            .unwrap();
        writeln!(
            script,
            "set rule [create_wiring_rule tray_ports]\n\
             set_property RT_WIRING_FROM [get_pins -regexp {{^[ab]/nic$}}] $rule\n\
             set_property RT_WIRING_TO [get_pins -regexp {{^t/port\\[[01]\\]$}}] $rule\n\
             set_property RT_WIRING_PATTERN full_bipartite $rule\n\
             set_property RT_WIRING_MAP {{{map}}} $rule\n\
             set_property RT_WIRING_SEVERITY {severity} $rule"
        )
        .unwrap();
        if plane {
            writeln!(
                script,
                "set plane [create_plane p]\n\
                 set_property RT_PLANE_FROM_DOMAIN [get_domains fabric] $plane\n\
                 set contract [create_contract c]\n\
                 set_property RT_CONTRACT_PLANES [get_planes p] $contract"
            )
            .unwrap();
        }
        let source = dir.path().join("design.v");
        let archive = tempfile::tempdir().unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        if severity == "error" {
            let err = model_store::physical::build_archive(
                &source,
                archive.path(),
                Default::default(),
                false,
            )
            .err()
            .unwrap();
            assert_eq!(model_store::flat_expansions_on_this_thread(), before);
            assert!(format!("{err:#}").contains("wiring_mismatch"), "{err:#}");
            continue;
        }
        let built = model_store::physical::build_archive(
            &source,
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        assert_eq!(
            built.checks.producer.isolation_findings.len(),
            expected_findings
        );
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let reopened = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            reopened.disclosures().unwrap().isolation_findings,
            built.checks.producer.isolation_findings
        );
    }
}

#[test]
fn the_reduced_2gw_rows_equal_the_flat_rows() {
    let dir = stage_2gw(&reduced(2, 2, 2, 2, 2));
    compare_rows("2gw 2x2x2", &dir.path().join("design.v"));
}

/// 2 halls of 8 rows by 10 racks: the flat build is large, so it runs only when
/// `DESIGN_ROWS_LARGE` is set; without it the composed rows alone are checked to be composed.
#[test]
fn the_reduced_2gw_of_two_halls_eight_rows_ten_racks() {
    let dir = stage_2gw(&reduced(2, 2, 2, 8, 10));
    let design = dir.path().join("design.v");
    if std::env::var_os("DESIGN_ROWS_LARGE").is_some() {
        compare_rows("2gw 2x8x10", &design);
        return;
    }
    eprintln!("design_rows: DESIGN_ROWS_LARGE is not set; 2 x 8 x 10 is not built flat here");
    with_term_cx(&design, |cx| {
        let model = fabric_engine::build::term_lower(cx).unwrap();
        let rows = design_rows(cx, &model).unwrap();
        for (id, composed) in word_rows(&rows) {
            composed.unwrap_or_else(|why| panic!("{id} is unsupported: {why}"));
        }
    });
}

#[test]
fn the_small_200mw_designs_have_all_seven_rows() {
    for project in [
        "hyperscale-200mw",
        "hyperscale-200mw-structure",
        "hyperscale-200mw-planar",
        "hyperscale-200mw-planar-structure",
    ] {
        let dir = stage_200mw(project);
        compare_rows(project, &dir.path().join("design.v"));
    }
}

/// One compute rack placement (rack 1 of row 0) gets `BREAK`, a rewiring that keeps every
/// required endpoint connected (the build refuses an unconnected one): 1 swaps the two ASIC
/// ordinals of GPU 0's tray-0 incidences, 2 swaps the trunk connectors of nodes 0 and 4 on trunk 0
/// (both have rear position q mod 4 = 0, so each lane stays on its plane and lands on the other's
/// shuffle module; moving a NIC to another plane is refused by the build's reachability-domain
/// check). Row 0 and that rack become variants.
fn break_one_rack(mode: u32) -> impl Fn(&str, String) -> String {
    move |name: &str, text: String| match name {
        "design.v" => {
            let text = text.replace(
                "module hs_compute_rack #(parameter TRUNK_MM=15000,PARITY=0)(",
                "module hs_compute_rack #(parameter TRUNK_MM=15000,PARITY=0,BREAK=0)(",
            );
            assert!(
                text.contains("PARITY=0,BREAK=0"),
                "rack header edit applied"
            );
            let text = text.replace(
                "hs_incidence link(.a(gpu_ports[g*18+s*2+a]),.b(switch_ports[s*144+(source_compute_slot(g/4)*4+g%4)*2+a]));",
                "hs_incidence link(.a(gpu_ports[g*18+s*2+a]),.b(switch_ports[s*144+(source_compute_slot(g/4)*4+g%4)*2+((BREAK==1 && g==0 && s==0) ? 1-a : a)]));",
            );
            let text = text.replace(
                "assign near[n*4+:4]=nics[n*32+p*4+:4];",
                "assign near[((BREAK==2 && p==0 && (n==0 || n==4)) ? 4-n : n)*4+:4]=nics[n*32+p*4+:4];",
            );
            assert!(text.contains("BREAK==1") && text.contains("BREAK==2"));
            let text = text.replace(
                "module hs_row #(parameter RACKS=10,TRUNK_MM=15000,PATCH_MM=1500,D=RACKS*9/2)",
                "module hs_row #(parameter RACKS=10,TRUNK_MM=15000,PATCH_MM=1500,BREAK_RACK=-1,BREAK=0,D=RACKS*9/2)",
            );
            let text = text.replace(
                "hs_compute_rack #(.TRUNK_MM(TRUNK_MM),.PARITY(r%2)) rack(.far(far));",
                "hs_compute_rack #(.TRUNK_MM(TRUNK_MM),.PARITY(r%2),.BREAK(r==BREAK_RACK ? BREAK : 0)) rack(.far(far));",
            );
            let edited = text.replace(
                "hs_row #(.RACKS(RACKS)) row(.up(leaf_up[rw*32*D*4+:32*D*4]));",
                &format!("hs_row #(.RACKS(RACKS),.BREAK_RACK(rw==0 ? 1 : -1),.BREAK({mode})) row(.up(leaf_up[rw*32*D*4+:32*D*4]));"),
            );
            assert!(edited.contains("BREAK_RACK(rw==0") && edited.contains("BREAK_RACK=-1"));
            edited
        }
        _ => text,
    }
}

/// The first spine rack of every spine hall gets 20 m patch cables from its frames where the
/// others have 15 m: a fork of the rack type inside the spine hall, a real variant of the spine-side
/// blocks while every connection is unchanged, so the composed answers must still equal the flat
/// ones and the cable bridges must be the unbroken build's. A leaf face is whole or absent and an
/// unconnected lane is a dangling end the build refuses, so no leaf can keep fewer than its lanes;
/// and the frames are bound to a specification that enumerates their wiring (a rewired frame is
/// refused), so a longer cable is the variant this proof can state.
fn longer_first_frame(name: &str, text: String) -> String {
    if name != "design.v" {
        return text;
    }
    let edited = text.replace(
        "hs_spine_rack #(.SPINES((SPINES-SPR*x)<SPR ? (SPINES-SPR*x) : SPR),.FACES(FACES),.F(F)) rack(",
        "hs_spine_rack #(.SPINES((SPINES-SPR*x)<SPR ? (SPINES-SPR*x) : SPR),.FACES(FACES),.F(F),.PATCH_MM(x==0 ? 20000 : 15000)) rack(",
    );
    assert!(edited.contains("x==0 ? 20000"), "rack edit applied");
    edited
}

/// One compute rack of one row rewired (the two ASIC ordinals of a GPU, or the trunk connectors
/// of two nodes swapped), on a hall of two rows: the rows are equal to the flat ones. (Replaces the
/// two `composed_answers_equal_flat_under_mutations` runs of the composition proof that rewired a
/// rack, on halls of 2 rows by 2 racks and 2 rows by 10 racks.)
#[test]
fn a_rewired_rack_gives_the_flat_rows() {
    for mode in [1, 2] {
        let dir = stage_2gw_edited(&reduced(1, 1, 1, 2, 2), break_one_rack(mode));
        compare_rows(
            &format!("2gw 1x1x1 2x2 rewired {mode}"),
            &dir.path().join("design.v"),
        );
    }
}

/// The 10-rack halls of the same mutations (the larger flat builds): set `DESIGN_ROWS_LARGE`.
#[test]
fn a_rewired_rack_of_a_row_of_ten_gives_the_flat_rows() {
    if std::env::var_os("DESIGN_ROWS_LARGE").is_none() {
        eprintln!("design_rows: DESIGN_ROWS_LARGE is not set; the 2 x 10 mutations are not run");
        return;
    }
    for mode in [1, 2] {
        let dir = stage_2gw_edited(&reduced(1, 1, 1, 2, 10), break_one_rack(mode));
        compare_rows(
            &format!("2gw 1x1x1 2x10 rewired {mode}"),
            &dir.path().join("design.v"),
        );
    }
}

/// A spine rack with longer patch cables forks the rack type of the spine hall (two row pairs
/// per hall, so that a spine hall holds a rack that differs) and changes no connection: the rows
/// are the flat ones, and equal those of the unchanged design (a cable of another length is no
/// change of connectivity).
#[test]
fn a_longer_first_frame_gives_the_flat_rows() {
    let base_dir = stage_2gw(&reduced(1, 1, 1, 4, 2));
    let base = compare_rows("2gw 1x1x1 4x2", &base_dir.path().join("design.v"));
    let dir = stage_2gw_edited(&reduced(1, 1, 1, 4, 2), longer_first_frame);
    let longer = compare_rows("2gw 1x1x1 4x2 longer frame", &dir.path().join("design.v"));
    assert_eq!(
        longer.bridges.as_ref().unwrap(),
        base.bridges.as_ref().unwrap(),
        "a cable of another length changes no bridge"
    );
}

// ---------------------------------------------------------------------------------------------
// The whole report on a small design with no island

/// The whole report of the composed rows (`design_rows`) against the flat report: the same rows
/// in the same order, field by field. Returns `false` when a row is not composed (the rest are
/// still compared one by one).
fn whole_report(label: &str, design: &Small) -> bool {
    let (_base, dir) = design.stage(&root());
    let built = build(&dir.join("design.v")).unwrap_or_else(|e| panic!("{label}: {e}"));
    whole_report_of(label, &built)
}

fn whole_report_of(label: &str, built: &PreparedDesign) -> bool {
    let cx = built.cx();
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let flat = flat_report(&built.flat).unwrap_or_else(|e| panic!("{label}: {e}"));
    let rows = design_rows(&cx, &model).unwrap();
    // A row that is not composed is named; the rest are compared one by one.
    let unsupported: Vec<_> = rows
        .listed()
        .into_iter()
        .filter(|(_, why)| why.is_some())
        .collect();
    if !unsupported.is_empty() {
        eprintln!("design_rows {label}: not composed: {unsupported:?}");
        for (id, composed) in word_rows(&rows) {
            if let Ok(row) = composed {
                let flat_row = flat.iter().find(|c| c.check_name() == id);
                let differences = row_differences(flat_row, row.as_ref());
                assert!(
                    differences.is_empty(),
                    "{label}: {id}: {}",
                    differences.join("; ")
                );
            }
        }
        return false;
    }
    let summaries = rows.summaries().unwrap();
    let producer = fabric_model::disclosures::ProducerDisclosures::default();
    let mut report =
        fabric_verify::design_validation::composed_design_report(&summaries, &producer).unwrap();
    let total = report.summary().total as usize;
    let composed: Vec<_> = report
        .page(None, total)
        .unwrap()
        .items
        .into_iter()
        .map(|i| i.check)
        .collect();
    let names: Vec<&str> = composed.iter().map(|c| c.check_name()).collect();
    let flat_same: Vec<_> = flat
        .iter()
        .filter(|c| names.contains(&c.check_name()))
        .collect();
    assert_eq!(
        flat_same.iter().map(|c| c.check_name()).collect::<Vec<_>>(),
        names,
        "{label}: the rows and their order"
    );
    for (flat_row, composed_row) in flat_same.iter().zip(&composed) {
        let differences = row_differences(Some(flat_row), Some(composed_row));
        assert!(
            differences.is_empty(),
            "{label}: {}: {}",
            composed_row.check_name(),
            differences.join("; ")
        );
    }
    true
}

#[test]
fn inferred_panel_pairs_retain_the_complete_flat_failure_report() {
    use serde_json::Value;
    use std::fs;

    for switches in [false, true] {
        let label = if switches {
            "switch-backed"
        } else {
            "direct NIC peers"
        };
        let fixture = root().join("tests/fixtures/verilog/panels");
        let stage = tempfile::tempdir().unwrap();
        for file in ["design.v", "devices.json"] {
            fs::copy(fixture.join(file), stage.path().join(file)).unwrap();
        }
        if switches {
            let path = stage.path().join("devices.json");
            let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            let switch_fixture =
                root().join("tests/fixtures/verilog/single-panel-route/devices.json");
            let switch_specs: Value =
                serde_json::from_slice(&fs::read(switch_fixture).unwrap()).unwrap();
            let switch = switch_specs["components"]
                .as_array()
                .unwrap()
                .iter()
                .find(|spec| spec["id"] == "spr.switch.v1")
                .unwrap();
            specs["components"]
                .as_array_mut()
                .unwrap()
                .push(switch.clone());
            fs::write(&path, specs.to_string()).unwrap();
            let path = stage.path().join("design.v");
            let source = fs::read_to_string(&path).unwrap().replace(
                "server right(.uplink(right_ports[i]));",
                "leaf right(.p(right_ports[i]));",
            );
            fs::write(&path, format!("(* blackbox, rt_spec=\"spr.switch.v1\" *) module leaf(inout wire p); endmodule\n{source}")).unwrap();
        }
        let path = stage.path().join("design.json");
        let manifest: Value =
            serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
        fs::write(&path, manifest.to_string()).unwrap();
        let compiled = build(&path).unwrap();
        let expected = flat_rows(&compiled.flat).unwrap();
        assert_eq!(compiled.flat.connections.len(), 3);
        assert!(compiled
            .flat
            .connections
            .iter()
            .all(|route| route.segment_cable_ids.len() == 3));
        for id in [
            "graph.full_mesh_reachability",
            "graph.fabric_only_reachability",
            "graph.no_partitions",
        ] {
            assert!(!expected[id].passed, "{id}");
        }

        let fabric = serde_json::to_value(&expected["graph.fabric_only_reachability"]).unwrap();
        assert_eq!(fabric["details"]["cut"].is_object(), switches, "{label}");

        let checks = archive_source_report(&path).unwrap();
        for id in fabric_engine::build::design_rows::ROW_IDS {
            let actual = checks
                .report
                .checks()
                .iter()
                .find(|check| check.check_name() == id);
            let differences = row_differences(expected.get(id), actual);
            assert!(differences.is_empty(), "{label} {id}: {differences:?}");
        }
    }
}

#[test]
fn disconnected_direct_nics_match_the_complete_flat_failure_report() {
    use std::fmt::Write as _;
    let fixture = root().join("tests/fixtures/verilog/direct");
    for (pairs, reversed) in [(2, false), (6, false), (6, true)] {
        let dir = tempfile::tempdir().unwrap();
        for file in ["design.json", "devices.json"] {
            std::fs::copy(fixture.join(file), dir.path().join(file)).unwrap();
        }
        let original = std::fs::read_to_string(fixture.join("design.v")).unwrap();
        let mut source = original.split_once("module design;").unwrap().0.to_owned();
        writeln!(&mut source, "module design;").unwrap();
        for idx in 0..pairs {
            let pair = if reversed { pairs - 1 - idx } else { idx };
            let peer = pair + pairs;
            writeln!(
                &mut source,
                "wire a{pair}, b{pair}; server host{pair}(.uplink(a{pair})); \
                 server host{peer}(.uplink(b{pair})); fiber link{pair}(.a(a{pair}), .b(b{pair}));"
            )
            .unwrap();
        }
        writeln!(&mut source, "endmodule").unwrap();
        let path = dir.path().join("design.v");
        std::fs::write(&path, source).unwrap();
        let built = build(&path).unwrap();
        let baseline = flat_rows(&built.flat).unwrap();
        assert!(!baseline["graph.full_mesh_reachability"].passed);
        assert!(!baseline["graph.fabric_only_reachability"].passed);
        assert!(whole_report_of(
            &format!("{pairs} disconnected direct pairs, reversed={reversed}"),
            &built
        ));
    }
}

#[test]
fn a_complete_small_design_reports_as_the_flat_design_does() {
    assert!(whole_report("small complete", &Small::complete(4, 2, 2)));
}

/// A leaf with one one-lane uplink: its cable is a bridge that separates its hosts.
#[test]
fn a_leaf_on_a_single_uplink_is_a_losing_bridge() {
    let mut design = Small::complete(4, 2, 2);
    design.up[0][0] = vec![true, false];
    assert!(whole_report("small losing bridge", &design));
}

/// A spine with one cable: a bridge that separates no member.
#[test]
fn a_spine_with_one_cable_is_a_harmless_bridge() {
    let mut design = Small::complete(4, 2, 2);
    design.up[0][1] = vec![true, false];
    assert!(whole_report("small harmless bridge", &design));
}

/// A cable between two planes: the flat row names the short between the domains.
#[test]
fn a_cable_between_two_planes_is_a_short() {
    let mut design = Small::complete(4, 2, 2);
    design.joined = vec![0];
    assert!(whole_report("small short", &design));
}

#[test]
fn multiple_partition_shorts_follow_the_first_physical_vertices() {
    use fabric_analysis::check_summary::PartitionSummary;
    use fabric_validate::{
        domains::DomainDescriptors,
        graph::{summarize_no_partitions, word_no_partitions},
    };

    for (leaves, reverse, tier_grouping, first_domains) in [
        (2, false, false, vec!["s0_0", "s1_0"]),
        (2, true, false, vec!["s1_0", "s0_0"]),
        (3, false, true, vec!["s0_0", "s2_0", "s1_0"]),
    ] {
        let mut design = Small::complete(2 * leaves, leaves, 0);
        design.joined = (0..leaves).collect();
        design.domains = small_fabric::Domains::Singles;
        let (_base, dir) = design.stage(&root());
        let source = dir.join("design.v");
        if reverse {
            let text = std::fs::read_to_string(&source).unwrap();
            // Move the first component's eligible switches later in GraphIR. The cable net
            // identities and all authored domain names and witness positions stay untouched.
            let text = text
                .replace("leaf0_0", "z_leaf0_0")
                .replace("leaf1_0", "z_leaf1_0");
            std::fs::write(&source, text).unwrap();
        }
        if tier_grouping {
            let text = std::fs::read_to_string(&source).unwrap();
            // The first switch establishes the spine tier ahead of leaf. The third
            // component now starts before the second, even though its hub names come later.
            let text = text
                .replace("rt_leaf16 leaf0_0", "rt_spine16 leaf0_0")
                .replace("rt_leaf16 leaf0_2", "rt_spine16 leaf0_2");
            std::fs::write(&source, text).unwrap();
        }
        let built = build(&source).unwrap();
        let (graph, _dir) = fabric_verify::generators::build_graph_from_def_with_scope(
            &built.flat,
            fabric_engine::native_reachability_scope_contract(&built.flat).unwrap(),
        )
        .unwrap();
        let expected =
            summarize_no_partitions(&graph, &DomainDescriptors::from_fabric(&built.flat));
        let PartitionSummary::Shorts { shorts, .. } = &expected else {
            panic!("both independently lowered components must carry a domain short");
        };
        assert_eq!(
            shorts
                .iter()
                .map(|short| short.domains[0].0.as_str())
                .collect::<Vec<_>>(),
            first_domains
        );
        assert_eq!(
            shorts
                .iter()
                .map(|short| short.vertices)
                .collect::<Vec<_>>(),
            vec![38; leaves]
        );
        assert!(!word_no_partitions(&expected).passed);
        let cx = built.cx();
        let model = fabric_engine::build::term_lower(&cx).unwrap();
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let actual = design_rows(&cx, &model).unwrap().partitions.unwrap();
        assert_eq!(actual, expected);
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
}

/// A NIC no cable reaches, in a domain of its own: the alone forms.
#[test]
fn an_uncabled_nic_in_a_domain_of_its_own_is_alone() {
    let mut design = Small::complete(2, 1, 1);
    design.domains = small_fabric::Domains::Singles;
    design.nic[0][1] = false;
    assert!(whole_report("small alone", &design));
}

/// Compare all evidence for an inferred failure, including the members named in each component.
#[test]
fn the_failing_inferred_row_names_the_same_components_and_members_as_graphir() {
    let mut design = Small::complete(4, 2, 2);
    design.domains = small_fabric::Domains::Inferred;
    design.up[0][0] = vec![false; 2];
    let (_base, dir) = design.stage(&root());
    let built = build(&dir.join("design.v")).unwrap();
    let cx = built.cx();
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let rows = design_rows(&cx, &model).unwrap();
    let result = fabric_validate::graph::word_reachability(&rows.full_mesh.unwrap());
    let flat = flat_rows(&built.flat).unwrap();
    let reference = &flat["graph.full_mesh_reachability"];
    assert!(!reference.passed);
    let differences = row_differences(Some(reference), Some(&result));
    assert!(differences.is_empty(), "{}", differences.join("\n"));
}

#[test]
fn random_small_designs_report_as_the_flat_design_does() {
    let seeds: u64 = std::env::var("DESIGN_ROWS_SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(200);
    let (mut whole, mut partial, mut rejected) = (0, 0, 0);
    let mut errors = Vec::new();
    for seed in 0..seeds {
        let design = Small::random(seed);
        let (_base, dir) = design.stage(&root());
        let outcome = std::panic::catch_unwind(|| {
            let built = build(&dir.join("design.v"))?;
            Ok::<_, String>(whole_report_of(&format!("seed {seed}"), &built))
        });
        match outcome {
            Ok(Ok(true)) => whole += 1,
            Ok(Ok(false)) => partial += 1,
            // The production build refuses a declared domain that is not reachable.
            Ok(Err(e)) if e.contains("not a finite hop distance") => rejected += 1,
            Ok(Err(e)) => errors.push(format!("seed {seed} {design:?}: {e}")),
            Err(_) => errors.push(format!("seed {seed} {design:?}: a row differs")),
        }
    }
    eprintln!(
        "design_rows random: {seeds} designs, {whole} whole reports equal, {partial} with a row not composed (the rest equal), {rejected} refused by the flat build"
    );
    assert!(
        errors.is_empty(),
        "{} designs differ:\n{}",
        errors.len(),
        errors.join("\n")
    );
    assert!(
        whole + partial >= 150.min(seeds as usize * 3 / 4),
        "only {} designs were compared",
        whole + partial
    );
}

/// Partly placed designs: the placement row names the first unplaced devices in the flat
/// hierarchy order, each with its rack, and is the flat row word for word (the small
/// `hyperscale-200mw-structure` leaves the compute panels unplaced: fewer than ten of them; the
/// corpus designs below leave 1 of 97, 2 of 12, 20 of 30 and 40 of 44 devices unplaced).
#[test]
fn a_partly_placed_design_gives_the_flat_placement_row() {
    let structure = stage_200mw("hyperscale-200mw-structure");
    let mut designs = vec![(
        "hyperscale-200mw-structure".to_owned(),
        structure.path().join("design.v"),
    )];
    for name in [
        "rack-to-chip",
        "dual-rail-clos",
        "lane-shuffle-two-stage",
        "lane-shuffle-800g",
    ] {
        designs.push((
            name.to_owned(),
            root().join("examples/designs").join(name).join("design.v"),
        ));
    }
    // Twelve racks a row: the first ten unplaced panels show whether a rack list is in decimal
    // text order (racks[1], racks[10], racks[11], racks[2], ...) or in index order.
    let twelve = stage_200mw_sized("hyperscale-200mw-structure", 2, 12);
    designs.push((
        "hyperscale-200mw-structure 2 x 12".to_owned(),
        twelve.path().join("design.v"),
    ));
    for (label, design) in designs {
        let built = build(&design).unwrap_or_else(|e| panic!("{label}: {e}"));
        let cx = built.cx();
        let model = fabric_engine::build::term_lower(&cx).unwrap();
        let rows = design_rows(&cx, &model).unwrap();
        let flat = flat_rows(&built.flat).unwrap();
        let id = "verify.RackPlacementCoverage";
        let composed = rows
            .placement
            .clone()
            .unwrap_or_else(|why| panic!("{label}: {why}"));
        let composed =
            fabric_verify::placement_diagnostics::word_rack_placement_coverage(&composed);
        let differences = row_differences(flat.get(id), composed.as_ref());
        assert!(
            differences.is_empty(),
            "{label}: {}",
            differences.join("; ")
        );
        let flat_row = flat
            .get(id)
            .unwrap_or_else(|| panic!("{label}: partly placed"));
        eprintln!(
            "design_rows {label}: the placement row ({:?}, passed {}) says: {}",
            flat_row.severity, flat_row.passed, flat_row.message
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Full size, by formula

/// Seconds and peak (MiB) of one stage, printed.
fn stage<T>(label: &str, body: impl FnOnce() -> T) -> (T, f64, u64) {
    let started = std::time::Instant::now();
    let value = body();
    let seconds = started.elapsed().as_secs_f64();
    let peak = isolated::peak_rss_mib();
    eprintln!("design_rows {label}: {seconds:.2} s, peak {peak} MiB");
    (value, seconds, peak)
}

/// The full 2GW (192 halls, 12 floors, 4 spine halls, 8 rows, 10 racks) with nothing expanded: the
/// rows by stage, then the whole report. By formula (`closed_form::FULL`): 32 planes, each a
/// domain of `nodes x 8` members... (276,480); both reachability rows pass; the contract
/// components are the 32 fabric components and 15,360 node racks x 18 NVLink switch islands
/// (two per tray module, 9 modules), none without an endpoint or a switch, so the row is a
/// mismatch; no fabric bridge, one attachment bridge per member lane and one shared segment per
/// cable; no non-uniform tier; the cable row is over its budget with two connector ends per cable;
/// no placement row (every top-level device is placed).
fn full_2gw_rows() {
    use fabric_engine::build::design_rows::vertex_sum;
    use fabric_engine::build::graph_bridges::bridge_facts;
    use fabric_engine::build::unit_graph::unit_parts;
    let cfg = closed_form::FULL;
    with_term_cx(
        &root().join("tests/fixtures/verilog/hyperscale-2gw/design.v"),
        |cx| {
            let (model, _, _) = stage("term_lower", || {
                fabric_engine::build::term_lower(cx).unwrap()
            });
            let (fc, _, _) = stage("fabric_components", || fabric_components(cx).unwrap());
            let (parts, _, _) = stage("unit_parts", || {
                unit_parts(cx, &model)
                    .unwrap()
                    .expect("the islands are composed")
            });
            stage("vertex_sum", || {
                vertex_sum(cx, &model, &fc, &parts)
                    .unwrap()
                    .expect("G-sum holds")
            });
            let (partitions, _, _) = stage("partitions_row", || {
                partitions_row(cx, &model, &fc, &parts)
                    .unwrap()
                    .expect("composed")
            });
            let (facts, _, facts_peak) = stage("bridge_facts", || bridge_facts(cx).unwrap());
            assert_eq!(facts.unsupported, None);
            // Everything, the facts cached: the five graph rows, the attachment sample (the one
            // slow stage), the cable and placement rows.
            let (rows, rows_seconds, rows_peak) = stage("design_rows (the facts cached)", || {
                design_rows(cx, &model).unwrap()
            });
            let summaries = rows
                .summaries()
                .unwrap_or_else(|(id, why)| panic!("{id}: {why}"));
            assert_full_2gw_summaries(&summaries);
            assert_eq!(partitions, summaries.partitions);
            let producer = fabric_model::disclosures::ProducerDisclosures::default();
            let report = assert_full_2gw_report(&summaries, &producer);
            eprintln!("design_rows full 2gw report: {:?}", report.summary());
            // The budget of the brief: the rows once the facts exist, 60 s (the attachment sample is
            // most of it); the bound is several times the figure of a loaded machine.
            // RT-ARCH-915: 450 s as the process bound below: its figures (4 x 92.2 s tinkara, 1.6 x 251.1 s
            // epyc) are the process's, because the stage's own seconds are printed only on failure.
            assert!(rows_seconds < 450.0, "the rows took {rows_seconds:.1} s");
            assert!(
                rows_peak - facts_peak < 2048,
                "the rows raised the peak from {facts_peak} to {rows_peak} MiB"
            );
        },
    );
}

#[test]
fn the_full_2gw_has_all_seven_rows_by_formula() {
    let Some(cost) = isolated::run("the_full_2gw_has_all_seven_rows_by_formula", full_2gw_rows)
    else {
        return;
    };
    eprintln!("design_rows full 2gw process: {cost:?}");
    // RT-ARCH-915: 4 x 92.2 s (tinkara, in the suite of cde5ebfd) and 1.6 x 251.1 s (epyc, in the suite
    // of e56d8716) = 402 s, rounded up: the bound holds on the slower node under load.
    assert!(cost.seconds < 450.0, "took {:.1} s", cost.seconds);
    assert!(cost.peak_mib < 4096, "peaked at {} MiB", cost.peak_mib);
}

/// The four full 200MW designs with nothing expanded: 8 rows of 22 compute racks, `NICS`
/// planes. By formula: `NICS` domains of `rows x racks x 8` members (a member is the NIC `p` of
/// a compute tray), both reachability rows pass, every row is composed. The islands per compute
/// rack, from `libraries/devices/hyperscale_200mw.v` (`rt_hs200_compute_rack`): the 8 computers
/// (576 NVLink terminals each) and 8 NVLink switch trays (576 ports each) are joined by 8 x 576
/// incidences, tray terminal `t*72 + v/8` of switch tray `v % 8`, so switch tray `s` is joined to
/// 72 terminals of every computer: it is one island of its own, the 576 tray ports, the 8 x 72
/// computer terminals and the tray's crossbar (577 + 576 = 1,153 vertices), and a compute rack
/// holds 8 of them; the computers' NIC ports are fabric vertices outside every island. So the
/// islands are `rows x racks x 8`, each switching, none with a bridge. The structure original
/// leave the compute panel of every compute rack unplaced (`rows x racks` devices), the other three
/// designs place everything.
fn full_200mw_rows() {
    let (rows_n, racks) = (8usize, 22usize);
    for (project, nics, unplaced) in [
        ("hyperscale-200mw", 2usize, 0usize),
        ("hyperscale-200mw-structure", 2, rows_n * racks),
        ("hyperscale-200mw-planar", 4, 0),
        ("hyperscale-200mw-planar-structure", 4, 0),
    ] {
        let started = std::time::Instant::now();
        with_term_cx(
            &root()
                .join("examples/designs")
                .join(project)
                .join("design.v"),
            |cx| {
                let model = fabric_engine::build::term_lower(cx).unwrap();
                let design = design_rows(cx, &model).unwrap();
                for (id, row) in word_rows(&design) {
                    row.unwrap_or_else(|why| panic!("{project}: {id} is unsupported: {why}"));
                }
                let summaries = design
                    .summaries()
                    .unwrap_or_else(|(id, why)| panic!("{project}: {id}: {why}"));
                full_200mw_rows_by_formula::assert_full_200mw_rows(
                    cx,
                    &model,
                    &summaries,
                    project,
                    (rows_n, racks, nics),
                    unplaced,
                );
            },
        );
        eprintln!(
            "design_rows {project}: {:.1} s",
            started.elapsed().as_secs_f64()
        );
    }
}

#[test]
fn the_full_200mw_designs_have_all_seven_rows_by_formula() {
    let Some(cost) = isolated::run(
        "the_full_200mw_designs_have_all_seven_rows_by_formula",
        full_200mw_rows,
    ) else {
        return;
    };
    eprintln!("design_rows full 200mw process: {cost:?}");
    assert!(cost.seconds < 300.0, "took {:.1} s", cost.seconds);
    assert!(cost.peak_mib < 2048, "peaked at {} MiB", cost.peak_mib);
}

#[test]
fn gb300_8su_partition_cut_uses_the_flat_device_order() {
    const ID: &str = "graph.no_partitions";
    let path = root().join("examples/designs/nvidia-gb300-ai-factory-8su/design.v");
    let built = build(&path).unwrap();
    let cx = built.cx();
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let summary = design_rows(&cx, &model).unwrap().partitions.unwrap();
    let actual = fabric_validate::graph::word_no_partitions(&summary);
    let flat = flat_rows(&built.flat).unwrap();
    let differences = row_differences(flat.get(ID), Some(&actual));
    assert!(differences.is_empty(), "{differences:?}");
}

/// RT-ARCH-967: tiered port degrees agree with flat when domains also name non-fabric terminals.
#[test]
fn port_degrees_match_flat_on_designs_with_non_fabric_domain_members() {
    for design in ["site-to-die", "site-to-die-fursoy", "board-pads"] {
        let path = root().join(format!("examples/designs/{design}/design.v"));
        let built = build(&path).unwrap_or_else(|error| panic!("{design}: {error}"));
        let cx = built.cx();
        let model = fabric_engine::build::term_lower(&cx).unwrap();
        let rows = design_rows(&cx, &model).unwrap();
        let degree = rows
            .degree
            .unwrap_or_else(|why| panic!("{design}: degree: {why}"));
        let actual = fabric_validate::graph::word_uniform_degree(&degree);
        let flat = flat_rows(&built.flat).unwrap();
        assert_eq!(
            serde_json::to_value(actual).unwrap(),
            serde_json::to_value(&flat["graph.uniform_degree"]).unwrap(),
            "{design}: graph.uniform_degree must match flat"
        );
    }
}

/// RT-ARCH-967: the term track assesses cable reach between located racks on both examples.
#[test]
fn located_cable_reach_matches_flat_on_site_to_die() {
    const ID: &str = "verify.CableLengthFeasibility";
    for design in ["site-to-die", "site-to-die-fursoy"] {
        let path = root().join(format!("examples/designs/{design}/design.v"));
        let built = build(&path).unwrap_or_else(|error| panic!("{design}: {error}"));
        let cx = built.cx();
        let model = fabric_engine::build::term_lower(&cx).unwrap();
        let rows = design_rows(&cx, &model).unwrap();
        let (_, actual) = word_rows(&rows)
            .into_iter()
            .find(|(id, _)| *id == ID)
            .unwrap();
        let actual = actual
            .unwrap_or_else(|why| panic!("{design}: {why}"))
            .unwrap();
        let flat = flat_rows(&built.flat).unwrap();
        assert_eq!(
            serde_json::to_value(actual).unwrap(),
            serde_json::to_value(&flat[ID]).unwrap(),
            "{design}: {ID} must match flat"
        );
    }
}

/// RT-ARCH-967: stored domain members carry real face pins even outside the device's fabric ports.
#[test]
fn stored_site_to_die_domain_members_have_face_pins() {
    use fabric_engine::model_store::StoredModel;
    for design in ["site-to-die", "site-to-die-fursoy"] {
        let path = root().join(format!("examples/designs/{design}/design.v"));
        let built = build(&path).unwrap_or_else(|error| panic!("{design}: {error}"));
        let cx = built.cx();
        let model = fabric_engine::build::term_lower(&cx).unwrap();
        let mut stored = StoredModel::new(model).unwrap();
        stored.bindings = fabric_engine::build::term_build::term_bindings(&cx).unwrap();
        let graph = fabric_engine::term_graph::derive(&stored).unwrap();
        let domains = graph.rows("tg_domain");
        assert!(!domains.is_empty(), "{design} declares terminal domains");
        for row in domains {
            use fabric_engine::term_graph::Val;
            assert!(
                matches!((&row[7], &row[8]), (Val::Int(first), Val::Int(last))
                    if u32::try_from(*first).is_ok() && u32::try_from(*last).is_ok()),
                "{design}: domain member has no pin: {row:?}"
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// verify.CableLengthFeasibility with strand assemblies (RT-ARCH-1025, V1 law 4)

const REACH: &str = "verify.CableLengthFeasibility";

/// The cable reach row of `design`, composed and flat, equal: counts, first cable and words.
fn compare_reach_row(label: &str, design: &Path) {
    let built = build(design).unwrap_or_else(|e| panic!("{label}: {e}"));
    let cx = built.cx();
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let rows = design_rows(&cx, &model).unwrap();
    let flat = flat_rows(&built.flat).unwrap_or_else(|e| panic!("{label}: {e}"));
    let (_, composed) = word_rows(&rows)
        .into_iter()
        .find(|(id, _)| *id == REACH)
        .expect("the reach row");
    let row = composed.unwrap_or_else(|why| panic!("{label}: {REACH} is unsupported: {why}"));
    let differences = row_differences(flat.get(REACH), row.as_ref());
    assert!(
        differences.is_empty(),
        "{label}: {}",
        differences.join("; ")
    );
    let words = flat
        .get(REACH)
        .map(|r| r.message.clone())
        .unwrap_or_default();
    eprintln!("reach {label}: equal: {words}");
}

/// The cable-harness fixture twice (two harnesses of one type, four legs each connected), one
/// reachability domain per harness; `harnesses` copies of the pair.
fn breakouts(pairs: usize) -> tempfile::TempDir {
    use serde_json::{json, Value};
    let dir = tempfile::tempdir().unwrap();
    let source = root().join("tests/fixtures/verilog/cable-harness");
    std::fs::copy(source.join("devices.json"), dir.path().join("devices.json")).unwrap();
    let mut hdl = String::from(
        "(* blackbox, rt_spec = \"fixture.harness_leaf.v1\" *)\nmodule harness_leaf(inout wire [3:0] f0); endmodule\n\
         (* blackbox, rt_spec = \"fixture.server100.v1\" *)\nmodule server100(inout wire uplink); endmodule\n\
         (* blackbox, rt_spec = \"fixture.mpo8_lc4.v1\" *)\nmodule mpo8_lc4(inout wire [3:0] a, inout wire [3:0] b); endmodule\n\
         module design;\n",
    );
    let mut tcl = String::new();
    for k in 0..pairs * 2 {
        hdl += &format!(
            "    wire [3:0] face{k}, host{k};\n    harness_leaf leaf{k}(.f0(face{k}));\n    mpo8_lc4 harness{k}(.a(face{k}), .b(host{k}));\n"
        );
        for i in 0..4 {
            hdl += &format!("    server100 s{k}_{i}(.uplink(host{k}[{i}]));\n");
        }
        tcl += &format!(
            "set p{k} {{}}\nforeach s {{s{k}_0 s{k}_1 s{k}_2 s{k}_3}} {{\n    lappend p{k} {{*}}[get_pins $s/uplink]\n}}\ncreate_network_domain fabric{k}\nset_property RT_REACHABILITY_TERMINALS $p{k} [get_domains fabric{k}]\n"
        );
    }
    hdl += "endmodule\n";
    std::fs::write(dir.path().join("design.v"), hdl).unwrap();
    std::fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    std::fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    dir
}

#[test]
fn the_harness_designs_give_the_flat_cable_reach_row() {
    for design in ["designer-shuffle", "dual-rail-clos", "striped-planes"] {
        let path = root().join(format!("examples/designs/{design}/design.v"));
        compare_reach_row(design, &path);
    }
}

#[test]
fn strand_assemblies_alone_give_the_flat_cable_reach_row_at_two_sizes() {
    for pairs in [1, 3] {
        let dir = breakouts(pairs);
        compare_reach_row(
            &format!("{} harnesses", pairs * 2),
            &dir.path().join("design.v"),
        );
    }
}

#[test]
fn two_breakouts_of_one_harness_type_equal_the_flat_configurations() {
    use fabric_engine::{model_store, term_graph::Val, verilog_constraints::ConfiguredCable};
    use fabric_model::normalized::{RowKey, Table, TermKey};

    let source = breakouts(1);
    let design = source.path().join("design.v");
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&design, archive.path(), Default::default(), false)
        .unwrap();
    source.close().unwrap();
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let stored = model_store::physical::load_for_graph(&db).unwrap();
    let model = &stored.model;
    assert_eq!(
        model.cells[&model.root][0].child,
        model.cells[&model.root][1].child
    );

    // Both harness cells are at the root and share one single-mode harness definition.
    let mut configured = BTreeMap::new();
    for cell in &model.cells[&model.root] {
        let Some(stock) = model.rows.get(&RowKey {
            term: cell.child,
            table: Table::CableTypes,
            key: String::new(),
        }) else {
            continue;
        };
        if stock["harness"]["legs"]
            .as_array()
            .is_none_or(|legs| legs.len() != 4)
        {
            continue;
        }
        let spec_id = cell.specification.as_ref().unwrap();
        let spec = &stored.bindings.specifications[spec_id];
        let (mode, rate_bps) = if let Some(op_raw) = stored.graph.term_fact(
            i64::from(cell.child.0),
            model_store::physical::OPERATING_MODE,
        ) {
            let op: serde_json::Value = serde_json::from_str(op_raw).unwrap();
            let m = op["mode"]
                .as_str()
                .or_else(|| op.as_str())
                .unwrap()
                .to_owned();
            let r = op
                .get("rate_bps")
                .and_then(serde_json::Value::as_u64)
                .or_else(|| {
                    spec["modes"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .find(|x| x["id"].as_str() == Some(m.as_str()))
                        .and_then(|x| {
                            x["rate_bps"]
                                .as_u64()
                                .or_else(|| x["rate_bps"]["literal"].as_u64())
                        })
                });
            (m, r)
        } else {
            let modes = spec["modes"].as_array().expect("cable modes array");
            assert_eq!(modes.len(), 1, "single-mode harness uses its sole mode");
            (
                modes[0]["id"].as_str().unwrap().to_owned(),
                modes[0]["rate_bps"]
                    .as_u64()
                    .or_else(|| modes[0]["rate_bps"]["literal"].as_u64()),
            )
        };
        let length_nm = stock["length_nm"].as_u64();
        assert!(model.rows.contains_key(&RowKey {
            term: model.root,
            table: Table::Cables,
            key: cell.name.clone(),
        }));
        assert!(
            configured
                .insert(
                    cell.name.clone(),
                    ConfiguredCable {
                        mode,
                        rate_bps,
                        length_nm,
                    },
                )
                .is_none(),
            "a harness must be configured once"
        );
    }
    assert_eq!(
        configured.keys().map(String::as_str).collect::<Vec<_>>(),
        ["harness0", "harness1"]
    );
    let classes = fabric_engine::term_graph::link_configurations(&stored).unwrap();
    let harness_cables: u128 = classes
        .iter()
        .filter(|c| {
            configured
                .values()
                .any(|cfg| cfg.mode == c.mode && cfg.rate_bps == c.rate_bps)
        })
        .map(|c| c.cables)
        .sum();
    assert!(
        harness_cables >= 2,
        "expected >= 2 configured harness cables: {classes:?}"
    );
}

#[test]
fn stored_internal_topology_gives_the_flat_site_to_die_partitions() {
    use fabric_engine::model_store::{self, StoredModel};
    use fabric_engine::term_graph::{
        connectivity::{KIND_ENDPOINT, KIND_SWITCH, KIND_VERTEX},
        local_graph::{rows_from_model, LocalGraphs},
    };

    for design in ["site-to-die", "site-to-die-fursoy"] {
        let path = root().join(format!("examples/designs/{design}/design.v"));
        let built = build(&path).unwrap();
        let cx = built.cx();
        let mut stored = StoredModel::new(fabric_engine::build::term_lower(&cx).unwrap()).unwrap();
        stored.bindings = fabric_engine::build::term_build::term_bindings(&cx).unwrap();
        stored.graph = fabric_engine::term_graph::derive(&stored).unwrap();
        fabric_engine::term_graph::folds::add_fold_tables(&cx, &stored.model, &mut stored.graph)
            .unwrap();
        let rows = rows_from_model(&stored.model, &stored.graph).unwrap();
        let graph = LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0)).unwrap();
        let summary = graph.physical_components();
        let mut sizes: BTreeMap<u128, u128> = BTreeMap::new();
        let mut domain_components: BTreeMap<u32, u128> = BTreeMap::new();
        let mut idle = 0;
        for (counts, n) in summary.closed_by_counts {
            let has_contract = counts
                .keys()
                .any(|(kind, _)| *kind == KIND_ENDPOINT || *kind == KIND_SWITCH);
            if has_contract {
                *sizes
                    .entry(counts.get(&(KIND_VERTEX, 0)).copied().unwrap_or(0))
                    .or_default() += n;
            } else {
                if counts.contains_key(&(KIND_VERTEX, 0)) {
                    idle += n;
                }
            }
            for ((kind, domain), _) in counts {
                if kind == KIND_ENDPOINT {
                    *domain_components.entry(domain).or_default() += n;
                }
            }
        }
        let flat = flat_rows(&built.flat).unwrap();
        let composed = design_rows(&cx, &stored.model).unwrap();
        for (id, row) in word_rows(&composed).into_iter().filter(|(id, _)| {
            matches!(
                *id,
                "graph.no_partitions"
                    | "graph.full_mesh_reachability"
                    | "graph.fabric_only_reachability"
            )
        }) {
            let actual = row
                .unwrap_or_else(|why| panic!("{design}: {id}: {why}"))
                .unwrap();
            assert_eq!(
                serde_json::to_value(actual).unwrap(),
                serde_json::to_value(&flat[id]).unwrap(),
                "{design}: {id}"
            );
        }
        let flat = serde_json::to_value(&flat["graph.no_partitions"]).unwrap();
        let exact = flat["details"]["component_sizes"]
            .as_array()
            .unwrap()
            .iter()
            .fold(BTreeMap::<u128, u128>::new(), |mut sizes, n| {
                *sizes.entry(u128::from(n.as_u64().unwrap())).or_default() += 1;
                sizes
            });
        assert_eq!(sizes, exact, "{design}: physical component sizes; domain components {domain_components:?}, idle {idle}");
        assert_eq!(
            domain_components.values().copied().collect::<Vec<_>>(),
            vec![1, 1, 1],
            "{design}"
        );
        assert_eq!(
            idle,
            flat["details"]["components_without_endpoints_or_switches"]
                .as_u64()
                .unwrap() as u128,
            "{design}"
        );
    }
}

/// A switch-only component has no bearing on the connected NICs' fabric route.
#[test]
fn inferred_fabric_reachability_ignores_repeated_isolated_switches() {
    let stage = tempfile::tempdir().unwrap();
    let relative = "examples/designs/rack-to-chip";
    let dir = stage.path().join(relative);
    std::fs::create_dir_all(&dir).unwrap();
    for name in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(root().join(name), stage.path().join(name)).unwrap();
    }
    let source = root().join(relative);
    let verilog = std::fs::read_to_string(source.join("design.v")).unwrap();
    let constraints = std::fs::read_to_string(source.join("constraints.tcl")).unwrap();
    std::fs::write(
        dir.join("constraints.tcl"),
        constraints.replace("$i < 8", "$i < 2"),
    )
    .unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({"SERVER_COUNT":2, "GPU_SERVER_COUNT":0});
    std::fs::write(dir.join("design.json"), manifest.to_string()).unwrap();
    let design = dir.join("design.v");
    for spares in [1, 2] {
        std::fs::write(
            &design,
            verilog.replace(
                "endmodule",
                &format!(
                    "genvar j; generate for (j=0;j<{spares};j=j+1) begin: extras
                        wire [31:0] ports;
                        rt_spine32 spare(.p(ports));
                     end endgenerate
                     endmodule"
                ),
            ),
        )
        .unwrap();
        let built = build(&design).unwrap();
        let cx = built.cx();
        let model = fabric_engine::build::term_lower(&cx).unwrap();
        let before = fabric_engine::build::expand::placement_listings();
        let rows = design_rows(&cx, &model).unwrap();
        assert_eq!(before, fabric_engine::build::expand::placement_listings());
        let flat = flat_rows(&built.flat).unwrap();
        let sizes = flat["graph.no_partitions"].details.as_ref().unwrap()["component_sizes"]
            .as_array()
            .unwrap();
        assert_eq!(sizes.len(), 1 + spares);
        for row in [rows.full_mesh, rows.fabric_only] {
            let row = fabric_validate::graph::word_reachability(
                &row.unwrap_or_else(|why| panic!("{spares} spare switches: {why}")),
            );
            let differences = row_differences(flat.get(row.check_name()), Some(&row));
            assert!(differences.is_empty(), "{differences:?}");
        }
    }
}

/// An uncabled server is its own inferred domain beside the connected fabric.
#[test]
fn inferred_singleton_checks_match_flat() {
    let stage = tempfile::tempdir().unwrap();
    let design = stage.path().join("examples/designs/minimal-leaf-spine");
    std::fs::create_dir_all(&design).unwrap();
    for relative in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(root().join(relative), stage.path().join(relative)).unwrap();
    }
    let source = root().join("examples/designs/minimal-leaf-spine");
    for name in ["design.json", "constraints.tcl"] {
        std::fs::copy(source.join(name), design.join(name)).unwrap();
    }
    let source = std::fs::read_to_string(source.join("design.v")).unwrap();
    let design = design.join("design.v");
    for (label, spares) in [
        ("inferred singleton", "rt_server spare(.uplink());"),
        (
            "inferred singleton sample",
            "genvar j;
             for (j=0; j<4; j=j+1) begin : extra
                 rt_server spare(.uplink());
             end",
        ),
    ] {
        std::fs::write(
            &design,
            source.replace("endmodule", &format!("{spares}\nendmodule")),
        )
        .unwrap();
        compare_rows(label, &design);
    }
}

/// Two-port switches, mapped panels, and breakout harnesses all lie on these eight NIC paths.
#[test]
fn the_physical_graph_proves_the_inferred_shuffle_fabric() {
    let path = root().join("examples/designs/designer-shuffle/design.v");
    let built = build(&path).unwrap();
    let cx = built.cx();
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let before = fabric_engine::build::expand::placement_listings();
    let rows = design_rows(&cx, &model).unwrap();
    let expected = flat_rows(&built.flat).unwrap();
    for row in [
        fabric_validate::graph::word_reachability(&rows.full_mesh.unwrap()),
        fabric_validate::graph::word_reachability(&rows.fabric_only.unwrap()),
        fabric_validate::graph::word_no_partitions(&rows.partitions.unwrap()),
    ] {
        let value = serde_json::to_value(row).unwrap();
        assert_eq!(
            value,
            serde_json::to_value(&expected[value["check_name"].as_str().unwrap()]).unwrap()
        );
    }
    assert_eq!(before, fabric_engine::build::expand::placement_listings());
}

#[test]
fn serial_shuffle_panel_fabric_checks_match_flat() {
    let built =
        build(&root().join("tests/fixtures/verilog/serial-shuffle-panels/design.v")).unwrap();
    let cx = built.cx();
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let before = fabric_engine::build::expand::placement_listings();
    let rows = design_rows(&cx, &model).unwrap();
    let expected = flat_rows(&built.flat).unwrap();
    for (id, row) in [
        (
            "graph.full_mesh_reachability",
            rows.full_mesh
                .map(|row| fabric_validate::graph::word_reachability(&row)),
        ),
        (
            "graph.fabric_only_reachability",
            rows.fabric_only
                .map(|row| fabric_validate::graph::word_reachability(&row)),
        ),
        (
            "graph.no_partitions",
            rows.partitions
                .map(|row| fabric_validate::graph::word_no_partitions(&row)),
        ),
    ] {
        let row = row.unwrap_or_else(|reason| panic!("{id}: {reason}; flat={:?}", expected[id]));
        assert_eq!(
            serde_json::to_value(row).unwrap(),
            serde_json::to_value(&expected[id]).unwrap()
        );
    }
    assert_eq!(before, fabric_engine::build::expand::placement_listings());
}

fn copied_designer_shuffle() -> (tempfile::TempDir, std::path::PathBuf) {
    let copy = tempfile::tempdir().unwrap();
    let design_dir = std::path::Path::new("examples/designs/designer-shuffle");
    let original = root().join(design_dir);
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(original.join("design.json")).unwrap()).unwrap();
    let lock: serde_json::Value =
        serde_json::from_slice(&std::fs::read(original.join("generation.lock.json")).unwrap())
            .unwrap();
    let mut files = vec![
        design_dir.join("design.json"),
        design_dir.join("generation.lock.json"),
    ];
    for group in ["sources", "specifications"] {
        files.extend(
            manifest[group]
                .as_array()
                .unwrap()
                .iter()
                .map(|name| design_dir.join(name.as_str().unwrap())),
        );
    }
    files.push(lock["generator"]["path"].as_str().unwrap().into());
    files.extend(
        lock["inputs"]
            .as_object()
            .unwrap()
            .keys()
            .map(std::path::PathBuf::from),
    );
    for file in files {
        let dest = copy.path().join(&file);
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        std::fs::copy(root().join(file), dest).unwrap();
    }
    let path = copy.path().join(design_dir).join("design.v");
    (copy, path)
}

#[test]
fn complete_repeated_shuffle_racks_match_the_global_graph_report() {
    let (_copy, source) = copied_designer_shuffle();
    let text = std::fs::read_to_string(&source).unwrap();
    let edited = text.replace(
        "shuffle_rack rack();",
        "shuffle_rack rack();
  shuffle_rack island();",
    );
    assert_ne!(edited, text);
    std::fs::write(&source, edited).unwrap();

    let compiled = build(&source).unwrap();
    let expected = flat_rows(&compiled.flat).unwrap();
    let reach = serde_json::to_value(&expected["graph.full_mesh_reachability"]).unwrap();
    assert_eq!(reach["details"]["unreachable_count"], 64);
    assert_eq!(reach["details"]["affected_compute_vertices"], 16);
    let partitions = &expected["graph.no_partitions"];
    assert!(!partitions.passed && partitions.message.contains("2 connected components"));
    assert!(!expected["graph.fabric_only_reachability"].passed);

    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let checks = archive_source_report(&source).unwrap();
    assert_eq!(checks.instances, 80);
    for id in fabric_engine::build::design_rows::ROW_IDS {
        let row = checks
            .report
            .checks()
            .iter()
            .find(|check| check.check_name() == id);
        let differences = row_differences(expected.get(id), row);
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}

#[test]
fn repeated_shuffle_with_an_internal_split_cannot_use_the_closed_component_proof() {
    let (_copy, source) = copied_designer_shuffle();
    let original = std::fs::read_to_string(&source).unwrap();
    let separated = original
        .replace(
            "endmodule\n\nmodule design;",
            r#"  wire a, b;
  designer_shuffle_server isolated_a(.uplink(a));
  designer_shuffle_server isolated_b(.uplink(b));
  designer_shuffle_patch isolated_pair(.a(a), .b(b));
endmodule

module design;"#,
        )
        .replace(
            "shuffle_rack rack();",
            "shuffle_rack rack();\n  shuffle_rack island();",
        );
    assert!(separated.contains("isolated_pair") && separated.contains("shuffle_rack island"));
    std::fs::write(&source, separated).unwrap();
    let compiled = build(&source).unwrap();
    let expected = flat_rows(&compiled.flat).unwrap();
    let reach = serde_json::to_value(&expected["graph.full_mesh_reachability"]).unwrap();
    assert_eq!(reach["details"]["unreachable_count"], 132);
    let partitions = &expected["graph.no_partitions"];
    assert!(!partitions.passed && partitions.message.contains("4 connected components"));

    match archive_source_report(&source) {
        Ok(checks) => {
            for id in fabric_engine::build::design_rows::ROW_IDS
                .into_iter()
                .take(3)
            {
                let row = checks
                    .report
                    .checks()
                    .iter()
                    .find(|check| check.check_name() == id);
                let differences = row_differences(expected.get(id), row);
                assert!(differences.is_empty(), "{id}: {differences:?}");
            }
        }
        Err(error) => {
            assert!(fabric_engine::build::uncomposed::is_uncomposed(&error));
            assert!(
                format!("{error:#}").contains("designer_shuffle_edge"),
                "{error:#}"
            );
        }
    }
}

/// Two NICs cabled only to one another split the global contract while every port stays wired.
#[test]
fn an_isolated_shuffle_pair_cannot_pass_the_connected_fabric_proof() {
    let (_copy, path) = copied_designer_shuffle();
    let text = std::fs::read_to_string(&path).unwrap();
    let edited = text.replace(
        "shuffle_rack rack();",
        r#"shuffle_rack rack();
        wire a, b;
        designer_shuffle_server isolated_a(.uplink(a));
        designer_shuffle_server isolated_b(.uplink(b));
        designer_shuffle_patch isolated_pair(.a(a), .b(b));"#,
    );
    assert_ne!(edited, text);
    std::fs::write(&path, edited).unwrap();
    let built = build(&path).unwrap();
    let cx = built.cx();
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let rows = design_rows(&cx, &model).unwrap();
    let flat = flat_rows(&built.flat).unwrap();
    for (id, row) in word_rows(&rows).into_iter().take(3) {
        assert!(
            !flat[id].passed,
            "{id}: the flat oracle must detect the isolated pair"
        );
        if let Ok(Some(report)) = row {
            assert_eq!(
                serde_json::to_value(report).unwrap(),
                serde_json::to_value(&flat[id]).unwrap(),
                "{id}"
            );
        }
    }
}

/// A board with declared electrical nets has no network NICs to assess.
#[test]
fn fabric_only_matches_flat_on_board_pads() {
    let path = root().join("examples/designs/board-pads/design.v");
    let built = build(&path).unwrap();
    let cx = built.cx();
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let composed = design_rows(&cx, &model).unwrap().fabric_only.unwrap();
    let flat = flat_rows(&built.flat).unwrap();
    assert_eq!(
        serde_json::to_value(fabric_validate::graph::word_reachability(&composed)).unwrap(),
        serde_json::to_value(&flat["graph.fabric_only_reachability"]).unwrap()
    );
}

/// Replace the first lead with an internal UART conductor in a tray that owns both devices.
fn stage_composite_mixed_attachment() -> tempfile::TempDir {
    let dir = stage_composite_switch(false);
    let path = dir.path().join("devices.json");
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let copy = |id| {
        components
            .iter()
            .find(|part| part["id"] == id)
            .unwrap()
            .clone()
    };
    let mut host = copy("composite.host.v1");
    let mut controller = host.clone();
    let mut conductor = copy("composite.link.v1");
    conductor["id"] = "mixed.uart-link.v1".into();
    conductor["internal_link"]["protocol"] = "uart".into();
    conductor["modes"][0]["protocol"] = "uart".into();
    conductor["modes"][0]["rate_bps"]["literal"] = 5_000_000.into();
    controller["id"] = "mixed.controller.v1".into();
    controller["kind"] = "nic_controller".into();
    controller["facts"] = serde_json::json!({});
    let terminal = controller["terminals"][0].as_object_mut().unwrap();
    terminal.remove("logical_index");
    terminal.remove("topology_direction");
    host["id"] = "mixed.host.v1".into();
    host["terminals"][0]["export"] =
        serde_json::json!({"instance":["controller"],"interface":"nic","bit":0});
    components.extend([
        host,
        controller,
        conductor,
        serde_json::json!({
            "id":"mixed.carrier.v1","revision":"1","kind":"tray",
            "source":{"title":"Illustrative device tray","reference":"fixture","revision":"1"},
            "interfaces":{},"terminals":[],"modes":[],"facts":{}
        }),
    ]);
    std::fs::write(path, specs.to_string()).unwrap();
    let path = dir.path().join("design.v");
    let design = std::fs::read_to_string(&path).unwrap();
    let carrier = design
        .replace(
            "module design;",
            "(* blackbox, rt_spec = \"mixed.uart-link.v1\" *)
             module uart_link(inout wire a, b); endmodule
             (* blackbox, rt_spec = \"mixed.controller.v1\" *)
             module nic_controller(inout wire nic); endmodule
             (* rt_spec = \"mixed.host.v1\" *)
             module carrier_host(inout wire nic); nic_controller controller(.nic(nic)); endmodule
             (* rt_spec = \"mixed.carrier.v1\" *)
             module carrier;",
        )
        .replace("    host a(", "    carrier_host a(")
        .replace("    lead lead_a(", "    uart_link lead_a(");
    std::fs::write(path, carrier + "\nmodule design; carrier bd(); endmodule\n").unwrap();
    std::fs::write(
        dir.path().join("constraints.tcl"),
        "current_block carrier {\ncreate_network_domain fabric\n\
         set_property RT_REACHABILITY_TERMINALS \
         [list {*}[get_pins a/nic] {*}[get_pins b/nic]] [get_domains fabric]\n}\n",
    )
    .unwrap();
    dir
}

#[test]
fn a_nic_joined_internally_to_a_composite_chip_uses_physical_cuts() {
    let dir = stage_composite_mixed_attachment();
    let path = dir.path().join("design.v");
    let flat = flat_rows(&build(&path).unwrap().flat).unwrap();
    let expansions = fabric_engine::model_store::flat_expansions_on_this_thread();
    let archive = tempfile::tempdir().unwrap();
    let built = fabric_engine::model_store::physical::build_archive(
        &path,
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let stored = fabric_engine::model_store::physical::load_for_graph(&db).unwrap();
    assert!(!stored.graph.certificate_digest().is_empty());
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        expansions
    );
    for name in [
        "graph.fabric_only_reachability",
        "graph.no_partitions",
        "graph.no_bridges",
    ] {
        let actual = built
            .checks
            .report
            .checks()
            .iter()
            .find(|c| c.check_name() == name);
        let differences = row_differences(flat.get(name), actual);
        assert!(differences.is_empty(), "{name}: {}", differences.join("; "));
    }
}

#[test]
fn stored_physical_cut_units_match_flat_bridge_samples() {
    use fabric_engine::term_graph::{folds, physical_cuts};
    const SAMPLE: usize = fabric_analysis::check_summary::BRIDGE_SAMPLE;
    for design in ["board-pads", "site-to-die", "site-to-die-fursoy"] {
        let path = root().join(format!("examples/designs/{design}/design.v"));
        let built = build(&path).unwrap();
        let cx = built.cx();
        let model = fabric_engine::build::term_lower(&cx).unwrap();
        let graph = folds::physical_graph(&cx, &model).unwrap();
        let physical = physical_cuts::bridge_facts(&graph, SAMPLE, &[]).unwrap();
        let composed = design_rows(&cx, &model)
            .unwrap()
            .bridges
            .unwrap_or_else(|why| panic!("{design}: graph.no_bridges: {why}"));
        let actual =
            serde_json::to_value(fabric_validate::graph::word_no_bridges(&composed)).unwrap();
        let flat = flat_rows(&built.flat).unwrap();
        let flat = serde_json::to_value(&flat["graph.no_bridges"]).unwrap();
        assert_eq!(actual, flat, "{design}: complete composed bridge check");
        let labels = |sample: &[physical_cuts::Bridge]| {
            sample
                .iter()
                .map(|bridge| bridge.label())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            serde_json::json!(physical.fabric as u64),
            flat["details"]["fabric_cable_bridges"],
            "{design}"
        );
        assert_eq!(
            serde_json::json!(physical.attachment as u64),
            flat["details"]["endpoint_attachment_cable_bridges"],
            "{design}"
        );
        assert_eq!(
            serde_json::json!(physical.losing as u64),
            flat["details"]["fabric_cable_bridges_losing_required_pairs"],
            "{design}"
        );
        assert_eq!(
            serde_json::json!(labels(&physical.fabric_sample)),
            flat["details"]["sample_fabric_bridges"],
            "{design}"
        );
        assert_eq!(
            serde_json::json!(labels(&physical.attachment_sample)),
            flat["details"]["sample_attachment_bridges"],
            "{design}"
        );
        assert_eq!(
            serde_json::json!(physical
                .fabric_sample
                .iter()
                .map(|bridge| bridge.pairs() as u64)
                .collect::<Vec<_>>()),
            flat["details"]["sample_fabric_bridge_lost_required_pairs"],
            "{design}"
        );
    }
}

#[test]
fn stored_parallel_mapped_cables_are_cut_as_physical_units() {
    use fabric_engine::term_graph::{folds, physical_cuts};
    const SAMPLE: usize = fabric_analysis::check_summary::BRIDGE_SAMPLE;
    for relative in [
        "tests/fixtures/verilog/binary-cable-shuffle/design.v",
        "examples/designs/binary-cable-shuffle/design.v",
        "examples/designs/designer-shuffle/design.v",
    ] {
        let path = root().join(relative);
        let built = build(&path).unwrap();
        let cx = built.cx();
        let model = fabric_engine::build::term_lower(&cx).unwrap();
        let graph = folds::physical_graph(&cx, &model).unwrap();
        let facts = physical_cuts::bridge_facts(&graph, SAMPLE, &[])
            .unwrap_or_else(|| panic!("{relative}: physical cut units could not be composed"));
        let flat = flat_rows(&built.flat).unwrap();
        let flat = serde_json::to_value(&flat["graph.no_bridges"]).unwrap();
        let composed = design_rows(&cx, &model)
            .unwrap()
            .bridges
            .unwrap_or_else(|why| panic!("{relative}: {why}"));
        let result = fabric_validate::graph::word_no_bridges(&composed);
        assert_eq!(serde_json::to_value(result).unwrap(), flat, "{relative}");
        assert_eq!(
            serde_json::json!(facts.fabric as u64),
            flat["details"]["fabric_cable_bridges"],
            "{relative}"
        );
        assert_eq!(
            serde_json::json!(facts.shared_segments as u64),
            flat["details"]["shared_risk_segments"],
            "{relative}"
        );
        assert_eq!(
            serde_json::json!(facts
                .fabric_sample
                .iter()
                .map(|bridge| bridge.label())
                .collect::<Vec<_>>()),
            flat["details"]["sample_fabric_bridges"],
            "{relative}"
        );
    }
}

#[test]
fn a_finite_hop_bound_crosses_the_internal_nic_to_chip_attachment() {
    let dir = stage_composite_mixed_attachment();
    let design = dir.path().join("design.v");
    let constraints = dir.path().join("constraints.tcl");
    let base = std::fs::read_to_string(&constraints).unwrap();
    let scope = base.trim_end().strip_suffix('}').unwrap();
    let bound = |max| {
        std::fs::write(
            &constraints,
            format!("{scope}set_property RT_MAX_HOP_COUNT {max} [get_domains fabric]\n}}\n"),
        )
        .unwrap();
    };
    bound(13);
    let out = tempfile::tempdir().unwrap();
    physical::build_archive(&design, out.path(), Default::default(), false)
        .unwrap_or_else(|error| panic!("{error:#}"));

    bound(12);
    let out_12 = tempfile::tempdir().unwrap();
    let term = physical::build_archive(&design, out_12.path(), Default::default(), false)
        .err()
        .expect("term rejects a 13-hop path under a 12-hop bound");
    assert!(
        format!("{term:#}").contains("13 graph-edge hops, exceeding 12"),
        "{term:#}"
    );

    let disconnected = std::fs::read_to_string(&design)
        .unwrap()
        .replace("    uart_link lead_a(.a(a_end), .b(tray_port[0]));\n", "");
    std::fs::write(&design, disconnected).unwrap();
    bound(u32::MAX);
    let out_disc = tempfile::tempdir().unwrap();
    let term = physical::build_archive(&design, out_disc.path(), Default::default(), false)
        .err()
        .expect("an unlimited term bound still demands a path");
    assert!(
        format!("{term:#}").contains("required terminals bd/a/nic -> bd/b/nic are unreachable"),
        "{term:#}"
    );
}

#[test]
fn site_recovery_terminals_inside_chains_obey_finite_hop_bounds() {
    let source = root().join("examples/designs/site-to-die");
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "design.v",
        "design.json",
        "connectors.json",
        "site-and-network.json",
        "package.json",
        "power.json",
        "recovery.json",
        "rtl/st_core.v",
        "vendor/st-package-pins.csv",
    ] {
        let output = dir.path().join(name);
        std::fs::create_dir_all(output.parent().unwrap()).unwrap();
        std::fs::copy(source.join(name), output).unwrap();
    }
    let constraints = dir.path().join("constraints.tcl");
    let original = std::fs::read_to_string(source.join("constraints.tcl")).unwrap();
    let recovery = "set_property RT_REACHABILITY_TERMINALS $usb [get_domains recovery]";
    assert!(original.contains(recovery));
    let bound = |max| {
        let edited =
            format!("{recovery}\nset_property RT_MAX_HOP_COUNT {max} [get_domains recovery]");
        std::fs::write(&constraints, original.replace(recovery, &edited)).unwrap();
    };
    let design = dir.path().join("design.v");
    let check_term_hops = || {
        with_term_cx(&design, |cx| {
            let model = fabric_engine::build::term_lower(cx).unwrap();
            let before = fabric_engine::build::expand::placement_listings();
            let result = fabric_engine::build::hop_bound::first_failure(cx, Some(&model)).unwrap();
            assert_eq!(fabric_engine::build::expand::placement_listings(), before);
            result
        })
    };
    bound(100);
    assert!(check_term_hops().is_none());
    let out_ok = tempfile::tempdir().unwrap();
    physical::build_archive(&design, out_ok.path(), Default::default(), false).unwrap();

    bound(1);
    let term = check_term_hops().expect("the term check rejects the one-hop cap");
    assert!(
        term.words.contains("graph-edge hops, exceeding 1"),
        "{}",
        term.words
    );
    let out_bad = tempfile::tempdir().unwrap();
    let archive_err = physical::build_archive(&design, out_bad.path(), Default::default(), false)
        .err()
        .expect("archive build rejects the one-hop cap");
    assert!(
        format!("{archive_err:#}").ends_with(&term.words),
        "{archive_err:#} vs {}",
        term.words
    );
}

/// The pinned external NanoDC copy brings an independently authored USB management
/// domain alongside two fabric planes.
#[test]
#[ignore = "requires the pinned NanoDC scratch fixture"]
fn nanodc_mixed_media_reachability_matches_flat() {
    let staged = corpus_checks::minimal::external("nanodc");
    let built = build(&staged.design).unwrap();
    let cx = built.cx();
    let model = fabric_engine::build::term_lower(&cx).unwrap();
    let rows = design_rows(&cx, &model).unwrap();
    let expected = flat_rows(&built.flat).unwrap();
    for (id, actual) in word_rows(&rows).into_iter().filter(|(id, _)| {
        matches!(
            *id,
            "graph.full_mesh_reachability" | "graph.fabric_only_reachability"
        )
    }) {
        let expected = expected.get(id).unwrap();
        assert!(expected.passed, "{id}: {expected:?}");
        assert!(
            expected.message.contains("management_usb: 3 NICs"),
            "{id}: {expected:?}"
        );
        assert!(
            expected.message.contains("plane_a: 16 NICs"),
            "{id}: {expected:?}"
        );
        assert!(
            expected.message.contains("plane_b: 16 NICs"),
            "{id}: {expected:?}"
        );
        let actual = actual.unwrap_or_else(|why| panic!("{id}: {why}"));
        let differences = row_differences(Some(expected), actual.as_ref());
        assert!(differences.is_empty(), "{id}: {differences:?}");
    }
    let out_ok = tempfile::tempdir().unwrap();
    physical::build_archive(&staged.design, out_ok.path(), Default::default(), false).unwrap();

    // A real break in the management assembly must still reject the required pair.
    let source = std::fs::read_to_string(&staged.design).unwrap();
    let lead = "nd_usb_trace link_257(.a(sc1_io[80]),.b(hub1_io[2]));";
    assert_eq!(source.matches(lead).count(), 1);
    std::fs::write(&staged.design, source.replace(lead, "")).unwrap();
    let out_bad = tempfile::tempdir().unwrap();
    let term_error =
        match physical::build_archive(&staged.design, out_bad.path(), Default::default(), false) {
            Ok(_) => panic!("the physical archive producer accepted the disconnected USB lead"),
            Err(error) => format!("{error:#}"),
        };
    assert!(term_error.contains("domain:management_usb"), "{term_error}");
    assert!(term_error.contains("cube/sc0/bmc/usb"), "{term_error}");
    assert!(term_error.contains("cube/sc1/bmc/usb"), "{term_error}");
    assert!(term_error.contains("unreachable"), "{term_error}");
}

#[test]
fn one_inferred_nic_through_two_panels_matches_the_flat_report() {
    let fixture = root().join("tests/fixtures/verilog/single-panel-route/design.v");
    let built = build(&fixture).unwrap();
    let [route] = built.flat.connections.as_slice() else {
        panic!("expected the single physical route");
    };
    assert_eq!(route.src_path, "DST/leaf/p0");
    assert_eq!(route.dst_path, "SRC/node/nic0");
    assert_eq!(route.segment_cable_ids, ["DST/patch", "trunk", "SRC/patch"]);
    let components = fabric_components(&built.cx()).unwrap();
    assert_eq!(components.unsupported, None);
    assert_eq!(components.component_sizes(), [1]);
    assert_eq!(components.links, 1);
    assert!(components
        .components
        .iter()
        .all(|component| component.hubs == 0));
    assert!(whole_report_of(
        "one inferred NIC through two panels",
        &built
    ));
}

#[test]
fn direct_links_on_separate_ports_of_the_same_device_stay_disconnected() {
    let fixture = root().join("tests/fixtures/verilog/direct");
    let dir = tempfile::tempdir().unwrap();
    let read = |name: &str| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(fixture.join(name)).unwrap()).unwrap()
    };
    let mut manifest = read("design.json");
    manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    let mut specs = read("devices.json");
    let server = &mut specs["components"][0];
    let mut secondary = server["interfaces"]["uplink"].clone();
    secondary["binding"]["terminals"] = serde_json::json!(["nic1"]);
    server["interfaces"]["secondary"] = secondary;
    let mut nic = server["terminals"][0].clone();
    nic["id"] = serde_json::json!("nic1");
    nic["logical_index"] = serde_json::json!(1);
    server["terminals"].as_array_mut().unwrap().push(nic);
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    let source = r#"(* blackbox, rt_spec="example.server.v1" *)
module server(inout wire uplink, secondary); endmodule
(* blackbox, rt_spec="example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module design;
    wire a, b, c, d;
    server left(.uplink(a), .secondary(b));
    server right(.uplink(c), .secondary(d));
    fiber first(.a(a), .b(c));
    fiber second(.a(b), .b(d));
endmodule"#;
    let design = dir.path().join("design.v");
    std::fs::write(&design, source).unwrap();
    let constraints = r#"
create_network_domain first_pair
set_property RT_REACHABILITY_TERMINALS [concat [get_pins left/uplink] [get_pins right/uplink]] [get_domains first_pair]
create_network_domain second_pair
set_property RT_REACHABILITY_TERMINALS [concat [get_pins left/secondary] [get_pins right/secondary]] [get_domains second_pair]
"#;
    let tcl = dir.path().join("constraints.tcl");
    std::fs::write(&tcl, constraints).unwrap();
    let built = build(&design).expect("the flat compiler accepts both isolated direct pairs");
    assert_eq!(built.flat.connections.len(), 2);
    let components = fabric_components(&built.cx()).unwrap();
    assert_eq!(components.unsupported, None);
    assert_eq!(components.component_sizes(), [2, 2]);
    assert!(whole_report_of(
        "two direct pairs on the same owners",
        &built
    ));

    // Swap only the declared far terminals. The two domain lists still have two
    // members each, but neither describes a connected pair of physical terminals.
    let crossed = constraints
        .replace("right/uplink", "swap")
        .replace("right/secondary", "right/uplink")
        .replace("swap", "right/secondary");
    std::fs::write(&tcl, crossed).unwrap();
    let archive_error = format!(
        "{:#}",
        archive_source_report(&design)
            .err()
            .expect("archive rejects the crossed declaration")
    );
    assert!(
        archive_error.contains("required terminals left/nic0 -> right/nic1 are unreachable"),
        "{archive_error}"
    );
    let flat_error = build(&design)
        .err()
        .expect("composed bounds reject the crossed declaration");
    assert!(
        flat_error.contains("required terminals left/nic0 -> right/nic1 are unreachable"),
        "{flat_error}"
    );
    let why = with_term_cx(&design, |cx| fabric_components(cx).unwrap().unsupported)
        .expect("the direct-pair proof must refuse the crossed declaration");
    assert!(
        why.contains("does not identify a distinct direct terminal pair"),
        "{why}"
    );

    // The inferred domain merges both pairs at one bookkeeping site. Without
    // a claim grouping those terminals, the site cannot witness one component.
    std::fs::write(&tcl, "").unwrap();
    let built = build(&design).unwrap();
    assert!(!flat_rows(&built.flat).unwrap()["graph.full_mesh_reachability"].passed);
    let why = fabric_components(&built.cx()).unwrap().unsupported.unwrap();
    assert!(
        why.contains("domain inferred does not hold a unique pair of terminals"),
        "{why}"
    );
}

fn staged_routed_islands(copies: u32) -> tempfile::TempDir {
    use std::fs;

    let stage = tempfile::tempdir().unwrap();
    let stock = root().join("examples/designs/lane-shuffle-800g");
    for name in ["components.v", "design.v", "constraints.tcl"] {
        fs::copy(stock.join(name), stage.path().join(name)).unwrap();
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(stock.join("design.json")).unwrap()).unwrap();
    let specs = manifest["specifications"][0].as_str().unwrap();
    fs::copy(stock.join(specs), stage.path().join("parts.json")).unwrap();
    manifest["specifications"] = serde_json::json!(["parts.json"]);
    fs::write(stage.path().join("design.json"), manifest.to_string()).unwrap();
    let source = stage.path().join("design.v");
    let hdl = fs::read_to_string(&source).unwrap();
    let hdl = hdl.replace(
        "ls8_plane plane();",
        &format!(
            "genvar p;\n    for (p = 0; p < {copies}; p = p + 1) begin : planes\n        ls8_plane plane();\n    end"
        ),
    );
    fs::write(source, hdl).unwrap();
    stage
}

#[test]
fn repeated_routed_island_reports_do_not_list_domain_placements() {
    use fabric_engine::{build::domains::legacy_claims_built, model_store};

    isolated::run(
        "repeated_routed_island_reports_do_not_list_domain_placements",
        || {
            for copies in [2, 4] {
                let source = staged_routed_islands(copies);
                let manifest = source.path().join("design.json");
                let independent = build(&manifest).unwrap();
                assert_eq!(
                    independent.flat.required_reachability_domains.len(),
                    copies as usize
                );
                let expected = flat_rows(&independent.flat).unwrap();

                let before = legacy_claims_built();
                let archive = tempfile::tempdir().unwrap();
                let built = model_store::physical::build_archive(
                    &manifest,
                    archive.path(),
                    Default::default(),
                    false,
                )
                .unwrap();
                let listed = legacy_claims_built() - before;
                for id in fabric_engine::build::design_rows::ROW_IDS {
                    let actual = built
                        .checks
                        .report
                        .checks()
                        .iter()
                        .find(|check| check.check_name() == id);
                    let discrepancies = row_differences(expected.get(id), actual);
                    assert!(discrepancies.is_empty(), "{id}: {discrepancies:?}");
                }
                eprintln!("ROUTED-ISLANDS placements={copies} claim_listings={listed}");
                assert_eq!(
                    listed, 0,
                    "the complete producer must use the held domain class"
                );
                let again = tempfile::tempdir().unwrap();
                model_store::physical::rebuild_matching(
                    &manifest,
                    again.path(),
                    Default::default(),
                    &built.seal,
                )
                .unwrap();
                let original = std::fs::read(archive.path().join(model_store::MODEL_FILE)).unwrap();
                assert_eq!(
                    std::fs::read(again.path().join(model_store::MODEL_FILE)).unwrap(),
                    original
                );
                assert_eq!(legacy_claims_built(), before, "source replay listed claims");
                source.close().unwrap();
                let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
                use fabric_engine::build::domains::{domain_members_page, domain_summaries};
                let model = model_store::physical::load_primary(&db).unwrap().model;
                let classes = domain_summaries(&model, &model).unwrap();
                assert_eq!(classes.len(), 1);
                assert_eq!(classes[0].count, u128::from(copies));
                assert_eq!(classes[0].members, 16);
                for (instance, members) in independent
                    .flat
                    .required_reachability_domains
                    .values()
                    .enumerate()
                {
                    assert_eq!(
                        &domain_members_page(&model, &model, 0, instance as u128, 0, 32).unwrap(),
                        members,
                    );
                }
                assert_eq!(
                    legacy_claims_built(),
                    before,
                    "detached replay listed claims"
                );
                assert_eq!(
                    std::fs::read(archive.path().join(model_store::MODEL_FILE)).unwrap(),
                    original
                );
            }
        },
    );
}

#[test]
fn repeated_routed_islands_retain_the_first_crossed_domain_member() {
    use std::fs;

    let source = staged_routed_islands(2);
    let design = source.path().join("design.v");
    let text = fs::read_to_string(&design).unwrap();
    let crossed = text
        .replace(
            "module ls8_plane;",
            "module ls8_plane(inout wire remote_host, remote_leaf);",
        )
        .replace(
            "ls8_fiber #(.LENGTH_MM(3000)) fiber(.a(nic),.b(down[d]));",
            r#"if (l == 0 && d == 0) begin : crossed
                    ls8_fiber #(.LENGTH_MM(3000)) fiber(.a(nic),.b(remote_host));
                    assign down[d] = remote_leaf;
                end else begin : local_wire
                    ls8_fiber #(.LENGTH_MM(3000)) fiber(.a(nic),.b(down[d]));
                end"#,
        )
        .replace("    genvar p;", "    wire [1:0] crossing;\n    genvar p;")
        .replace(
            "ls8_plane plane();",
            "ls8_plane plane(.remote_host(crossing[p]), .remote_leaf(crossing[1-p]));",
        );
    assert_ne!(crossed, text);
    fs::write(&design, crossed).unwrap();
    let manifest = source.path().join("design.json");
    let out = tempfile::tempdir().unwrap();
    let composed = physical::build_archive(&manifest, out.path(), Default::default(), false)
        .err()
        .expect("crossed domain member must fail reachability");
    let expected = format!("{composed:#}");
    assert!(
        expected.contains("planes[0]/plane/leaves[0]/hosts[0]/node/nic")
            && expected.contains("unreachable"),
        "{expected}"
    );
}

#[test]
fn physical_service_islands_do_not_need_shared_service_annotations() {
    use fabric_model::normalized::Table;
    use serde_json::{json, Value};
    use std::fs;

    let stock = root().join("examples/designs/c-layout-machine");
    let dir = tempfile::tempdir().unwrap();
    let fixture = dir.path();
    for name in ["design.v", "constraints.tcl"] {
        fs::copy(stock.join(name), fixture.join(name)).unwrap();
    }
    fs::create_dir(fixture.join("lib")).unwrap();
    let library = fs::read_to_string(root().join("libraries/devices/service_machines.v")).unwrap();
    let removed = "  rt_service_c_transit leaf_forwarding(.a(p0),.b(p1));\n";
    assert_eq!(library.matches(removed).count(), 1);
    fs::write(fixture.join("lib/services.v"), library.replace(removed, "")).unwrap();
    let mut specs: Value =
        serde_json::from_slice(&fs::read(stock.join("specifications.json")).unwrap()).unwrap();
    for spec in specs["components"].as_array_mut().unwrap() {
        let object = spec.as_object_mut().unwrap();
        object.remove("fabric_service_resources");
        if object["kind"] == "datacenter" {
            object.remove("service_resources");
        }
    }
    fs::write(fixture.join("specifications.json"), specs.to_string()).unwrap();
    let design = fixture.join("design.json");
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(stock.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    fs::write(&design, manifest.to_string()).unwrap();
    let flat = build(&design).unwrap();
    let expected = flat_rows(&flat.flat).unwrap();
    let partition = &expected["graph.no_partitions"];
    assert_eq!(
        partition.message,
        "graph has 1 connected component(s) with 9 vertices"
    );
    assert_eq!(
        partition.details.as_ref().unwrap()["components_without_endpoints_or_switches"],
        2
    );

    let archive = tempfile::tempdir().unwrap();
    let checks = match physical::build_archive(&design, archive.path(), Default::default(), false) {
        Ok(built) => built.checks,
        Err(err) => {
            err.downcast::<physical::compiler::FailedChecks>()
                .expect("FailedChecks")
                .checks
        }
    };
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    for table in [
        Table::TopoFabricServiceResources,
        Table::TopoFabricServiceLinks,
        Table::TopoFabricServiceTransits,
    ] {
        assert!(!stored.model.rows.keys().any(|key| key.table == table));
    }
    for id in fabric_engine::build::design_rows::ROW_IDS {
        let row = checks
            .report
            .checks()
            .iter()
            .find(|row| row.check_name() == id);
        let diff = row_differences(expected.get(id), row);
        assert!(diff.is_empty(), "{id}: {diff:?}");
    }
}
