//! The islands of the island terms (RT-ARCH-814 step 7m, part B; RT-ARCH-1010).
//!
//! There is no flat graph, so the components of `graph.no_partitions` and the internal-link
//! bridges of `graph.no_bridges` come from two places: the cabled fabric (the hubs and the NICs the
//! skeleton knows) and the *islands* of the terms that own internal topology. An island term is a
//! term with a `TopoInstances` or `TopoLogicalLinks` row, whatever its size. Its graph is lowered
//! once per internal class from the universe the topology rows already come from
//! (`internal::lower_universe`: the term and the cells its `internal` aspect reads, never a
//! placement of it and never a cell no topology reads), by [`universe_islands`]. A vertex is a
//! *fabric vertex* when it is a NIC port or a port or the `#crossbar` of a *hub device* (a device
//! whose `#crossbar` has three or more forwarding edges), and an *island* is a connected component
//! of the graph with no fabric vertex. Every placement of the term has the same islands: the
//! count of placements multiplies them and a label is stored once, rooted at the universe.
//!
//! [`unit_parts`] gives, per island term, its islands: their size, whether they are a contract
//! component (a vertex of a switch or an NVLink switch), the switch nodes that own their vertices
//! and the bridges inside them. What it rests on is guarded, each guard an `Err` with its words:
//!
//! - **G-one**: no edge of a graph joins the cabled fabric to another part, and no internal link
//!   joins two fabric vertices, so a component is all fabric or an island;
//! - **G-link, identity**: the fabric is composed (7f): no cabled link lies outside every domain;
//! - **G-link, ends**: a cable that ends on a device inside an island term ends on a fabric
//!   terminal, by the type of the device, so that no island is cabled from outside its term
//!   (a device outside every island term is fabric by its cable).
//!
//! An island is the same at every placement of its term (the oracle's: `tests/unit_graph.rs`).
use super::constraints::Whole;
use super::flat_order::{DeviceInfo, FlatVertexKey, Seq, VertexKey};
use super::graph_fabric::{fabric_components, FabricComponents};
use super::internal::{InternalTopology, LocalPin};
use super::paths::{placements, shared_closed_flat};
use super::wiring::WireSource;
use super::{BuildCx, LocalCell};
use crate::verilog_hops::{EdgeKind, UnitGraph};
use anyhow::Result;
use fabric_analysis::cable_cuts::{cable_bridges, CableGraph};
use fabric_graph::{HierarchyKind, NodeType};
use fabric_model::identifier_escape::escape;
use fabric_model::normalized::{Model, Table, TermKey};
use fabric_model::FabricDef;
use std::collections::{BTreeSet, HashMap, HashSet};

pub(super) type IslandAnchor = (String, Option<String>, u32);

mod idle_switches;
pub(super) use idle_switches::idle_two_port_switches;
mod placement_owners;
use placement_owners::{OwnerPlacements, SelectedPlacements};

/// The islands of every island term. An island exists once per placement of its term.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UnitParts {
    /// One entry per island term, ascending, with islands or without.
    pub units: Vec<UnitIslands>,
}

