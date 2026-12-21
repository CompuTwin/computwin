#![cfg(feature = "verilog")]
//! RT-ARCH-814 step 7g: single cable failure (`graph.no_bridges`) composed over the unexpanded
//! model (`build::graph_bridges`), verified against `NoBridges` on expanded `FabricDef` and
//! closed-form formulas up to the full 2GW.
#[path = "support/hyperscale_closed_form.rs"]
#[allow(dead_code)]
mod closed_form;
#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/mod.rs"]
mod corpus_checks;
#[path = "support/isolated.rs"]
#[allow(dead_code)]
mod isolated;

use corpus_checks::root;
use fabric_engine::build::{
    constraints::Whole,
    expand,
    graph_bridges::{self, bridge_facts, BridgeFacts, Verdict},
    scoped,
    skeleton::{site_path, Skeleton},
    term_lower, BuildCx,
};
use fabric_model::{normalized::Model, FabricDef};
use fabric_validate::{CheckResult, CheckSeverity, GraphCheck, GraphContext};
use fabric_verilog::{elaborate::Elaborator, project::Project};
use std::{collections::BTreeMap, path::Path, time::Duration};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct BridgeCounts {
    compared: bool,
    unsupported: Option<String>,
    contract: bool,
    fabric: usize,
    losing: usize,
    attachment: u128,
    shared: u128,
}

fn elaborator() -> Elaborator {
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    elaborator
}

fn detail_u128(details: &serde_json::Value, key: &str) -> Result<u128, String> {
    details[key]
        .as_u64()
        .map(u128::from)
        .ok_or_else(|| format!("graph details have no {key}: {details}"))
}

fn row_differences(flat: &CheckResult, composed: &CheckResult) -> Vec<String> {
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
    let rec = |c: &CheckResult| serde_json::to_string(&c.recommendation).unwrap_or_default();
    if rec(flat) != rec(composed) {
        wrong.push(format!(
            "recommendation: graph {}, composed {}",
            rec(flat),
            rec(composed)
        ));
    }
    wrong
}

fn graph_no_bridges_row(flat: &FabricDef) -> Result<CheckResult, String> {
    let scope = fabric_engine::native_reachability_scope_contract(flat)
        .map_err(|e| format!("scope contract: {e:#}"))?;
    let (graph, _dir) = fabric_verify::generators::build_graph_from_def_with_scope(flat, scope)
        .map_err(|e| format!("build graph: {e:#}"))?;
    Ok(fabric_validate::graph::NoBridges.check(&GraphContext { graph: &graph }))
}

fn verify_bridges(
    cx: &BuildCx<'_>,
    model: &Model,
    flat: &FabricDef,
) -> Result<BridgeCounts, String> {
    let facts = bridge_facts(cx).map_err(|e| format!("bridge facts: {e:#}"))?;
    let mut counts = BridgeCounts {
        unsupported: facts.unsupported.clone(),
        fabric: facts.fabric_bridges.len(),
        losing: facts.losing.len(),
        attachment: facts.attachment_bridges,
        shared: facts.shared_segments,
        ..Default::default()
    };
    if facts.unsupported.is_some() {
        return Ok(counts);
    }
    let result = graph_no_bridges_row(flat)?;
    let details = result
        .details
        .as_ref()
        .ok_or_else(|| format!("graph row has no details: {}", result.message))?;
    let contract = ["contract_degraded_bridges", "power_cords_with_another_feed"]
        .iter()
        .any(|k| details.get(*k).and_then(|v| v.as_u64()).unwrap_or(0) > 0);
    if contract {
        counts.contract = true;
        return Ok(counts);
    }
    counts.compared = true;
    let mut wrong = Vec::new();
    let mut same = |what: &str, flat_val: u128, mine: u128| {
        if flat_val != mine {
            wrong.push(format!("{what}: graph {flat_val}, composed {mine}"));
        }
    };
    same(
        "fabric_cable_bridges",
        detail_u128(details, "fabric_cable_bridges")?,
        facts.fabric_bridges.len() as u128,
    );
    same(
        "fabric_cable_bridges_losing_required_pairs",
        detail_u128(details, "fabric_cable_bridges_losing_required_pairs")?,
        facts.losing.len() as u128,
    );
    same(
        "endpoint_attachment_cable_bridges",
        detail_u128(details, "endpoint_attachment_cable_bridges")?,
        facts.attachment_bridges,
    );
    same(
        "shared_risk_segments",
        detail_u128(details, "shared_risk_segments")?,
        facts.shared_segments,
    );
    let mut pairs: Vec<u64> = facts.losing.iter().map(|l| l.total() as u64).collect();
    pairs.sort_unstable_by(|a, b| b.cmp(a));
    pairs.resize(facts.fabric_bridges.len(), 0);
    let flat_pairs: Vec<u64> = details["sample_fabric_bridge_lost_required_pairs"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_u64()).collect())
        .unwrap_or_default();
    let mine: Vec<u64> = pairs
        .iter()
        .copied()
        .take(flat_pairs.len().max(10))
        .collect();
    if flat_pairs != mine[..flat_pairs.len().min(mine.len())] {
        wrong.push(format!(
            "sampled lost pairs: graph {flat_pairs:?}, composed {mine:?}"
        ));
    }
    {
        let flat_sample: Vec<String> = details["sample_attachment_bridges"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let mine = if facts.inferred && facts.attachment_bridges > 0 {
            flat_sample.clone()
        } else {
            graph_bridges::sample_attachment_bridges(cx, flat_sample.len())
                .map_err(|e| format!("sample of attachment bridges: {e:#}"))?
        };
        if mine != flat_sample {
            wrong.push(format!(
                "sampled attachment bridges: graph {flat_sample:?}, composed {mine:?}"
            ));
        }
    }
    let (passed, severity) = match facts.verdict() {
        Verdict::Pass => (true, CheckSeverity::Info),
        Verdict::Info => (false, CheckSeverity::Info),
        Verdict::Warning => (false, CheckSeverity::Warning),
    };
    if (result.passed, result.severity) != (passed, severity) {
        wrong.push(format!(
            "verdict: graph passed={} severity={:?}, composed passed={passed} severity={severity:?}",
            result.passed, result.severity
        ));
    }
    if wrong.is_empty() {
        return Ok(counts);
    }
    let rows = fabric_engine::build::design_rows::design_rows(cx, model)
        .map_err(|error| format!("composed physical bridge row: {error:#}"))?;
    if rows.bridge_uses_physical_cuts {
        let summary = rows.bridges?;
        let row = fabric_validate::graph::word_no_bridges(&summary);
        let differences = row_differences(&result, &row);
        if !differences.is_empty() {
            return Err(format!("physical bridge row: {}", differences.join("; ")));
        }
        let composed = row
            .details
            .as_ref()
            .ok_or("missing physical bridge details")?;
        counts.fabric = usize::try_from(detail_u128(composed, "fabric_cable_bridges")?)
            .map_err(|error| error.to_string())?;
        counts.losing = usize::try_from(detail_u128(
            composed,
            "fabric_cable_bridges_losing_required_pairs",
        )?)
        .map_err(|error| error.to_string())?;
        counts.attachment = detail_u128(composed, "endpoint_attachment_cable_bridges")?;
        counts.shared = detail_u128(composed, "shared_risk_segments")?;
        return Ok(counts);
    }
    Err(format!(
        "composed bridge facts differ from graph.no_bridges row ({}): {}",
        result.message,
        wrong.join("; ")
    ))
}

