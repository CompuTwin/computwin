//! Bridge findings for closed optical routes with separate logical links.

mod domains;
mod logical;
mod nearby;
mod partition;

use super::{Bridge, Cuts, PowerNames};
use crate::build::{
    internal::LocalPin,
    paths::{
        device_pair_bounds, prove_plain_cable_path_usage, shared_cable_segments, DeviceSites,
        FlatLink, PlainCablePathUsage,
    },
    placement_runs::{cell_contexts_from, chain_at, count},
    routes::ModelSource,
    wiring::{lane_path_from, Pinned, WireSource},
    LocalCell,
};
use crate::model_store::StoredModel;
use crate::term_graph::{
    connectivity::{Dsu, Engine, KIND_ENDPOINT, KIND_SWITCH},
    local_graph::{
        separated_saved_nvlink, ChainRow, ChainRun, End, LocalGraphs, PhysicalKind, PortNode,
        RankedChain, RunEnd, TermRows, VClass,
    },
};
use anyhow::{Context, Result};
use fabric_model::{
    affine::Aff,
    normalized::{join, Model, TermKey},
    stage_timing::mark,
};
use fabric_verilog::specification::ComponentKind;
use std::collections::{BTreeMap, BTreeSet};

/// Verify optical bridge facts for an authenticated graph whose declared NIC
/// domains have equal connected size. Refuse when independent route-unit or
/// forwarding evidence is insufficient.
pub fn compact_routed_optical_cuts(
    stored: &StoredModel,
    rows: &[TermRows],
    graph: &LocalGraphs,
    sample: usize,
) -> Result<Option<Cuts>> {
    if !separated_saved_nvlink(stored, graph)? {
        return Ok(None);
    }
    Ok(
        routed_optical_cuts(stored, rows, sample, RouteEvidence::Graph(None))?
            .map(|(cuts, _)| cuts),
    )
}

/// Retain original switch links that join two previously disconnected switch
/// components. Reachability on this subgraph is a lower bound. The caller must
/// establish that it already contains every required pair; all cut counts,
/// route-unit checks and ordered attachment names use the intact rows.
pub fn routed_optical_cut_forest(
    stored: &StoredModel,
    rows: &mut [TermRows],
    sample: usize,
) -> Result<Option<(Cuts, LocalGraphs)>> {
    let mut forest = SwitchForest::default();
    let Some((cuts, _)) = routed_optical_cuts(
        stored,
        rows,
        sample,
        RouteEvidence::Graph(Some(&mut forest)),
    )?
    else {
        return Ok(None);
    };
    let Some(owner) = forest.owner else {
        return Ok(None);
    };
    let index = rows
        .iter()
        .position(|row| row.id == i64::from(owner.0))
        .context("optical fabric term has no physical rows")?;
    let row = &mut rows[index];
    if row.chains.len() == forest.chains.len()
        && row.chain_runs.len() == forest.runs.len()
        && row.ranked_chains.len() == forest.ranked.len()
    {
        return Ok(None);
    }
    let chains = std::mem::replace(&mut row.chains, forest.chains);
    let runs = std::mem::replace(&mut row.chain_runs, forest.runs);
    let ranked = std::mem::replace(&mut row.ranked_chains, forest.ranked);
    let graph = LocalGraphs::from_rows(rows, i64::from(stored.model.root.0));
    rows[index].chains = chains;
    rows[index].chain_runs = runs;
    rows[index].ranked_chains = ranked;
    let graph = graph?;
    if !separated_saved_nvlink(stored, &graph)? {
        return Ok(None);
    }
    Ok(Some((cuts, graph)))
}

#[derive(Default)]
struct SwitchForest {
    owner: Option<TermKey>,
    chains: Vec<ChainRow>,
    runs: Vec<ChainRun>,
    ranked: Vec<RankedChain>,
}