/// The islands of one internal class: what its universe's graph holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UniverseIslands {
    /// The root the labels and switch nodes are relative to: the universe's root path.
    pub at: String,
    pub non_device_vertices: u64,
    pub islands: Vec<Island>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitIslands {
    pub term: TermKey,
    /// If terminal ends vary, these islands belong to one combined placement context.
    pub context: Option<u32>,
    /// The root of the bridge labels: replace it by a placement's path to name one there.
    pub at: String,
    /// `paths::placements(cx)` of the term.
    pub placements: u128,
    /// Vertices of the graph that are neither a port nor the `#crossbar` of a device
    /// (crossbars of forwarding owners, internal vertices): the term's share of `V` in G-sum.
    pub non_device_vertices: u64,
    /// In ascending order of each island's least vertex index in the graph.
    pub islands: Vec<Island>,
    /// A term can be both the island owner and part of a higher owner's graph.
    exposed: Option<SelectedPlacements>,
    active_two_port_sites: Option<Vec<u32>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Island {
    pub vertices: u64,
    /// Vertices that are device ports (neither the `#crossbar` nor an internal vertex).
    pub terminals: u64,
    /// Forwarding edges inside it.
    pub forwarding: u64,
    /// Internal links inside it.
    pub internal_links: u64,
    /// A vertex has a parent device whose kind `is_switching()`: a contract component.
    pub switching: bool,
    /// Paths of the `HierarchyKind::Switch` nodes that own a vertex of it, sorted, relative to
    /// `at` (the part after `at/`; the whole path when `at` is empty).
    pub switch_nodes: Vec<String>,
    /// Labels of the bridges `cable_bridges` counts in the island alone, as lowered at `at`,
    /// sorted. At placement `p` the label is this one with the leading `at` replaced by `p`.
    pub bridges: Vec<String>,
}

/// The terms that can own islands. A topology row can contribute an island
/// when the placement that carries it is outside any higher topology owner.
fn topology_owners(model: &Model) -> BTreeSet<TermKey> {
    model
        .rows
        .keys()
        .filter(|key| matches!(key.table, Table::TopoInstances | Table::TopoLogicalLinks))
        .map(|key| base_of(model, key.term))
        .collect()
}

/// Terms that can contribute islands at one or more placements, in row order.
/// A variant of a mixed owner can contribute only its uncovered contexts.
/// The model and context come from the same completed term lowering.
pub fn island_terms(cx: &BuildCx<'_>, model: &Model) -> Vec<TermKey> {
    let owners = topology_owners(model);
    let uncovered = placement_owners::uncovered(cx, &owners)
        .expect("the model was lowered with this build context");
    model
        .terms
        .keys()
        .copied()
        .filter(|&term| {
            let base = base_of(model, term);
            owners.contains(&base) && uncovered[base.0 as usize] != 0
        })
        .collect()
}

/// The terms strictly below any of `terms` (reachable through cells).
fn terms_inside(cx: &BuildCx<'_>, owners: &BTreeSet<TermKey>) -> HashSet<TermKey> {
    let ids = cx.ids();
    let mut inside: HashSet<_> = owners.iter().copied().collect();
    let mut stack: Vec<_> = owners.iter().copied().collect();
    while let Some(term) = stack.pop() {
        for &child in ids.distinct_children(term) {
            if inside.insert(child) {
                stack.push(child);
            }
        }
    }
    inside
}

impl UnitIslands {
    pub(super) fn idle_two_port_count(&self) -> u128 {
        self.active_two_port_sites
            .as_ref()
            .map_or(0, |_| self.placements)
    }

    /// The first placements covered by these islands, for the bounded diagnostic witnesses.
    pub fn placement_paths(
        &self,
        cx: &BuildCx<'_>,
        model: &Model,
        limit: usize,
    ) -> Result<Vec<String>> {
        if let Some(active) = &self.active_two_port_sites {
            return idle_switches::idle_paths(cx, self.term, active, limit);
        }
        if let Some(exposed) = &self.exposed {
            return exposed.paths(model, limit);
        }
        match self.context {
            None => super::unit::placements_of(cx, model, self.term, limit),
            Some(context) => model
                .contexts
                .chains(base_of(model, self.term).0, context)
                .take(limit)
                .map(|chain| model.chain_path(&chain))
                .collect(),
        }
    }
}

fn append_islands(
    units: &mut Vec<UnitIslands>,
    census: Option<Result<&UniverseIslands, &String>>,
    term: TermKey,
    context: Option<u32>,
    placements: u128,
    exposed: Option<SelectedPlacements>,
) -> Result<(), String> {
    if exposed.is_some() && placements == 0 {
        return Ok(());
    }
    let islands = match census {
        None => return Ok(()),
        Some(Err(reason)) => return Err(reason.clone()),
        Some(Ok(islands)) => islands,
    };
    units.push(UnitIslands {
        term,
        context,
        at: islands.at.clone(),
        placements,
        non_device_vertices: islands.non_device_vertices,
        islands: islands.islands.clone(),
        exposed,
        active_two_port_sites: None,
    });
    Ok(())
}

/// The islands of every island term of the design, or why they are not composed.
pub fn unit_parts(cx: &BuildCx<'_>, model: &Model) -> Result<Result<UnitParts, String>> {
    compose_unit_parts(cx, model, None)
}

pub(super) fn unit_parts_with_fabric(
    cx: &BuildCx<'_>,
    model: &Model,
    fabric: &FabricComponents,
    idle: Vec<UnitIslands>,
) -> Result<Result<UnitParts, String>> {
    compose_unit_parts(cx, model, Some((fabric, idle)))
}

fn compose_unit_parts(
    cx: &BuildCx<'_>,
    model: &Model,
    prepared: Option<(&FabricComponents, Vec<UnitIslands>)>,
) -> Result<Result<UnitParts, String>> {
    // A variant of an island term has the body of its block term: the ids and the cells below are
    // the block term's (a variant is no block type of the tree).
    let owners = topology_owners(model);
    let inside = terms_inside(cx, &owners);
    if let Err(reason) = link_ends(cx, &inside)? {
        return Ok(Err(reason));
    }
    let held;
    let (fabric, idle) = match prepared {
        Some(prepared) => prepared,
        None => {
            held = fabric_components(cx)?;
            (&held, idle_two_port_switches(cx, model, &held)?)
        }
    };
    if let Some(reason) = &fabric.unsupported {
        return Ok(Err(reason.clone()));
    }
    let counts = placements(cx);
    let exposed = OwnerPlacements::new(cx, model, &owners, &counts)?;
    let mut parts = UnitParts::default();
    let ends = super::terminal_ends::terminal_end_contexts(cx)?;
    let variable_ends = ends.as_ref().filter(|ends| ends.needs_variants());
    for &term in model.terms.keys() {
        let base = base_of(model, term);
        if !owners.contains(&base) || !exposed.contains(base) {
            continue;
        }
        if variable_ends.and_then(|ends| ends.contexts(base)).is_none() {
            let selected = exposed.select(model, base, term, None);
            let placements = selected
                .as_ref()
                .map_or_else(|| placement_count(model, &counts, term), |s| s.count());
            if selected.is_some() && placements == 0 {
                continue;
            }
            let class = cx.internal_class(base);
            let rack = super::internal::checked_rack_islands(cx, class)?;
            let owner = if rack.is_none() {
                super::internal::owner_islands(cx, class)?
            } else {
                None
            };
            let topology;
            let census = match (rack.as_ref(), owner.as_ref()) {
                (Some(islands), _) => Some(Ok(islands)),
                (None, Some(res)) => Some(res.as_ref()),
                (None, None) => {
                    topology = cx.get::<InternalTopology>(class)?;
                    topology.islands.as_ref().map(Result::as_ref)
                }
            };
            if let Err(reason) =
                append_islands(&mut parts.units, census, term, None, placements, selected)
            {
                return Ok(Err(reason));
            }
            continue;
        }
        let rack = super::internal::checked_rack_islands(cx, cx.internal_class(base))?;
        let owner_contexts = if rack.is_none() {
            super::internal::context_owner_islands(cx, base)?
                .filter(|contexts| contexts.iter().all(Option::is_some))
        } else {
            None
        };
        let topologies = (rack.is_none() && owner_contexts.is_none())
            .then(|| cx.get::<super::internal::ContextTopologies>(base))
            .transpose()?;
        let view = cx.get::<super::scoped::ScopedView>(base)?;
        let assigned = model.variant_contexts.get(&term);
        let mut excluded = HashSet::new();
        if assigned.is_none() {
            for (variant, ordinals) in &model.variant_contexts {
                if base_of(model, *variant) == base {
                    excluded.extend(ordinals.iter().copied());
                }
            }
        }
        for (ordinal, context) in view.contexts.iter().enumerate() {
            let ordinal = ordinal as u32;
            let belongs = assigned.map_or_else(
                || !excluded.contains(&ordinal),
                |list| list.contains(&ordinal),
            );
            if !belongs {
                continue;
            }
            let census = match (rack.as_ref(), owner_contexts.as_ref()) {
                (Some(islands), _) => Some(Ok(islands)),
                (None, Some(contexts)) => contexts[context.terminal_context as usize]
                    .as_ref()
                    .map(Result::as_ref),
                (None, None) => topologies.as_ref().expect("complete island topologies")
                    [context.terminal_context as usize]
                    .islands
                    .as_ref()
                    .map(Result::as_ref),
            };
            let selected = exposed.select(model, base, term, Some(ordinal));
            let placements = selected.as_ref().map_or(context.weight, |s| s.count());
            if let Err(reason) = append_islands(
                &mut parts.units,
                census,
                term,
                Some(ordinal),
                placements,
                selected,
            ) {
                return Ok(Err(reason));
            }
        }
    }
    if !idle.is_empty() {
        parts.units.extend(idle);
        parts.units.sort_by_key(|unit| unit.term);
    }
    Ok(Ok(parts))
}

/// The islands of the graph of one universe, lowered at its root `at` (called once per internal
/// class by `internal::lower_universe`), or the words of the guard it breaks.
pub fn universe_islands(
    fabric: &FabricDef,
    at: &str,
    label: &str,
) -> Result<std::result::Result<UniverseIslands, String>> {
    Ok(universe_islands_with_anchors(fabric, at, label)?.map(|(islands, _)| islands))
}

pub(super) fn universe_islands_with_anchors(
    fabric: &FabricDef,
    at: &str,
    label: &str,
) -> Result<std::result::Result<(UniverseIslands, Vec<IslandAnchor>), String>> {
    let graph = match crate::verilog_hops::unit_graph(fabric) {
        Ok(graph) => graph,
        Err(error) => {
            return Ok(Err(format!(
                "{label}: the universe does not lower: {error:#}"
            )))
        }
    };
    let at_slash = format!("{at}/");
    Ok(
        analyze_with_least(&graph, at, label).map(|(analysis, least)| {
            let anchors = least
                .into_iter()
                .map(|rep_v| {
                    let path = graph.paths[rep_v as usize]
                        .strip_prefix(&at_slash)
                        .unwrap_or(&graph.paths[rep_v as usize])
                        .to_owned();
                    let parent = graph.parent_paths[rep_v as usize].as_deref().map(|p| {
                        if p == at {
                            String::new()
                        } else {
                            p.strip_prefix(&at_slash).unwrap_or(p).to_owned()
                        }
                    });
                    (path, parent, rep_v)
                })
                .collect();
            (
                UniverseIslands {
                    at: at.to_owned(),
                    non_device_vertices: analysis.non_device_vertices,
                    islands: analysis.islands,
                },
                anchors,
            )
        }),
    )
}

fn vertex_key_for_anchor(
    cx: &BuildCx<'_>,
    order: &super::flat_order::VertexOrder,
    root_prefix: &str,
    (rel_path, rel_parent, local): &IslandAnchor,
) -> Option<VertexKey> {
    let full_path = if root_prefix.is_empty() {
        rel_path.clone()
    } else {
        format!("{root_prefix}/{rel_path}")
    };
    if let Some(key) = order.key(cx, &full_path, true).ok()? {
        return Some(key);
    }
    let owner = match rel_parent {
        Some(p) if p.is_empty() => root_prefix.to_owned(),
        Some(p) if root_prefix.is_empty() => p.clone(),
        Some(p) => format!("{root_prefix}/{p}"),
        None => full_path,
    };
    Some(VertexKey::Internal {
        owner,
        local: *local,
    })
}

pub(super) fn merge_sorted_islands(
    cx: &BuildCx<'_>,
    term: TermKey,
    at: &str,
    groups: Vec<(String, UniverseIslands, Vec<IslandAnchor>)>,
) -> Option<(UniverseIslands, Vec<IslandAnchor>)> {
    let ids = cx.ids();
    let root_prefix = if term == ids.root() {
        String::new()
    } else {
        super::constraints::render_chain(
            ids,
            &cx.get::<super::constraints::FirstPlacement>(term).ok()?,
        )
    };
    let order = cx.get::<FlatVertexKey>(Whole).ok()?;
    let at_slash = format!("{at}/");
    let mut total_non_device = 0u64;
    let mut items: Vec<(VertexKey, Island, IslandAnchor)> = Vec::new();
    for (prefix, unit, anchors) in groups {
        total_non_device = total_non_device.checked_add(unit.non_device_vertices)?;
        if unit.islands.len() != anchors.len() {
            return None;
        }
        for (mut island, anchor) in unit.islands.into_iter().zip(anchors) {
            let rebased_anchor = if prefix.is_empty() {
                anchor
            } else {
                for node in &mut island.switch_nodes {
                    if node.is_empty() {
                        *node = prefix.clone();
                    } else {
                        *node = format!("{prefix}/{node}");
                    }
                }
                island.switch_nodes.sort();
                island.switch_nodes.dedup();
                for bridge in &mut island.bridges {
                    let rest = bridge.strip_prefix(&at_slash)?;
                    *bridge = format!("{at_slash}{prefix}/{rest}");
                }
                island.bridges.sort();
                let path = format!("{prefix}/{}", anchor.0);
                let parent = anchor.1.map(|p| {
                    if p.is_empty() {
                        prefix.clone()
                    } else {
                        format!("{prefix}/{p}")
                    }
                });
                (path, parent, anchor.2)
            };
            let key = vertex_key_for_anchor(cx, &order, &root_prefix, &rebased_anchor)?;
            items.push((key, island, rebased_anchor));
        }
    }
    items.sort_by(|a, b| a.0.cmp(&b.0));
    let mut islands = Vec::with_capacity(items.len());
    let mut anchors = Vec::with_capacity(items.len());
    for (_, island, anchor) in items {
        islands.push(island);
        anchors.push(anchor);
    }
    Some((
        UniverseIslands {
            at: at.to_owned(),
            non_device_vertices: total_non_device,
            islands,
        },
        anchors,
    ))
}

fn match_member_prefix<'a>(
    prefixes: &'a [(String, String)],
    rel: &str,
) -> Option<(usize, &'a str, &'a str)> {
    prefixes.iter().enumerate().find_map(|(i, (rep, copy))| {
        if rel == rep {
            Some((i, rep.as_str(), copy.as_str()))
        } else if rel
            .strip_prefix(rep.as_str())
            .is_some_and(|rest| rest.starts_with('/') || rest.starts_with('#'))
        {
            Some((i, rep.as_str(), copy.as_str()))
        } else {
            None
        }
    })
}