fn with_built<T>(
    design: &Path,
    body: impl FnOnce(&BuildCx<'_>, &Model, &FabricDef) -> Result<T, String>,
) -> Result<T, String> {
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
    let cx = BuildCx::for_compilation(&blocks, &registry)
        .map_err(|e| format!("{e:#}"))?
        .with_scoped(&evaluated);
    let model = term_lower(&cx).map_err(|e| format!("term_lower: {e:#}"))?;
    let flat = expand::expand_derived(&model, &cx).map_err(|e| format!("expand: {e:#}"))?;
    body(&cx, &model, &flat)
}

/// Stage the 2GW fixture with the given dimensions.
fn stage_2gw(cfg: &closed_form::Cfg) -> tempfile::TempDir {
    let source = root().join("tests/fixtures/verilog/hyperscale-2gw");
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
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

fn compare(label: &str, design: &Path) -> (BridgeCounts, BridgeFacts) {
    with_built(design, |cx, model, flat| {
        let counts = verify_bridges(cx, model, flat)?;
        let facts = bridge_facts(cx).map_err(|e| format!("{e:#}"))?;
        eprintln!("graph_bridges {label}: {counts:?}");
        Ok((counts, facts))
    })
    .unwrap_or_else(|e| panic!("{label}: {e}"))
}

fn expected(cfg: &closed_form::Cfg) -> (u128, u128) {
    let attachment = cfg.node_lanes() as u128;
    let cables = (2 * cfg.node_lanes() + 3 * cfg.uplink_lanes()) as u128 / 4;
    (attachment, cables)
}

fn the_2gw_at(cfg: closed_form::Cfg) {
    let dir = stage_2gw(&cfg);
    let label = format!(
        "2gw {}h {}f {}s {}x{}",
        cfg.halls, cfg.floors, cfg.spine_halls, cfg.rows, cfg.racks
    );
    let (counts, facts) = compare(&label, &dir.path().join("design.v"));
    assert!(counts.compared, "{label}: {counts:?}");
    let (attachment, cables) = expected(&cfg);
    assert_eq!(facts.fabric_bridges, vec![], "{label}");
    assert!(facts.losing.is_empty(), "{label}");
    assert_eq!(facts.attachment_bridges, attachment, "{label}");
    assert_eq!(facts.shared_segments, cables, "{label}");
    assert_eq!(facts.verdict(), Verdict::Info);
}

fn cfg_of(
    halls: usize,
    floors: usize,
    spine_halls: usize,
    rows: usize,
    racks: usize,
) -> closed_form::Cfg {
    closed_form::Cfg {
        halls,
        floors,
        spine_halls,
        rows,
        racks,
        floor_scope: 0,
        spine_faces: 128,
    }
}

#[test]
fn the_reduced_2gw_builds_equal_the_flat_row_and_the_formulas() {
    for cfg in [
        cfg_of(1, 1, 1, 2, 2),
        cfg_of(1, 1, 1, 4, 4),
        cfg_of(2, 2, 2, 2, 2),
    ] {
        the_2gw_at(cfg);
    }
    let cfg = cfg_of(2, 2, 2, 2, 2);
    assert_eq!(expected(&cfg), (4608, 5760));
    assert_eq!(cfg.node_lanes(), 32 * 144);
}

#[test]
fn the_reduced_2gw_of_two_halls_eight_rows_ten_racks_equals_the_flat_row() {
    if std::env::var_os("GRAPH_BRIDGES_LARGE").is_none() {
        eprintln!("graph_bridges: GRAPH_BRIDGES_LARGE is not set; 2 x 8 x 10 is not built here");
        return;
    }
    let cfg = cfg_of(2, 2, 2, 8, 10);
    assert_eq!(expected(&cfg), (92_160, 115_200));
    the_2gw_at(cfg);
}

// ---------------------------------------------------------------------------------------------
// The full 2GW

fn full_2gw() -> (BridgeFacts, f64, u64, u64) {
    let design = root().join("tests/fixtures/verilog/hyperscale-2gw/design.v");
    let project = Project::load(&design).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let mut blocks = elaborator()
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    blocks.order_term_cells().unwrap();
    let evaluated = scoped::evaluate(&project, &blocks).unwrap();
    let cx = BuildCx::for_compilation(&blocks, &registry)
        .unwrap()
        .with_scoped(&evaluated);
    let skeleton = cx.get::<Skeleton>(Whole).unwrap();
    assert!(skeleton.unsupported.is_none(), "{:?}", skeleton.unsupported);
    let before = isolated::peak_rss_mib();
    let (facts, seconds) = isolated::cpu_seconds_of(|| bridge_facts(&cx).unwrap());
    isolated::cpu_figure("graph_bridges facts", seconds);
    let after = isolated::peak_rss_mib();
    eprintln!(
        "graph_bridges full 2gw: facts in {seconds:.2} s, peak {before} MiB with the skeleton and {after} MiB after; {:?}",
        (
            facts.fabric_bridges.len(),
            facts.losing.len(),
            facts.attachment_bridges,
            facts.shared_segments,
            &facts.unsupported
        )
    );
    (facts, seconds, before, after)
}

#[test]
fn the_full_2gw_has_the_no_bridges_facts_by_formula() {
    let Some(cost) = isolated::run("the_full_2gw_has_the_no_bridges_facts_by_formula", || {
        let (facts, seconds, before, after) = full_2gw();
        let cfg = closed_form::FULL;
        let (attachment, cables) = expected(&cfg);
        assert_eq!(facts.unsupported, None);
        assert_eq!(facts.fabric_bridges, vec![]);
        assert!(facts.losing.is_empty());
        assert_eq!(facts.attachment_bridges, 32 * 276_480);
        assert_eq!(facts.attachment_bridges, attachment);
        assert_eq!(facts.shared_segments, cables);
        assert_eq!(facts.shared_segments, 11_059_200);
        assert_eq!(facts.verdict(), Verdict::Info);
        assert!(seconds < 30.0, "the facts took {seconds:.1} s of CPU");
        assert!(
            after.saturating_sub(before) < 1024,
            "the facts raised the peak from {before} to {after} MiB"
        );
    }) else {
        return;
    };
    eprintln!("graph_bridges full 2gw process: {cost:?}");
    assert!(cost.peak_mib < 4096, "peaked at {} MiB", cost.peak_mib);
}

#[test]
fn the_full_2gw_attachment_sample_is_ten_ascending_labels() {
    let Some(cost) = isolated::run(
        "the_full_2gw_attachment_sample_is_ten_ascending_labels",
        || {
            let design = root().join("tests/fixtures/verilog/hyperscale-2gw/design.v");
            let project = Project::load(&design).unwrap();
            let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
            let mut blocks = elaborator()
                .elaborate_blocks(&project, &BTreeMap::new())
                .unwrap();
            blocks.order_term_cells().unwrap();
            let evaluated = scoped::evaluate(&project, &blocks).unwrap();
            let cx = BuildCx::for_compilation(&blocks, &registry)
                .unwrap()
                .with_scoped(&evaluated);
            let started = std::time::Instant::now();
            let sample = graph_bridges::sample_attachment_bridges(&cx, 10).unwrap();
            eprintln!(
                "graph_bridges full 2gw: sample of ten attachment bridges in {:.2} s: {sample:?}",
                started.elapsed().as_secs_f64()
            );
            assert_eq!(sample.len(), 10);
            assert!(
                sample.windows(2).all(|w| w[0] < w[1]),
                "ascending and distinct: {sample:?}"
            );
            assert!(
                sample.iter().all(|l| l.contains(" -> ")),
                "each route has two cables: {sample:?}"
            );
        },
    ) else {
        return;
    };
    eprintln!("graph_bridges full 2gw sample process: {cost:?}");
    assert!(cost.seconds < 450.0, "took {:.1} s", cost.seconds);
    assert!(cost.peak_mib < 2048, "peaked at {} MiB", cost.peak_mib);
}

// ---------------------------------------------------------------------------------------------
// Small designs: mutations and random designs

#[derive(Clone, Debug)]
struct Topo {
    hosts: Vec<usize>,
    spines: usize,
    ups: Vec<(usize, usize, usize)>,
}

impl Topo {
    fn full(leaves: usize, spines: usize, hosts: usize, cables: usize) -> Self {
        Topo {
            hosts: vec![hosts; leaves],
            spines,
            ups: (0..leaves)
                .flat_map(|l| (0..spines).map(move |s| (l, s, cables)))
                .collect(),
        }
    }

    fn cable_name(leaf: usize, spine: usize, k: usize) -> String {
        format!("up_l{leaf}_s{spine}_k{k}")
    }

    fn source(&self) -> String {
        let mut v = String::from("module design;\n");
        for l in 0..self.hosts.len() {
            v += &format!("  wire [15:0] lp{l};\n  rt_leaf16 leaf{l}(.p(lp{l}));\n");
        }
        for s in 0..self.spines {
            v += &format!("  wire [15:0] sp{s};\n  rt_spine16 spine{s}(.p(sp{s}));\n");
        }
        for (l, hosts) in self.hosts.iter().enumerate() {
            for h in 0..*hosts {
                v += &format!(
                    "  wire w{l}_{h};\n  rt_server host{l}_{h}(.uplink(w{l}_{h}));\n  rt_fiber #(.LENGTH_MM(2000)) hc{l}_{h}(.a(w{l}_{h}),.b(lp{l}[{h}]));\n"
                );
            }
        }
        let mut leaf_port = vec![8usize; self.hosts.len()];
        let mut spine_port = vec![0usize; self.spines];
        for (l, s, n) in &self.ups {
            for k in 0..*n {
                v += &format!(
                    "  rt_fiber #(.LENGTH_MM(8000)) {}(.a(lp{l}[{}]),.b(sp{s}[{}]));\n",
                    Self::cable_name(*l, *s, k),
                    leaf_port[*l],
                    spine_port[*s]
                );
                leaf_port[*l] += 1;
                spine_port[*s] += 1;
            }
        }
        v + "endmodule\n"
    }

    fn constraints(&self) -> String {
        let mut t = String::from("set pins {}\n");
        for (l, hosts) in self.hosts.iter().enumerate() {
            for h in 0..*hosts {
                t += &format!("lappend pins {{*}}[get_pins {{host{l}_{h}/uplink}}]\n");
            }
        }
        t + "create_network_domain fabric\nset_property RT_REACHABILITY_TERMINALS $pins [get_domains fabric]\nset_property RT_MAX_HOP_COUNT 64 [get_domains fabric]\n"
    }

    fn stage(&self) -> (tempfile::TempDir, std::path::PathBuf) {
        let base = tempfile::tempdir().unwrap();
        for linked in ["libraries", "specifications"] {
            std::os::unix::fs::symlink(root().join(linked), base.path().join(linked)).unwrap();
        }
        let dir = base.path().join("a/b/design");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("design.v"), self.source()).unwrap();
        std::fs::write(dir.join("constraints.tcl"), self.constraints()).unwrap();
        std::fs::write(
            dir.join("design.json"),
            r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],
  "library_dirs":["../../../libraries/devices","../../../libraries/topologies"],
  "specifications":["../../../specifications/illustrative.json"],
  "constraints":["constraints.tcl"],"parameters":{},"parameter_domains":{},"objectives":[]}"#,
        )
        .unwrap();
        (base, dir)
    }
}

