//! `analyze` on a sealed term model (RT-ARCH-1023): the answers that need only the stored graph
//! tables, computed through the connectivity engine on the adapter's local graphs.
use anyhow::{Context, Result};
use fabric_engine::model_store::{Seal, StoredModel};
use fabric_engine::term_graph::analyze::{compact_articulation, named_articulation_summary};
use fabric_engine::term_graph::connectivity::{Engine, Summary};
use fabric_engine::term_graph::local_graph::{
    require_domains, rows_from_model, rows_with_logical_cut_names, LocalGraphs, TermRows,
};
use fabric_engine::term_graph::physical_cuts;
use fabric_engine::term_graph::physical_hops::{Distances, Terminal};
use fabric_model::normalized::Table;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

mod affine_domains;
mod inferred;
mod repeated;
mod switch_domains;
mod valley;

#[cfg(test)]
fn valley_free_answer(dir: &Path) -> Result<Option<ReachabilityAnswer>> {
    let (stored, seal) = load_verified_with_seal(dir)?;
    reachability_from_model(
        &stored,
        seal.graph.is_some(),
        fabric_analysis::RoutingPolicy::ValleyFree,
    )
}

#[cfg(test)]
fn load_verified(dir: &Path) -> Result<StoredModel> {
    load_verified_with_seal(dir).map(|(stored, _)| stored)
}

pub(crate) fn load_verified_with_seal(dir: &Path) -> Result<(StoredModel, Seal)> {
    fabric_model::stage_timing::mark("analyze_load_seal");
    let (seal, stored) = crate::term_graph::load_model_pair(dir, "analyze")?;
    if seal.graph.is_none() {
        crate::term_graph::verify_graph(dir, &seal)?;
    }
    fabric_model::stage_timing::mark("analyze_loaded_model");
    Ok((stored, seal))
}

/// The local graphs of a verified model, when their physical incidence covers the query.
fn has_physical_incidence(stored: &StoredModel) -> bool {
    let has = |table| stored.model.rows.keys().any(|key| key.table == table);
    (!has(Table::Connectors) || has(Table::Connections))
        && (!has(Table::Cables) || stored.graph.row_count("tg_chain") != 0)
}

fn local_graph_rows(stored: &StoredModel) -> Result<Option<Vec<TermRows>>> {
    if !has_physical_incidence(stored)
        || stored
            .model
            .rows
            .keys()
            .any(|key| key.table == Table::TopoLogicalLinks)
    {
        return Ok(None);
    }
    rows_from_model(&stored.model, &stored.graph).map(Some)
}

/// Resolve each explicitly listed member against its independently stored physical address box.
fn listed_members_from_boxes(
    graph: &LocalGraphs,
    rows: &[TermRows],
    classes: &[fabric_engine::build::domains::DomainSummary],
    distances: &Distances<'_>,
) -> Option<BTreeMap<u32, BTreeSet<Terminal>>> {
    use fabric_engine::term_graph::connectivity::KIND_ENDPOINT;

    let mut domains = BTreeMap::<_, BTreeSet<_>>::new();
    let domain_sizes: BTreeMap<_, _> = classes
        .iter()
        .map(|class| (class.class, class.members))
        .collect();
    let mut all_members = BTreeSet::new();
    for row in rows.iter().flat_map(|row| &row.domains) {
        if row.kind != KIND_ENDPOINT
            || row.weight != 1
            || row.first.len() != row.last.len()
            || row.pin > row.pin_last
            || row.first.iter().zip(&row.last).any(|(lo, hi)| lo > hi)
        {
            return None;
        }
        let size = *domain_sizes.get(&(row.domain as usize))?;
        let points = domains.entry(row.domain).or_default();
        // A listed declaration already stores each member. Bound its decoded box
        // by that declaration before walking any of its addresses.
        let volume = row
            .first
            .iter()
            .zip(&row.last)
            .try_fold(u128::from(row.pin_last - row.pin) + 1, |n, (&lo, &hi)| {
                n.checked_mul(u128::from(hi - lo) + 1)
            });
        if volume.is_none_or(|n| n > size.saturating_sub(points.len() as u128)) {
            return None;
        }
        let mut cells = row.first.clone();
        loop {
            for pin in row.pin..=row.pin_last {
                let terminal =
                    distances.owned(domain_terminal_at(graph, graph.root, &cells, pin)?)?;
                if !all_members.insert(terminal.clone()) {
                    return None;
                }
                points.insert(terminal);
            }
            let Some(axis) = (0..cells.len()).rfind(|&i| cells[i] < row.last[i]) else {
                break;
            };
            cells[axis] += 1;
            cells[axis + 1..].copy_from_slice(&row.first[axis + 1..]);
        }
    }
    Some(domains)
}

pub(crate) struct ReachabilityAnswer {
    pub(crate) reachable_pairs: u64,
    pub(crate) required_pairs: u64,
    pub(crate) report: fabric_analysis::failure::TierReachabilityReport,
    pub(crate) longest: (String, Option<String>),
}

fn domain_terminal_in(
    graph: &LocalGraphs,
    term: usize,
    row: &fabric_engine::term_graph::local_graph::DomainRow,
) -> Option<fabric_engine::term_graph::physical_hops::Terminal> {
    domain_terminal_at(graph, term, &row.first, row.pin)
}

fn domain_terminal_at(
    graph: &LocalGraphs,
    mut term: usize,
    cells: &[u32],
    pin: u32,
) -> Option<fabric_engine::term_graph::physical_hops::Terminal> {
    use fabric_engine::term_graph::{local_graph::End, physical_hops::Terminal};

    let mut path = Default::default();
    for (level, &cell) in cells.iter().enumerate() {
        let end = End {
            path: cells[level..].to_vec(),
            pin,
        };
        if let Some(&vertex) = graph.vertex_aliases[term].get(&end) {
            return Some(Terminal { path, vertex });
        }
        path.push(*graph.cell_at[term].get(cell as usize)?);
        term = *graph.cell_child[term].get(cell as usize)?;
    }
    let vertex = graph.info[term][..graph.own_vertices[term] as usize]
        .iter()
        .position(|info| info.pin == Some(pin))?;
    Some(Terminal {
        path,
        vertex: vertex.try_into().ok()?,
    })
}

fn reachability_rows(stored: &StoredModel) -> Result<Option<Vec<TermRows>>> {
    use fabric_engine::term_graph::local_graph::rows_with_logical_incidence;

    if require_domains(&stored.model, &stored.graph).is_err() {
        return Ok(None);
    }
    let has = |table| stored.model.rows.keys().any(|key| key.table == table);
    if (has(Table::Connectors) && !has(Table::Connections))
        || (has(Table::Cables) && stored.graph.row_count("tg_chain") == 0)
    {
        return Ok(None);
    }
    fabric_model::stage_timing::mark("analyze_decode_incidence");
    let rows = rows_with_logical_incidence(&stored.model, &stored.graph)?;
    fabric_model::stage_timing::mark("analyze_decoded_incidence");
    Ok(Some(rows))
}

fn reachability_graph(rows: &[TermRows], root: i64) -> Result<LocalGraphs> {
    fabric_model::stage_timing::mark("analyze_build_quotients");
    let graph = LocalGraphs::from_rows(rows, root)?;
    fabric_model::stage_timing::mark("analyze_built_quotients");
    Ok(graph)
}

struct ReachabilityCensus {
    reachable_pairs: u64,
    required_pairs: u64,
    report: fabric_analysis::failure::TierReachabilityReport,
}

/// Grade connectivity using the weighted endpoint partitions. Each class must
/// be one active domain: collapsing several domain instances onto one class ID
/// could otherwise count pairs whose endpoints have no mutual obligation.
fn reachability_census(
    graph: &LocalGraphs,
    classes: &[fabric_engine::build::domains::DomainSummary],
) -> Result<Option<ReachabilityCensus>> {
    if classes.iter().any(|class| class.count != 1) {
        return Ok(None);
    }
    let Some(summary) = reachability_partitions(graph) else {
        return Ok(None);
    };
    census_from_components(&summary, classes)
}

fn reachability_partitions(graph: &LocalGraphs) -> Option<Summary> {
    if !graph.terms[graph.root].ports.is_empty() {
        return None;
    }
    fabric_model::stage_timing::mark("analyze_partition_domains");
    let summary = Engine::for_reachability().summarize(&graph.terms, graph.root, &[]);
    fabric_model::stage_timing::mark("analyze_partitioned_domains");
    Some(summary)
}

fn census_from_components(
    summary: &Summary,
    classes: &[fabric_engine::build::domains::DomainSummary],
) -> Result<Option<ReachabilityCensus>> {
    use fabric_analysis::failure::TierReachabilityReport;
    use fabric_engine::term_graph::connectivity::KIND_ENDPOINT;

    let (mut count, mut required_pairs, mut reachable_pairs) = (0u128, 0u128, 0u128);
    let (mut fully, mut partially, mut isolated) = (0u128, 0u128, 0u128);
    let mut fractions = 0.0;
    for class in classes {
        let domain = u32::try_from(class.class)?;
        let members = class.members;
        let key = (KIND_ENDPOINT, domain);
        let population = members * class.count;
        if summary.closed_counts.get(&key).copied().unwrap_or(0) != population {
            return Ok(None);
        }
        count += population;
        required_pairs += class.count * (members * members.saturating_sub(1) / 2);
        reachable_pairs += summary.closed_pairs.get(&key).copied().unwrap_or(0);
        for (&(_, _, size), &copies) in summary
            .closed_components
            .range((KIND_ENDPOINT, domain, 1)..=(KIND_ENDPOINT, domain, u128::MAX))
        {
            if size > members {
                return Ok(None);
            }
            let population = size * copies;
            if size == members {
                fully += population;
            } else if size == 1 {
                isolated += population;
            } else {
                partially += population;
            }
            fractions += population as f64
                * if members == 1 {
                    1.0
                } else {
                    (size - 1) as f64 / (members - 1) as f64
                };
        }
    }
    if summary
        .closed_counts
        .iter()
        .filter(|((kind, _), _)| *kind == KIND_ENDPOINT)
        .map(|(_, &count)| count)
        .sum::<u128>()
        != count
        || fully + partially + isolated != count
    {
        return Ok(None);
    }
    Ok(Some(ReachabilityCensus {
        reachable_pairs: reachable_pairs.try_into()?,
        required_pairs: required_pairs.try_into()?,
        report: TierReachabilityReport {
            compute_count: count.try_into()?,
            fully_reachable: fully.try_into()?,
            partially_reachable: partially.try_into()?,
            isolated: isolated.try_into()?,
            avg_reachability: if count == 0 {
                0.0
            } else {
                fractions / count as f64
            },
        },
    }))
}

fn listed_pairs_within(distances: &mut Distances<'_>, members: &[Terminal], limit: u32) -> bool {
    for (i, source) in members.iter().enumerate() {
        let targets = &members[i + 1..];
        // A legal ValleyFree path is also an unrestricted path. One bounded
        // search can supply all the required upper bounds for this source.
        let paths = distances.bounded_valley_distances(source, targets);
        for (j, target) in targets.iter().enumerate() {
            if paths
                .as_ref()
                .and_then(|row| row[j])
                .is_some_and(|d| d <= limit)
            {
                continue;
            }
            if distances.distance(source, target).is_none_or(|d| d > limit) {
                return false;
            }
        }
    }
    true
}

/// Starting with the first terminal's eccentricity, retain GraphIR's first witness
/// each time a pivot increases the lower bound. A tied midpoint needs a proven
/// emission order only if it could change the result.
fn certify_domain_diameter<'a>(
    distances: &mut Distances<'_>,
    members: &'a [Terminal],
    mut radius: u32,
    mut farthest: &'a Terminal,
    rank: impl Fn(&Terminal) -> Option<u32>,
) -> Result<Option<(u32, &'a Terminal, &'a Terminal)>> {
    use fabric_engine::term_graph::physical_hops::Bound;
    let mut pivot = &members[0];
    loop {
        match distances.bound(members, radius, |candidate| Ok(rank(candidate)))? {
            Bound::Within => break,
            Bound::Exceeded { from, to, distance } => {
                pivot = &members[from];
                farthest = &members[to];
                radius = distance;
            }
            Bound::Unsupported if listed_pairs_within(distances, members, radius) => break,
            Bound::Unsupported | Bound::Unreachable { .. } => return Ok(None),
        }
    }
    Ok(Some((radius, pivot, farthest)))
}