/// Compute the whole census from representatives of checked closed groups.
pub(super) fn repeated_universe_census(
    cx: &BuildCx<'_>,
    term: TermKey,
    fabric: &FabricDef,
    at: &str,
    label: &str,
    group_of: impl Fn(&str) -> Option<(usize, u64)>,
    group_copies: &[Vec<Vec<LocalCell>>],
) -> Option<(UniverseIslands, Vec<IslandAnchor>)> {
    let graph = crate::verilog_hops::unit_graph(fabric).ok()?;
    let (analysis, least) = analyze_with_least(&graph, at, label).ok()?;
    let non_device_vertices = counted_vertices(&graph, group_of)?;
    let at_slash = format!("{at}/");
    if analysis.islands.is_empty() {
        return Some((
            UniverseIslands {
                at: at.to_owned(),
                non_device_vertices,
                islands: analysis.islands,
            },
            Vec::new(),
        ));
    }
    let ids = cx.ids();
    let paths = ids.paths(term);
    let mut rendered_groups: Vec<Vec<Vec<(String, String)>>> =
        Vec::with_capacity(group_copies.len());
    let mut all_prefixes: Vec<String> = Vec::new();
    for copies in group_copies {
        let rep_cells = copies.first()?;
        let mut rep_order: Vec<(String, usize)> = rep_cells
            .iter()
            .enumerate()
            .map(|(i, &c)| (paths.render(c), i))
            .collect();
        rep_order.sort_unstable();
        let rep_ranks: Vec<usize> = rep_order.iter().map(|(_, i)| *i).collect();
        let mut copies_rendered = Vec::with_capacity(copies.len());
        for copy_cells in copies {
            if copy_cells.len() != rep_cells.len() {
                return None;
            }
            let mut copy_order: Vec<(String, usize)> = copy_cells
                .iter()
                .enumerate()
                .map(|(i, &c)| (paths.render(c), i))
                .collect();
            copy_order.sort_unstable();
            if copy_order
                .iter()
                .zip(&rep_ranks)
                .any(|((_, ci), ri)| ci != ri)
            {
                return None;
            }
            let mut pairs = Vec::with_capacity(rep_cells.len());
            for (&rc, &cc) in rep_cells.iter().zip(copy_cells) {
                let rp = paths.render(rc);
                let cp = paths.render(cc);
                all_prefixes.push(cp.clone());
                pairs.push((rp, cp));
            }
            copies_rendered.push(pairs);
        }
        rendered_groups.push(copies_rendered);
    }
    all_prefixes.sort();
    for pair in all_prefixes.windows(2) {
        if pair[1] == pair[0]
            || pair[1]
                .strip_prefix(&pair[0])
                .is_some_and(|rest| rest.starts_with('/'))
        {
            return None;
        }
    }
    let root_prefix = if term == ids.root() {
        String::new()
    } else {
        super::constraints::render_chain(
            ids,
            &cx.get::<super::constraints::FirstPlacement>(term).ok()?,
        )
    };
    let order = cx.get::<FlatVertexKey>(Whole).ok()?;
    let mut expanded: Vec<(VertexKey, Island, IslandAnchor)> = Vec::new();
    for (island_idx, rep_island) in analysis.islands.iter().enumerate() {
        let rep_v = least[island_idx] as usize;
        let rel_path = graph.paths[rep_v].strip_prefix(&at_slash)?;
        let (group_idx, rep_prefix, _) =
            rendered_groups
                .iter()
                .enumerate()
                .find_map(|(gi, copies)| {
                    let rep = copies.first()?;
                    let (_, rp, _) = match_member_prefix(rep, rel_path)?;
                    Some((gi, rp, ()))
                })?;
        let rep_tail = rel_path.strip_prefix(rep_prefix)?;
        let rep_parent_rel = graph.parent_paths[rep_v]
            .as_deref()
            .and_then(|p| p.strip_prefix(&at_slash));
        let rep_pairs = rendered_groups[group_idx].first()?;
        for copy_pairs in &rendered_groups[group_idx] {
            let mut member_idx = None;
            for (mi, (rp, _)) in copy_pairs.iter().enumerate() {
                if rp == rep_prefix {
                    member_idx = Some(mi);
                    break;
                }
            }
            let copy_prefix = &copy_pairs[member_idx?].1;
            let placed_rel = format!("{copy_prefix}{rep_tail}");
            let placed_parent = match rep_parent_rel {
                Some(parent_rel) => {
                    let (mi, rp, _) = match_member_prefix(rep_pairs, parent_rel)?;
                    let tail = parent_rel.strip_prefix(rp)?;
                    Some(format!("{}{tail}", copy_pairs[mi].1))
                }
                None => None,
            };
            let anchor = (placed_rel, placed_parent, rep_v as u32);
            let vertex_key = vertex_key_for_anchor(cx, &order, &root_prefix, &anchor)?;
            let mut placed_island = rep_island.clone();
            for node in &mut placed_island.switch_nodes {
                let (mi, rp, _) = match_member_prefix(rep_pairs, node)?;
                let tail = node.strip_prefix(rp)?;
                *node = format!("{}{tail}", copy_pairs[mi].1);
            }
            placed_island.switch_nodes.sort();
            placed_island.switch_nodes.dedup();
            for bridge in &mut placed_island.bridges {
                let rel_bridge = bridge.strip_prefix(&at_slash)?;
                let (mi, rp, _) = match_member_prefix(rep_pairs, rel_bridge)?;
                let tail = rel_bridge.strip_prefix(rp)?;
                *bridge = format!("{at_slash}{}{tail}", copy_pairs[mi].1);
            }
            placed_island.bridges.sort();
            expanded.push((vertex_key, placed_island, anchor));
        }
    }
    expanded.sort_by(|a, b| a.0.cmp(&b.0));
    let mut islands = Vec::with_capacity(expanded.len());
    let mut anchors = Vec::with_capacity(expanded.len());
    for (_, island, anchor) in expanded {
        islands.push(island);
        anchors.push(anchor);
    }
    Some((
        UniverseIslands {
            at: at.to_owned(),
            non_device_vertices,
            islands,
        },
        anchors,
    ))
}