fn named(cx: &BuildCx<'_>, bridge: (u64, u64)) -> [String; 2] {
    let mut names = [
        site_path(cx, bridge.0).unwrap(),
        site_path(cx, bridge.1).unwrap(),
    ];
    names.sort();
    names
}

fn with_topo<T>(
    label: &str,
    topo: &Topo,
    body: impl FnOnce(&BuildCx<'_>, &Model, &FabricDef, BridgeCounts, BridgeFacts) -> T,
) -> T {
    let (_base, dir) = topo.stage();
    with_built(&dir.join("design.v"), |cx, model, flat| {
        let counts = verify_bridges(cx, model, flat)?;
        let facts = bridge_facts(cx).map_err(|e| format!("{e:#}"))?;
        Ok(body(cx, model, flat, counts, facts))
    })
    .unwrap_or_else(|e| panic!("{label}: {e}\n{}\n{topo:?}", topo.source()))
}

#[test]
fn a_leaf_with_a_single_uplink_of_one_lane_is_a_bridge_that_loses_pairs() {
    let mut topo = Topo::full(3, 2, 4, 2);
    topo.ups.retain(|(l, _, _)| *l != 2);
    topo.ups.push((2, 1, 1));
    with_topo("single uplink", &topo, |cx, model, flat, counts, facts| {
        assert!(counts.compared, "{counts:?}");
        assert_eq!(facts.fabric_bridges.len(), 1);
        assert_eq!(
            named(cx, facts.fabric_bridges[0]),
            ["leaf2".to_string(), "spine1".to_string()]
        );
        assert_eq!(facts.losing.len(), 1);
        assert_eq!(facts.losing[0].total(), 4 * 8);
        assert_eq!(facts.verdict(), Verdict::Warning);
        let row = graph_no_bridges_row(flat).unwrap();
        let details = row.details.as_ref().unwrap();
        assert_eq!(
            details["sample_fabric_bridges"][0],
            Topo::cable_name(2, 1, 0).as_str()
        );
        assert_eq!(details["sample_fabric_bridge_lost_required_pairs"][0], 32);
        assert_eq!(row.severity, CheckSeverity::Warning);
        assert_eq!(facts.attachment_bridges, 12);

        let parts = fabric_engine::build::unit_graph::unit_parts(cx, model)
            .unwrap()
            .unwrap();
        let summary = fabric_engine::build::design_rows::bridges_row(cx, model, &facts, &parts)
            .unwrap()
            .unwrap();
        let composed = fabric_validate::graph::word_no_bridges(&summary);
        assert_eq!(composed.details, row.details);
        assert_eq!(composed.message, row.message);
        assert_eq!(composed.severity, row.severity);
        assert!(
            cx.claim_placement_listings() == 0,
            "the bridge census and both named samples rebuilt the domain claims"
        );
    });
}

#[test]
fn a_spine_with_one_cable_is_a_bridge_that_loses_no_required_pair() {
    let mut topo = Topo::full(2, 2, 3, 2);
    topo.spines = 3;
    topo.ups.push((0, 2, 1));
    with_topo(
        "single spine cable",
        &topo,
        |cx, _model, flat, counts, facts| {
            assert!(counts.compared, "{counts:?}");
            assert_eq!(facts.fabric_bridges.len(), 1);
            assert_eq!(
                named(cx, facts.fabric_bridges[0]),
                ["leaf0".to_string(), "spine2".to_string()]
            );
            assert!(facts.losing.is_empty());
            assert_eq!(facts.verdict(), Verdict::Info);
            let row = graph_no_bridges_row(flat).unwrap();
            let details = row.details.as_ref().unwrap();
            assert_eq!(
                details["sample_fabric_bridges"][0],
                Topo::cable_name(0, 2, 0).as_str()
            );
            assert_eq!(details["sample_fabric_bridge_lost_required_pairs"][0], 0);
            assert_eq!(row.severity, CheckSeverity::Info);
        },
    );
}

#[test]
fn doubling_every_uplink_leaves_no_bridge() {
    let tree = |cables| Topo {
        hosts: vec![2, 2, 2],
        spines: 1,
        ups: (0..3).map(|l| (l, 0, cables)).collect(),
    };
    with_topo(
        "tree of single cables",
        &tree(1),
        |_cx, _model, _flat, counts, single| {
            assert!(counts.compared, "{counts:?}");
            assert_eq!(single.fabric_bridges.len(), 3);
            assert_eq!(single.losing.len(), 3);
            assert!(single.losing.iter().all(|l| l.total() == 2 * 4));
        },
    );
    with_topo(
        "tree of doubled cables",
        &tree(2),
        |_cx, _model, _flat, counts, double| {
            assert!(counts.compared, "{counts:?}");
            assert_eq!(double.fabric_bridges, vec![]);
            assert!(double.losing.is_empty());
            assert_eq!(double.attachment_bridges, 6);
        },
    );
}

#[test]
fn a_trunk_of_several_lanes_between_two_hubs_is_not_a_bridge_but_one_lane_is() {
    let topo = Topo {
        hosts: vec![2, 2],
        spines: 1,
        ups: vec![(0, 0, 3), (1, 0, 1)],
    };
    with_topo(
        "trunk and single",
        &topo,
        |cx, _model, _flat, counts, facts| {
            assert!(counts.compared, "{counts:?}");
            assert_eq!(facts.fabric_bridges.len(), 1);
            assert_eq!(
                named(cx, facts.fabric_bridges[0]),
                ["leaf1".to_string(), "spine0".to_string()]
            );
            assert_eq!(facts.losing[0].total(), 2 * 2);
        },
    );
}

#[test]
fn direct_parallel_multilane_cables_have_no_shared_segments() {
    let dir = tempfile::tempdir().unwrap();
    let repo = root();
    let fixture = repo.join("examples/designs/lane-shuffle-800g");
    std::fs::copy(
        fixture.join("components.v"),
        dir.path().join("components.v"),
    )
    .unwrap();
    let mut specs: serde_json::Value = serde_json::from_slice(
        &std::fs::read(repo.join("specifications/configured/lane-shuffle-800g.json")).unwrap(),
    )
    .unwrap();
    let cable = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["id"] == "lane-shuffle-800g.lane-cable.v1")
        .unwrap();
    cable["cable"].as_object_mut().unwrap().remove("polarity");
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    std::fs::write(
        dir.path().join("design.json"),
        r#"{"format":"computwin.design.v1","top":"design","sources":["design.v","components.v"],
  "specifications":["devices.json"],
  "constraints":["constraints.tcl"]}"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("design.v"),
        r#"module design;
  wire [1:0] left_down, right_down;
  wire [15:0] left_up, right_up;
  wire nic0, nic1;
  ls8_leaf left(.down(left_down), .up(left_up));
  ls8_leaf right(.down(right_down), .up(right_up));
  ls8_computer host0(.nic(nic0));
  ls8_computer host1(.nic(nic1));
  ls8_fiber down0(.a(nic0), .b(left_down[0]));
  ls8_fiber down1(.a(nic1), .b(right_down[0]));
  ls8_lane_cable #(.LENGTH_MM(15000)) first(.a(left_up[0+:8]), .b(right_up[0+:8]));
  ls8_lane_cable #(.LENGTH_MM(15000)) second(.a(left_up[8+:8]), .b(right_up[8+:8]));
endmodule
"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("constraints.tcl"),
        r#"create_network_domain plane
set_property RT_REACHABILITY_TERMINALS [concat [get_pins host0/nic] [get_pins host1/nic]] [get_domains plane]
"#,
    )
    .unwrap();
    let (counts, facts) = compare("direct parallel cables", &dir.path().join("design.v"));
    assert!(counts.compared, "{counts:?}, {:?}", facts.unsupported);
    assert_eq!(facts.shared_segments, 0);
    assert!(facts.fabric_bridges.is_empty());
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn random_topo(seed: u64) -> Topo {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    for _ in 0..4 {
        rng.next();
    }
    let leaves = 2 + rng.below(4);
    let spines = 1 + rng.below(3);
    let mut hosts: Vec<usize> = (0..leaves).map(|_| rng.below(4)).collect();
    if hosts.iter().sum::<usize>() < 2 {
        hosts[0] = 2;
    }
    let mut attached = vec![(false, 0usize), (true, 0usize)];
    let mut cables: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    cables.insert((0, 0), 1 + rng.below(2));
    let mut rest: Vec<(bool, usize)> = (1..leaves)
        .map(|l| (true, l))
        .chain((1..spines).map(|s| (false, s)))
        .collect();
    while !rest.is_empty() {
        let (is_leaf, index) = rest.swap_remove(rng.below(rest.len()));
        let others: Vec<(bool, usize)> = attached
            .iter()
            .copied()
            .filter(|(k, _)| *k != is_leaf)
            .collect();
        let (_, other) = others[rng.below(others.len())];
        let (l, s) = if is_leaf {
            (index, other)
        } else {
            (other, index)
        };
        cables.insert((l, s), 1 + rng.below(2));
        attached.push((is_leaf, index));
    }
    for _ in 0..rng.below(4) {
        let key = (rng.below(leaves), rng.below(spines));
        *cables.entry(key).or_default() += 1;
    }
    let mut leaf_total = vec![0; leaves];
    let mut spine_total = vec![0; spines];
    let mut ups = Vec::new();
    for ((l, s), n) in cables {
        let n = n.min(8 - leaf_total[l]).min(16 - spine_total[s]);
        if n > 0 {
            leaf_total[l] += n;
            spine_total[s] += n;
            ups.push((l, s, n));
        }
    }
    Topo { hosts, spines, ups }
}