/// A whole source-free report for explicit root domains. Weighted components
/// count populations and pairs. A distance witness is served when its domain
/// has held point members with a proved flat emission order and diameter.
#[cfg(test)]
pub(crate) fn reachability_answer(dir: &Path) -> Result<Option<ReachabilityAnswer>> {
    let (stored, seal) = load_verified_with_seal(dir)?;
    reachability_from_model(
        &stored,
        seal.graph.is_some(),
        fabric_analysis::RoutingPolicy::Any,
    )
}

pub(crate) fn reachability_from_model(
    stored: &StoredModel,
    has_graph: bool,
    routing: fabric_analysis::RoutingPolicy,
) -> Result<Option<ReachabilityAnswer>> {
    match routing {
        fabric_analysis::RoutingPolicy::Any => any_path_answer(stored, has_graph),
        fabric_analysis::RoutingPolicy::ValleyFree if has_graph => Ok(None),
        fabric_analysis::RoutingPolicy::ValleyFree => valley::answer(stored),
    }
}

/// A listed domain supplies the exact NIC order for a measured physical witness.
fn listed_switch_answer(
    stored: &StoredModel,
    rows: &[TermRows],
    class: &fabric_engine::build::domains::DomainSummary,
) -> Result<Option<ReachabilityAnswer>> {
    let key = fabric_model::normalized::RowKey {
        term: stored.model.root,
        table: Table::DomainDecls,
        key: format!("listed:{}", class.first_key),
    };
    let Some(names) = stored
        .model
        .rows
        .get(&key)
        .and_then(|row| row["members"].as_array())
        .filter(|names| names.len() as u128 == class.members)
        .and_then(|names| names.iter().map(|n| n.as_str()).collect::<Option<Vec<_>>>())
    else {
        return Ok(None);
    };
    let answer = switch_answer(stored, rows, &names)?;
    if answer.is_some() {
        fabric_model::stage_timing::mark("analyze_listed_switch_diameter");
    }
    Ok(answer)
}

/// The caller supplies first-to-last members in the routing policy's order.
fn switch_answer(
    stored: &StoredModel,
    rows: &[TermRows],
    names: &[&str],
) -> Result<Option<ReachabilityAnswer>> {
    let Some((hops, far)) = fabric_engine::term_graph::physical_hops::ordered_switch_diameter(
        &stored.model,
        rows,
        names,
    )?
    else {
        return Ok(None);
    };
    let count = u64::try_from(names.len())?;
    let pairs = u64::try_from(u128::from(count) * u128::from(count - 1) / 2)?;
    Ok(Some(ReachabilityAnswer {
        reachable_pairs: pairs,
        required_pairs: pairs,
        report: fabric_analysis::failure::TierReachabilityReport {
            compute_count: count,
            fully_reachable: count,
            partially_reachable: 0,
            isolated: 0,
            avg_reachability: 1.0,
        },
        longest: (
            format!("{hops} graph-edge hops"),
            Some(format!("between {} and {}", names[0], names[far])),
        ),
    }))
}

fn any_path_answer(stored: &StoredModel, has_graph: bool) -> Result<Option<ReachabilityAnswer>> {
    use fabric_engine::{
        build::domains::domain_summaries,
        term_graph::{local_graph::PhysicalKind, physical_hops::Distances},
    };
    use fabric_model::normalized::REL;
    use std::collections::{BTreeMap, BTreeSet};

    let root = i64::from(stored.model.root.0);
    let mut classes = domain_summaries(&stored.model, &stored.model)?;
    if classes.is_empty() && !has_graph {
        if let Some(answer) = inferred::answer(stored, fabric_analysis::RoutingPolicy::Any)? {
            return Ok(Some(answer));
        }
    }
    // The flat scope orders domains by their exact keys, independently of
    // the compiler's natural placement order for the classes.
    classes.sort_by(|a, b| a.first_key.cmp(&b.first_key));
    if classes.iter().any(|class| class.count != 1) {
        return repeated::answer(stored, &classes, fabric_analysis::RoutingPolicy::Any);
    }
    let needs_witness = classes.iter().any(|class| class.members > 1);
    let affine = needs_witness && classes.iter().any(|class| class.term != stored.model.root);
    let has_logical_links = stored
        .model
        .rows
        .keys()
        .any(|key| key.table == Table::TopoLogicalLinks);
    if affine && classes.iter().any(|class| class.term != classes[0].term) {
        return repeated::answer(stored, &classes, fabric_analysis::RoutingPolicy::Any);
    }
    let packet_domains = needs_witness && !affine && has_logical_links;
    if (affine || packet_domains) && affine_domains::unsupported_member_boxes(stored, &classes)? {
        return Ok(None);
    }
    let Some(rows) = reachability_rows(stored)? else {
        return Ok(None);
    };
    if needs_witness
        && !affine
        && rows
            .iter()
            .any(|row| row.id != root && !row.domains.is_empty())
    {
        return Ok(None);
    }
    if let [class] = classes.as_slice() {
        if needs_witness && !affine && !has_logical_links {
            if let Some(answer) = listed_switch_answer(stored, &rows, class)? {
                return Ok(Some(answer));
            }
        }
    }
    let graph = reachability_graph(&rows, root)?;
    if packet_domains
        && !affine_domains::proves_root_packet_domains(stored, &graph, &rows, &classes)?
    {
        return Ok(None);
    }
    if affine || packet_domains {
        let Some(partitions) = reachability_partitions(&graph) else {
            return Ok(None);
        };
        let Some(census) = census_from_components(&partitions, &classes)? else {
            return Ok(None);
        };
        if census.reachable_pairs != census.required_pairs {
            return Ok(None);
        }
        let Some(diameters) =
            affine_domains::diameters(stored, &graph, &rows, &classes, &partitions)?
        else {
            return Ok(None);
        };
        let Some(longest) = diameters.into_iter().reduce(|first, other| {
            if other.hops > first.hops {
                other
            } else {
                first
            }
        }) else {
            return Ok(None);
        };
        let longest = longest.report();
        return Ok(Some(ReachabilityAnswer {
            reachable_pairs: census.reachable_pairs,
            required_pairs: census.required_pairs,
            report: census.report,
            longest,
        }));
    }
    if !needs_witness {
        return Ok(
            reachability_census(&graph, &classes)?.map(|census| ReachabilityAnswer {
                reachable_pairs: census.reachable_pairs,
                required_pairs: census.required_pairs,
                report: census.report,
                longest: ("no required pairs".to_owned(), None),
            }),
        );
    }
    let listed_domains: BTreeMap<_, _> = stored
        .model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::DomainDecls && key.key.starts_with("listed:"))
        .filter_map(|(_, row)| Some((row["key"].as_str()?, row["members"].as_array()?)))
        .collect();
    if classes.iter().any(|class| {
        class.members > 1
            && listed_domains
                .get(class.first_key.as_str())
                .is_none_or(|names| names.len() as u128 != class.members)
    }) {
        return Ok(None);
    }
    if let Some(census) = reachability_census(&graph, &classes)? {
        if let Some(answer) = switch_domains::report(
            stored,
            &rows,
            &classes,
            census.required_pairs,
            census.report.compute_count,
            fabric_analysis::RoutingPolicy::Any,
        )? {
            return Ok(Some(answer));
        }
    }
    let mut distances = Distances::new(&graph);
    let Some(domains) = listed_members_from_boxes(&graph, &rows, &classes, &distances) else {
        return Ok(None);
    };
    let mut longest = None::<(u32, String, String)>;
    let mut unreachable = None;
    for class in &classes {
        if class.members < 2 {
            continue;
        }
        let domain = u32::try_from(class.class)?;
        let Some(members) = domains.get(&domain) else {
            return Ok(None);
        };
        if members.len() as u128 != class.members {
            return Ok(None);
        }
        if unreachable.is_some() {
            continue;
        }

        // GraphIR keeps the listed declaration's member order. A packed
        // vertex index is the physical emission order, which can differ.
        let Some(listed) = listed_domains.get(class.first_key.as_str()) else {
            return Ok(None);
        };
        let mut ordered = Vec::new();
        let mut seen = BTreeSet::new();
        for name in *listed {
            let Some((path, _, vertex)) =
                name.as_str().and_then(|name| graph.resolve_terminal(name))
            else {
                return Ok(None);
            };
            let Some(terminal) = distances.owned(Terminal { path, vertex }) else {
                return Ok(None);
            };
            if !members.contains(&terminal) || !seen.insert(terminal.clone()) {
                return Ok(None);
            }
            ordered.push(terminal);
        }
        if ordered.len() != members.len() {
            return Ok(None);
        }
        // The first member is the initial pivot of the physical graph check.
        let members = ordered;
        let first = &members[0];
        let term = distances.term_at(&first.path);
        let local_terminal_order = members.iter().all(|member| {
            member.path == first.path
                && graph.info[term][member.vertex as usize].physical_kind == PhysicalKind::Terminal
        }) && {
            let mut owners = stored.model.rows.iter().filter(|(key, _)| {
                key.table == Table::TopoInstances
                    && graph.ids.get(&i64::from(key.term.0)) == Some(&term)
            });
            owners
                .next()
                .is_some_and(|(_, row)| row["owner_path"].as_str() == Some(&REL.to_string()))
                && owners.next().is_none()
        };
        let mut farthest = first;
        let mut radius = 0;
        for member in &members {
            match distances.distance(first, member) {
                Some(distance) if distance > radius => {
                    radius = distance;
                    farthest = member;
                }
                Some(_) => {}
                None => {
                    let a = distances
                        .name(first)
                        .context("missing stored domain terminal name")?;
                    let b = distances
                        .name(member)
                        .context("missing stored domain terminal name")?;
                    unreachable = Some(format!("none, {a} cannot reach {b}"));
                    break;
                }
            }
        }
        if unreachable.is_some() {
            continue;
        }
        let Some((radius, pivot, farthest)) =
            certify_domain_diameter(&mut distances, &members, radius, farthest, |candidate| {
                (local_terminal_order && candidate.path == first.path).then_some(candidate.vertex)
            })?
        else {
            return Ok(None);
        };
        if longest.as_ref().is_none_or(|(old, _, _)| radius > *old) {
            let a = distances
                .name(pivot)
                .context("missing stored domain terminal name")?;
            let b = distances
                .name(farthest)
                .context("missing stored domain terminal name")?;
            longest = Some((radius, a, b));
        }
    }
    let Some(census) = reachability_census(&graph, &classes)? else {
        return Ok(None);
    };
    let longest = if let Some(unreachable) = unreachable {
        (unreachable, None)
    } else if let Some((hops, a, b)) = longest {
        (
            format!("{hops} graph-edge hops"),
            Some(format!("between {a} and {b}")),
        )
    } else {
        ("no required pairs".to_owned(), None)
    };
    Ok(Some(ReachabilityAnswer {
        reachable_pairs: census.reachable_pairs,
        required_pairs: census.required_pairs,
        report: census.report,
        longest,
    }))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct BridgeAnswer {
    pub(crate) fabric: u128,
    pub(crate) attachment: u128,
    pub(crate) shared: u128,
    pub(crate) first: Vec<(String, fabric_analysis::CableBridgeKind, u128)>,
}

fn infer_bridge_membership(stored: &StoredModel) -> Result<Option<bool>> {
    let authored = stored
        .model
        .rows
        .keys()
        .any(|row| row.table == Table::DomainDecls);
    if !authored && stored.graph.row_count("tg_domain") == 0 {
        return Ok(Some(true));
    }
    if require_domains(&stored.model, &stored.graph).is_err() {
        return Ok(None);
    }
    Ok(Some(false))
}