fn counted_vertices(
    graph: &UnitGraph,
    group_of: impl Fn(&str) -> Option<(usize, u64)>,
) -> Option<u64> {
    let mut groups = Vec::with_capacity(graph.paths.len());
    let mut count = 0u64;
    for (v, name) in graph.paths.iter().enumerate() {
        let group = group_of(name)?;
        if let Some(parent) = &graph.parent_paths[v] {
            if group_of(parent) != Some(group) {
                return None;
            }
        }
        if is_non_device_vertex(graph, v) {
            count = count.checked_add(group.1)?;
        }
        groups.push(group);
    }
    if graph
        .edges
        .iter()
        .any(|&(a, b)| groups[a as usize] != groups[b as usize])
    {
        return None;
    }
    Some(count)
}

/// How many placements the term has: those of a variant term are its own, those of any other
/// term are its block term's less the ones variants took.
fn placement_count(model: &Model, counts: &[u128], term: TermKey) -> u128 {
    match model.terms.get(&term).and_then(|t| t.variant_of) {
        Some(_) => model.placement_counts.get(&term).copied().unwrap_or(0),
        None => {
            let taken: u128 = model
                .terms
                .iter()
                .filter(|(_, t)| t.variant_of == Some(term))
                .map(|(key, _)| model.placement_counts.get(key).copied().unwrap_or(0))
                .sum();
            counts[term.0 as usize].saturating_sub(taken)
        }
    }
}

