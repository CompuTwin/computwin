#![cfg(feature = "verilog")]
//! RT-ARCH-814 step 7f: the fabric's connected components, reachability and degree summaries
//! (`build::graph_fabric`) verified against graph checks on expanded `FabricDef` and closed-form
//! topology formulas, including the full 2GW without expansion.
#[path = "support/hyperscale_closed_form.rs"]
#[allow(dead_code)]
mod closed_form;
#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/mod.rs"]
mod corpus_checks;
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
    expand,
    graph_fabric::{
        fabric_components, least_hubs, least_members, switch_port_degrees, FabricComponents,
    },
    scoped, term_lower, BuildCx,
};
use fabric_model::{optical::ConstraintMode, FabricDef};
use fabric_verilog::{elaborate::Elaborator, project::Project};
use small_fabric::Small;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Duration,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct FabricCounts {
    compared: bool,
    unsupported: Option<String>,
    domains: usize,
    components: usize,
    members: u128,
    links: u128,
    failing_rows: usize,
    flat_rows_pass: Option<bool>,
}

fn elaborator() -> Elaborator {
    let mut elaborator = Elaborator::default();
    elaborator.limits.timeout = Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    elaborator
}

fn graph_rows(flat: &FabricDef) -> Result<BTreeMap<String, fabric_validate::CheckResult>, String> {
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
            lowered(&bare).map_err(|_| first)
        })
        .map_err(|e| format!("graph: {e:#}"))?;
    let checks = fabric_validate::graph::production_graph_checks_for(
        fabric_validate::domains::DomainDescriptors::from_fabric(flat),
    );
    let components = fabric_analysis::StaticComponentIndex::build(&graph)
        .map_err(|e| format!("components: {e}"))?;
    let report = fabric_validate::validate_all_prepared(&checks, Some(&components));
    Ok(report
        .checks()
        .iter()
        .map(|c| (c.check_name().to_owned(), c.clone()))
        .collect())
}

fn detail<'a>(row: &'a fabric_validate::CheckResult, key: &str) -> Option<&'a serde_json::Value> {
    row.details.as_ref().and_then(|d| d.get(key))
}

fn same_verdict(
    name: &str,
    mine_passes: bool,
    flat: &fabric_validate::CheckResult,
) -> Result<(), String> {
    if flat.passed != mine_passes {
        return Err(format!(
            "{name}: composed {} vs graph {}: {}",
            if mine_passes { "passes" } else { "fails" },
            if flat.passed { "passes" } else { "fails" },
            flat.message
        ));
    }
    Ok(())
}

fn parts_of(fc: &FabricComponents, d: usize) -> Vec<u128> {
    let mut parts: Vec<u128> = fc
        .components
        .iter()
        .filter_map(|c| c.members.get(&d).copied())
        .collect();
    parts.extend(std::iter::repeat_n(1, fc.domains[d].unattached as usize));
    parts
}