/// Resolve both ends against the same naming scheme used by the term graph's public vertices.
pub(crate) fn edge_connectivity_from_model(
    stored: &StoredModel,
    names: [&str; 2],
) -> Result<Option<(fabric_analysis::CableCut, u128)>> {
    use fabric_engine::term_graph::local_graph::PhysicalKind;
    use fabric_engine::term_graph::physical_hops::Terminal;

    if !has_physical_incidence(stored) {
        return Ok(None);
    }
    fabric_model::stage_timing::mark("edge_connectivity_decode");
    let mut rows = rows_with_logical_cut_names(&stored.model, &stored.graph)?;
    let query = |rows: &[TermRows], direct_only| -> Result<_> {
        fabric_model::stage_timing::mark("edge_connectivity_build_graph");
        let graph = LocalGraphs::from_rows(rows, i64::from(stored.model.root.0))?;
        let resolve = |name: &str| -> Result<Terminal> {
            if let Some((path, _, vertex)) = graph.resolve_terminal(name) {
                return Ok(Terminal { path, vertex });
            }
            let crossbar = name.strip_suffix("#crossbar").and_then(|path| {
                let scope = graph.resolve_scope(path).ok()?;
                let vertex = graph.info[scope.term][..graph.own_vertices[scope.term] as usize]
                    .iter()
                    .position(|info| {
                        info.physical_kind == PhysicalKind::Crossbar && info.pin_name.is_none()
                    })?;
                Some(Terminal {
                    path: scope.path,
                    vertex: vertex.try_into().ok()?,
                })
            });
            crossbar.ok_or_else(|| fabric_graph::GraphError::VertexNotFound(name.to_owned()).into())
        };
        fabric_model::stage_timing::mark("edge_connectivity_resolve");
        let source = resolve(names[0])?;
        let target = resolve(names[1])?;
        if direct_only {
            if let Some(cut) = physical_cuts::switch_pair_cut(stored, &graph, &source, &target)? {
                fabric_model::stage_timing::mark("edge_connectivity_source_cut");
                return Ok(Some(cut));
            }
            if let Some(cut) =
                physical_cuts::single_attachment_cut(stored, &graph, &source, &target)?
            {
                return Ok(Some(cut));
            }
        }
        physical_cuts::edge_connectivity(&graph, source, target, direct_only).with_context(|| {
            format!(
                "cannot count cable-disjoint paths between '{}' and '{}'",
                names[0], names[1]
            )
        })
    };
    if let Some(answer) = query(&rows, true)? {
        return Ok(Some(answer));
    }
    fabric_model::stage_timing::mark("edge_connectivity_restore_routes");
    if physical_cuts::restore_route_units(stored, &mut rows)? {
        return query(&rows, false);
    }
    Ok(None)
}

pub(crate) struct CutAnswers {
    pub(crate) articulation: Option<(u128, Vec<String>)>,
    pub(crate) bridges: Option<BridgeAnswer>,
}

#[cfg(test)]
pub(crate) fn cut_answers(
    dir: &Path,
    find_ap: bool,
    find_bridges: bool,
) -> Result<Option<CutAnswers>> {
    let stored = load_verified(dir)?;
    cuts_from_model(&stored, find_ap, find_bridges)
}