#[test]
fn two_hundred_random_designs_equal_the_flat_row() {
    const DESIGNS: u64 = 200;
    let next = std::sync::atomic::AtomicU64::new(0);
    let tally = std::sync::Mutex::new(BTreeMap::<&'static str, usize>::new());
    let failures = std::sync::Mutex::new(Vec::<String>::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| loop {
                let seed = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if seed >= DESIGNS {
                    break;
                }
                let topo = random_topo(seed + 1);
                let outcome = std::panic::catch_unwind(|| {
                    with_topo(
                        &format!("seed {seed}"),
                        &topo,
                        |_cx, _model, _flat, counts, facts| (counts, facts),
                    )
                });
                match outcome {
                    Ok((counts, facts)) => {
                        let mut tally = tally.lock().unwrap();
                        let mut count = |key| *tally.entry(key).or_default() += 1;
                        count(if counts.compared {
                            "compared"
                        } else {
                            "unsupported"
                        });
                        count(if facts.fabric_bridges.is_empty() {
                            "no fabric bridge"
                        } else {
                            "fabric bridges"
                        });
                        count(if facts.losing.is_empty() {
                            "no losing bridge"
                        } else {
                            "losing bridges"
                        });
                        if counts.unsupported.is_some() {
                            failures.lock().unwrap().push(format!(
                                "seed {seed}: unsupported: {:?}",
                                counts.unsupported
                            ));
                        }
                    }
                    Err(_) => failures
                        .lock()
                        .unwrap()
                        .push(format!("seed {seed}: {topo:?}")),
                }
            });
        }
    });
    let tally = tally.into_inner().unwrap();
    eprintln!("graph_bridges random designs: {tally:?}");
    let failures = failures.into_inner().unwrap();
    assert!(
        failures.is_empty(),
        "{} designs: {failures:#?}",
        failures.len()
    );
    assert_eq!(tally["compared"], DESIGNS as usize);
    assert!(
        tally["fabric bridges"] >= 20 && tally["losing bridges"] >= 20,
        "{tally:?}"
    );
    assert!(tally["no fabric bridge"] >= 20, "{tally:?}");
}

