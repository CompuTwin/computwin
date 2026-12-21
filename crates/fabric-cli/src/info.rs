//! `computwin info` on a sealed term model (RT-ARCH-1034). Stored vertex and edge
//! counts include the physical topology. The degree fold joins the incidences of
//! each terminal through placement wires and aliases without opening a flat graph.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result};
use fabric_engine::model_store::StoredModel;
use fabric_engine::term_graph::local_graph::{
    LocalGraphs, PhysicalDegrees, PhysicalKind, PortNode, TierRole, VClass,
};
use fabric_graph::NodeType;
use fabric_model::normalized::{Table, TermKey};

use crate::cmd::{degree_lines, info_header, kind_line, reachability_line, tier_line};
/// What `info` can say of a term model: the served lines (blank entries separate the blocks), the
/// blocks it refuses with the table each needs, and how many stored rows it read.
pub(crate) struct Served {
    pub lines: Vec<String>,
    pub refused: Vec<String>,
    #[cfg_attr(not(test), allow(dead_code))]
    pub rows_read: usize,
}

/// The own vertices of one part type, by kind, tier and class.
#[derive(Default, Clone, Copy)]
struct Own {
    ports: u64,
    crossbars: u64,
    leaf: u64,
    spine: u64,
    core: u64,
    generic: u64,
    internal_nets: u64,
    internal_terminals: u64,
}

pub(crate) fn served(dir: &Path) -> Result<Served> {
    use fabric_engine::model_store::physical;
    use fabric_engine::term_graph::failure_checks::FailureCheck;
    use std::sync::Arc;

    let (_, db) = crate::term_graph::verify_model_pair_with(dir, "info", physical::open_sealed)?;
    let primary = Arc::new(physical::load_primary(&db)?);
    if let Some(census) = FailureCheck::prepare(Arc::clone(&primary))? {
        if let Some((local, degrees)) = census.device_degrees()? {
            // The packet domain reader verifies complete, disjoint NIC membership.
            let reachability = reachability_line(
                u64::try_from(census.domain_count())?,
                u64::try_from(census.nics)?,
            );
            return physical_info(
                &primary,
                &local,
                &degrees,
                &Ok(reachability),
                local.info.iter().map(Vec::len).sum(),
            );
        }
    }
    let stored = physical::load_for_graph(&db)?;
    let local = physical_graphs(&stored)?;
    let degrees = local.physical_degrees(&[])?;
    let reachability = saved_reachability(&stored, Some(&local));
    physical_info(
        &stored,
        &local,
        &degrees,
        &reachability,
        stored.graph.row_count("tg_vertex"),
    )
}

fn design_name(stored: &StoredModel) -> Result<&str> {
    stored
        .model
        .root_facts
        .get("name")
        .and_then(|value| value.as_str())
        .context("the model records no design name")
}

fn physical_graphs(stored: &StoredModel) -> Result<LocalGraphs> {
    use fabric_engine::term_graph::local_graph::rows_with_logical_incidence;
    let rows = rows_with_logical_incidence(&stored.model, &stored.graph)?;
    fabric_model::stage_timing::mark("info_term_rows");
    let local = LocalGraphs::from_owned_rows(rows, i64::from(stored.model.root.0))?;
    fabric_model::stage_timing::mark("info_local_graphs");
    Ok(local)
}

fn saved_reachability(stored: &StoredModel, local: Option<&LocalGraphs>) -> Result<String> {
    let model = &stored.model;
    let declared = model.rows.keys().any(|row| row.table == Table::DomainDecls);
    let (domains, members) = if declared {
        let totals = fabric_engine::build::domains::domain_totals(model, model)?;
        (totals.domains, totals.members)
    } else {
        let local = local.context("the stored graph does not prove terminal attachment")?;
        anyhow::ensure!(
            stored.graph.row_count("tg_chain") != 0 || stored.graph.row_count("tg_closed") == 0,
            "closed links are missing their stored chain incidences"
        );
        let nics = local.inferred_nic_incidence();
        let global = u128::from(nics.attached > 0 || nics.unattached == 0);
        (global + nics.unattached, nics.attached + nics.unattached)
    };
    Ok(reachability_line(
        u64::try_from(domains)?,
        u64::try_from(members)?,
    ))
}