fn verify_fabric(cx: &BuildCx<'_>, flat: &FabricDef) -> Result<FabricCounts, String> {
    let fc = fabric_components(cx).map_err(|e| format!("fabric_components: {e:#}"))?;
    let mut counts = FabricCounts {
        unsupported: fc.unsupported.clone(),
        ..Default::default()
    };
    if fc.unsupported.is_some() {
        counts.flat_rows_pass = graph_rows(flat).ok().map(|rows| {
            [
                "graph.full_mesh_reachability",
                "graph.fabric_only_reachability",
                "graph.no_partitions",
                "graph.uniform_degree",
            ]
            .iter()
            .all(|name| rows.get(*name).is_none_or(|r| r.passed))
        });
        return Ok(counts);
    }
    let rows = graph_rows(flat)?;
    let row = |name: &str| -> Result<&fabric_validate::CheckResult, String> {
        rows.get(name)
            .ok_or_else(|| format!("graph checks give no {name}"))
    };
    let mut non_nic = false;
    let nics: BTreeSet<&str> = flat.nic_port_paths().collect();
    if flat.required_reachability_domains.is_empty() {
        let attached_ends: BTreeSet<&str> = flat
            .connections
            .iter()
            .flat_map(|c| [c.src_path.as_str(), c.dst_path.as_str()])
            .collect();
        let attached = nics.iter().filter(|p| attached_ends.contains(**p)).count() as u128;
        let lone = nics.len() as u128 - attached;
        let mine = fc.domains.first().map_or(0, |d| d.members);
        if mine != attached || fc.lone != lone || fc.domains.len() != usize::from(attached > 0) {
            return Err(format!(
                "inferred domains: {mine} attached NIC ports and {} lone composed, {attached} and {lone} expanded",
                fc.lone
            ));
        }
        counts.members = attached + lone;
    } else {
        if flat.required_reachability_domains.len() != fc.domains.len() {
            return Err(format!(
                "{} domains composed and {} expanded",
                fc.domains.len(),
                flat.required_reachability_domains.len()
            ));
        }
        for (d, (key, members)) in flat.required_reachability_domains.iter().enumerate() {
            let mine = &fc.domains[d];
            if *key != mine.name || members.len() as u128 != mine.members {
                return Err(format!(
                    "domain {}: {} members composed, {key} with {} expanded",
                    mine.name,
                    mine.members,
                    members.len()
                ));
            }
            non_nic |= members.iter().any(|m| !nics.contains(m.as_str()));
            counts.members += mine.members;
        }
    }
    counts.domains = fc.domains.len();
    counts.components = fc.components.len();
    counts.links = fc.links;

    let mesh = row("graph.full_mesh_reachability")?;
    let failing: Vec<usize> = (0..fc.domains.len())
        .filter(|d| fc.domains[*d].parts() > 1)
        .collect();
    same_verdict("graph.full_mesh_reachability", failing.is_empty(), mesh)?;
    if !failing.is_empty() {
        counts.failing_rows += 1;
        let mut unreachable = 0u128;
        let mut affected = 0u128;
        let mut cut: BTreeSet<usize> = BTreeSet::new();
        let mut lone = 0u128;
        for d in &failing {
            let n = fc.domains[*d].members;
            unreachable += n * (n - 1) / 2
                - parts_of(&fc, *d)
                    .iter()
                    .map(|s| s * (s.max(&1) - 1) / 2)
                    .sum::<u128>();
            affected += n;
            cut.extend(fc.domains[*d].components.iter().copied());
            lone += fc.domains[*d].unattached;
        }
        let want = |key: &str| detail(mesh, key).and_then(|v| v.as_u64()).map(u128::from);
        if want("unreachable_count") != Some(unreachable)
            || want("affected_compute_vertices") != Some(affected)
        {
            return Err(format!(
                "full mesh: {unreachable} unreachable pairs of {affected} members composed, graph {:?} of {:?}",
                want("unreachable_count"),
                want("affected_compute_vertices")
            ));
        }
        let flat_cut = detail(mesh, "cut")
            .and_then(|c| c.get("components"))
            .and_then(|c| c.as_u64());
        if flat_cut.map(u128::from) != Some(cut.len() as u128 + lone) {
            return Err(format!(
                "full mesh: failing domains cut into {} components composed, graph {flat_cut:?}",
                cut.len() as u128 + lone
            ));
        }
    }

    let fabric_only = row("graph.fabric_only_reachability")?;
    if non_nic {
        counts.compared = true;
    } else {
        same_verdict(
            "graph.fabric_only_reachability",
            failing.is_empty(),
            fabric_only,
        )?;
        if fabric_only.severity != mesh.severity {
            return Err(format!(
                "full mesh and fabric only differ in severity: {:?} and {:?}",
                mesh.severity, fabric_only.severity
            ));
        }
    }

    let partitions = row("graph.no_partitions")?;
    let mut sizes = fc.component_sizes();
    sizes.extend(std::iter::repeat_n(1, fc.lone_members() as usize));
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    let mut shorts = 0usize;
    for c in &fc.components {
        if c.members.values().filter(|n| **n > 0).count() > 1 {
            shorts += 1;
        }
    }
    let flat_shorts = detail(partitions, "shorts")
        .or_else(|| detail(partitions, "accepted_shorts"))
        .and_then(|s| s.as_array())
        .map(|s| s.len());
    if let Some(flat_shorts) = flat_shorts {
        if flat_shorts != shorts {
            return Err(format!(
                "no_partitions: {shorts} components joined between domains composed, {flat_shorts} graph"
            ));
        }
    } else if shorts > 0 && flat.required_reachability_domains.len() > 1 {
        if fabric_validate::domains::DomainDescriptors::from_fabric(flat).origin()
            == fabric_validate::domains::DomainOrigin::Authored
        {
            return Err(format!(
                "no_partitions: {shorts} components joined between domains composed, graph row names none: {}",
                partitions.message
            ));
        }
    } else if let Some(cut) = detail(partitions, "cut").filter(|c| !c.is_null()) {
        let total = cut["components"].as_u64().unwrap_or(0) as usize;
        let listed: Vec<u64> = cut["listed"]
            .as_array()
            .map(|l| {
                l.iter()
                    .filter_map(|e| e["member_count"].as_u64())
                    .collect()
            })
            .unwrap_or_default();
        let nonzero: Vec<u128> = listed
            .iter()
            .filter(|n| **n > 0)
            .map(|n| u128::from(*n))
            .collect();
        let mine: Vec<u128> = sizes.iter().take(nonzero.len()).copied().collect();
        let mut want = nonzero.clone();
        want.sort_unstable_by(|a, b| b.cmp(a));
        if mine != want || (listed.len() == total && nonzero.len() != sizes.len()) {
            return Err(format!(
                "no_partitions: components with members have sizes {sizes:?} composed, graph cut lists {listed:?} of {total}"
            ));
        }
        if total < sizes.len() {
            return Err(format!(
                "no_partitions: {} components hold a member and graph cut has {total}",
                sizes.len()
            ));
        }
    } else if let Some(n) = detail(partitions, "num_components").and_then(|n| n.as_u64()) {
        if (n as usize) < sizes.len() {
            return Err(format!(
                "no_partitions: {} components hold a member and graph row counts {n}",
                sizes.len()
            ));
        }
    }

    let degrees = switch_port_degrees(cx).map_err(|e| format!("switch_port_degrees: {e:#}"))?;
    let uniform = row("graph.uniform_degree")?;
    let non_uniform = degrees.non_uniform();
    same_verdict("graph.uniform_degree", non_uniform.is_empty(), uniform)?;
    if !non_uniform.is_empty() {
        counts.failing_rows += 1;
        let flat_tiers = detail(uniform, "non_uniform_tiers")
            .and_then(|t| t.as_array())
            .cloned()
            .unwrap_or_default();
        let mine: Vec<(String, Vec<(u128, u128)>)> = non_uniform
            .iter()
            .map(|t| {
                (
                    t.name.clone(),
                    t.degrees
                        .iter()
                        .map(|(d, n)| (u128::from(*d), *n))
                        .collect(),
                )
            })
            .collect();
        let want: Vec<(String, Vec<(u128, u128)>)> = flat_tiers
            .iter()
            .map(|t| {
                (
                    t["tier"].as_str().unwrap_or_default().to_owned(),
                    t["degree_distribution"]
                        .as_array()
                        .map(|l| {
                            l.iter()
                                .map(|e| {
                                    (
                                        u128::from(e["degree"].as_u64().unwrap_or(0)),
                                        u128::from(e["count"].as_u64().unwrap_or(0)),
                                    )
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                )
            })
            .collect();
        if mine != want {
            return Err(format!(
                "uniform_degree: tiers {mine:?} composed vs {want:?} graph"
            ));
        }
    }
    counts.compared = true;
    Ok(counts)
}

/// Evaluate, lower, enforce hop reachability bounds, and expand `design` for analytical & graph verification.
fn with_built<T>(
    design: &Path,
    body: impl FnOnce(&BuildCx<'_>, &FabricDef) -> Result<T, String>,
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
    composed_bounds::decide(&cx, Some(&model), &evaluated, ConstraintMode::Strict)
        .map_err(|e| format!("bounds: {e:#}"))?;
    let flat = expand::expand_derived(&model, &cx).map_err(|e| format!("expand: {e:#}"))?;
    body(&cx, &flat)
}

/// Run `body` on the term track of `design` alone (no expansion).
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

fn compare(label: &str, design: &Path) -> (FabricCounts, FabricComponents) {
    with_built(design, |cx, flat| {
        let counts = verify_fabric(cx, flat)?;
        let fc = fabric_components(cx).map_err(|e| format!("{e:#}"))?;
        eprintln!(
            "graph_fabric {label}: {counts:?} components={} links={}",
            fc.components.len(),
            fc.links
        );
        Ok((counts, fc))
    })
    .unwrap_or_else(|e| panic!("{label}: {e}"))
}

// ---------------------------------------------------------------------------------------------
// The 2GW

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

/// What every plane of a 2GW build holds, by the closed form: the members (one lane of every
/// node), the anchors (one leaf per row of every hall) and the spines.
fn check_2gw(cx: &BuildCx<'_>, cfg: &Cfg) -> FabricComponents {
    let fc = fabric_components(cx).unwrap();
    assert!(fc.unsupported.is_none(), "{:?}", fc.unsupported);
    let planes = closed_form::PLANES;
    assert_eq!(fc.components.len(), planes);
    assert_eq!(fc.domains.len(), planes);
    let members = (cfg.node_lanes() / planes) as u128;
    let leaves = cfg.halls * cfg.rows;
    let spines: usize = cfg.spines() / planes;
    for (p, c) in fc.components.iter().enumerate() {
        assert_eq!(c.members.len(), 1, "component {p}");
        assert_eq!(
            *c.members.values().next().unwrap(),
            members,
            "component {p}"
        );
        assert_eq!(c.hubs as usize, leaves + spines, "component {p}");
    }
    for d in &fc.domains {
        assert_eq!(d.members, members);
        assert_eq!(d.components.len(), 1);
        assert_eq!(d.unattached, 0);
        assert!(d.declared);
    }
    assert_eq!(fc.links, (cfg.node_lanes() + cfg.uplink_lanes()) as u128);
    fc
}

/// The three least member paths of plane `p` by the closed form's path functions, in natural order.
fn least_members_of_plane(cfg: &Cfg, p: usize, k: usize) -> Vec<String> {
    let (face, o) = (p / 4, p % 4);
    let mut all = Vec::new();
    for hall in 0..cfg.halls {
        for row in 0..cfg.rows {
            for rack in 0..cfg.racks {
                for c in 0..closed_form::NODES {
                    let q = closed_form::NODES * (rack % 2) + c;
                    let y = (o + 4 - q % 4) % 4;
                    all.push(format!(
                        "{}/computers[{c}]/unit/n{face}_{y}",
                        cfg.node_rack_path(hall, row, rack)
                    ));
                }
            }
        }
    }
    all.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
    all.truncate(k);
    all
}

/// The least hub paths of plane `p`: its leaves and its spines.
fn least_hubs_of_plane(cfg: &Cfg, p: usize, k: usize) -> Vec<String> {
    let mut all = Vec::new();
    for hall in 0..cfg.halls {
        for row in 0..cfg.rows {
            all.push(format!(
                "{}/leaves[{}]/leaf",
                cfg.group_path(hall, row, p / 4),
                p % 4
            ));
        }
    }
    for h in 0..cfg.spine_halls {
        let (classes, m) = (cfg.ch(h), cfg.m());
        for class in 0..classes {
            for j in 0..m {
                let s = (p * classes + class) * m + j;
                all.push(format!("{}/spine", cfg.spine_rack_path(h, s)));
            }
        }
    }
    all.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
    all.truncate(k);
    all
}

fn check_least(cx: &BuildCx<'_>, cfg: &Cfg, fc: &FabricComponents) {
    let mut names: Vec<(String, usize)> = (0..closed_form::PLANES)
        .map(|p| (format!("plane{p}"), p))
        .collect();
    names.sort_by(|a, b| fabric_model::path_order::compare_paths(&a.0, &b.0));
    for (d, (name, p)) in names.iter().enumerate() {
        assert!(
            fc.domains[d].name.ends_with(name.as_str()),
            "{} is not {name}",
            fc.domains[d].name
        );
        let c = fc.domains[d].components[0];
        assert_eq!(
            least_members(cx, fc, c, d, 3).unwrap(),
            least_members_of_plane(cfg, *p, 3),
            "{name}"
        );
        assert_eq!(
            least_hubs(cx, fc, c, 3).unwrap(),
            least_hubs_of_plane(cfg, *p, 3),
            "{name}"
        );
    }
}

#[test]
fn the_reduced_2gw_matches_the_flat_checks_and_the_closed_form() {
    let cfg = reduced(2, 2, 2, 2, 2);
    let dir = stage_2gw(&cfg);
    let (counts, fc) = compare("2gw 2x2x2", &dir.path().join("design.v"));
    assert!(counts.compared, "{counts:?}");
    assert_eq!(fc.components.len(), 32);
    for c in &fc.components {
        assert_eq!(c.members.values().copied().collect::<Vec<_>>(), [144]);
    }
    assert_eq!(fc.links, (cfg.node_lanes() + cfg.uplink_lanes()) as u128);
    with_term_cx(&dir.path().join("design.v"), |cx| {
        let fc = check_2gw(cx, &cfg);
        check_least(cx, &cfg, &fc);
        let own = cx
            .get::<fabric_engine::build::skeleton::Skeleton>(Whole)
            .unwrap();
        let all = cx
            .get::<fabric_engine::build::skeleton::SkeletonAll>(Whole)
            .unwrap();
        assert!(std::sync::Arc::ptr_eq(&own, &all));
        let computes = cx
            .counters()
            .into_iter()
            .filter(|(name, _)| name.starts_with("Skeleton"))
            .map(|(name, c)| (name, c.computes))
            .collect::<Vec<_>>();
        assert_eq!(computes, [("Skeleton", 1), ("SkeletonAll", 1)]);
    });
}

#[test]
fn the_2gw_of_two_halls_of_eight_rows_by_ten_racks_has_2880_members_a_plane() {
    let cfg = reduced(2, 2, 2, 8, 10);
    let dir = stage_2gw(&cfg);
    with_term_cx(&dir.path().join("design.v"), |cx| {
        let fc = check_2gw(cx, &cfg);
        assert_eq!(fc.domains[0].members, 2880);
        check_least(cx, &cfg, &fc);
        let degrees = switch_port_degrees(cx).unwrap();
        eprintln!("graph_fabric 2x8x10 degrees={degrees:?}");
    });
}

fn stage_200mw(project: &str) -> tempfile::TempDir {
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
    manifest["parameters"] = serde_json::json!({"ROWS": 2, "RACKS": 3, "LEAF_RACKS": 2,
        "UPLINKS": 30, "SPINES": 4});
    std::fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    dir
}

#[test]
fn the_small_200mw_designs_are_composed_and_equal_the_flat_checks() {
    for project in [
        "hyperscale-200mw",
        "hyperscale-200mw-structure",
        "hyperscale-200mw-planar",
        "hyperscale-200mw-planar-structure",
    ] {
        let dir = stage_200mw(project);
        let (counts, fc) = compare(project, &dir.path().join("design.v"));
        assert!(counts.compared, "{project}: {counts:?}");
        assert!(fc.unsupported.is_none(), "{project}: {:?}", fc.unsupported);
    }
}

#[test]
fn the_full_2gw_fabric_is_composed_within_its_budget() {
    let Some(cost) = isolated::run("the_full_2gw_fabric_is_composed_within_its_budget", || {
        let cfg = closed_form::FULL;
        let design = root().join("tests/fixtures/verilog/hyperscale-2gw/design.v");
        let started = std::time::Instant::now();
        with_term_cx(&design, |cx| {
            let elaborated = started.elapsed().as_secs_f64();
            let t = std::time::Instant::now();
            let fc = check_2gw(cx, &cfg);
            let fabric = t.elapsed().as_secs_f64();
            let t = std::time::Instant::now();
            for d in 0..fc.domains.len() {
                let c = fc.domains[d].components[0];
                assert_eq!(least_members(cx, &fc, c, d, 3).unwrap().len(), 3);
                assert_eq!(least_hubs(cx, &fc, c, 3).unwrap().len(), 3);
            }
            let least = t.elapsed().as_secs_f64();
            let t = std::time::Instant::now();
            let degrees = switch_port_degrees(cx).unwrap();
            let degree = t.elapsed().as_secs_f64();
            eprintln!(
                "graph_fabric 2gw: elaborate {elaborated:.2} s, fabric_components {fabric:.2} s, least {least:.2} s, degrees {degree:.2} s; components={} hubs={} members={} links={} tiers={:?}",
                fc.components.len(),
                fc.components[0].hubs,
                fc.domains[0].members,
                fc.links,
                degrees.tiers
            );
            assert!(degrees.non_uniform().is_empty(), "{degrees:?}");
            let sk = cx
                .get::<fabric_engine::build::skeleton::SkeletonAll>(Whole)
                .unwrap();
            eprintln!("graph_fabric 2gw: skeleton stats {:?}", sk.stats);
        });
    }) else {
        return;
    };
    assert!(cost.seconds < 120.0, "took {:.1} s", cost.seconds);
    assert!(cost.peak_mib < 2048, "peaked at {} MiB", cost.peak_mib);
}

#[test]
fn the_full_2gw_least_members_and_hubs_equal_the_closed_form() {
    let cfg = closed_form::FULL;
    let design = root().join("tests/fixtures/verilog/hyperscale-2gw/design.v");
    with_term_cx(&design, |cx| {
        let fc = check_2gw(cx, &cfg);
        check_least(cx, &cfg, &fc);
    });
}

// ---------------------------------------------------------------------------------------------
// Small designs: the mutations and the random designs

fn compare_small(label: &str, design: &Small) -> (FabricCounts, FabricComponents) {
    let (_base, dir) = design.stage(&root());
    compare(label, &dir.join("design.v"))
}

#[test]
fn a_complete_small_design_is_two_components_and_matches_the_flat_checks() {
    let (counts, fc) = compare_small("small complete", &Small::complete(4, 2, 2));
    assert!(counts.compared, "{counts:?}");
    assert_eq!(fc.components.len(), 2);
    assert!(fc.domains.iter().all(|d| d.parts() == 1));
    assert_eq!(fc.links, 8 + 8);
}

#[test]
fn cutting_the_uplinks_of_one_leaf_splits_the_domain_as_the_flat_row_does() {
    let mut design = Small::complete(4, 2, 2);
    design.domains = small_fabric::Domains::Inferred;
    design.up[0][0] = vec![false; 2];
    let (counts, fc) = compare_small("small cut leaf", &design);
    assert!(counts.compared, "{counts:?}");
    assert_eq!(fc.domains.len(), 1);
    assert!(!fc.domains[0].declared);
    assert_eq!(fc.domains[0].parts(), 3);
    assert_eq!(fc.components.len(), 3);
    assert_eq!(counts.failing_rows, 1);
}

#[test]
fn a_member_without_a_cable_is_a_part_of_its_own() {
    let mut design = Small::complete(4, 2, 2);
    design.domains = small_fabric::Domains::Inferred;
    design.nic[3][1] = false;
    let (counts, fc) = compare_small("small open NIC", &design);
    assert!(counts.compared, "{counts:?}");
    assert_eq!(fc.lone, 1);
    assert_eq!(fc.domains[0].members, 7);
    assert_eq!(fc.domains[0].parts(), 2);
}

#[test]
fn a_declared_domain_of_one_uncabled_member_is_a_lone_component() {
    let mut design = Small::complete(2, 1, 1);
    design.domains = small_fabric::Domains::Singles;
    design.nic[0][1] = false;
    let (counts, fc) = compare_small("small lone declared", &design);
    assert!(counts.compared, "{counts:?}");
    assert_eq!(fc.domains.len(), 4);
    assert_eq!(fc.lone_members(), 1);
    assert!(fc.domains.iter().all(|d| d.parts() == 1));
}

#[test]
fn a_declared_domain_that_a_missing_cable_cuts_is_refused_by_the_build() {
    let mut design = Small::complete(4, 2, 2);
    design.nic[3][1] = false;
    let (_base, dir) = design.stage(&root());
    let error = with_built(&dir.join("design.v"), |_, _| Ok(()))
        .err()
        .expect("the build refuses");
    assert!(error.contains("not a finite hop distance"), "{error}");
}

#[test]
fn a_cable_between_two_planes_merges_their_components() {
    let (_, apart) = compare_small("small planes", &Small::complete(4, 2, 2));
    assert_eq!(apart.components.len(), 2);
    let mut design = Small::complete(4, 2, 2);
    design.joined = vec![0];
    let (counts, fc) = compare_small("small joined", &design);
    assert!(counts.compared, "{counts:?}");
    assert_eq!(fc.components.len(), 1);
    assert_eq!(fc.components[0].members.len(), 2);
}

#[test]
fn random_small_designs_match_the_flat_checks() {
    let seeds: u64 = std::env::var("GRAPH_FABRIC_SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(200);
    let (mut composed, mut refused) = (0, BTreeMap::<String, usize>::new());
    let (mut failing, mut parts, mut rejected) = (0, 0, 0);
    let mut errors = Vec::new();
    for seed in 0..seeds {
        let design = Small::random(seed);
        let (_base, dir) = design.stage(&root());
        let outcome = std::panic::catch_unwind(|| {
            with_built(&dir.join("design.v"), |cx, flat| verify_fabric(cx, flat))
        });
        match outcome {
            Ok(Ok(counts)) if counts.compared => {
                composed += 1;
                failing += counts.failing_rows;
                parts += counts.components;
            }
            Ok(Ok(counts)) => {
                *refused
                    .entry(counts.unsupported.unwrap_or_default())
                    .or_default() += 1
            }
            Ok(Err(e)) if e.contains("not a finite hop distance") => rejected += 1,
            Ok(Err(e)) => errors.push(format!("seed {seed} {design:?}: {e}")),
            Err(_) => errors.push(format!("seed {seed} {design:?}: panicked")),
        }
    }
    eprintln!(
        "graph_fabric random: {seeds} designs, {composed} composed ({failing} failing rows, {parts} components), {rejected} refused by hop reachability, refused {refused:?}"
    );
    assert!(
        errors.is_empty(),
        "{} disagreements:\n{}",
        errors.len(),
        errors.join("\n")
    );
    assert!(composed * 2 > seeds as usize, "too few composed designs");
    assert!(
        failing >= seeds as usize / 20,
        "too few failing rows were compared"
    );
}

#[test]
fn uncabled_computer_domains_keep_the_same_components_at_every_population() {
    for (copies, switch_port) in [(3, false), (4097, false), (3, true)] {
        let fixture = Small::complete(2, 1, 1);
        let (_base, dir) = fixture.stage(&root());
        let source = fixture.verilog().replace(
            "module design; network net(); endmodule",
            &format!("module idle; wire port; rt_server host(.uplink(port)); endmodule\n\
                module design; network net(); genvar i; generate for (i=0;i<{copies};i=i+1) begin: units\n\
                idle unit(); end endgenerate endmodule"),
        );
        let source = if switch_port {
            source.replace(
                "wire port; rt_server host(.uplink(port));",
                "wire [15:0] port; rt_leaf16 host(.p(port));",
            )
        } else {
            source
        };
        std::fs::write(dir.join("design.v"), source).unwrap();
        let script = fixture.constraints()
            + "\ncurrent_block idle {\ncreate_network_domain solo\n\
            set_property RT_REACHABILITY_TERMINALS [get_pins host/uplink] [get_domains solo]\n}\n";
        let script = if switch_port {
            script.replace("get_pins host/uplink", "get_pins {host/p[2]}")
        } else {
            script
        };
        std::fs::write(dir.join("constraints.tcl"), script).unwrap();
        let design = dir.join("design.v");
        if copies == 3 && !switch_port {
            let (counts, _) = compare("uncabled domain placements", &design);
            assert!(counts.compared, "{counts:?}");
        }
        with_term_cx(&design, |cx| {
            let result = fabric_components(cx).unwrap();
            if switch_port {
                let refusal = result
                    .unsupported
                    .expect("an unattached switch port is not an isolated NIC");
                assert_eq!(refusal, "units[0]/unit/host/p2, a member of domain domain:units%5B0%5D%2Funit%3Asolo, has no cable and is no port of a computer");
                return;
            }
            assert!(result.unsupported.is_none(), "{:?}", result.unsupported);
            assert_eq!(result.lone_members(), copies as u128);
            assert_eq!(
                result
                    .domains
                    .iter()
                    .filter(|domain| domain.unattached == 1 && domain.parts() == 1)
                    .count(),
                copies
            );
        });
    }
}