fn base_of(model: &Model, term: TermKey) -> TermKey {
    model
        .terms
        .get(&term)
        .and_then(|t| t.variant_of)
        .unwrap_or(term)
}

/// Whether a device type has a hub: a `#crossbar` of three or more ports in the graph.
fn is_hub(info: &DeviceInfo, view: bool) -> bool {
    if info.nvswitch || (info.nvlink_envelope && view) || info.composite {
        return false;
    }
    match info.seq {
        Seq::Switch => info.ports >= 3,
        Seq::Compute => info.nvlink_ports > 0 && info.ports + info.nvlink_ports >= 3,
    }
}

/// Whether the port in `slot` of a device type is a fabric vertex: a port of a hub, or a NIC port
/// (a computer's NIC ports come first) or a port of a composite switch's chip.
fn fabric_slot(info: &DeviceInfo, slot: u32, view: bool) -> bool {
    is_hub(info, view) || info.composite || (info.seq == Seq::Compute && slot < info.ports)
}

/// G-link, ends: every closed link class with a cable step that ends on a device inside an island
/// term ends on a fabric terminal by type.
pub fn link_ends(cx: &BuildCx<'_>, inside: &HashSet<TermKey>) -> Result<Result<(), String>> {
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let view = super::internal::has_topology_view(cx)?;
    for (link, _) in shared_closed_flat(cx)?.iter() {
        if !link.steps.iter().any(|step| step.cable) {
            continue;
        }
        for end in [link.a, link.b] {
            // A device outside every island term has no island to be cabled from outside: its
            // component is fabric by the cable itself, whatever its ports are by type.
            if !inside.contains(&end.0) {
                continue;
            }
            let pin = cx.terminal_id(end.0, LocalPin(end.1))?;
            let fabric = order.device(end.0).is_some_and(|info| {
                info.slots
                    .get(&escape(&pin))
                    .is_some_and(|&slot| fabric_slot(info, slot, view))
            });
            if !fabric {
                return Ok(Err(format!(
                    "a cable ends on {pin} of {}, which is neither a hub port nor a NIC",
                    cx.ids().name(end.0)
                )));
            }
        }
    }
    Ok(Ok(()))
}

/// G-link, identity: every cabled link is in the skeleton of the fabric (7f), so that no island is
/// cabled from outside its unit and the cabled fabric is the one the components are made of. The
/// reason is the one `fabric_components` gives.
pub fn link_identity(cx: &BuildCx<'_>) -> Result<Result<(), String>> {
    Ok(
        match super::graph_fabric::fabric_components(cx)?.unsupported {
            Some(reason) => Err(reason),
            None => Ok(()),
        },
    )
}