fn append_reachability(
    lines: &mut Vec<String>,
    refused: &mut Vec<String>,
    report: &Result<String>,
) {
    match report {
        Ok(line) => lines.extend([String::new(), line.clone()]),
        Err(error) => refused.push(format!("Reachability ({error:#})")),
    }
}

/// Physical graphs are counted from effective variants. The older root rollup
/// counts device ports, but cannot account for terminal ends or internal topology.
fn physical_info(
    stored: &StoredModel,
    graphs: &LocalGraphs,
    degrees: &PhysicalDegrees,
    reachability: &Result<String>,
    rows_read: usize,
) -> Result<Served> {
    let name = design_name(stored)?;
    let mut kinds = BTreeMap::<usize, u128>::new();
    let mut own = BTreeMap::<i64, Own>::new();
    let mut placements = BTreeMap::new();
    let (mut nets, mut terminals) = (0u128, 0u128);
    for (&id, &term) in &graphs.ids {
        let copies = stored.placements(TermKey(u32::try_from(id)?))?;
        if copies == 0 {
            continue;
        }
        placements.insert(id, copies);
        let entry = own.entry(id).or_default();
        for vertex in &graphs.info[term] {
            let kind = match vertex.physical_kind {
                PhysicalKind::Net => {
                    nets += copies;
                    entry.internal_nets += 1;
                    continue;
                }
                PhysicalKind::Terminal => {
                    terminals += copies;
                    entry.internal_terminals += 1;
                    continue;
                }
                PhysicalKind::Crossbar => {
                    entry.crossbars += 1;
                    NodeType::CrossbarPort
                }
                PhysicalKind::Port => {
                    entry.ports += 1;
                    match vertex.tier {
                        Some(TierRole::Leaf) => entry.leaf += 1,
                        Some(TierRole::Spine) => entry.spine += 1,
                        Some(TierRole::Core) => entry.core += 1,
                        Some(TierRole::Other) => entry.generic += 1,
                        None => {}
                    }
                    match (vertex.node, vertex.class, vertex.tier) {
                        (PortNode::NvSwitchPort, _, _) => NodeType::NvSwitchPort,
                        (PortNode::NvlinkPort, _, _) => NodeType::GenericPort,
                        (_, VClass::Endpoint, _) => NodeType::ComputeNic,
                        (_, _, Some(TierRole::Leaf)) => NodeType::LeafPort,
                        (_, _, Some(TierRole::Spine)) => NodeType::SpinePort,
                        (_, _, Some(TierRole::Core)) => NodeType::CorePort,
                        (_, _, Some(TierRole::Other)) => NodeType::GenericPort,
                        _ => anyhow::bail!("a stored physical port has no class or tier"),
                    }
                }
            };
            *kinds.entry(kind as usize).or_default() += copies;
        }
    }
    let vertices = kinds.values().sum::<u128>() + nets + terminals;
    let (min, max, average, counted) = degree_statistics(&degrees.histogram).unwrap_or_default();
    let incidences = degrees
        .histogram
        .iter()
        .map(|(&degree, copies)| u128::from(degree) * copies)
        .sum::<u128>();
    anyhow::ensure!(
        vertices == counted && incidences % 2 == 0,
        "physical degree totals disagree with owned vertices"
    );
    let mut lines = info_header(
        name,
        u64::try_from(vertices)?,
        Some(u64::try_from(incidences / 2)?),
    );
    lines.extend([String::new(), "Vertex kinds:".to_owned()]);
    for kind in NodeType::ALL {
        if let Some(&count) = kinds.get(&(kind as usize)) {
            lines.push(kind_line(&format!("{kind:?}"), u64::try_from(count)?));
        }
    }
    let other = terminals
        .checked_sub(degrees.endpoint_terminals)
        .context("more endpoint terminals than owned terminals")?;
    for (name, count) in [
        ("endpoint_terminal", degrees.endpoint_terminals),
        ("net", nets),
        ("terminal", other),
    ] {
        if count > 0 {
            lines.push(kind_line(name, u64::try_from(count)?));
        }
    }
    lines.extend([String::new(), "Switch tiers:".to_owned()]);
    lines.extend(
        tier_lines(&stored.model, &stored.bindings, &own, &placements)
            .map_err(anyhow::Error::msg)?,
    );
    let mut refused = Vec::new();
    append_reachability(&mut lines, &mut refused, reachability);
    lines.extend([String::new(), "Degree statistics (exact):".to_owned()]);
    lines.extend(degree_lines(min, max, average));
    Ok(Served {
        lines,
        refused,
        rows_read,
    })
}