#[cfg(test)]
thread_local! {
    static COMPLETE_BRIDGE_GRAPHS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Answer all requested cuts over one verified model and one local graph.
pub(crate) fn cuts_from_model(
    stored: &StoredModel,
    find_ap: bool,
    find_bridges: bool,
) -> Result<Option<CutAnswers>> {
    let infer = if find_bridges {
        let Some(infer) = infer_bridge_membership(stored)? else {
            return Ok(None);
        };
        infer
    } else {
        false
    };
    if !has_physical_incidence(stored) {
        return Ok(None);
    }
    let read_rows = || rows_with_logical_cut_names(&stored.model, &stored.graph);
    let mut rows = read_rows()?;
    let root = i64::from(stored.model.root.0);
    let projected = if find_ap {
        compact_articulation(&stored.model, &mut rows, 10)?
    } else {
        None
    };
    if projected.is_some() && !find_bridges {
        return Ok(Some(CutAnswers {
            articulation: projected,
            bridges: None,
        }));
    }
    if find_bridges && !infer && (!find_ap || projected.is_some()) {
        if let Ok(Some(bridges)) = uniform_bridges_from_forest(stored, &mut rows) {
            return Ok(Some(CutAnswers {
                articulation: projected,
                bridges: Some(bridges),
            }));
        }
        // On an inconclusive projection the complete reader owns the first diagnostic.
    }
    let (graph, bridges) = if infer {
        let cuts = match physical_cuts::inferred_direct_bridge_analysis(rows, root, 10)? {
            Some(cuts) => Some(cuts),
            None if stored.graph.row_count("tg_chain") != 0 => {
                // The held failure units can coalesce routes that share a segment.
                // Restore the complete route identities for the same inferred NIC scope.
                physical_cuts::inferred_routed_bridge_analysis(stored, read_rows()?, 10)?
            }
            None => None,
        };
        let Some((graph, cuts)) = cuts else {
            return Ok(None);
        };
        (graph, Some(bridge_answer(cuts)))
    } else {
        #[cfg(test)]
        if find_bridges {
            COMPLETE_BRIDGE_GRAPHS.with(|count| count.set(count.get() + 1));
        }
        let mut graph = LocalGraphs::from_rows(&rows, root)?;
        let bridges = if find_bridges {
            let scopes = match physical_cuts::bridge_domain_scopes(&stored.model, &graph, &rows)? {
                Some(scopes) => scopes,
                None if repeated::share_closed_bridge_domains(stored, &mut rows, &mut graph)? => {
                    BTreeMap::new()
                }
                None => return Ok(None),
            };
            let answer = if let Some(answer) = uniform_attachment_bridges(stored, &rows, &graph)? {
                Some(answer)
            } else if let Some(cuts) = physical_cuts::scoped_bridge_facts(&graph, 10, true, &scopes)
            {
                Some(bridge_answer(cuts))
            } else if physical_cuts::restore_route_units(stored, &mut rows)? {
                let routes = LocalGraphs::from_owned_rows(rows, root)?;
                physical_cuts::scoped_bridge_facts(&routes, 10, false, &scopes).map(bridge_answer)
            } else {
                None
            };
            let Some(answer) = answer else {
                return Ok(None);
            };
            Some(answer)
        } else {
            None
        };
        (graph, bridges)
    };
    Ok(Some(CutAnswers {
        articulation: projected.or_else(|| find_ap.then(|| named_articulation_summary(&graph, 10))),
        bridges,
    }))
}

/// Losing one single-homed NIC disconnects it from every other member of
/// its domain. When those domains are complete and equal in size, the loss
/// is the same for every named attachment.
fn uniform_attachment_bridges(
    stored: &StoredModel,
    rows: &[TermRows],
    graph: &LocalGraphs,
) -> Result<Option<BridgeAnswer>> {
    let Some((classes, members)) = uniform_domains(stored)? else {
        return Ok(None);
    };
    let Some(cuts) = physical_cuts::compact_routed_optical_cuts(stored, rows, graph, 10)? else {
        return Ok(None);
    };
    uniform_cut_answer(cuts, graph, &classes, members)
}

fn uniform_bridges_from_forest(
    stored: &StoredModel,
    rows: &mut [TermRows],
) -> Result<Option<BridgeAnswer>> {
    let Some((classes, members)) = uniform_domains(stored)? else {
        return Ok(None);
    };
    let Some((cuts, graph)) = physical_cuts::routed_optical_cut_forest(stored, rows, 10)? else {
        return Ok(None);
    };
    uniform_cut_answer(cuts, &graph, &classes, members)
}

fn uniform_domains(
    stored: &StoredModel,
) -> Result<Option<(Vec<fabric_engine::build::domains::DomainSummary>, u128)>> {
    if !stored
        .model
        .rows
        .keys()
        .any(|row| row.table == Table::TopoLogicalLinks)
    {
        return Ok(None);
    }
    let classes = fabric_engine::build::domains::domain_summaries(&stored.model, &stored.model)?;
    let Some(members) = classes.first().map(|class| class.members) else {
        return Ok(None);
    };
    if members == 0
        || classes
            .iter()
            .any(|class| class.count != 1 || class.members != members)
    {
        return Ok(None);
    }
    Ok(Some((classes, members)))
}

fn uniform_cut_answer(
    cuts: physical_cuts::Cuts,
    graph: &LocalGraphs,
    classes: &[fabric_engine::build::domains::DomainSummary],
    members: u128,
) -> Result<Option<BridgeAnswer>> {
    if cuts.fabric != 0 || cuts.attachment != members * classes.len() as u128 {
        return Ok(None);
    }
    let Some(census) = reachability_census(graph, classes)? else {
        return Ok(None);
    };
    if census.reachable_pairs != census.required_pairs {
        return Ok(None);
    }
    let mut answer = bridge_answer(cuts);
    for (_, _, lost) in &mut answer.first {
        *lost = members - 1;
    }
    Ok(Some(answer))
}

/// Named cable and internal-link cuts with required-domain losses.
fn bridge_answer(cuts: physical_cuts::Cuts) -> BridgeAnswer {
    use fabric_analysis::CableBridgeKind::{EndpointAttachment, Fabric};

    let first = cuts
        .fabric_sample
        .iter()
        .map(|bridge| (bridge.label(), Fabric, bridge.pairs()))
        .chain(
            cuts.attachment_sample
                .iter()
                .map(|bridge| (bridge.label(), EndpointAttachment, bridge.pairs())),
        )
        .take(10)
        .collect();
    BridgeAnswer {
        fabric: cuts.fabric,
        attachment: cuts.attachment,
        shared: cuts.shared_segments,
        first,
    }
}

#[cfg(test)]
mod reachability_tests {
    use super::*;
    use crate::term_graph_tests::{seal_of, term_project};
    use fabric_analysis::{FailureSimulator, RoutingPolicy};

    fn query_graph(saved: &std::path::Path) -> (tempfile::TempDir, fabric_graph::FabricGraph) {
        let stored = load_verified(saved).unwrap();
        crate::term_query_graph::open(std::sync::Arc::new(stored)).unwrap()
    }

    #[test]
    fn saved_repeated_closed_domain_analysis_matches_flat() {
        let (inputs, source) = crate::target_term_tests::authored_repeated_domains();
        let (_saved_owner, saved) = term_project(&source);
        assert!(seal_of(&saved).graph.is_none());
        drop(inputs);
        assert!(!source.exists());

        let (_graph_dir, oracle) = query_graph(&saved);
        let no_failures = fabric_graph::FailureSet::new();
        let simulator = FailureSimulator::with_routing(&oracle, RoutingPolicy::Any).unwrap();
        let pairs = simulator.required_pair_counts(&no_failures).unwrap();
        assert_eq!(pairs, (8, 8));
        let expected = simulator.compute_tier_reachability(&no_failures).unwrap();
        assert_eq!(expected.compute_count, 10);
        let scope = oracle.reachability_scope().unwrap();
        assert_eq!(scope.domain_count(), 4);
        let view = fabric_analysis::RoutingView::new(&oracle, RoutingPolicy::Any).unwrap();
        let fabric_analysis::LongestTerminalPath::Longest { hops, endpoints } =
            view.longest_terminal_path(scope.domain(0).unwrap())
        else {
            panic!("the independently built domain has a diameter");
        };
        assert_eq!(hops, 4);
        let a = oracle.vertex(endpoints.0).unwrap().path().to_owned();
        let b = oracle.vertex(endpoints.1).unwrap().path().to_owned();
        assert_eq!(
            (a.as_str(), b.as_str()),
            (
                "pods[10]/pod0/green[0]/server/nic0",
                "pods[10]/pod0/green[1]/server/nic0"
            ),
        );

        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        crate::cmd::cmd_analyze(&saved, true, false, false, None, RoutingPolicy::Any).unwrap();
        let answer = reachability_answer(&saved).unwrap().unwrap();
        assert_eq!((answer.reachable_pairs, answer.required_pairs), pairs);
        assert_eq!(answer.report, expected);
        assert_eq!(
            answer.longest,
            (
                format!("{hops} graph-edge hops"),
                Some(format!("between {a} and {b}"))
            ),
        );
        let bridges = crate::cmd::bridge_answer(&oracle).unwrap();
        assert_eq!(bridges.attachment, 10);
        assert_eq!(
            cut_answers(&saved, false, true)
                .unwrap()
                .expect("each closed pod declares its own domains")
                .bridges,
            Some(bridges)
        );
        let valley = RoutingPolicy::ValleyFree;
        let policy = FailureSimulator::with_routing(&oracle, valley).unwrap();
        let answer = valley_free_answer(&saved).unwrap().expect(
            "one representative per closed domain class suffices under valley-free routing",
        );
        assert_eq!(
            (answer.reachable_pairs, answer.required_pairs),
            policy.required_pair_counts(&no_failures).unwrap()
        );
        assert_eq!(
            answer.report,
            policy.compute_tier_reachability(&no_failures).unwrap()
        );
        assert_eq!(
            answer.longest,
            crate::cmd::longest_required_path(&oracle, valley).unwrap()
        );
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn closed_domains_in_distinct_single_owners_match_graphir() {
        let (inputs, source) = crate::target_term_tests::authored_repeated_domains();
        let original = std::fs::read_to_string(&source).unwrap();
        let (pod, _) = original.split_once("module design;").unwrap();
        let other = pod
            .replace("module pod;", "module annex;")
            .replace("2000", "4000");
        std::fs::write(
            &source,
            format!("{pod}\n{other}\nmodule design; pod west(); annex east(); endmodule\n"),
        )
        .unwrap();
        let file = source.with_file_name("constraints.tcl");
        let constraints = std::fs::read_to_string(&file).unwrap();
        std::fs::write(
            &file,
            format!(
                "{constraints}\n{}",
                constraints.replace("current_block pod", "current_block annex")
            ),
        )
        .unwrap();
        let (_root, archive) = term_project(&source);
        inputs.close().unwrap();
        let (_graph_dir, oracle) = query_graph(&archive);
        let failures = fabric_graph::FailureSet::new();
        let expansions = fabric_engine::model_store::flat_expansions_on_this_thread();

        let (stored, seal) = load_verified_with_seal(&archive).unwrap();
        assert!(seal.graph.is_none());
        let classes =
            fabric_engine::build::domains::domain_summaries(&stored.model, &stored.model).unwrap();
        assert!(classes.iter().all(|class| class.count == 1));
        assert_eq!(
            classes
                .iter()
                .map(|class| class.term)
                .collect::<BTreeSet<_>>()
                .len(),
            2
        );
        for routing in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            let policy = FailureSimulator::with_routing(&oracle, routing).unwrap();
            let answer = reachability_from_model(&stored, false, routing)
                .unwrap()
                .expect("independent domain owners each have their own closed component");
            assert_eq!(
                (answer.reachable_pairs, answer.required_pairs),
                policy.required_pair_counts(&failures).unwrap()
            );
            assert_eq!(
                answer.report,
                policy.compute_tier_reachability(&failures).unwrap()
            );
            assert_eq!(
                answer.longest,
                crate::cmd::longest_required_path(&oracle, routing).unwrap()
            );
            for input in [&archive, &archive.join(crate::term_graph::MODEL_FILE)] {
                crate::cmd::cmd_analyze(input, true, false, false, None, routing).unwrap();
            }
        }

        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            expansions
        );
    }

    #[test]
    fn repeated_domains_with_one_boundary_match_flat_under_both_policies() {
        let (inputs, source) = crate::target_term_tests::authored_repeated_domains_with_boundary();
        let (_saved_owner, saved) = term_project(&source);
        drop(inputs);
        assert!(!source.exists());
        let (_graph_dir, graph) = query_graph(&saved);
        let stored = load_verified(&saved).unwrap();
        let classes =
            fabric_engine::build::domains::domain_summaries(&stored.model, &stored.model).unwrap();
        assert_eq!(classes.len(), 2);
        let rows = reachability_rows(&stored).unwrap().unwrap();
        let local = LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0)).unwrap();
        assert!(classes.iter().all(|class| {
            class.count == 2
                && !local.terms[local.ids[&i64::from(class.term.0)]]
                    .ports
                    .is_empty()
        }));

        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            assert_one_port_domain_reachability(&stored, &graph, policy);
            crate::cmd::cmd_analyze(&saved, true, false, false, None, policy).unwrap();
        }
        assert_eq!(
            cut_answers(&saved, false, true)
                .unwrap()
                .expect("the boundary does not connect different domain instances")
                .bridges,
            Some(crate::cmd::bridge_answer(&graph).unwrap())
        );
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    fn two_boundary_pods() -> (tempfile::TempDir, std::path::PathBuf) {
        let (inputs, source) = crate::target_term_tests::authored_repeated_domains_with_boundary();
        let design = std::fs::read_to_string(&source)
            .unwrap()
            .replace(
                "module pod(inout wire outside);",
                "module pod(inout wire outside, inout wire second);",
            )
            .replace(
                "assign outside = ports_b[3];",
                "assign outside = ports_b[3]; assign second = ports_a[2];",
            )
            .replace("wire a, b;", "wire a, b, a2, b2; wire [15:0] left, right;")
            .replace(".outside(a)", ".outside(a), .second(a2)")
            .replace(".outside(b)", ".outside(b), .second(b2)");
        let (body, _) = design.rsplit_once("endmodule").unwrap();
        std::fs::write(
            &source,
            format!(
                r#"{body}
            rt_leaf16 left_switch(.p(left));
            rt_leaf16 right_switch(.p(right));
            rt_fiber #(.LENGTH_MM(2000)) left_link(.a(a2),.b(left[0]));
            rt_fiber #(.LENGTH_MM(2000)) right_link(.a(b2),.b(right[0]));
            endmodule
        "#
            ),
        )
        .unwrap();
        (inputs, source)
    }

    #[test]
    fn disjoint_pods_with_two_boundary_ports_match_all_bridge_losses() {
        let (inputs, source) = two_boundary_pods();
        let (_saved_owner, saved) = term_project(&source);
        drop(inputs);
        let (_graph_dir, oracle_graph) = query_graph(&saved);
        let expected = crate::cmd::bridge_answer(&oracle_graph).unwrap();
        let stored = load_verified(&saved).unwrap();
        let rows = reachability_rows(&stored).unwrap().unwrap();
        let graph = LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0)).unwrap();
        let classes =
            fabric_engine::build::domains::domain_summaries(&stored.model, &stored.model).unwrap();
        let shapes: Vec<_> = classes
            .iter()
            .map(|class| {
                (
                    class.count,
                    graph.terms[graph.ids[&i64::from(class.term.0)]].ports.len(),
                )
            })
            .collect();
        assert!(
            !shapes.is_empty() && shapes.iter().all(|&(count, ports)| count == 2 && ports > 1),
            "{shapes:?}"
        );
        let actual = cuts_from_model(&stored, false, true)
            .unwrap()
            .expect("the two pods have disjoint components");
        assert_eq!(actual.bridges, Some(expected));
    }

    /// Each pod declares one domain with two NICs behind one switch and three
    /// behind the other. Its two groups first meet through a cable in the parent.
    fn pods_connected_outside_their_scope() -> (tempfile::TempDir, std::path::PathBuf) {
        let (inputs, source) = two_boundary_pods();
        std::fs::write(
            inputs.path().join("constraints.tcl"),
            r#"current_block pod {
                create_network_domain data
                set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^(blue|green)\[[0-2]\]/server/uplink$}] [get_domains data]
            }"#,
        ).unwrap();
        let design = std::fs::read_to_string(&source).unwrap();
        let (body, _) = design.rsplit_once("endmodule").unwrap();
        std::fs::write(
            &source,
            format!(
                r#"{body}
                rt_fiber #(.LENGTH_MM(2000)) aaa_join_a(.a(ext_a[1]),.b(left[1]));
                rt_fiber #(.LENGTH_MM(2000)) aaa_join_b(.a(ext_b[1]),.b(right[1]));
                endmodule"#
            ),
        )
        .unwrap();
        (inputs, source)
    }

    #[test]
    fn external_cables_join_groups_only_within_the_declaring_placement() {
        let (inputs, source) = pods_connected_outside_their_scope();
        let (_saved_owner, saved) = term_project(&source);
        drop(inputs);
        let (_graph_dir, oracle_graph) = query_graph(&saved);
        let expected = crate::cmd::bridge_answer(&oracle_graph).unwrap();
        for cable in ["aaa_join_a", "aaa_join_b"] {
            assert!(
                expected
                    .first
                    .iter()
                    .any(|(name, _, lost)| name.contains(cable) && *lost == 6),
                "{expected:?}"
            );
        }
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let answer = cut_answers(&saved, false, true)
            .unwrap()
            .expect("the two independently reconnected five-member placements stay separate");
        assert_eq!(answer.bridges, Some(expected));
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn a_cable_between_two_pods_preserves_each_pods_required_pairs() {
        let (stored, oracle, _files) =
            joined_pod_models(crate::target_term_tests::authored_repeated_domains_with_boundary());
        joined_pods_match_flat(&stored, &oracle);
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let rows = reachability_rows(&stored).unwrap().unwrap();
        let graph = reachability_graph(&rows, i64::from(stored.model.root.0)).unwrap();
        let pooled = Engine::default().summarize(&graph.terms, graph.root, &[]);
        let pooled_pairs: u128 = pooled
            .root_pairs()
            .iter()
            .filter(|((kind, _), _)| {
                *kind == fabric_engine::term_graph::connectivity::KIND_ENDPOINT
            })
            .map(|(_, &pairs)| pairs)
            .sum();
        assert!(
            pooled_pairs > 8,
            "pooling both pods produced {pooled_pairs} pairs"
        );
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            assert_one_port_domain_reachability(&stored, &oracle, policy);
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn a_cable_between_multiport_pods_preserves_each_pods_required_pairs() {
        let (stored, oracle, _files) = joined_pod_models(two_boundary_pods());
        joined_pods_match_flat(&stored, &oracle);
    }

    #[test]
    fn a_shared_bridge_loses_pairs_only_within_each_declaring_pod() {
        let (inputs, source) = pods_connected_outside_their_scope();
        let base_v = std::fs::read_to_string(&source).unwrap();
        let design = base_v
            .replace(
                "aaa_join_a(.a(ext_a[1]),.b(left[1]))",
                "aaa_join_a(.a(ext_a[1]),.b(ext_b[1]))",
            )
            .replace(
                "aaa_join_b(.a(ext_b[1]),.b(right[1]))",
                "aaa_join_b(.a(left[1]),.b(right[1]))",
            );
        let (body, _) = design.rsplit_once("endmodule").unwrap();
        std::fs::write(&source, format!("{body}rt_fiber #(.LENGTH_MM(2000)) shared_cut(.a(ext_a[2]),.b(left[2]));\nendmodule\n")).unwrap();
        let cabled_tcl = "create_network_domain c_all\n\
            set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^pod_(a|b)/(blue|green)\\[[0-9]+\\]/server/uplink$}] [get_domains c_all]\n";
        let (stored, oracle, _files) = unpublished_pod_models(inputs, &source, &base_v, cabled_tcl);
        let expected = crate::cmd::bridge_answer(&oracle).unwrap();
        let shared_loss = |answer: &BridgeAnswer| {
            answer
                .first
                .iter()
                .find(|(name, _, _)| name.contains("shared_cut"))
                .map(|(_, _, lost)| *lost)
        };
        assert_eq!(shared_loss(&expected), Some(12), "{expected:?}");
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let rows = rows_with_logical_cut_names(&stored.model, &stored.graph).unwrap();
        let graph = LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0)).unwrap();
        let pooled = bridge_answer(physical_cuts::direct_bridge_facts(&graph, 10).unwrap());
        assert_eq!(shared_loss(&pooled), Some(24), "{pooled:?}");
        let actual = cuts_from_model(&stored, false, true)
            .unwrap()
            .expect("each pod contributes its own two-by-three split across the common bridge");
        assert_eq!(actual.bridges, Some(expected));
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    fn assert_one_port_domain_reachability(
        stored: &StoredModel,
        oracle: &fabric_graph::FabricGraph,
        policy: RoutingPolicy,
    ) {
        let no_failures = fabric_graph::FailureSet::new();
        let simulation = FailureSimulator::with_routing(oracle, policy).unwrap();
        let expected = simulation.required_pair_counts(&no_failures).unwrap();
        assert_eq!(expected, (8, 8));
        let answer = reachability_from_model(stored, false, policy)
            .unwrap()
            .expect("a shortest path within a pod never needs a detour through its single port");
        assert_eq!((answer.reachable_pairs, answer.required_pairs), expected);
        assert_eq!(
            answer.report,
            simulation.compute_tier_reachability(&no_failures).unwrap()
        );
        assert_eq!(
            answer.longest,
            crate::cmd::longest_required_path(oracle, policy).unwrap()
        );
    }

    fn joined_pod_models(
        (inputs, source): (tempfile::TempDir, std::path::PathBuf),
    ) -> (StoredModel, fabric_graph::FabricGraph, tempfile::TempDir) {
        let original = std::fs::read_to_string(&source).unwrap();
        let (body, _) = original.rsplit_once("endmodule").unwrap();
        let shorted = format!(
            "{body}rt_fiber #(.LENGTH_MM(2000)) interpod(.a(ext_a[1]),.b(ext_b[1]));\nendmodule\n"
        );
        let unshorted = format!(
            "{body}rt_fiber #(.LENGTH_MM(2000)) interpod(.a(ext_a[1]),.b(ext_a[15]));\nendmodule\n"
        );
        std::fs::write(&source, &shorted).unwrap();
        let cabled_tcl = "current_block pod {\n\
            create_network_domain zeta\n\
            set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^blue\\[[0-1]\\]/server/uplink$}] [get_domains zeta]\n\
            }\n\
            create_network_domain c_green\n\
            set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^pod_(a|b)/green\\[[0-9]+\\]/server/uplink$}] [get_domains c_green]\n";
        unpublished_pod_models(inputs, &source, &unshorted, cabled_tcl)
    }

    fn unpublished_pod_models(
        inputs: tempfile::TempDir,
        source: &std::path::Path,
        unshorted_v: &str,
        cabled_tcl: &str,
    ) -> (StoredModel, fabric_graph::FabricGraph, tempfile::TempDir) {
        // The joined domains intentionally fail the no-shorts publication check.
        // Build the unshorted design to capture the pod's declared domain rows,
        // build the shorted topology under temporary aligned root domains, then
        // replace those root domain rows with the pod's declared domain rows.
        let tcl = inputs.path().join("constraints.tcl");
        let existing_tcl = std::fs::read_to_string(&tcl).unwrap();
        let shorted_v = std::fs::read_to_string(source).unwrap();

        std::fs::write(source, unshorted_v).unwrap();
        let dom_dir = tempfile::tempdir().unwrap();
        crate::snapshot_compiler::build_archive(source, dom_dir.path(), Default::default(), false)
            .unwrap();

        std::fs::write(source, &shorted_v).unwrap();
        std::fs::write(&tcl, cabled_tcl).unwrap();
        let dir = tempfile::tempdir().unwrap();
        crate::snapshot_compiler::build_archive(source, dir.path(), Default::default(), false)
            .unwrap();
        std::fs::write(&tcl, &existing_tcl).unwrap();

        let cabled_sqlite = dir.path().join("model.sqlite");
        let dom_sqlite = dom_dir.path().join("model.sqlite");
        {
            let db = rusqlite::Connection::open(&cabled_sqlite).unwrap();
            db.execute("attach database ?1 as dom", [dom_sqlite.to_str().unwrap()])
                .unwrap();
            db.execute_batch(
                "delete from main.physical_fact where collection = 'domain_decls';
                 delete from main.authored_clause;
                 delete from main.assessment where name = 'constraint_evaluation';
                 insert into main.physical_fact(term, collection, key, value)
                 select mt.id, df.collection, df.key, df.value
                 from dom.physical_fact df
                 join dom.physical_term dt on dt.id = df.term
                 join main.physical_term mt on mt.definition = dt.definition
                 where df.collection = 'domain_decls';
                 insert or replace into main.collection(name, present, ordering)
                 select name, present, ordering from dom.collection where name = 'domain_decls';",
            )
            .unwrap();
            db.execute_batch("detach database dom;").unwrap();
        }
        let resealed = fabric_engine::model_store::physical::seal(&cabled_sqlite).unwrap();
        std::fs::write(
            dir.path().join("trust/model.sqlite.json"),
            resealed.to_json().unwrap(),
        )
        .unwrap();
        let (_, db) = fabric_engine::model_store::physical::open_archive(dir.path()).unwrap();
        let stored = fabric_engine::model_store::physical::load_for_graph(&db).unwrap();
        let (flat_owner, oracle) =
            crate::term_query_graph::open(std::sync::Arc::new(stored.clone())).unwrap();
        drop(inputs);
        (stored, oracle, flat_owner)
    }

    fn joined_pods_match_flat(stored: &StoredModel, oracle: &fabric_graph::FabricGraph) {
        let expected = crate::cmd::bridge_answer(oracle).unwrap();
        assert!(expected
            .first
            .iter()
            .any(|(name, _, lost)| name.contains("interpod") && *lost == 0));
        assert!(expected.first.iter().any(|(_, _, lost)| *lost > 0));
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let rows = rows_with_logical_cut_names(&stored.model, &stored.graph).unwrap();
        let graph = LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0)).unwrap();
        let pooled = bridge_answer(physical_cuts::direct_bridge_facts(&graph, 10).unwrap());
        assert!(pooled
            .first
            .iter()
            .any(|(name, _, lost)| name.contains("interpod") && *lost > 0));
        let actual = cuts_from_model(stored, false, true)
            .unwrap()
            .expect("each domain is internally connected before the inter-pod cable is added");
        assert_eq!(actual.bridges, Some(expected));
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn stock_inferred_leaf_spine_reopens_with_both_routing_policies() {
        use crate::term_graph_tests::{copy_dir, design};

        let staging = tempfile::tempdir().unwrap();
        let source = design("minimal-leaf-spine");
        let repo = source.ancestors().nth(4).unwrap();
        let author = staging.path().join("examples/designs/minimal-leaf-spine");
        std::fs::create_dir_all(author.parent().unwrap()).unwrap();
        for dir in ["libraries", "specifications"] {
            std::os::unix::fs::symlink(repo.join(dir), staging.path().join(dir)).unwrap();
        }
        copy_dir(source.parent().unwrap(), &author);
        let input = author.join("design.v");
        let (_saved_owner, saved) = term_project(&input);
        assert!(seal_of(&saved).graph.is_none());
        std::fs::rename(author, staging.path().join("hidden")).unwrap();
        assert!(!input.exists());

        let (_graph_dir, oracle) = query_graph(&saved);
        let no_failures = fabric_graph::FailureSet::new();
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            let simulator = FailureSimulator::with_routing(&oracle, policy).unwrap();
            let pairs = simulator.required_pair_counts(&no_failures).unwrap();
            let expected = simulator.compute_tier_reachability(&no_failures).unwrap();
            let view = fabric_analysis::RoutingView::new(&oracle, policy).unwrap();
            let scope = oracle.reachability_scope().unwrap();
            assert_eq!(scope.domain_count(), 1);
            let fabric_analysis::LongestTerminalPath::Longest { hops, endpoints } =
                view.longest_terminal_path(scope.domain(0).unwrap())
            else {
                panic!("the stock domain has a diameter");
            };
            assert_eq!(hops, 10);
            let a = oracle.vertex(endpoints.0).unwrap().path().to_owned();
            let b = oracle.vertex(endpoints.1).unwrap().path().to_owned();
            assert_eq!((&*a, &*b), ("hosts[0]/server/nic0", "hosts[4]/server/nic0"));
            assert_eq!(pairs, (28, 28));

            let answer = match policy {
                RoutingPolicy::Any => reachability_answer(&saved),
                RoutingPolicy::ValleyFree => valley_free_answer(&saved),
            }
            .unwrap()
            .unwrap_or_else(|| panic!("no term answer from {} under {policy:?}", saved.display()));
            assert_eq!((answer.reachable_pairs, answer.required_pairs), pairs);
            assert_eq!(answer.report, expected);
            assert_eq!(
                answer.longest,
                (
                    format!("{hops} graph-edge hops"),
                    Some(format!("between {a} and {b}"))
                )
            );
            crate::cmd::cmd_analyze(&saved, true, false, false, None, policy).unwrap();
        }
        std::fs::write(saved.join("meta.json"), "{}").unwrap();
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            let error =
                crate::cmd::cmd_analyze(&saved, true, false, false, None, policy).unwrap_err();
            assert!(
                format!("{error:#}").contains("a graph is beside a model whose seal records none")
            );
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn saved_valley_free_analysis_matches_graphir_for_a_listed_domain() {
        use crate::term_graph_tests::{copy_dir, design};
        use std::io::Write as _;

        for crosses_valley in [false, true] {
            let staging = tempfile::tempdir().unwrap();
            let source = design("minimal-leaf-spine");
            let repo = source.ancestors().nth(4).unwrap();
            let author = staging.path().join("examples/designs/minimal-leaf-spine");
            std::fs::create_dir_all(author.parent().unwrap()).unwrap();
            for dir in ["libraries", "specifications"] {
                std::os::unix::fs::symlink(repo.join(dir), staging.path().join(dir)).unwrap();
            }
            copy_dir(source.parent().unwrap(), &author);
            let input = author.join("design.v");
            if crosses_valley {
                let original = std::fs::read_to_string(&input).unwrap();
                let altered = original
                    .replace("wire [7:0] servers, leaf_uplinks;", "wire [7:0] servers;")
                    .replace("leaf0, leaf1, spine_ports;", "leaf0, leaf1, spine_ports, other_spine_ports, middle_ports;")
                    .replace("assign leaf_uplinks = {leaf1[11:8],leaf0[11:8]};",
                        "rt_spine16 other_spine(.p(other_spine_ports)); rt_leaf16 middle(.p(middle_ports));");
                let (devices, _) = altered.split_once("    rt_leaf_spine_links").unwrap();
                std::fs::write(&input, format!("{devices}
                    rt_fiber #(.LENGTH_MM(8000)) left_uplink(.a(leaf0[8]), .b(spine_ports[0]));
                    rt_fiber #(.LENGTH_MM(8000)) middle_left(.a(middle_ports[0]), .b(spine_ports[1]));
                    rt_fiber #(.LENGTH_MM(8000)) middle_right(.a(middle_ports[1]), .b(other_spine_ports[1]));
                    rt_fiber #(.LENGTH_MM(8000)) right_uplink(.a(leaf1[8]), .b(other_spine_ports[0]));
                    endmodule")).unwrap();
            }
            let tcl = author.join("constraints.tcl");
            let physical = std::fs::read_to_string(&tcl).unwrap();
            let delivery = r#"
                create_network_domain delivery
                set members {}
                for {set i 0} {$i < 8} {incr i} {
                    lappend members {*}[get_pins [format {hosts[%d]/server/uplink} $i]]
                }
                set_property RT_REACHABILITY_TERMINALS $members [get_domains delivery]
            "#;
            std::fs::write(&tcl, format!("{physical}\n{delivery}\n")).unwrap();
            let (_saved_owner, saved) = term_project(&input);
            assert!(seal_of(&saved).graph.is_none());
            let retired = staging.path().join("hidden");
            std::fs::rename(&author, &retired).unwrap();
            let (_graph_dir, oracle) = query_graph(&saved);
            let no_failures = fabric_graph::FailureSet::new();
            let flat_any = FailureSimulator::new(&oracle).unwrap();
            assert_eq!(
                flat_any.required_pair_counts(&no_failures).unwrap(),
                (28, 28)
            );
            let policy = RoutingPolicy::ValleyFree;
            let flat_valley = FailureSimulator::with_routing(&oracle, policy).unwrap();
            let pairs = flat_valley.required_pair_counts(&no_failures).unwrap();
            assert_eq!(pairs, (if crosses_valley { 12 } else { 28 }, 28));
            let report = flat_valley.compute_tier_reachability(&no_failures).unwrap();
            assert_eq!(
                report.partially_reachable,
                if crosses_valley { 8 } else { 0 }
            );
            let before = fabric_engine::model_store::flat_expansions_on_this_thread();
            let answer = valley_free_answer(&saved).unwrap().unwrap();
            assert_eq!((answer.reachable_pairs, answer.required_pairs), pairs);
            assert_eq!(answer.report, report);
            assert_eq!(
                answer.longest,
                if crosses_valley {
                    (
                        "none, hosts[0]/server/nic0 cannot reach hosts[4]/server/nic0".to_owned(),
                        None,
                    )
                } else {
                    (
                        "10 graph-edge hops".to_owned(),
                        Some("between hosts[0]/server/nic0 and hosts[4]/server/nic0".to_owned()),
                    )
                }
            );
            crate::cmd::cmd_analyze(&saved, true, false, false, None, policy).unwrap();
            assert_eq!(
                fabric_engine::model_store::flat_expansions_on_this_thread(),
                before
            );
            if crosses_valley {
                std::fs::rename(&retired, &author).unwrap();
                // Keep the original design module and its authored block on both placements.
                let mut hdl = std::fs::OpenOptions::new()
                    .append(true)
                    .open(&input)
                    .unwrap();
                writeln!(
                    hdl,
                    "\nmodule repeated; design first(); design second(); endmodule"
                )
                .unwrap();
                let manifest = author.join("design.json");
                let mut config: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
                config["top"] = "repeated".into();
                std::fs::write(manifest, serde_json::to_vec(&config).unwrap()).unwrap();
                std::fs::write(
                    &tcl,
                    format!("{physical}\ncurrent_block design {{\n{delivery}\n}}\n"),
                )
                .unwrap();
                let (_saved_owner, saved) = term_project(&input);
                std::fs::rename(&author, retired).unwrap();
                let (_graph_dir, oracle) = query_graph(&saved);
                let flat = FailureSimulator::with_routing(&oracle, policy).unwrap();
                let expected = flat.compute_tier_reachability(&no_failures).unwrap();
                let pairs = flat.required_pair_counts(&no_failures).unwrap();
                assert_eq!(pairs, (24, 56));
                let before = fabric_engine::model_store::flat_expansions_on_this_thread();
                let answer = valley_free_answer(&saved)
                    .unwrap()
                    .expect("two closed pods have the same local valley");
                assert_eq!((answer.reachable_pairs, answer.required_pairs), pairs);
                assert_eq!(
                    answer.longest,
                    crate::cmd::longest_required_path(&oracle, policy).unwrap()
                );
                assert_eq!(answer.report.compute_count, expected.compute_count);
                assert_eq!(answer.report.partially_reachable, 16);
                assert_eq!(
                    answer.report.partially_reachable,
                    expected.partially_reachable
                );
                assert_eq!(answer.report.fully_reachable, expected.fully_reachable);
                assert_eq!(answer.report.isolated, expected.isolated);
                assert!(
                    (answer.report.avg_reachability - expected.avg_reachability).abs()
                        < f64::EPSILON
                );
                assert_eq!(
                    format!("{:.1}", answer.report.avg_reachability * 100.0),
                    format!("{:.1}", expected.avg_reachability * 100.0)
                );
                assert_eq!(
                    fabric_engine::model_store::flat_expansions_on_this_thread(),
                    before
                );
            }
        }
    }

    #[test]
    fn saved_local_singleton_domain_has_no_required_pairs() {
        use crate::term_graph_tests::{copy_dir, design};

        let staging = tempfile::tempdir().unwrap();
        let author = staging.path().join("authored");
        copy_dir(design("xiao-uart-cluster").parent().unwrap(), &author);
        std::fs::write(
            author.join("constraints.tcl"),
            "current_block cluster_carrier {
                create_network_domain heartbeat
                set_property RT_REACHABILITY_TERMINALS [get_pins {host/tx[0]}] [get_domains heartbeat]
            }",
        )
        .unwrap();
        let input = author.join("design.v");
        let (_sealed_dir, sealed) = term_project(&input);
        assert!(seal_of(&sealed).graph.is_none());
        std::fs::rename(author, staging.path().join("hidden")).unwrap();

        let (_graph_dir, oracle) = query_graph(&sealed);
        let simulator = FailureSimulator::new(&oracle).unwrap();
        let failure = fabric_graph::FailureSet::new();
        let pairs = simulator.required_pair_counts(&failure).unwrap();
        let expected = simulator.compute_tier_reachability(&failure).unwrap();
        assert_eq!(pairs, (0, 0));
        assert_eq!(expected.fully_reachable, 1);

        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let stored = load_verified(&sealed).unwrap();
        let classes =
            fabric_engine::build::domains::domain_summaries(&stored.model, &stored.model).unwrap();
        assert!(matches!(classes.as_slice(), [class] if class.term != stored.model.root));
        let actual = reachability_answer(&sealed).unwrap().unwrap();
        assert_eq!((actual.reachable_pairs, actual.required_pairs), pairs);
        assert_eq!(actual.report, expected);
        assert_eq!(actual.longest, ("no required pairs".to_owned(), None));
        crate::cmd::cmd_analyze(&sealed, true, false, false, None, RoutingPolicy::Any).unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn reduced_hall_distance_quotient_needs_relative_rows() {
        use fabric_engine::term_graph::{
            local_graph::PhysicalKind,
            physical_hops::{Distances, Terminal},
        };

        for racks in [2, 4] {
            let (staging, input) = crate::term_view_tests::small_2gw_with_halls(1);
            let mut manifest: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&input).unwrap()).unwrap();
            manifest["parameters"]["FLOORS"] = serde_json::json!(1);
            manifest["parameters"]["SPINE_HALLS"] = serde_json::json!(1);
            manifest["parameters"]["RACKS_PER_ROW"] = serde_json::json!(racks);
            std::fs::write(&input, manifest.to_string()).unwrap();
            let (_sealed_dir, sealed) = term_project(&input);
            assert!(seal_of(&sealed).graph.is_none());
            std::fs::rename(input.parent().unwrap(), staging.path().join("hidden")).unwrap();
            let (_graph_dir, oracle) = query_graph(&sealed);
            let routing = fabric_analysis::RoutingView::new(&oracle, RoutingPolicy::Any).unwrap();
            let failure = fabric_graph::FailureSet::new();

            let before = fabric_engine::model_store::flat_expansions_on_this_thread();
            let stored = load_verified(&sealed).unwrap();
            let rows = reachability_rows(&stored).unwrap().unwrap();
            let graph = LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0)).unwrap();
            let mut native = Distances::new(&graph);
            let endpoint = |row, computer| {
                format!("DC/single_floor/halls[0]/hall/rows[{row}]/row/node_racks[0]/rack/computers[{computer}]/unit/n0_0")
            };
            let names = [endpoint(0, 0), endpoint(0, 4), endpoint(1, 0)];
            let held: Vec<_> = names
                .iter()
                .map(|name| {
                    let (path, _, vertex) = graph.resolve_terminal(name).unwrap();
                    native.owned(Terminal { path, vertex }).unwrap()
                })
                .collect();
            let quotient_key =
                |terminal: &Terminal| (native.term_at(&terminal.path), terminal.vertex);
            assert!(held
                .iter()
                .all(|terminal| quotient_key(terminal) == quotient_key(&held[0])));

            let hall = graph
                .resolve_scope("DC/single_floor/halls[0]/hall")
                .unwrap();
            let coordinates = |terminal: &Terminal| {
                let mut term = hall.term;
                let mut cells = Vec::new();
                for &(placement, offset) in &terminal.path[hall.path.len()..] {
                    let cell = graph.cell_of(term, placement, offset);
                    cells.push(cell);
                    term = graph.cell_child[term][cell as usize];
                }
                cells
            };
            let term = native.term_at(&held[0].path);
            let pin = graph.info[term][held[0].vertex as usize].pin.unwrap();
            let lo = coordinates(&held[0]);
            let hi = coordinates(&held[2]);
            assert!(
                rows.iter()
                    .filter(|row| { graph.ids.get(&row.id) == Some(&hall.term) })
                    .flat_map(|row| &row.domains)
                    .any(|domain| {
                        domain.domain == 0
                            && domain.pin == pin
                            && domain.first == lo
                            && domain.last == hi
                    }),
                "one stored affine box spans both pivot and farthest member"
            );

            let flat_ids = |name: &str| oracle.vertex_by_path(name).unwrap().index();
            let oracle_distances = routing.distances_from(flat_ids(&names[0]), &failure);
            for (index, known) in [(0, 0), (1, 4), (2, 10)] {
                assert_eq!(oracle_distances[flat_ids(&names[index]) as usize], known);
                assert_eq!(native.distance(&held[0], &held[index]), Some(known));
            }

            assert_eq!(
                affine_domains::anchor_distances(&graph, &held[0], &held).unwrap(),
                [Some(0), Some(4), Some(10)]
            );

            // A real shared midpoint supplies both halves of the diameter
            // certificate for this plane. It is a boundary-distance problem
            // over the membership boxes, even though their endpoint roles agree.
            let trace =
                fabric_analysis::trace_between_paths(&oracle, &names[0], &names[2], &failure)
                    .unwrap();
            let center = &trace.segments[4].to;
            let owner = center.path.strip_suffix("#crossbar").unwrap();
            let resolved = graph.resolve_scope(owner).unwrap();
            let vertex = graph.info[resolved.term][..graph.own_vertices[resolved.term] as usize]
                .iter()
                .position(|info| info.physical_kind == PhysicalKind::Crossbar)
                .unwrap() as u32;
            let midpoint = Terminal {
                path: resolved.path,
                vertex,
            };
            assert_eq!(native.distance(&midpoint, &held[0]), Some(5));
            assert_eq!(native.distance(&midpoint, &held[2]), Some(5));
            let scope = oracle.reachability_scope().unwrap();
            let domain = scope.domain_of(flat_ids(&names[0])).unwrap();
            let members = scope.domain(domain).unwrap();
            assert_eq!(members.len(), 2 * racks * 18);
            let from_center = routing.distances_from(center.index, &failure);
            assert_eq!(
                members
                    .iter()
                    .map(|&member| from_center[member as usize])
                    .max(),
                Some(5)
            );
            assert!(members
                .iter()
                .all(|&member| from_center[member as usize] == 5));

            // Derive the hall's vertex labels from the detached stored graph.
            // One child profile per stored box covers both row positions.
            let labels = native
                .boundary_distance_field(&midpoint, &hall.path)
                .unwrap();
            let hall_graph = &graph.terms[hall.term];
            let boxes = rows
                .iter()
                .filter(|row| graph.ids.get(&row.id) == Some(&hall.term))
                .flat_map(|row| &row.domains)
                .filter(|row| row.domain == 0);
            let mut count = 0;
            for member in boxes {
                assert_eq!(member.first[1..], member.last[1..]);
                assert_eq!(member.pin, member.pin_last);
                let (placement, first) = graph.cell_at[hall.term][member.first[0] as usize];
                let (last_placement, last) = graph.cell_at[hall.term][member.last[0] as usize];
                assert_eq!(last_placement, placement);
                let repeated = &hall_graph.children[placement];
                let mut term = repeated.term;
                let path = member.first[1..]
                    .iter()
                    .map(|&cell| {
                        let place = graph.cell_at[term][cell as usize];
                        term = graph.cell_child[term][cell as usize];
                        place
                    })
                    .collect();
                let vertex = graph.info[term][..graph.own_vertices[term] as usize]
                    .iter()
                    .position(|info| info.pin == Some(member.pin))
                    .unwrap() as u32;
                let profile = native
                    .terminal_boundary_profile(repeated.term, &Terminal { path, vertex })
                    .unwrap();
                let mut covered = 0;
                for wire_run in &repeated.runs {
                    for span in profile.project(&labels, wire_run).unwrap() {
                        let lo = span.indices.start.max(first);
                        let hi = span.indices.end.min(last + 1);
                        if lo < hi {
                            assert_eq!(span.distance, Some(5));
                            covered += hi - lo;
                        }
                    }
                }
                assert_eq!(covered, last + 1 - first);
                count += covered;
            }
            if racks == 4 {
                let mut classes =
                    fabric_engine::build::domains::domain_summaries(&stored.model, &stored.model)
                        .unwrap();
                classes.sort_by(|a, b| a.first_key.cmp(&b.first_key));
                let partitions = reachability_partitions(&graph).unwrap();
                let diameters =
                    affine_domains::diameters(&stored, &graph, &rows, &classes, &partitions)
                        .unwrap()
                        .unwrap();
                assert_eq!(diameters.len(), scope.domain_count());
                for (domain, saved) in diameters.iter().enumerate() {
                    let members = scope.domain(domain as u32).unwrap();
                    let fabric_analysis::LongestTerminalPath::Longest {
                        hops,
                        endpoints: (from, to),
                    } = routing.longest_terminal_path(members)
                    else {
                        panic!("a checked domain must have a flat diameter");
                    };
                    assert_eq!(hops, 10);
                    assert_eq!(saved.hops, hops);
                    assert_eq!(saved.from, oracle.vertex(from).unwrap().path());
                    assert_eq!(saved.to, oracle.vertex(to).unwrap().path());
                }
            }
            assert_eq!(count, members.len() as u64);
            assert_eq!(
                fabric_engine::model_store::flat_expansions_on_this_thread(),
                before
            );
        }
    }

    #[test]
    fn reduced_hall_valley_certificates_match_every_graphir_witness() {
        use affine_domains::ValleyDomainDiameter;
        use fabric_analysis::{LongestTerminalPath, RoutingView};
        use fabric_engine::build::domains::domain_summaries;

        for inverted_rank in [false, true] {
            let (staging, input) = crate::term_view_tests::small_2gw_with_halls(1);
            let mut manifest: serde_json::Value =
                serde_json::from_slice(&std::fs::read(&input).unwrap()).unwrap();
            manifest["parameters"]["FLOORS"] = serde_json::json!(1);
            manifest["parameters"]["SPINE_HALLS"] = serde_json::json!(1);
            std::fs::write(&input, manifest.to_string()).unwrap();
            if inverted_rank {
                let path = input.with_file_name("specifications.json");
                let mut library: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
                let leaf = library
                    .as_object_mut()
                    .unwrap()
                    .values_mut()
                    .filter_map(serde_json::Value::as_array_mut)
                    .flatten()
                    .find(|spec| spec["id"] == "hyperscale.leaf.v1")
                    .unwrap();
                assert_eq!(leaf["switch_tier"], "leaf");
                leaf["switch_tier"] = "core".into();
                std::fs::write(path, library.to_string()).unwrap();
            }
            let (_sealed_dir, sealed) = term_project(&input);
            assert!(seal_of(&sealed).graph.is_none());
            std::fs::rename(input.parent().unwrap(), staging.path().join("hidden")).unwrap();
            assert!(!input.exists());

            let (_graph_dir, oracle) = query_graph(&sealed);
            let scope = oracle.reachability_scope().unwrap();
            assert_eq!(scope.domain_count(), 32);
            let policy = RoutingPolicy::ValleyFree;
            let routing = RoutingView::new(&oracle, policy).unwrap();
            let no_failures = fabric_graph::FailureSet::new();
            assert_eq!(
                FailureSimulator::new(&oracle)
                    .unwrap()
                    .required_pair_counts(&no_failures)
                    .unwrap(),
                (81_792, 81_792)
            );
            let pairs = FailureSimulator::with_routing(&oracle, policy)
                .unwrap()
                .required_pair_counts(&no_failures)
                .unwrap();
            assert_eq!(pairs, (if inverted_rank { 40_320 } else { 81_792 }, 81_792));

            let before = fabric_engine::model_store::flat_expansions_on_this_thread();
            let stored = load_verified(&sealed).unwrap();
            let rows = reachability_rows(&stored).unwrap().unwrap();
            let graph = LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0)).unwrap();
            let mut classes = domain_summaries(&stored.model, &stored.model).unwrap();
            classes.sort_by(|a, b| a.first_key.cmp(&b.first_key));
            let partitions = reachability_partitions(&graph).unwrap();
            let saved =
                affine_domains::valley_diameters(&stored, &graph, &rows, &classes, &partitions)
                    .unwrap()
                    .expect("the saved boundary shape is certified");
            assert_eq!(saved.len(), scope.domain_count());
            for (ordinal, result) in saved.into_iter().enumerate() {
                let members = scope.domain(ordinal as u32).unwrap();
                let path = |v| oracle.vertex(v).unwrap().path().to_owned();
                match (result, routing.longest_terminal_path(members)) {
                    (
                        ValleyDomainDiameter::Connected(saved),
                        LongestTerminalPath::Longest {
                            hops,
                            endpoints: (a, b),
                        },
                    ) => {
                        assert!(!inverted_rank);
                        assert_eq!(hops, 10);
                        assert_eq!((saved.hops, saved.from, saved.to), (hops, path(a), path(b)));
                    }
                    (
                        ValleyDomainDiameter::Unreachable { from, to },
                        LongestTerminalPath::Unreachable { endpoints: (a, b) },
                    ) => {
                        assert!(inverted_rank);
                        assert_eq!((from, to), (path(a), path(b)));
                    }
                    _ => panic!("different policy witness in domain {ordinal}"),
                }
            }
            if inverted_rank {
                let isolated =
                    affine_domains::isolated_peak_components(&stored, &graph, &rows, &classes)
                        .unwrap()
                        .expect("the repeated rank-isolated rows have a complete census");
                for (ordinal, class) in classes.iter().enumerate() {
                    let domain = class.class as u32;
                    assert_eq!(isolated.components.closed_components[&(0, domain, 36)], 2);
                    assert_eq!(isolated.components.closed_pairs[&(0, domain)], 1260);
                    let Some((from, to)) = &isolated.witnesses[ordinal] else {
                        panic!("this class is split");
                    };
                    let LongestTerminalPath::Unreachable { endpoints: (a, b) } =
                        routing.longest_terminal_path(scope.domain(ordinal as u32).unwrap())
                    else {
                        panic!("the oracle must be split");
                    };
                    assert_eq!(from, oracle.vertex(a).unwrap().path());
                    assert_eq!(to, oracle.vertex(b).unwrap().path());
                }
            }
            let answer = valley_free_answer(&sealed)
                .unwrap()
                .expect("exact policy census");
            let flat_report = FailureSimulator::with_routing(&oracle, policy)
                .unwrap()
                .compute_tier_reachability(&no_failures)
                .unwrap();
            assert_eq!((answer.reachable_pairs, answer.required_pairs), pairs);
            assert_eq!(answer.report.compute_count, flat_report.compute_count);
            assert_eq!(answer.report.fully_reachable, flat_report.fully_reachable);
            assert_eq!(
                answer.report.partially_reachable,
                flat_report.partially_reachable
            );
            assert_eq!(answer.report.isolated, flat_report.isolated);
            assert_eq!(
                format!("{:.1}%", answer.report.avg_reachability * 100.0),
                format!("{:.1}%", flat_report.avg_reachability * 100.0)
            );
            let from = "DC/single_floor/halls[0]/hall/rows[0]/row/node_racks[0]/rack/computers[0]/unit/n0_0";
            let to = "DC/single_floor/halls[0]/hall/rows[1]/row/node_racks[0]/rack/computers[0]/unit/n0_0";
            let longest = if inverted_rank {
                assert_eq!(answer.report.partially_reachable, 2304);
                assert_eq!(
                    format!("{:.1}%", answer.report.avg_reachability * 100.0),
                    "49.3%"
                );
                (format!("none, {from} cannot reach {to}"), None)
            } else {
                (
                    "10 graph-edge hops".to_owned(),
                    Some(format!("between {from} and {to}")),
                )
            };
            assert_eq!(answer.longest, longest);
            crate::cmd::cmd_analyze(&sealed, true, false, false, None, policy).unwrap();
            assert_eq!(
                fabric_engine::model_store::flat_expansions_on_this_thread(),
                before
            );
        }
    }

    #[test]
    fn saved_nested_domains_match_graphir_reachability_and_diameter() {
        use fabric_engine::build::domains::domain_summaries;

        let (staging, input) = crate::term_view_tests::small_2gw_with_halls(2);
        let (_sealed_dir, sealed) = term_project(&input);
        let seal = seal_of(&sealed);
        assert!(seal.graph.is_none());
        std::fs::rename(input.parent().unwrap(), staging.path().join("hidden")).unwrap();
        assert!(!input.exists());

        let (_graph_dir, oracle) = query_graph(&sealed);
        let simulator = FailureSimulator::new(&oracle).unwrap();
        let failed = fabric_graph::FailureSet::new();
        assert_eq!(
            simulator.required_pair_counts(&failed).unwrap(),
            (329_472, 329_472)
        );
        let stored = load_verified(&sealed).unwrap();
        let classes = domain_summaries(&stored.model, &stored.model).unwrap();
        let domain_rows = fabric_engine::term_graph::local_graph::stored_domain_rows(&stored.graph);
        assert!(domain_rows.map(Result::unwrap).any(|(_, row)| row
            .first
            .iter()
            .zip(&row.last)
            .filter(|(a, b)| a != b)
            .count()
            > 1));
        assert_eq!(classes.len(), 32);
        assert!(classes
            .iter()
            .all(|class| class.count == 1 && class.members == 144));

        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let first = "DC/multi_floor/floors[0]/level/halls[0]/hall/rows[0]/row/node_racks[0]/rack/computers[0]/unit/n0_0";
        let second = "DC/multi_floor/floors[1]/level/halls[0]/hall/rows[0]/row/node_racks[0]/rack/computers[0]/unit/n0_0";
        let leaf = |row| {
            format!(
            "DC/multi_floor/floors[0]/level/halls[0]/hall/rows[{row}]/row/leaf_racks[0]/rack/groups[0]/group/leaves[0]/leaf#crossbar"
        )
        };
        let (a, b) = (leaf(0), leaf(1));
        crate::term_graph_tests::assert_saved_edge_cuts(
            &sealed,
            &oracle,
            &[(first, second), (&a, &b), (&b, &a)],
        );
        let mut cut_rows = rows_with_logical_cut_names(&stored.model, &stored.graph).unwrap();
        assert_eq!(
            compact_articulation(&stored.model, &mut cut_rows, 10).unwrap(),
            Some(crate::cmd::articulation_answer(&oracle)),
            "the projected switch blocks must preserve every articulation and its name"
        );
        let kept = LocalGraphs::from_rows(&cut_rows, i64::from(stored.model.root.0)).unwrap();
        let partitions = reachability_partitions(&kept).unwrap();
        let bound = |rows: &[TermRows], hops, valley| {
            fabric_engine::term_graph::physical_hops::common_switch_cover(
                &stored.model,
                rows,
                &partitions,
                hops,
                valley,
            )
            .unwrap()
            .is_some()
        };
        assert!(bound(&cut_rows, 10, false));
        assert!(bound(&cut_rows, 10, true));
        assert!(!bound(&cut_rows, 9, false));
        let mut missing_forwarding = cut_rows.clone();
        for row in &mut missing_forwarding {
            row.forwarding.clear();
            row.forwarding_runs.clear();
        }
        assert!(!bound(&missing_forwarding, 10, false));
        assert!(
            physical_cuts::routed_optical_cut_forest(&stored, &mut missing_forwarding, 10)
                .unwrap()
                .is_none()
        );
        let complete_rows = cut_rows.clone();
        let (cuts, forest) = physical_cuts::routed_optical_cut_forest(&stored, &mut cut_rows, 10)
            .unwrap()
            .expect("the optical proof kept a proper subset of real switch runs");
        assert_eq!(
            cut_rows, complete_rows,
            "a query must restore every physical route"
        );
        let census = |graph| {
            let result = reachability_census(graph, &classes).unwrap().unwrap();
            (result.required_pairs, result.reachable_pairs, result.report)
        };
        assert_eq!(census(&forest), census(&kept));
        let mut disconnected = cut_rows.clone();
        let external = disconnected
            .iter_mut()
            .find(|row| {
                stored
                    .model
                    .placement_counts
                    .get(&fabric_model::normalized::TermKey(row.id as u32))
                    == Some(&1)
                    && (!row.chain_runs.is_empty() || !row.ranked_chains.is_empty())
            })
            .expect("the external switch fabric");
        external.chain_runs.clear();
        external.ranked_chains.clear();
        external.chains.clear();
        let disconnected =
            LocalGraphs::from_rows(&disconnected, i64::from(stored.model.root.0)).unwrap();
        assert!(
            uniform_cut_answer(cuts, &disconnected, &classes, 144)
                .unwrap()
                .is_none(),
            "a subgraph that loses required pairs cannot certify their original connectivity"
        );

        let flat_bridges = crate::cmd::bridge_answer(&oracle).unwrap();
        assert!(flat_bridges.first.iter().all(|(_, _, loss)| *loss == 143));
        let complete_before = COMPLETE_BRIDGE_GRAPHS.get();
        for find_ap in [false, true] {
            let actual = cuts_from_model(&stored, find_ap, true).unwrap().unwrap();
            assert_eq!(actual.bridges.as_ref(), Some(&flat_bridges));
            if find_ap {
                assert_eq!(
                    actual.articulation,
                    Some(crate::cmd::articulation_answer(&oracle))
                );
            }
        }
        assert_eq!(
            COMPLETE_BRIDGE_GRAPHS.get(),
            complete_before,
            "qualified optical bridges built the complete physical graph"
        );
        assert_eq!(
            uniform_attachment_bridges(&stored, &cut_rows, &kept)
                .unwrap()
                .expect("the detached optical routes prove every sampled attachment"),
            flat_bridges
        );
        // Join two distinct, real NICs from one held packet range through an
        // internal link. Both physical attachments stay in the archive, but
        // disconnecting either one no longer isolates its NIC.
        use fabric_engine::term_graph::local_graph::{
            EdgeAttrs, End, InternalEdge, InternalEnd, Relation,
        };
        let mut crossing = cut_rows.clone();
        let owner = crossing
            .iter_mut()
            .find(|row| {
                row.domains.iter().any(|member| {
                    member.kind == fabric_engine::term_graph::connectivity::KIND_ENDPOINT
                        && member.first != member.last
                })
            })
            .unwrap();
        let domain = owner
            .domains
            .iter()
            .find(|member| {
                member.kind == fabric_engine::term_graph::connectivity::KIND_ENDPOINT
                    && member.first != member.last
            })
            .unwrap();
        let end = |path: &[u32], pin: u32| {
            InternalEnd::Terminal(End {
                path: path.to_vec(),
                pin,
            })
        };
        owner.internal_edges.push(InternalEdge {
            a: end(&domain.first, domain.pin),
            b: end(&domain.last, domain.pin_last),
            attrs: EdgeAttrs {
                relation: Some(Relation::InternalLink),
                link_identity: Some("query-crosses-two-real-nics".into()),
                ..Default::default()
            },
        });
        let crossed = LocalGraphs::from_rows(&crossing, i64::from(stored.model.root.0)).unwrap();
        assert!(
            physical_cuts::compact_routed_optical_cuts(&stored, &crossing, &crossed, 10)
                .unwrap()
                .is_none()
        );

        assert!(
            physical_cuts::routed_optical_cut_forest(&stored, &mut crossing, 10)
                .unwrap()
                .is_none(),
            "a cross-NIC bypass invalidates the route-cut proof"
        );

        let point = |name: &str| {
            let (path, _, vertex) = kept.resolve_terminal(name).unwrap();
            fabric_engine::term_graph::physical_hops::Terminal { path, vertex }
        };
        let source = point(first);
        let target = point(second);
        let same_plane = physical_cuts::single_attachment_cut(&stored, &kept, &source, &target)
            .unwrap()
            .expect("the source is a single-homed NIC");
        assert_eq!((same_plane.0.count, same_plane.1), (1, 5760));
        let other_plane = point(&second.replace("n0_0", "n0_1"));
        assert!(
            physical_cuts::single_attachment_cut(&stored, &kept, &source, &other_plane)
                .unwrap()
                .is_none()
        );
        assert!(
            physical_cuts::single_attachment_cut(&stored, &kept, &source, &source)
                .unwrap()
                .is_none()
        );
        let cuts = cuts_from_model(&stored, false, true)
            .unwrap()
            .expect("saved bridges across both halls");
        assert_eq!(cuts.bridges, Some(flat_bridges));
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            let simulator = FailureSimulator::with_routing(&oracle, policy).unwrap();
            let expected = simulator.required_pair_counts(&failed).unwrap();
            let longest = crate::cmd::longest_required_path(&oracle, policy).unwrap();
            let answer = reachability_from_model(&stored, false, policy)
                .unwrap()
                .unwrap_or_else(|| panic!("the saved ranges cover both halls under {policy:?}"));
            assert_eq!(
                (answer.reachable_pairs, answer.required_pairs),
                expected,
                "{policy:?}"
            );
            assert_eq!(
                answer.report,
                simulator.compute_tier_reachability(&failed).unwrap(),
                "{policy:?}"
            );
            assert_eq!(answer.longest, longest, "{policy:?}");
            crate::cmd::cmd_analyze(&sealed, true, false, false, None, policy).unwrap();
        }
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn saved_nested_peak_components_match_graphir() {
        let (stage, input) = crate::term_view_tests::small_2gw_with_halls(2);
        let specifications = input.with_file_name("specifications.json");
        let mut library: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&specifications).unwrap()).unwrap();
        let leaf = library
            .as_object_mut()
            .unwrap()
            .values_mut()
            .filter_map(serde_json::Value::as_array_mut)
            .flatten()
            .find(|specification| specification["id"] == "hyperscale.leaf.v1")
            .unwrap();
        assert_eq!(leaf["switch_tier"], "leaf");
        leaf["switch_tier"] = "core".into();
        std::fs::write(&specifications, library.to_string()).unwrap();
        let (_saved_root, saved) = term_project(&input);
        assert!(seal_of(&saved).graph.is_none());
        std::fs::rename(input.parent().unwrap(), stage.path().join("hidden")).unwrap();

        let (_graph_dir, graph) = query_graph(&saved);
        let policy = RoutingPolicy::ValleyFree;
        let oracle = FailureSimulator::with_routing(&graph, policy).unwrap();
        let failed = fabric_graph::FailureSet::new();
        let expected_pairs = oracle.required_pair_counts(&failed).unwrap();
        assert_eq!(expected_pairs.1, 329_472);
        assert!(expected_pairs.0 > 0 && expected_pairs.0 < expected_pairs.1);
        let expected_report = oracle.compute_tier_reachability(&failed).unwrap();
        let expected_path = crate::cmd::longest_required_path(&graph, policy).unwrap();
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let held = valley_free_answer(&saved)
            .unwrap()
            .expect("complete peak components");
        assert_eq!((held.reachable_pairs, held.required_pairs), expected_pairs);
        assert_eq!(held.report.compute_count, expected_report.compute_count);
        assert_eq!(held.report.fully_reachable, expected_report.fully_reachable);
        assert_eq!(
            held.report.partially_reachable,
            expected_report.partially_reachable
        );
        assert_eq!(held.report.isolated, expected_report.isolated);
        assert_eq!(
            format!("{:.1}%", held.report.avg_reachability * 100.0),
            format!("{:.1}%", expected_report.avg_reachability * 100.0)
        );
        assert_eq!(held.longest, expected_path);
        crate::cmd::cmd_analyze(&saved, true, false, false, None, policy).unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn reduced_two_gw_affine_domain_census_matches_graphir() {
        use fabric_engine::build::domains::domain_summaries;

        let (staging, input) = crate::term_view_tests::small_2gw_with_halls(1);
        let mut manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&input).unwrap()).unwrap();
        manifest["parameters"]["FLOORS"] = serde_json::json!(1);
        manifest["parameters"]["SPINE_HALLS"] = serde_json::json!(1);
        std::fs::write(&input, manifest.to_string()).unwrap();

        let (_sealed_dir, sealed) = term_project(&input);
        assert!(seal_of(&sealed).graph.is_none());
        std::fs::rename(input.parent().unwrap(), staging.path().join("hidden")).unwrap();

        let (_graph_dir, oracle) = query_graph(&sealed);
        let simulator = FailureSimulator::new(&oracle).unwrap();
        let failure = fabric_graph::FailureSet::new();
        let expected_pairs = simulator.required_pair_counts(&failure).unwrap();
        let expected_report = simulator.compute_tier_reachability(&failure).unwrap();
        assert_eq!(expected_pairs, (81_792, 81_792));
        assert_eq!(expected_report.compute_count, 2_304);
        let scope = oracle.reachability_scope().unwrap();
        let routing = fabric_analysis::RoutingView::new(&oracle, RoutingPolicy::Any).unwrap();
        assert_eq!(scope.domain_count(), 32);
        let best = (0..32)
            .map(
                |domain| match routing.longest_terminal_path(scope.domain(domain).unwrap()) {
                    fabric_analysis::LongestTerminalPath::Longest { hops, endpoints } => {
                        (hops, endpoints)
                    }
                    other => panic!("unexpected flat diameter: {other:?}"),
                },
            )
            .reduce(|best, next| if next.0 > best.0 { next } else { best })
            .unwrap();
        let names =
            [best.1 .0, best.1 .1].map(|vertex| oracle.vertex(vertex).unwrap().path().to_owned());
        assert_eq!(best.0, 10);
        assert_eq!(names, [
            "DC/single_floor/halls[0]/hall/rows[0]/row/node_racks[0]/rack/computers[0]/unit/n0_0",
            "DC/single_floor/halls[0]/hall/rows[1]/row/node_racks[0]/rack/computers[0]/unit/n0_0",
        ]);

        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let stored = load_verified(&sealed).unwrap();
        let rows = reachability_rows(&stored).unwrap().unwrap();
        assert!(stored
            .model
            .rows
            .keys()
            .any(|key| key.table == Table::TopoLogicalLinks));
        let root = i64::from(stored.model.root.0);
        let domains: Vec<_> = rows
            .iter()
            .flat_map(|term| term.domains.iter().map(|domain| (term.id, domain)))
            .collect();
        assert_eq!(domains.len(), 1_152);
        assert!(domains
            .iter()
            .all(|(term, domain)| *term != root && domain.first != domain.last));
        let graph = LocalGraphs::from_rows(&rows, root).unwrap();
        let classes = domain_summaries(&stored.model, &stored.model).unwrap();
        assert_eq!(classes.len(), 32);
        assert!(classes
            .iter()
            .all(|class| class.count == 1 && class.members == 72));
        assert!(!affine_domains::unsupported_member_boxes(&stored, &classes).unwrap());
        let exact = reachability_census(&graph, &classes).unwrap().unwrap();
        assert_eq!(
            (exact.reachable_pairs, exact.required_pairs),
            expected_pairs
        );
        assert_eq!(exact.report, expected_report);
        let answer = reachability_answer(&sealed).unwrap().unwrap();
        assert_eq!(
            (answer.reachable_pairs, answer.required_pairs),
            expected_pairs
        );
        assert_eq!(answer.report, expected_report);
        assert_eq!(
            answer.longest,
            (
                "10 graph-edge hops".to_owned(),
                Some(format!("between {} and {}", names[0], names[1]))
            )
        );
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }
}