/// What the graph of one unit holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Analysis {
    /// Per vertex: whether it is a fabric vertex.
    pub fabric: Vec<bool>,
    pub non_device_vertices: u64,
    pub islands: Vec<Island>,
}

pub(super) fn find(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        parent[x as usize] = parent[parent[x as usize] as usize];
        x = parent[x as usize];
    }
    x
}

pub(super) fn union(parent: &mut [u32], a: u32, b: u32) {
    let (ra, rb) = (find(parent, a), find(parent, b));
    if ra != rb {
        // The lower index stays the root.
        let (low, high) = (ra.min(rb), ra.max(rb));
        parent[high as usize] = low;
    }
}

/// The path below `at`: `at/rest` gives `rest`; with an empty `at` the whole path; `at` itself
/// gives an empty path.
fn relative<'a>(at: &str, path: &'a str) -> Option<&'a str> {
    if at.is_empty() {
        return Some(path);
    }
    if path == at {
        return Some("");
    }
    path.strip_prefix(at)?.strip_prefix('/')
}

/// The fabric vertices of a unit graph: the NIC ports, and the `#crossbar` of every hub device
/// with the ports it joins.
pub fn fabric_vertices(graph: &UnitGraph) -> Vec<bool> {
    let n = graph.paths.len();
    let mut forwarding = vec![0u32; n];
    for (&(a, b), kind) in graph.edges.iter().zip(&graph.edge_kinds) {
        if *kind == EdgeKind::Forwarding {
            forwarding[a as usize] += 1;
            forwarding[b as usize] += 1;
        }
    }
    let hub = |v: u32| graph.device_crossbar[v as usize] && forwarding[v as usize] >= 3;
    let mut fabric: Vec<bool> = graph
        .kinds
        .iter()
        .map(|kind| kind.well_known() == Some(NodeType::ComputeNic))
        .collect();
    for v in 0..n as u32 {
        if hub(v) {
            fabric[v as usize] = true;
        }
    }
    // A composite switch is part of the cabled fabric whole: its chips are hubs and its ports are
    // theirs (RT-ARCH-1003).
    for (v, owned) in graph.composite_owned.iter().enumerate() {
        if *owned {
            fabric[v] = true;
        }
    }
    for (&(a, b), kind) in graph.edges.iter().zip(&graph.edge_kinds) {
        if *kind == EdgeKind::Forwarding {
            if hub(a) {
                fabric[b as usize] = true;
            }
            if hub(b) {
                fabric[a as usize] = true;
            }
        }
    }
    fabric
}

fn is_non_device_vertex(graph: &UnitGraph, v: usize) -> bool {
    let port = graph.kinds[v]
        .well_known()
        .is_some_and(|kind| kind != NodeType::CrossbarPort);
    !(port || graph.device_crossbar[v])
}

/// The islands of one unit graph lowered at `at`, or the words of the guard it breaks (G-one).
/// `label` names the unit term in the words.
#[cfg(test)]
pub(crate) fn analyze(
    graph: &UnitGraph,
    at: &str,
    label: &str,
) -> std::result::Result<Analysis, String> {
    analyze_with_least(graph, at, label).map(|(analysis, _)| analysis)
}