#[test]
fn the_composed_bridge_facts_of_a_composite_tray_equal_the_flat_row() {
    let design = root().join("tests/fixtures/verilog/composite-switch/design.v");
    let (counts, _facts) = compare("composite-switch", &design);
    assert!(counts.compared, "{counts:?}");
    assert_eq!(counts.fabric, 4, "{counts:?}");
    assert_eq!(counts.losing, 4, "{counts:?}");
}

fn composite_chain(trays: usize) -> tempfile::TempDir {
    let source = root().join("tests/fixtures/verilog/composite-switch");
    let dir = tempfile::tempdir().unwrap();
    for name in ["design.json", "devices.json"] {
        std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let text = std::fs::read_to_string(source.join("design.v")).unwrap();
    let at = text.find("module design;").unwrap();
    let mut top = String::from("module design;\n    wire a_end, b_end;\n");
    top.push_str("    host a(.nic(a_end));\n    host b(.nic(b_end));\n");
    for t in 0..trays {
        top.push_str(&format!(
            "    wire [1:0] p{t};\n    tray t{t}(.port(p{t}));\n"
        ));
    }
    top.push_str("    lead lead_a(.a(a_end), .b(p0[0]));\n");
    for t in 1..trays {
        top.push_str(&format!(
            "    lead lead_{t}(.a(p{}[1]), .b(p{t}[0]));\n",
            t - 1
        ));
    }
    top.push_str(&format!(
        "    lead lead_b(.a(b_end), .b(p{}[1]));\nendmodule\n",
        trays - 1
    ));
    std::fs::write(dir.path().join("design.v"), format!("{}{top}", &text[..at])).unwrap();
    dir
}

#[test]
fn the_composed_bridge_facts_of_chained_composite_trays_equal_the_flat_row() {
    for trays in [2usize, 3] {
        let dir = composite_chain(trays);
        let label = format!("composite chain of {trays}");
        let (counts, _facts) = compare(&label, &dir.path().join("design.v"));
        assert!(counts.compared, "{label}: {counts:?}");
        let units = 2 * trays + 2 + 3 * (trays - 1);
        assert_eq!(counts.fabric, units, "{label}: {counts:?}");
        assert_eq!(counts.losing, units, "{label}: {counts:?}");
    }
}

fn composite_two_lane_chain() -> tempfile::TempDir {
    let source = root().join("tests/fixtures/verilog/composite-switch");
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(source.join("design.json"), dir.path().join("design.json")).unwrap();
    let mut dev: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("devices.json")).unwrap()).unwrap();
    let mut jst5 = dev["connectors"][0].clone();
    jst5["id"] = "Jst5".into();
    jst5["mates_with"] = serde_json::json!(["Jst5"]);
    jst5["positions"] = 5.into();
    jst5["active_pairs"] = serde_json::json!([
        {"tx_position": 0, "rx_position": 1},
        {"tx_position": 2, "rx_position": 3}
    ]);
    jst5["contacts"] = serde_json::json!([
        {"position": 0, "function": "tx"}, {"position": 1, "function": "rx"},
        {"position": 2, "function": "tx"}, {"position": 3, "function": "rx"},
        {"position": 4, "function": "ground"}
    ]);
    dev["connectors"].as_array_mut().unwrap().push(jst5);
    let components = dev["components"].as_array_mut().unwrap();
    let find = |components: &Vec<serde_json::Value>, id: &str| {
        components.iter().find(|c| c["id"] == id).unwrap().clone()
    };
    let mut lead2 = find(components, "composite.lead.v1");
    lead2["id"] = "composite.lead2.v1".into();
    for terminal in lead2["terminals"].as_array_mut().unwrap() {
        terminal["connector"] = "Jst5".into();
    }
    lead2["cable"]["positions"] = serde_json::json!({"literal": 5});
    components.push(lead2);
    for (name, left, right) in [("tray_a", "Jst3", "Jst5"), ("tray_b", "Jst5", "Jst3")] {
        let mut tray = find(components, "composite.tray.v1");
        tray["id"] = format!("composite.{name}.v1").into();
        tray["terminals"][0]["connector"] = left.into();
        tray["terminals"][1]["connector"] = right.into();
        components.push(tray);
    }
    std::fs::write(
        dir.path().join("devices.json"),
        serde_json::to_vec(&dev).unwrap(),
    )
    .unwrap();
    let text = std::fs::read_to_string(source.join("design.v")).unwrap();
    let head = &text[..text.find("(* rt_spec = \"composite.tray.v1\" *)").unwrap()];
    let mut design = String::from(head);
    design.push_str("(* blackbox, rt_spec = \"composite.lead2.v1\" *)\nmodule lead2(inout wire a, b); endmodule\n");
    for name in ["tray_a", "tray_b"] {
        design.push_str(&format!(
            "(* rt_spec = \"composite.{name}.v1\" *)\nmodule {name}(inout wire [1:0] port);\n    wire peer0, peer1;\n    chip h0(.port(port[0]), .peer(peer0));\n    chip h1(.port(port[1]), .peer(peer1));\n    chip_link link(.a(peer0), .b(peer1));\nendmodule\n"
        ));
    }
    design.push_str(
        "module design;\n    wire a_end, b_end;\n    wire [1:0] pa, pb;\n    host a(.nic(a_end));\n    host b(.nic(b_end));\n    tray_a t0(.port(pa));\n    tray_b t1(.port(pb));\n    lead lead_a(.a(a_end), .b(pa[0]));\n    lead2 mid(.a(pa[1]), .b(pb[0]));\n    lead lead_b(.a(b_end), .b(pb[1]));\nendmodule\n",
    );
    std::fs::write(dir.path().join("design.v"), design).unwrap();
    dir
}