enum RouteEvidence<'a> {
    Graph(Option<&'a mut SwitchForest>),
    Wiring(&'a mut Option<(partition::PartitionRows, domains::DomainLocations)>),
}

/// The connected-component graph and membership labels established by the same wiring traversal.
pub struct WiredComponents {
    pub cuts: Cuts,
    pub paths: PlainCablePathUsage,
    pub graph: LocalGraphs,
    sites: domains::DomainLocations,
}

impl WiredComponents {
    pub fn domains(&self) -> &[crate::build::domains::DomainSummary] {
        &self.sites.summaries
    }

    /// Look up a resolved packet switch in the same device ordering used to join domain NICs.
    pub fn switch_domains(&self, model: &Model, path: &[(usize, u64)]) -> Option<&[u32]> {
        let mut term = self.graph.root;
        let mut cells = Vec::with_capacity(path.len());
        for &(placement, index) in path {
            let cell = *self
                .graph
                .members
                .get(term)?
                .get(placement)?
                .get(usize::try_from(index).ok()?)?;
            cells.push(LocalCell(cell));
            term = self.graph.cell_child[term][cell as usize];
        }
        let site = self.sites.layout.origin(model, model.root, &cells)?;
        let component = self.sites.components.get(site as usize)?;
        Some(
            self.sites
                .by_component
                .get(component)
                .map_or(&[], Vec::as_slice),
        )
    }
}

/// Recompute the physical cuts and the connected components of equally sized NIC
/// domains from placed cables and device forwarding. The returned graph preserves
/// component membership and vertex weights. Its edges are for partition queries.
pub fn wired_optical_partition(
    stored: &StoredModel,
    sample: usize,
) -> Result<Option<WiredComponents>> {
    if !stored.model.variant_contexts.is_empty()
        || !stored.model.context_overrides.is_empty()
        || !stored.model.placement_overrides.is_empty()
    {
        return Ok(None);
    }
    let rows = crate::term_graph::derive::device_rows(stored)?;
    let mut wiring = None;
    let Some((cuts, paths)) =
        routed_optical_cuts(stored, &rows, sample, RouteEvidence::Wiring(&mut wiring))?
    else {
        return Ok(None);
    };
    let (partition, sites) = wiring.context("missing verified switch components")?;
    let graph = partition.graph(rows, stored.model.root)?;
    Ok(
        separated_saved_nvlink(stored, &graph)?.then_some(WiredComponents {
            cuts,
            paths,
            graph,
            sites,
        }),
    )
}

fn routed_optical_cuts(
    stored: &StoredModel,
    rows: &[TermRows],
    sample: usize,
    routes: RouteEvidence<'_>,
) -> Result<Option<(Cuts, PlainCablePathUsage)>> {
    let Some(usage) = prove_plain_cable_path_usage(stored)? else {
        return Ok(None);
    };
    mark("validate_saved_optical_bridge_path_classes");
    let model = &stored.model;
    let wires = ModelSource::new(model, model);
    let Some((attachment, fabric)) = optical_scopes(&usage, &wires)? else {
        return Ok(None);
    };
    if !crate::term_graph::network::complete_declared_nic_partition(&model.placement_counts, rows) {
        return Ok(None);
    }
    mark("validate_saved_optical_bridge_nic_domains");
    let (shared, held_attachment, located) = match routes {
        RouteEvidence::Graph(forest) => {
            let row_of = |term: TermKey| rows.iter().find(|row| row.id == i64::from(term.0));
            let (Some(fabric_row), Some(attachment_row)) = (row_of(fabric), row_of(attachment))
            else {
                return Ok(None);
            };
            let Some(shared) = shared_cable_segments(stored, &usage, Some(rows))? else {
                return Ok(None);
            };
            if !fabric_has_no_route_cut(
                &wires,
                &DeviceSites::of(model)?,
                rows,
                fabric,
                fabric_row,
                forest,
            )? {
                return Ok(None);
            }
            (shared, Some(attachment_row), None)
        }
        RouteEvidence::Wiring(partition) => {
            let switches = switch_pins(rows)?;
            let mut nics = BTreeSet::new();
            for row in rows {
                let term = TermKey(u32::try_from(row.id)?);
                for vertex in &row.vertices {
                    if crate::term_graph::network::is_compute_nic(
                        vertex.class,
                        vertex.node,
                        vertex.pin,
                    ) {
                        if let Some(pin) = vertex.pin {
                            nics.insert((term, pin));
                        }
                    }
                }
            }
            for classes in usage.classes().values() {
                for link in classes.keys() {
                    for (term, pin) in [link.a, link.b] {
                        let attached = match wires.kind(term)? {
                            Some(ComponentKind::Switch) => {
                                switches.get(&term).is_some_and(|pins| pins.contains(&pin))
                            }
                            Some(ComponentKind::Computer) => nics.contains(&(term, pin)),
                            _ => false,
                        };
                        if !attached {
                            return Ok(None);
                        }
                    }
                }
            }
            let Some(located) = device_pair_bounds(stored, usage.classes(), Some(fabric))? else {
                return Ok(None);
            };
            let Some(shared) = usage.shared_segments(located.maximum) else {
                return Ok(None);
            };
            (shared, None, Some((located, switches, partition)))
        }
    };
    mark("validate_saved_optical_bridge_fabric_cuts");
    let Some((count, names, anchors)) =
        attachment_units(model, &wires, attachment, &usage, held_attachment, sample)?
    else {
        return Ok(None);
    };
    if let Some((located, switches, wiring)) = located {
        let Some((sites, members)) =
            domains::equally_connected(model, rows, located, fabric, attachment, &anchors)?
        else {
            return Ok(None);
        };
        let mut partition = partition::PartitionRows::default();
        if !partition.add(
            model,
            &sites.layout,
            fabric,
            attachment,
            &switches,
            &anchors,
            members,
        ) {
            return Ok(None);
        }
        *wiring = Some((partition, sites));
    }
    mark("validate_saved_optical_bridge_attachment_units");

    // The remaining internal links may contain forwarding parts. A component
    // with one significant vertex has no reportable cut and cannot bypass an
    // attachment or join two switches when the optical edges are restored.
    if logical::isolated(rows).is_some() {
        mark("validate_saved_optical_bridge_local_components");
    } else {
        let mut logical = rows.to_vec();
        for row in &mut logical {
            row.clear_all_chains();
            row.link_names.clear();
            row.link_name_runs.clear();
        }
        let logical = LocalGraphs::from_owned_rows(logical, i64::from(model.root.0))?;
        if !logical_components_have_one_member(&logical) {
            return Ok(None);
        }
    }
    mark("validate_saved_optical_bridge_logical_cuts");

    let cuts = Cuts {
        attachment: count,
        shared_segments: shared,
        attachment_sample: names
            .into_iter()
            .map(|paths| Bridge {
                paths,
                // All declared NICs have one attachment and equal loss. The
                // report only words that loss for fabric bridges.
                pairs_by_domain: Vec::new(),
                power_effect: None,
                power_names: PowerNames::Absolute,
            })
            .collect(),
        ..Default::default()
    };
    Ok(Some((cuts, usage)))
}

fn logical_components_have_one_member(graph: &LocalGraphs) -> bool {
    let mut terms = graph.terms.clone();
    terms[graph.root].ports.clear();
    Engine::default()
        .summarize(&terms, graph.root, &[])
        .closed_by_counts
        .keys()
        .all(|counts| {
            counts
                .iter()
                .filter(|((kind, _), _)| matches!(*kind, KIND_ENDPOINT | KIND_SWITCH))
                .map(|(_, count)| count)
                .sum::<u128>()
                <= 1
        })
}

fn optical_scopes(
    usage: &PlainCablePathUsage,
    wires: &ModelSource<'_>,
) -> Result<Option<(TermKey, TermKey)>> {
    let mut attachment = None;
    let mut fabric = None;
    for (&term, links) in usage.classes() {
        for link in links.keys() {
            let ends = (wires.kind(link.a.0)?, wires.kind(link.b.0)?);
            let holder = match ends {
                (Some(ComponentKind::Computer), Some(ComponentKind::Switch))
                | (Some(ComponentKind::Switch), Some(ComponentKind::Computer)) => &mut attachment,
                (Some(ComponentKind::Switch), Some(ComponentKind::Switch)) => &mut fabric,
                _ => return Ok(None),
            };
            if holder
                .replace(term)
                .is_some_and(|previous| previous != term)
            {
                return Ok(None);
            }
        }
    }
    let (Some(attachment), Some(fabric)) = (attachment, fabric) else {
        return Ok(None);
    };
    Ok((attachment != fabric).then_some((attachment, fabric)))
}

const LOCAL_ATTACHMENT_LIMIT: usize = 8192;

fn held_attachment_ends(row: &TermRows) -> Option<Vec<(Pinned, Option<Pinned>)>> {
    if row
        .total_chain_lanes()
        .is_none_or(|total| total > LOCAL_ATTACHMENT_LIMIT as u128)
    {
        return None;
    }
    let pinned = |end: &End| Pinned {
        chain: end.path.iter().copied().map(LocalCell).collect(),
        pin: LocalPin(end.pin),
    };
    Some(
        row.expand_all_chains()?
            .into_iter()
            .map(|lane| (pinned(&lane.a), Some(pinned(&lane.b))))
            .collect(),
    )
}

fn attachment_units(
    model: &Model,
    wires: &ModelSource<'_>,
    term: TermKey,
    usage: &PlainCablePathUsage,
    held: Option<&TermRows>,
    sample: usize,
) -> Result<Option<(u128, Vec<Vec<String>>, BTreeMap<Pinned, Pinned>)>> {
    let classes = &usage.classes()[&term];
    let mut observed = BTreeMap::new();
    let mut nic_pins = BTreeMap::<TermKey, BTreeSet<u32>>::new();
    for link in classes.keys() {
        let (device, pin) = if wires.kind(link.a.0)? == Some(ComponentKind::Computer) {
            link.a
        } else {
            link.b
        };
        nic_pins.entry(device).or_default().insert(pin);
    }
    let starts = if let Some(row) = held {
        let Some(ends) = held_attachment_ends(row) else {
            return Ok(None);
        };
        ends
    } else {
        let mut starts = Vec::new();
        for (&device, pins) in &nic_pins {
            for context in cell_contexts_from(model, term, device) {
                let copies = count(&context);
                if copies > ((LOCAL_ATTACHMENT_LIMIT - starts.len()) / pins.len()) as u128 {
                    return Ok(None);
                }
                for index in 0..copies {
                    let chain: Vec<_> = chain_at(&context, index)
                        .into_iter()
                        .map(|(_, cell)| cell)
                        .collect();
                    starts.extend(pins.iter().map(|&pin| {
                        (
                            Pinned {
                                chain: chain.clone(),
                                pin: LocalPin(pin),
                            },
                            None,
                        )
                    }));
                }
            }
        }
        starts
    };

    let mut nics = BTreeMap::new();
    let mut units = BTreeSet::new();
    let mut labels = Vec::new();
    for (start, held_end) in starts {
        let Some(path) = lane_path_from(wires, term, &start)? else {
            return Ok(None);
        };
        if held_end.as_ref().is_some_and(|end| *end != path.end) {
            return Ok(None);
        }
        let link = FlatLink::from_lane(wires, term, &path);
        let (nic, switch) = if nic_pins
            .get(&link.a.0)
            .is_some_and(|pins| pins.contains(&link.a.1))
        {
            (start, path.end.clone())
        } else {
            (path.end.clone(), start)
        };
        *observed.entry(link.canonical()).or_default() += 1u64;
        let mut segments: Vec<_> = path.cables().cloned().collect();
        segments.sort_unstable();
        segments.dedup();
        if segments.is_empty()
            || nics.insert(nic, switch).is_some()
            || !units.insert(segments.clone())
        {
            return Ok(None);
        }
        let mut names: Vec<_> = segments
            .iter()
            .map(|path| crate::build::wiring::render_chain(wires, term, path))
            .collect();
        if names.iter().any(|name| name.contains(" -> ")) {
            return Ok(None);
        }
        names.sort_unstable();
        labels.push(names);
    }
    if &observed != classes {
        return Ok(None);
    }
    trim(&mut labels, sample);
    let copies = model
        .placement_counts
        .get(&term)
        .copied()
        .unwrap_or_default();
    let count = (units.len() as u128)
        .checked_mul(copies)
        .context("placed attachment count overflow")?;
    let names = placed_labels(
        model,
        model.root,
        term,
        &labels,
        sample,
        &mut BTreeMap::new(),
    );
    if names.len() as u128 != count.min(sample as u128) {
        return Ok(None);
    }
    Ok(Some((count, names, nics)))
}

fn trim(labels: &mut Vec<Vec<String>>, count: usize) {
    labels.sort_by_cached_key(|paths| paths.join(" -> "));
    labels.truncate(count);
}

fn placed_labels(
    model: &Model,
    term: TermKey,
    closure: TermKey,
    local: &[Vec<String>],
    sample: usize,
    memo: &mut BTreeMap<TermKey, Vec<Vec<String>>>,
) -> Vec<Vec<String>> {
    if let Some(labels) = memo.get(&term) {
        return labels.clone();
    }
    if term == closure {
        return local.to_vec();
    }
    let mut labels = Vec::new();
    for cell in model.cells_of(term) {
        labels.extend(
            placed_labels(model, cell.child, closure, local, sample, memo)
                .into_iter()
                .map(|paths| {
                    paths
                        .into_iter()
                        .map(|path| join(&cell.name, &path))
                        .collect()
                }),
        );
    }
    trim(&mut labels, sample);
    memo.insert(term, labels.clone());
    labels
}

fn forwarding_components(row: &TermRows) -> Result<Dsu> {
    let valid_vertex = |idx| (idx as usize) < row.vertices.len();
    let mut groups = Dsu::new(row.vertices.len());
    for &(a, b) in &row.forwarding {
        anyhow::ensure!(
            valid_vertex(a) && valid_vertex(b),
            "invalid switch forwarding vertices"
        );
        groups.union(a as usize, b as usize);
    }
    for run in &row.forwarding_runs {
        let a = Aff {
            base: run.a_base,
            step: run.a_step,
            outer: run.a_outer,
        };
        let b = Aff {
            base: run.b_base,
            step: run.b_step,
            outer: run.b_outer,
        };
        for j in 0..run.outer {
            for i in 0..run.count {
                let a = u32::try_from(a.at(i, j)?)?;
                let b = u32::try_from(b.at(i, j)?)?;
                anyhow::ensure!(
                    valid_vertex(a) && valid_vertex(b),
                    "invalid switch forwarding vertices"
                );
                groups.union(a as usize, b as usize);
            }
        }
    }
    Ok(groups)
}

fn switch_pins(rows: &[TermRows]) -> Result<BTreeMap<TermKey, BTreeSet<u32>>> {
    let mut hosts = BTreeMap::new();
    for row in rows {
        let Some(main) = row.vertices.iter().find(|v| {
            v.switching && v.node == PortNode::Plain && v.physical_kind == PhysicalKind::Crossbar
        }) else {
            continue;
        };
        let valid_vertex = |idx| (idx as usize) < row.vertices.len();
        if row.vertices.iter().any(|v| !valid_vertex(v.idx)) {
            continue;
        }
        let mut groups = forwarding_components(row)?;
        let crossbar = groups.find(main.idx as usize);
        let pins = row
            .vertices
            .iter()
            .filter_map(|v| {
                (v.class == VClass::Switching
                    && v.node == PortNode::Plain
                    && groups.find(v.idx as usize) == crossbar)
                    .then_some(v.pin)
                    .flatten()
            })
            .collect();
        hosts.insert(TermKey(u32::try_from(row.id)?), pins);
    }
    Ok(hosts)
}

fn fabric_has_no_route_cut(
    wires: &ModelSource<'_>,
    sites: &DeviceSites,
    rows: &[TermRows],
    term: TermKey,
    row: &TermRows,
    mut forest: Option<&mut SwitchForest>,
) -> Result<bool> {
    if let Some(forest) = &mut forest {
        forest.owner = Some(term);
    }
    let pins = switch_pins(rows)?;
    let size = sites
        .size(term)
        .context("fabric closing term has no device positions")? as usize;
    let mut forests = [Dsu::new(size), Dsu::new(size), Dsu::new(size)];
    let mut counts = [0usize; 3];
    let mut add = |a: (u32, TermKey), apin: u32, b: (u32, TermKey), bpin: u32, unit: u64| {
        if !pins.get(&a.1).is_some_and(|set| set.contains(&apin))
            || !pins.get(&b.1).is_some_and(|set| set.contains(&bpin))
        {
            return None;
        }
        let (a, b) = (a.0 as usize, b.0 as usize);
        let mut joined = false;
        for index in [0, 1 + forest_side(unit)] {
            let dsu = &mut forests[index];
            if dsu.find(a) != dsu.find(b) {
                joined |= index == 0;
                counts[index] += 1;
                dsu.union(a, b);
            }
        }
        Some(joined)
    };
    for chain in &row.chains {
        let a = sites.device(term, chain.a.path.iter().copied().map(Some));
        let b = sites.device(term, chain.b.path.iter().copied().map(Some));
        let (Some(a), Some(b)) = (a, b) else {
            return Ok(false);
        };
        let Some(joined) = add(a, chain.a.pin, b, chain.b.pin, chain.link) else {
            return Ok(false);
        };
        if joined {
            if let Some(forest) = &mut forest {
                forest.chains.push(chain.clone());
            }
        }
    }
    let pin = |end: &RunEnd| Aff {
        base: end.pin,
        step: end.vstep,
        outer: end.vouter,
    };
    for run in &row.chain_runs {
        let pins = [pin(&run.a), pin(&run.b)];
        let link = Aff {
            base: run.link,
            step: run.l_step,
            outer: run.l_outer,
        };
        let mut contributes = false;
        for j in 0..u64::try_from(run.outer)? {
            for i in 0..u64::try_from(run.n)? {
                let (Some(a), Some(b)) = (
                    sites.run_device(term, &run.a, i as i64, j as i64),
                    sites.run_device(term, &run.b, i as i64, j as i64),
                ) else {
                    return Ok(false);
                };
                let unit = u64::try_from(link.at(i, j)?)?;
                let Some(joined) = add(
                    a,
                    u32::try_from(pins[0].at(i, j)?)?,
                    b,
                    u32::try_from(pins[1].at(i, j)?)?,
                    unit,
                ) else {
                    return Ok(false);
                };
                contributes |= joined;
            }
        }
        if contributes {
            if let Some(forest) = &mut forest {
                forest.runs.push(run.clone());
            }
        }
    }
    for run in &row.ranked_chains {
        let mut contributes = false;
        let ok = run.visit_lanes(|unit, _lane, pa, va, pb, vb| {
            let a = sites.device(term, pa.iter().copied().map(Some))?;
            let b = sites.device(term, pb.iter().copied().map(Some))?;
            let joined = add(a, va, b, vb, unit)?;
            contributes |= joined;
            Some(())
        });
        if ok.is_none() {
            return Ok(false);
        }
        if contributes {
            if let Some(forest) = &mut forest {
                forest.ranked.push(run.clone());
            }
        }
    }
    // Every actual route unit is contained in a held group. Removing any one
    // group leaves one complete forest, which refines the original partition
    // with the same number of merges. Attachment NICs cannot join switches.
    if counts[0] > 0 && counts == [counts[0]; 3] {
        return Ok(true);
    }
    refine_fabric_units(wires, sites, term, row, counts[0])
}

type SwitchPair = (usize, usize);

struct FabricLane {
    pair: SwitchPair,
    chain: ChainRow,
}

fn refine_fabric_units(
    wires: &ModelSource<'_>,
    sites: &DeviceSites,
    term: TermKey,
    row: &TermRows,
    intact_rank: usize,
) -> Result<bool> {
    const LOCAL_LANE_LIMIT: u128 = 8192;
    if intact_rank == 0
        || row
            .total_chain_lanes()
            .is_none_or(|lanes| lanes > LOCAL_LANE_LIMIT)
    {
        return Ok(false);
    }
    let mut groups = BTreeMap::<u64, Vec<FabricLane>>::new();
    let mut positions = BTreeMap::new();
    let mut site = |end: &End| {
        let (site, _) = sites.device(term, end.path.iter().copied().map(Some))?;
        let next = positions.len();
        Some(*positions.entry(site).or_insert(next))
    };
    let Some(all_chains) = row.expand_all_chains() else {
        return Ok(false);
    };
    for chain in all_chains {
        let (Some(a), Some(b)) = (site(&chain.a), site(&chain.b)) else {
            return Ok(false);
        };
        groups.entry(chain.link).or_default().push(FabricLane {
            pair: (a, b),
            chain,
        });
    }
    let outside = |removed| {
        let mut forest = Dsu::new(positions.len());
        let rank = join_pairs(
            &mut forest,
            groups
                .iter()
                .filter(|(unit, _)| **unit != removed)
                .flat_map(|(_, lanes)| lanes.iter().map(|lane| lane.pair)),
        );
        (forest, rank)
    };
    let pinned = |end: &End| Pinned {
        chain: end.path.iter().copied().map(LocalCell).collect(),
        pin: LocalPin(end.pin),
    };
    for (&unit, lanes) in &groups {
        let (_, remaining) = outside(unit);
        if remaining == intact_rank {
            continue;
        }
        // A coarse group can include different physical routes that share a
        // segment. Resolve only groups whose removal changes connectivity.
        let mut routes = BTreeMap::<Vec<Vec<LocalCell>>, Vec<SwitchPair>>::new();
        for lane in lanes {
            let Some(path) = lane_path_from(wires, term, &pinned(&lane.chain.a))? else {
                return Ok(false);
            };
            if path.end != pinned(&lane.chain.b) {
                return Ok(false);
            }
            let mut segments: Vec<_> = path.cables().cloned().collect();
            segments.sort_unstable();
            segments.dedup();
            if segments.is_empty() {
                return Ok(false);
            }
            routes.entry(segments).or_default().push(lane.pair);
        }
        let routes: Vec<_> = routes.into_values().collect();
        if !route_deletions_preserve_rank(&routes, || outside(unit), intact_rank) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn route_deletions_preserve_rank(
    routes: &[Vec<SwitchPair>],
    outside: impl Fn() -> (Dsu, usize),
    intact_rank: usize,
) -> bool {
    (0..routes.len()).all(|removed| {
        let (mut forest, outside_rank) = outside();
        let restored = join_pairs(
            &mut forest,
            routes
                .iter()
                .enumerate()
                .filter(|(index, _)| *index != removed)
                .flat_map(|(_, pairs)| pairs.iter().copied()),
        );
        outside_rank + restored == intact_rank
    })
}

fn join_pairs(forest: &mut Dsu, pairs: impl Iterator<Item = SwitchPair>) -> usize {
    pairs
        .filter(|&(a, b)| {
            if forest.find(a) == forest.find(b) {
                return false;
            }
            forest.union(a, b);
            true
        })
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_segment_group_is_refined_to_physical_route_cuts() {
        let outside_group = || (Dsu::new(2), 0);
        let independent = [vec![(0, 1)], vec![(0, 1)]];
        assert!(route_deletions_preserve_rank(
            &independent,
            outside_group,
            1
        ));
        let same_route = [vec![(0, 1), (0, 1)]];
        assert!(!route_deletions_preserve_rank(
            &same_route,
            outside_group,
            1
        ));
    }
}

fn forest_side(unit: u64) -> usize {
    let mixed = (unit ^ (unit >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    let mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d049bb133111eb);
    ((mixed ^ (mixed >> 31)) & 1) as usize
}