pub(crate) fn analyze_with_least(
    graph: &UnitGraph,
    at: &str,
    label: &str,
) -> std::result::Result<(Analysis, Vec<u32>), String> {
    let n = graph.paths.len();
    let fabric = fabric_vertices(graph);
    // G-one.
    for (e, &(a, b)) in graph.edges.iter().enumerate() {
        let (fa, fb) = (fabric[a as usize], fabric[b as usize]);
        let kind = graph.edge_kinds[e];
        // An edge inside a composite switch joins fabric vertices: it is no internal part.
        let inside = graph.composite_owned.get(a as usize) == Some(&true)
            && graph.composite_owned.get(b as usize) == Some(&true);
        let breaks = !inside
            && (fa != fb
                || (kind == EdgeKind::InternalLink && fa && fb)
                || (matches!(kind, EdgeKind::Cable(_)) && !fa));
        if breaks {
            let at_fabric = if fa { a } else { b };
            return Err(format!(
                "unit {label}: {} joins the cabled fabric to an internal part",
                graph.paths[at_fabric as usize]
            ));
        }
    }
    let mut parent: Vec<u32> = (0..n as u32).collect();
    for &(a, b) in &graph.edges {
        union(&mut parent, a, b);
    }
    let mut holds_fabric = vec![false; n];
    for v in 0..n as u32 {
        if fabric[v as usize] {
            let root = find(&mut parent, v);
            holds_fabric[root as usize] = true;
        }
    }
    // Islands in ascending order of their least vertex.
    let mut island_of = vec![u32::MAX; n];
    let mut islands: Vec<Island> = Vec::new();
    let mut least: Vec<u32> = Vec::new();
    for v in 0..n as u32 {
        let root = find(&mut parent, v);
        if holds_fabric[root as usize] {
            continue;
        }
        if island_of[root as usize] == u32::MAX {
            island_of[root as usize] = islands.len() as u32;
            least.push(v);
            islands.push(Island {
                vertices: 0,
                terminals: 0,
                forwarding: 0,
                internal_links: 0,
                switching: false,
                switch_nodes: Vec::new(),
                bridges: Vec::new(),
            });
        }
        let island = &mut islands[island_of[root as usize] as usize];
        island.vertices += 1;
        if graph.kinds[v as usize]
            .well_known()
            .is_some_and(|kind| kind != NodeType::CrossbarPort)
        {
            island.terminals += 1;
        }
        match graph.parent_kinds[v as usize] {
            Some(kind) if kind.is_switching() => island.switching = true,
            _ => {}
        }
        if graph.parent_kinds[v as usize] == Some(HierarchyKind::Switch) {
            let path = graph.parent_paths[v as usize]
                .as_deref()
                .expect("a vertex with a parent kind has a parent path");
            let Some(rest) = relative(at, path) else {
                return Err(format!(
                    "unit {label}: {path} owns a vertex of an island and is not under {at}"
                ));
            };
            island.switch_nodes.push(rest.to_owned());
        }
    }
    for island in &mut islands {
        island.switch_nodes.sort();
        island.switch_nodes.dedup();
    }
    for (&(a, _), kind) in graph.edges.iter().zip(&graph.edge_kinds) {
        let root = find(&mut parent, a);
        let Some(island) = islands.get_mut(island_of[root as usize] as usize) else {
            continue;
        };
        match kind {
            EdgeKind::Forwarding => island.forwarding += 1,
            EdgeKind::InternalLink => island.internal_links += 1,
            _ => {}
        }
    }
    // Bridges: forwarding edges contracted, one unit per internal link with an identity, over the
    // vertices of the islands.
    let mut forwarding: Vec<u32> = (0..n as u32).collect();
    for (&(a, b), kind) in graph.edges.iter().zip(&graph.edge_kinds) {
        if *kind == EdgeKind::Forwarding {
            union(&mut forwarding, a, b);
        }
    }
    let mut node_of_root: HashMap<u32, usize> = HashMap::new();
    let mut node_has_switch: Vec<bool> = Vec::new();
    let mut node_of = vec![usize::MAX; n];
    for v in 0..n as u32 {
        if holds_fabric[find(&mut parent, v) as usize] {
            continue;
        }
        let root = find(&mut forwarding, v);
        let next = node_of_root.len();
        let node = *node_of_root.entry(root).or_insert_with(|| {
            node_has_switch.push(false);
            next
        });
        node_of[v as usize] = node;
        if graph.parent_kinds[v as usize].is_some_and(HierarchyKind::is_switching) {
            node_has_switch[node] = true;
        }
    }
    let mut units: Vec<(String, Vec<usize>)> = Vec::new();
    let mut unit_island: Vec<u32> = Vec::new();
    for (e, &(a, b)) in graph.edges.iter().enumerate() {
        let Some(identity) = &graph.link_ids[e] else {
            continue;
        };
        if graph.edge_kinds[e] != EdgeKind::InternalLink {
            continue;
        }
        let (na, nb) = (node_of[a as usize], node_of[b as usize]);
        if na == usize::MAX || nb == usize::MAX || na == nb {
            continue;
        }
        units.push((identity.clone(), vec![na, nb]));
        unit_island.push(island_of[find(&mut parent, a) as usize]);
    }
    let cables = CableGraph::from_parts(node_of_root.len(), node_has_switch, units);
    for bridge in cable_bridges(&cables) {
        islands[unit_island[bridge.unit] as usize]
            .bridges
            .push(bridge.label);
    }
    for island in &mut islands {
        island.bridges.sort();
    }
    let non_device_vertices = (0..n).filter(|&v| is_non_device_vertex(graph, v)).count() as u64;
    Ok((
        Analysis {
            fabric,
            non_device_vertices,
            islands,
        },
        least,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_graph::{VertexKindDef, VertexKindFlags};

    /// A hand-built unit graph: parts of one switch node each, joined by internal links.
    struct Builder {
        graph: UnitGraph,
    }

    impl Builder {
        fn new() -> Self {
            Self {
                graph: UnitGraph::default(),
            }
        }

        /// A vertex of a switch (an NVLink switch port) owned by `owner`.
        fn part(&mut self, path: &str, owner: &str, kind: HierarchyKind) -> u32 {
            self.vertex(NodeType::NvSwitchPort.into(), path, owner, kind)
        }

        fn vertex(
            &mut self,
            kind: VertexKindDef,
            path: &str,
            owner: &str,
            parent: HierarchyKind,
        ) -> u32 {
            let g = &mut self.graph;
            g.paths.push(path.to_owned());
            g.parent_paths.push(Some(owner.to_owned()));
            g.kinds.push(kind);
            g.parent_kinds.push(Some(parent));
            g.device_crossbar.push(false);
            (g.paths.len() - 1) as u32
        }

        fn edge(&mut self, a: u32, b: u32, kind: EdgeKind, id: Option<&str>) {
            let g = &mut self.graph;
            g.edges.push((a, b));
            g.edge_kinds.push(kind);
            g.link_ids.push(id.map(str::to_owned));
        }

        fn link(&mut self, a: u32, b: u32, id: &str) {
            self.edge(a, b, EdgeKind::InternalLink, Some(id));
        }

        /// A switching part of one vertex pair joined by a forwarding edge: a contracted node.
        fn node(&mut self, name: &str) -> (u32, u32) {
            let owner = format!("u/{name}");
            let a = self.part(&format!("{owner}/a"), &owner, HierarchyKind::Switch);
            let b = self.part(&format!("{owner}/b"), &owner, HierarchyKind::Switch);
            self.edge(a, b, EdgeKind::Forwarding, None);
            (a, b)
        }
    }

    #[test]
    fn repeated_census_counts_closed_groups_and_refuses_crossing_edges() {
        let mut graph = Builder::new();
        let a = graph.vertex(
            NodeType::CrossbarPort.into(),
            "u/a/x",
            "u/a",
            HierarchyKind::Switch,
        );
        let b = graph.vertex(
            NodeType::CrossbarPort.into(),
            "u/a/y",
            "u/a",
            HierarchyKind::Switch,
        );
        let c = graph.vertex(
            NodeType::CrossbarPort.into(),
            "u/b/x",
            "u/b",
            HierarchyKind::Switch,
        );
        graph.edge(a, b, EdgeKind::Forwarding, None);
        let groups = |name: &str| match name.split('/').nth(1)? {
            "a" => Some((0, 3)),
            "b" => Some((1, 2)),
            _ => None,
        };
        assert_eq!(counted_vertices(&graph.graph, groups), Some(8));
        graph.graph.parent_paths[c as usize] = Some("u/a".to_owned());
        assert_eq!(counted_vertices(&graph.graph, groups), None);
        graph.graph.parent_paths[c as usize] = Some("u/b".to_owned());
        graph.edge(b, c, EdgeKind::Forwarding, None);
        let same_weights = |name: &str| groups(name).map(|(group, _)| (group, 3));
        assert_eq!(
            counted_vertices(&graph.graph, same_weights),
            None,
            "equal multiplicity cannot disguise an edge between distinct groups"
        );
    }

    #[test]
    fn two_switching_nodes_joined_by_one_internal_link_are_one_bridge() {
        let mut b = Builder::new();
        let (a0, _) = b.node("x");
        let (b0, _) = b.node("y");
        b.link(a0, b0, "u/link0");
        let analysis = analyze(&b.graph, "u", "T").unwrap();
        assert_eq!(analysis.islands.len(), 1);
        let island = &analysis.islands[0];
        assert_eq!(island.vertices, 4);
        assert!(island.switching);
        assert_eq!(island.switch_nodes, ["x", "y"]);
        assert_eq!(island.bridges, ["u/link0"]);
        assert_eq!(analysis.non_device_vertices, 0);
    }

    #[test]
    fn two_internal_links_between_two_nodes_are_no_bridge() {
        let mut b = Builder::new();
        let (a0, a1) = b.node("x");
        let (b0, b1) = b.node("y");
        b.link(a0, b0, "u/link0");
        b.link(a1, b1, "u/link1");
        let analysis = analyze(&b.graph, "u", "T").unwrap();
        assert_eq!(analysis.islands.len(), 1);
        assert!(analysis.islands[0].bridges.is_empty());
    }

    #[test]
    fn a_star_has_a_bridge_only_where_both_sides_are_switching() {
        // A hub node joined to three switching leaves: every link has a switching node on each
        // side, so every link is a bridge between switching parts.
        let mut b = Builder::new();
        let (h, _) = b.node("hub");
        for i in 0..3 {
            let (leaf, _) = b.node(&format!("leaf{i}"));
            b.link(h, leaf, &format!("u/l{i}"));
        }
        let analysis = analyze(&b.graph, "u", "T").unwrap();
        assert_eq!(analysis.islands[0].bridges, ["u/l0", "u/l1", "u/l2"]);
        // The same star in which the leaves hold no switching part has no bridge: a side with no
        // switch and no endpoint is a dead end.
        let mut b = Builder::new();
        let (h, _) = b.node("hub");
        for i in 0..3 {
            let leaf = b.part(&format!("u/p{i}"), &format!("u/p{i}"), HierarchyKind::Tray);
            b.link(h, leaf, &format!("u/l{i}"));
        }
        let analysis = analyze(&b.graph, "u", "T").unwrap();
        assert!(analysis.islands[0].bridges.is_empty());
    }

    #[test]
    fn a_fabric_vertex_makes_its_component_no_island() {
        let mut b = Builder::new();
        let nic = b.vertex(
            NodeType::ComputeNic.into(),
            "u/n/nic0",
            "u/n",
            HierarchyKind::Compute,
        );
        let other = b.vertex(
            VertexKindDef::custom("t", VertexKindFlags::default()),
            "u/n/t",
            "u/n/c",
            HierarchyKind::Other,
        );
        let analysis = analyze(&b.graph, "u", "T").unwrap();
        // The NIC is alone; the custom vertex is an island of one, not switching.
        assert_eq!(analysis.islands.len(), 1);
        assert_eq!(analysis.islands[0].vertices, 1);
        assert!(!analysis.islands[0].switching);
        assert_eq!(analysis.non_device_vertices, 1);
        assert!(analysis.fabric[nic as usize] && !analysis.fabric[other as usize]);
    }

    #[test]
    fn g_one_refuses_a_nic_linked_to_an_internal_vertex() {
        let mut b = Builder::new();
        let nic = b.vertex(
            NodeType::ComputeNic.into(),
            "u/n/nic0",
            "u/n",
            HierarchyKind::Compute,
        );
        let internal = b.vertex(
            VertexKindDef::custom("t", VertexKindFlags::default()),
            "u/n/t",
            "u/n/c",
            HierarchyKind::Other,
        );
        b.link(nic, internal, "u/link");
        assert_eq!(
            analyze(&b.graph, "u", "T").unwrap_err(),
            "unit T: u/n/nic0 joins the cabled fabric to an internal part"
        );
    }

    #[test]
    fn g_one_refuses_an_internal_link_between_two_fabric_vertices() {
        let mut b = Builder::new();
        let nics: Vec<u32> = (0..2)
            .map(|i| {
                b.vertex(
                    NodeType::ComputeNic.into(),
                    &format!("u/n/nic{i}"),
                    "u/n",
                    HierarchyKind::Compute,
                )
            })
            .collect();
        b.link(nics[0], nics[1], "u/link");
        assert!(analyze(&b.graph, "u", "T").is_err());
    }

    #[test]
    fn a_switch_node_path_is_relative_to_the_placement() {
        assert_eq!(relative("a/b", "a/b/c/d"), Some("c/d"));
        assert_eq!(relative("", "a/b"), Some("a/b"));
        assert_eq!(relative("a/b", "a/bc/d"), None);
        assert_eq!(relative("a/b", "a/b"), Some(""));
    }
}