/// Composite switches can own internal vertices whose names lie under child
/// cells. It is safe to count them with the switch when those cells cannot own
/// any separate vertices or switches, including in their effective variants.
fn subtree_has_separate_tier_members(
    model: &fabric_model::normalized::Model,
    occupied: &BTreeSet<TermKey>,
    memo: &mut BTreeMap<TermKey, bool>,
    term: TermKey,
) -> bool {
    if let Some(&has_members) = memo.get(&term) {
        return has_members;
    }
    let has_members = occupied.contains(&term)
        || model
            .cells_of(term)
            .iter()
            .any(|cell| subtree_has_separate_tier_members(model, occupied, memo, cell.child));
    memo.insert(term, has_members);
    has_members
}

/// Each generic switch class keeps its named binding even though the graph
/// role flag is shared with other generic tiers.
fn named_generic_tiers(
    model: &fabric_model::normalized::Model,
    bindings: &fabric_engine::model_store::TermBindings,
    own: &BTreeMap<i64, Own>,
    placements: &BTreeMap<i64, u128>,
    names: &[&str],
) -> Result<BTreeMap<String, (u128, u128)>> {
    let mut by_name: BTreeMap<String, (u128, u128)> = names
        .iter()
        .map(|name| ((*name).to_owned(), (0, 0)))
        .collect();
    anyhow::ensure!(
        by_name.len() == names.len(),
        "the generic tier names are not distinct"
    );
    let mut occupied = BTreeSet::new();
    let mut mark_occupied = |term: TermKey| {
        occupied.insert(term);
        occupied.extend(model.terms[&term].variant_of);
    };
    for (&term, rows) in own {
        if rows.ports + rows.crossbars + rows.internal_nets + rows.internal_terminals > 0 {
            mark_occupied(TermKey(u32::try_from(term)?));
        }
    }
    for key in model.rows.keys().filter(|key| key.table == Table::Switches) {
        mark_occupied(key.term);
    }
    let mut subtree_members = BTreeMap::new();
    for (&term, rows) in own.iter().filter(|(_, rows)| rows.generic != 0) {
        let copies = placements[&term];
        if copies == 0 {
            continue;
        }
        let term = TermKey(u32::try_from(term)?);
        anyhow::ensure!(
            !model.cells_of(term).iter().any(|cell| {
                subtree_has_separate_tier_members(model, &occupied, &mut subtree_members, cell.child)
            }),
            "generic tier ownership extends below a switch term with separate descendant vertices or switches"
        );
        let base = model.terms[&term].variant_of.unwrap_or(term);
        let binding = bindings
            .terms
            .get(&base)
            .with_context(|| format!("generic switch term {} has no saved binding", term.0))?;
        let part = fabric_engine::verilog_persistence::bound_from_tables(
            &bindings.specifications,
            &bindings.bindings,
            binding,
        )?;
        let name = serde_json::to_value(part.specification.switch_tier)?;
        let name = name
            .as_str()
            .context("a generic switch has no bound tier name")?;
        let totals = by_name.get_mut(name).with_context(|| {
            format!("bound generic tier {name:?} is absent from the tier table")
        })?;
        anyhow::ensure!(
            rows.ports == rows.generic,
            "the generic switch term has unclassified ports"
        );
        totals.0 += copies;
        totals.1 += copies
            * u128::from(
                rows.ports + rows.crossbars + rows.internal_nets + rows.internal_terminals,
            );
    }
    // Each physical switch must be present in the authored switch population
    // as well as in the term graph. This also rules out a zero-port switch
    // disappearing from the vertex-derived census.
    let mut authored = BTreeMap::<&str, u128>::new();
    for (key, row) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Switches)
    {
        let Some(name) = row["tier"]
            .as_str()
            .filter(|name| by_name.contains_key(*name))
        else {
            continue;
        };
        *authored.entry(name).or_default() +=
            model.placement_counts.get(&key.term).copied().unwrap_or(0);
    }
    anyhow::ensure!(
        by_name
            .iter()
            .all(|(name, (switches, _))| *switches
                == authored.get(name.as_str()).copied().unwrap_or(0)),
        "the bound generic switch counts disagree with the stored switch rows"
    );
    Ok(by_name)
}