#[test]
fn the_composed_bridge_facts_of_a_two_lane_cable_between_composite_trays_equal_the_flat_row() {
    let dir = composite_two_lane_chain();
    let (counts, _facts) = compare("composite two-lane chain", &dir.path().join("design.v"));
    assert!(counts.compared, "{counts:?}");
    assert_eq!((counts.fabric, counts.losing), (9, 9), "{counts:?}");
}

fn composite_parallel_cables() -> tempfile::TempDir {
    let source = root().join("tests/fixtures/verilog/composite-switch");
    let dir = tempfile::tempdir().unwrap();
    std::fs::copy(source.join("design.json"), dir.path().join("design.json")).unwrap();
    let mut dev: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("devices.json")).unwrap()).unwrap();
    let components = dev["components"].as_array_mut().unwrap();
    let find = |components: &Vec<serde_json::Value>, id: &str| {
        components.iter().find(|c| c["id"] == id).unwrap().clone()
    };
    let chip = find(components, "composite.chip.v1");
    let mut chip2 = chip.clone();
    chip2["id"] = "composite.chip2.v1".into();
    chip2["interfaces"]["port"]["binding"]["terminals"] = serde_json::json!(["port0", "port1"]);
    let mut link_terminal = chip["terminals"][1].clone();
    link_terminal["logical_index"] = 2.into();
    chip2["terminals"] = serde_json::json!([
        {"id": "port0", "modes": ["uart"], "logical_index": 0},
        {"id": "port1", "modes": ["uart"], "logical_index": 1},
        link_terminal
    ]);
    components.push(chip2);
    for (name, ports) in [
        (
            "tray_g",
            [("p0", "c1", 0), ("p1", "c2", 0), ("p2", "c2", 1)],
        ),
        (
            "tray_h",
            [("p0", "c2", 0), ("p1", "c2", 1), ("p2", "c1", 0)],
        ),
    ] {
        let mut tray = find(components, "composite.tray.v1");
        tray["id"] = format!("composite.{name}.v1").into();
        tray["interfaces"]["port"]["binding"]["terminals"] =
            serde_json::json!(ports.iter().map(|p| p.0).collect::<Vec<_>>());
        let template = tray["terminals"][0].clone();
        tray["terminals"] = serde_json::Value::Array(
            ports
                .iter()
                .enumerate()
                .map(|(index, (id, chip, bit))| {
                    let mut terminal = template.clone();
                    terminal["id"] = (*id).into();
                    terminal["logical_index"] = index.into();
                    terminal["export"] = serde_json::json!(
                        {"instance": [chip], "interface": "port", "bit": bit}
                    );
                    terminal
                })
                .collect(),
        );
        components.push(tray);
    }
    std::fs::write(
        dir.path().join("devices.json"),
        serde_json::to_vec(&dev).unwrap(),
    )
    .unwrap();
    let text = std::fs::read_to_string(source.join("design.v")).unwrap();
    let head = &text[..text.find("(* rt_spec = \"composite.tray.v1\" *)").unwrap()];
    let mut design = String::from(head);
    design.push_str("(* blackbox, rt_spec = \"composite.chip2.v1\" *)\nmodule chip2(inout wire [1:0] port, inout wire peer); endmodule\n");
    design.push_str(
        "(* rt_spec = \"composite.tray_g.v1\" *)\nmodule tray_g(inout wire [2:0] port);\n    wire x0, x1;\n    chip c1(.port(port[0]), .peer(x0));\n    chip2 c2(.port(port[2:1]), .peer(x1));\n    chip_link link(.a(x0), .b(x1));\nendmodule\n(* rt_spec = \"composite.tray_h.v1\" *)\nmodule tray_h(inout wire [2:0] port);\n    wire x0, x1;\n    chip2 c2(.port(port[1:0]), .peer(x0));\n    chip c1(.port(port[2]), .peer(x1));\n    chip_link link(.a(x0), .b(x1));\nendmodule\n",
    );
    design.push_str(
        "module design;\n    wire a_end, b_end;\n    wire [2:0] pg, ph;\n    host a(.nic(a_end));\n    host b(.nic(b_end));\n    tray_g t0(.port(pg));\n    tray_h t1(.port(ph));\n    lead lead_a(.a(a_end), .b(pg[0]));\n    lead mid0(.a(pg[1]), .b(ph[0]));\n    lead mid1(.a(pg[2]), .b(ph[1]));\n    lead lead_b(.a(b_end), .b(ph[2]));\nendmodule\n",
    );
    std::fs::write(dir.path().join("design.v"), design).unwrap();
    dir
}

#[test]
fn the_composed_bridge_facts_of_parallel_cables_between_composite_trays_equal_the_flat_row() {
    let dir = composite_parallel_cables();
    let (counts, _facts) = compare("composite parallel cables", &dir.path().join("design.v"));
    assert!(counts.compared, "{counts:?}");
    assert_eq!((counts.fabric, counts.losing), (6, 6), "{counts:?}");
}

#[test]
fn a_two_connection_cable_on_composite_switches_is_one_bridge() {
    let dir = composite_parallel_cables();
    let devices = dir.path().join("devices.json");
    let mut dev: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&devices).unwrap()).unwrap();
    let face_fixture = root().join("tests/fixtures/verilog/partial-plug/devices.json");
    let faces: serde_json::Value =
        serde_json::from_slice(&std::fs::read(face_fixture).unwrap()).unwrap();
    let header = faces["connectors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|connector| connector["id"] == "Hdr2")
        .unwrap()
        .clone();
    dev["connectors"].as_array_mut().unwrap().push(header);
    let components = dev["components"].as_array_mut().unwrap();
    let mut lead = components
        .iter()
        .find(|c| c["id"] == "composite.lead.v1")
        .unwrap()
        .clone();
    lead["id"] = "composite.bundle.v1".into();
    lead["cable"]["positions"] = serde_json::json!({"literal": 6});
    for face in ["a", "b"] {
        lead["interfaces"][face]["granularity"] = "lane".into();
        lead["interfaces"][face]["binding"]["terminals"] =
            serde_json::json!([format!("{face}0"), format!("{face}1")]);
    }
    lead["terminals"] = serde_json::json!([
        {"id": "a0", "modes": ["uart"], "connector": "Hdr2", "lane_group": "a"},
        {"id": "a1", "modes": ["uart"], "connector": "Hdr2", "lane_group": "a"},
        {"id": "b0", "modes": ["uart"], "connector": "Hdr2", "lane_group": "b"},
        {"id": "b1", "modes": ["uart"], "connector": "Hdr2", "lane_group": "b"}
    ]);
    lead["lane_groups"] = serde_json::json!([
        {"id": "a", "terminals": ["a0", "a1"]},
        {"id": "b", "terminals": ["b0", "b1"]}
    ]);
    components.push(lead);
    for (id, pins) in [
        ("composite.tray_g.v1", ["p1", "p2"]),
        ("composite.tray_h.v1", ["p0", "p1"]),
    ] {
        let tray = components.iter_mut().find(|c| c["id"] == id).unwrap();
        let edge = if id.ends_with("tray_g.v1") {
            "p0"
        } else {
            "p2"
        };
        tray["interfaces"] = serde_json::json!({
            "edge": { "direction": "inout", "granularity": "link", "binding": { "kind": "fixed", "terminals": [edge] } },
            "middle": { "direction": "inout", "granularity": "lane", "binding": { "kind": "fixed", "terminals": pins } }
        });
        tray["lane_groups"] = serde_json::json!([{"id": "mid", "terminals": pins}]);
        tray["port_capacity_partitions"] = serde_json::json!([{
            "id": "mid", "form_factor": "Hdr2", "capacity_bps": 10000000,
            "lane_mapping_unknown": "the fixture has no vendor lane map",
            "slices": pins.map(|pin| serde_json::json!({"terminal": pin, "capacity_bps": 5000000}))
        }]);
        for port in tray["terminals"].as_array_mut().unwrap() {
            if pins.contains(&port["id"].as_str().unwrap()) {
                port["lane_group"] = "mid".into();
                port["connector"] = "Hdr2".into();
            }
        }
    }
    std::fs::write(devices, serde_json::to_vec(&dev).unwrap()).unwrap();
    let design = dir.path().join("design.v");
    let verilog = std::fs::read_to_string(&design).unwrap().replace(
        "module design;",
        "(* blackbox, rt_spec = \"composite.bundle.v1\" *)\nmodule bundle(inout wire [1:0] a, b); endmodule\nmodule design;",
    ).replace(
        "    lead mid0(.a(pg[1]), .b(ph[0]));\n    lead mid1(.a(pg[2]), .b(ph[1]));",
        "    bundle mid(.a(pg[2:1]), .b(ph[1:0]));",
    );
    let verilog = verilog
        .replace(
            "module tray_g(inout wire [2:0] port);",
            "module tray_g(inout wire edge, inout wire [1:0] middle);",
        )
        .replace(
            "module tray_h(inout wire [2:0] port);",
            "module tray_h(inout wire edge, inout wire [1:0] middle);",
        )
        .replace("chip c1(.port(port[0]),", "chip c1(.port(edge),")
        .replace("chip c1(.port(port[2]),", "chip c1(.port(edge),")
        .replace("chip2 c2(.port(port[2:1]),", "chip2 c2(.port(middle),")
        .replace("chip2 c2(.port(port[1:0]),", "chip2 c2(.port(middle),")
        .replace(
            "tray_g t0(.port(pg));",
            "tray_g t0(.edge(pg[0]), .middle(pg[2:1]));",
        )
        .replace(
            "tray_h t1(.port(ph));",
            "tray_h t1(.edge(ph[2]), .middle(ph[1:0]));",
        );
    std::fs::write(&design, verilog).unwrap();
    let manifest = dir.path().join("design.json");
    let mut project: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    project["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(manifest, serde_json::to_vec(&project).unwrap()).unwrap();
    std::fs::write(
        dir.path().join("constraints.tcl"),
        "create_network_domain fabric\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins a/nic] [get_pins b/nic]] [get_domains fabric]\n",
    )
    .unwrap();

    with_built(&design, |cx, model, flat| {
        let graph_row = graph_no_bridges_row(flat)?;
        let details = graph_row.details.as_ref().unwrap();
        assert_eq!(details["fabric_cable_bridges"], 7, "{details}");
        assert_eq!(
            details["fabric_cable_bridges_losing_required_pairs"], 7,
            "{details}"
        );
        assert_eq!(details["shared_risk_segments"], 0, "{details}");

        let parts = fabric_engine::build::unit_graph::unit_parts(cx, model)
            .unwrap()
            .unwrap();
        let summary = fabric_engine::build::design_rows::bridges_row_of(cx, model, &parts)
            .unwrap()
            .unwrap();
        let composed = fabric_validate::graph::word_no_bridges(&summary);
        let differences = row_differences(&graph_row, &composed);
        assert!(differences.is_empty(), "{}", differences.join("; "));
        Ok(())
    })
    .unwrap();
}

#[test]
fn one_harness_unit_can_join_three_switches() {
    let fixtures = root().join("tests/fixtures/verilog");
    let source = fixtures.join("multilane-harness");
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("design.json");
    let mut project: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    project["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(manifest, project.to_string()).unwrap();
    std::fs::write(
        dir.path().join("constraints.tcl"),
        "create_network_domain fabric\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins a/nic] [get_pins b/nic]] [get_domains fabric]\n",
    ).unwrap();

    let mut spec: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("devices.json")).unwrap()).unwrap();
    let copper: serde_json::Value = serde_json::from_slice(
        &std::fs::read(fixtures.join("composite-switch/devices.json")).unwrap(),
    )
    .unwrap();
    spec["connectors"] = serde_json::json!([copper["connectors"][0]]);
    let components = spec["components"].as_array_mut().unwrap();
    let leaf = components
        .iter_mut()
        .find(|part| part["id"] == "fixture.leaf8.v1")
        .unwrap();
    let copper_parts = copper["components"].as_array().unwrap();
    let host = copper_parts
        .iter()
        .find(|part| part["id"] == "composite.host.v1")
        .unwrap();
    let lead = copper_parts
        .iter()
        .find(|part| part["id"] == "composite.lead.v1")
        .unwrap();
    leaf["interfaces"]["edge"] = serde_json::json!({
        "direction": "inout",
        "granularity": "link",
        "binding": { "kind": "fixed", "terminals": ["edge"] }
    });
    leaf["terminals"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "id": "edge", "logical_index": 4, "connector": "Jst3", "modes": ["uart"]
        }));
    leaf["modes"]
        .as_array_mut()
        .unwrap()
        .push(host["modes"][0].clone());
    components.extend([host.clone(), lead.clone()]);
    std::fs::write(dir.path().join("devices.json"), spec.to_string()).unwrap();

    let design = std::fs::read_to_string(source.join("design.v"))
        .unwrap()
        .replace(
            "module leaf8(inout wire [3:0] f0);",
            "module leaf8(inout wire [3:0] f0, inout wire edge);",
        )
        .replace(
            "module design;",
            r#"(* blackbox, rt_spec = "composite.host.v1" *)
module host(inout wire nic); endmodule
(* blackbox, rt_spec = "composite.lead.v1" *)
module lead(inout wire a, b); endmodule
module design;
    wire a_nic, a_leaf, b_nic, b_leaf;
    host a(.nic(a_nic));
    host b(.nic(b_nic));
    lead lead_a(.a(a_nic), .b(a_leaf));
    lead lead_b(.a(b_nic), .b(b_leaf));"#,
        )
        .replace("leaf0(.f0(l0f))", "leaf0(.f0(l0f), .edge(a_leaf))")
        .replace("leaf1(.f0(l1f))", "leaf1(.f0(l1f), .edge(b_leaf))");
    let staged = dir.path().join("design.v");
    std::fs::write(&staged, design).unwrap();

    with_built(&staged, |cx, model, flat| {
        let graph_row = graph_no_bridges_row(flat)?;
        let details = graph_row.details.as_ref().unwrap();
        assert_eq!(details["fabric_cable_bridges"], 1, "{details}");

        let parts = fabric_engine::build::unit_graph::unit_parts(cx, model)
            .unwrap()
            .unwrap();
        let summary = fabric_engine::build::design_rows::bridges_row_of(cx, model, &parts)
            .unwrap()
            .unwrap();
        let composed = fabric_validate::graph::word_no_bridges(&summary);
        let differences = row_differences(&graph_row, &composed);
        assert!(differences.is_empty(), "{}", differences.join("; "));
        Ok(())
    })
    .unwrap();
}