fn tier_lines(
    model: &fabric_model::normalized::Model,
    bindings: &fabric_engine::model_store::TermBindings,
    own: &BTreeMap<i64, Own>,
    placements: &BTreeMap<i64, u128>,
) -> std::result::Result<Vec<String>, String> {
    use fabric_model::{normalized::RowKey, schema::NodeKind};
    use serde::Deserialize;

    // Empty tier tables can be omitted. Auxiliary switches have no tier in GraphIR.
    let only_auxiliary_switches = || {
        model
            .rows
            .iter()
            .filter(|(key, _)| key.table == Table::Switches)
            .all(|(key, row)| {
                row["path"]
                    .as_str()
                    .and_then(|path| {
                        model.rows.get(&RowKey {
                            term: key.term,
                            table: Table::AuxiliarySwitchKinds,
                            key: path.to_owned(),
                        })
                    })
                    .is_some_and(|kind| NodeKind::deserialize(kind).is_ok())
            })
    };
    let tiers = match model.root_facts.get("switch_tiers") {
        Some(serde_json::Value::Array(tiers)) => tiers,
        None if only_auxiliary_switches()
            && own.values().all(|term| {
                term.leaf == 0 && term.spine == 0 && term.core == 0 && term.generic == 0
            }) =>
        {
            return Ok(vec!["  none".to_owned()]);
        }
        None => return Err("the model records no switch_tiers fact".to_owned()),
        Some(_) => return Err("the model records a malformed switch_tiers fact".to_owned()),
    };
    if tiers.is_empty() {
        return Ok(vec!["  none".to_owned()]);
    }
    let generic_names: Vec<_> = tiers
        .iter()
        .filter(|tier| tier["role"] == "generic")
        .map(|tier| tier["name"].as_str().unwrap_or_default())
        .collect();
    let named = if generic_names.len() > 1 {
        named_generic_tiers(model, bindings, own, placements, &generic_names)
            .map_err(|error| format!("{error:#}"))?
    } else {
        BTreeMap::new()
    };
    let mut lines = Vec::new();
    let mut roles = Vec::new();
    for (ordinal, tier) in tiers.iter().enumerate() {
        let name = tier["name"].as_str().unwrap_or_default();
        let role = tier["role"].as_str().unwrap_or_default();
        let (label, pick): (&str, fn(&Own) -> u64) = match role {
            "leaf" => ("Leaf", |o| o.leaf),
            "spine" => ("Spine", |o| o.spine),
            "core" => ("Core", |o| o.core),
            "generic" => ("Generic", |o| o.generic),
            other => return Err(format!("the tier role {other:?} has no flag in tg_vertex")),
        };
        if role != "generic" && roles.contains(&role) {
            return Err(format!("two tiers have the role {role:?}"));
        }
        roles.push(role);
        let (switches, vertices) = named.get(name).copied().unwrap_or_else(|| {
            own.iter().filter(|(_, rows)| pick(rows) > 0).fold(
                (0, 0),
                |(switches, vertices), (term, rows)| {
                    let count = placements[term];
                    let owned =
                        rows.ports + rows.crossbars + rows.internal_nets + rows.internal_terminals;
                    (switches + count, vertices + count * u128::from(owned))
                },
            )
        });
        lines.push(tier_line(
            ordinal as u32,
            name,
            label,
            u64::try_from(switches).map_err(|_| "switches over 2^64".to_owned())?,
            u64::try_from(vertices).map_err(|_| "vertices over 2^64".to_owned())?,
        ));
    }
    Ok(lines)
}

/// `info` on a term model: the served lines, then (when a block is refused) the refusal naming
/// each block it cannot serve, with a non-zero exit.
pub(crate) fn info_of_term_model(dir: &Path) -> Result<()> {
    let served = served(dir)?;
    for line in &served.lines {
        println!("{line}");
    }
    println!();
    if served.refused.is_empty() {
        return Ok(());
    }
    anyhow::bail!(
        "info does not serve these blocks from the term model yet: {}",
        served.refused.join("; ")
    )
}

/// A physical degree and the number of vertices having that degree.
pub(crate) type DegreeHistogram = BTreeMap<u64, u128>;

/// The exact minimum, maximum and average degree of every vertex, by arithmetic over the
/// histogram (the average is the sum of degree times count over the vertices); `None` when the
/// histogram holds no vertex.
pub(crate) fn degree_statistics(histogram: &DegreeHistogram) -> Option<(u64, u64, f64, u128)> {
    let (mut min, mut max, mut sum, mut vertices) = (u64::MAX, 0u64, 0u128, 0u128);
    for (degree, count) in histogram {
        if *count == 0 {
            continue;
        }
        min = min.min(*degree);
        max = max.max(*degree);
        sum += u128::from(*degree) * count;
        vertices += count;
    }
    (vertices > 0).then(|| (min, max, sum as f64 / vertices as f64, vertices))
}

#[cfg(test)]
mod degree_tests {
    use super::*;
    use std::sync::Arc;

    fn query_graph_of(model_dir: &Path) -> (tempfile::TempDir, fabric_graph::FabricGraph) {
        let (stored, _) = crate::term_analyze::load_verified_with_seal(model_dir).unwrap();
        crate::term_query_graph::open(Arc::new(stored)).unwrap()
    }

    #[test]
    fn lane_shuffle_degree_statistics_match_the_derived_adjacency() {
        use crate::term_graph_tests::{design, term_project};
        for name in ["lane-shuffle-800g", "lane-shuffle-two-stage"] {
            let input = design(name);
            let (_term_dir, model) = term_project(&input);
            let (_graph_dir, graph) = query_graph_of(&model);
            let report = served(&model).unwrap();
            assert!(report.refused.is_empty(), "{name}: {:?}", report.refused);
            let expected = crate::cmd::flat_degree_lines(&graph).unwrap();
            assert!(
                report.lines.ends_with(&expected),
                "{name}: {:?}",
                report.lines
            );
        }
    }

    #[test]
    fn info_keeps_different_attachments_on_copies_of_the_same_leaf() {
        use crate::term_graph_tests::{copy_dir, design};
        use fabric_engine::{model_store::physical, term_graph::failure_checks::FailureCheck};

        let stage = tempfile::tempdir().unwrap();
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for shared in ["specifications", "libraries"] {
            std::os::unix::fs::symlink(repository.join(shared), stage.path().join(shared)).unwrap();
        }
        let source = stage.path().join("examples/designs/asymmetric");
        copy_dir(design("minimal-leaf-spine").parent().unwrap(), &source);
        let input = source.join("design.v");
        let original = std::fs::read_to_string(&input).unwrap();
        assert!(original.contains("leaf1[i-4]"));
        std::fs::write(&input, original.replace("leaf1[i-4]", "leaf1[i]")).unwrap();
        let saved = stage.path().join("saved.graph");
        crate::cmd::cmd_build(
            &input,
            &saved,
            false,
            crate::cmd::AuthorityPolicy::DiagnosticReview,
            Default::default(),
        )
        .unwrap();
        std::fs::remove_dir_all(&source).unwrap();
        let (_, db) = physical::open_archive(&saved).unwrap();
        let census =
            FailureCheck::prepare(std::sync::Arc::new(physical::load_primary(&db).unwrap()))
                .unwrap()
                .expect("all NICs are attached");
        assert!(census.device_degrees().unwrap().is_none());
        let (_graph_dir, graph) = query_graph_of(&saved);
        let info = served(&saved).unwrap();
        assert!(info.refused.is_empty());
        assert_eq!(info.lines, flat_report(&graph));
    }

    #[test]
    fn named_generic_tiers_equal_derived_graph_without_sources() {
        use crate::term_graph_tests::{copy_dir, design, seal_of, term_project};
        let stage = tempfile::tempdir().unwrap();
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for shared in ["specifications", "libraries"] {
            std::os::unix::fs::symlink(repository.join(shared), stage.path().join(shared)).unwrap();
        }
        let source = stage.path().join("examples/designs/distinct-generic");
        copy_dir(design("minimal-leaf-spine").parent().unwrap(), &source);
        std::fs::write(
            source.join("constraints.tcl"),
            "set_property RT_SWITCH_TIER access [get_cells {leaf_a}]
             set_property RT_SWITCH_TIER access [get_cells {leaf_b}]
             set_property RT_SWITCH_TIER endpoint [get_cells {spine}]
",
        )
        .unwrap();
        let input = source.join("design.v");
        let (_above_dir, above) = term_project(&input);
        assert!(seal_of(&above).graph.is_none());
        std::fs::remove_dir_all(&source).unwrap();
        let (_graph_dir, graph) = query_graph_of(&above);
        assert_eq!(
            crate::cmd::flat_tier_lines(&graph).unwrap(),
            [
                "  0 access (Generic role): switches 2, vertices 34",
                "  1 endpoint (Generic role): switches 1, vertices 17",
            ]
        );
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let report = served(&above).unwrap();
        assert!(report.refused.is_empty(), "{:?}", report.refused);
        let expected = flat_report(&graph);
        assert_eq!(report.lines, expected);
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    fn flat_report(graph: &fabric_graph::FabricGraph) -> Vec<String> {
        let mut expected = crate::cmd::info_header(
            graph.name(),
            graph.num_vertices() as u64,
            Some(graph.num_edges() as u64),
        );
        expected.extend([String::new(), "Vertex kinds:".to_owned()]);
        expected.extend(crate::cmd::flat_kind_lines(graph));
        expected.extend([String::new(), "Switch tiers:".to_owned()]);
        expected.extend(crate::cmd::flat_tier_lines(graph).unwrap());
        let scope = graph.reachability_scope().unwrap();
        let endpoints = graph
            .vertices()
            .filter(|vertex| scope.domain_of(vertex.index()).is_some())
            .count();
        expected.extend([
            String::new(),
            reachability_line(scope.domain_count() as u64, endpoints as u64),
        ]);
        expected.extend([String::new(), "Degree statistics (exact):".to_owned()]);
        expected.extend(crate::cmd::flat_degree_lines(graph).unwrap());
        expected
    }

    #[test]
    fn named_composite_tiers_equal_derived_graph_without_sources() {
        use crate::term_graph_tests::{copy_dir, seal_of, term_project};
        let stage = tempfile::tempdir().unwrap();
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/composite-switch");
        let source = stage.path().join("composite");
        copy_dir(&fixture, &source);
        let input = source.join("design.v");
        let original = std::fs::read_to_string(&input).unwrap();
        let (body, _) = original.rsplit_once("endmodule").unwrap();
        std::fs::write(
            &input,
            format!(
                "{body}
                wire c_end, d_end;
                wire [1:0] second_port;
                host c(.nic(c_end));
                host d(.nic(d_end));
                tray second(.port(second_port));
                lead lead_c(.a(c_end), .b(second_port[0]));
                lead lead_d(.a(d_end), .b(second_port[1]));
            endmodule"
            ),
        )
        .unwrap();
        let manifest = source.join("design.json");
        let mut value: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
        value["constraints"] = serde_json::json!(["constraints.tcl"]);
        std::fs::write(&manifest, value.to_string()).unwrap();
        std::fs::write(
            source.join("constraints.tcl"),
            "set_property RT_SWITCH_TIER access [get_cells t]
             set_property RT_SWITCH_TIER endpoint [get_cells second]
             create_network_domain first
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins a/nic] [get_pins b/nic]] [get_domains first]
             create_network_domain second
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins c/nic] [get_pins d/nic]] [get_domains second]",
        )
        .unwrap();
        let (_term_dir, model) = term_project(&input);
        assert!(seal_of(&model).graph.is_none());
        std::fs::rename(&source, stage.path().join("hidden")).unwrap();
        let (_graph_dir, graph) = query_graph_of(&model);
        let expected = crate::cmd::flat_tier_lines(&graph).unwrap();
        assert_eq!(
            expected,
            [
                "  0 access (Generic role): switches 1, vertices 9",
                "  1 endpoint (Generic role): switches 1, vertices 9",
            ]
        );
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let report = served(&model).unwrap();
        assert!(report.refused.is_empty(), "{:?}", report.refused);
        assert_eq!(report.lines, flat_report(&graph));
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn absent_switch_tiers_require_no_tiered_switches_or_flags() {
        use fabric_model::normalized::{RowKey, Table};
        use serde_json::json;

        let mut model = fabric_reconcile::term_delta::empty_model();
        let bindings = Default::default();
        let no_own = BTreeMap::new();
        let no_placements = BTreeMap::new();
        assert_eq!(
            tier_lines(&model, &bindings, &no_own, &no_placements).unwrap(),
            ["  none"]
        );

        let own = BTreeMap::from([(
            0,
            Own {
                leaf: 1,
                ..Own::default()
            },
        )]);
        let placements = BTreeMap::from([(0, 1)]);
        assert_eq!(
            tier_lines(&model, &bindings, &own, &placements).unwrap_err(),
            "the model records no switch_tiers fact"
        );

        model.rows.insert(
            RowKey {
                term: model.root,
                table: Table::Switches,
                key: "switch".to_owned(),
            },
            json!({"path": "switch"}),
        );
        assert_eq!(
            tier_lines(&model, &bindings, &no_own, &no_placements).unwrap_err(),
            "the model records no switch_tiers fact"
        );

        let marker = RowKey {
            term: model.root,
            table: Table::AuxiliarySwitchKinds,
            key: "switch".to_owned(),
        };
        model.rows.insert(marker.clone(), json!("invalid_kind"));
        assert_eq!(
            tier_lines(&model, &bindings, &no_own, &no_placements).unwrap_err(),
            "the model records no switch_tiers fact"
        );
        model.rows.insert(marker, json!("nv_switch"));
        assert_eq!(
            tier_lines(&model, &bindings, &no_own, &no_placements).unwrap(),
            ["  none"]
        );
        assert_eq!(
            tier_lines(&model, &bindings, &own, &placements).unwrap_err(),
            "the model records no switch_tiers fact"
        );

        model
            .root_facts
            .insert("switch_tiers".to_owned(), json!("unknown"));
        assert_eq!(
            tier_lines(&model, &bindings, &no_own, &no_placements).unwrap_err(),
            "the model records a malformed switch_tiers fact"
        );
    }

    #[test]
    fn saved_nvlink_only_switches_match_an_empty_tier_registry() {
        use crate::ports_term_tests::minimal;
        use crate::term_graph_tests::{design, seal_of, term_project};

        for name in ["nvl72-gb200", "nvl72-gb300-two-racks"] {
            let original = design(name);
            let source = minimal::stage(original.parent().unwrap(), &minimal::Recipe::default());
            let authored = source.design.clone();
            let (_term, model) = term_project(&authored);
            let (stored, _) = crate::term_graph::load_for_inspect(&model).unwrap();
            assert!(!stored.model.root_facts.contains_key("switch_tiers"));
            assert!(stored
                .model
                .rows
                .keys()
                .any(|key| key.table == Table::AuxiliarySwitchKinds));
            assert!(seal_of(&model).graph.is_none());
            drop(stored);
            drop(source);
            assert!(!authored.exists());

            let (_graph_dir, graph) = query_graph_of(&model);
            assert_eq!(crate::cmd::flat_tier_lines(&graph).unwrap(), ["  none"]);

            let before = fabric_engine::model_store::flat_expansions_on_this_thread();
            let report = served(&model).unwrap();
            assert!(report.refused.is_empty(), "{name}: {:?}", report.refused);
            assert_eq!(report.lines, flat_report(&graph), "{name}");
            assert_eq!(
                fabric_engine::model_store::flat_expansions_on_this_thread(),
                before
            );
        }
    }

    #[test]
    fn the_statistics_are_arithmetic_over_the_histogram() {
        let histogram = DegreeHistogram::from([(2, 3), (4, 1), (1, 6)]);
        let (min, max, average, vertices) = degree_statistics(&histogram).unwrap();
        assert_eq!((min, max, vertices), (1, 4, 10));
        // (2*3 + 4*1 + 1*6) / 10
        assert!((average - 1.6).abs() < 1e-12);
        assert_eq!(degree_statistics(&DegreeHistogram::new()), None);
    }
}
