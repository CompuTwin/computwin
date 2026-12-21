//! Exact required-pair loss on a closed two-tier data backbone.

use super::{switch_backbone, Backbone, DevicePorts, Port, Switch};
use crate::build::paths::DeviceSites;
use crate::term_graph::{
    connectivity::{Summary, TermId},
    local_graph::{InternalEnd, LocalGraphs, Path, RunEnd, TermRows, VertexRow},
    physical_hops::{Distances, RouteFailures, Terminal},
};
use anyhow::Result;
use fabric_model::normalized::{Model, TermKey};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

type Lane = (TermKey, Port, Port);
type LaneCuts<'a> = BTreeMap<Lane, BTreeMap<&'a Path, bool>>;
type CableEdges = BTreeMap<Path, BTreeSet<u32>>;
type SwitchLink = (u32, u32);

#[derive(Default)]
struct CutLink {
    cut: bool,
    kept: bool,
}

#[derive(Clone, Copy)]
struct Members {
    intact: u128,
    surviving: u128,
    attached: u128,
}

#[derive(Default)]
pub struct FabricCutImpact {
    pub lost: u128,
    pub failed: u128,
}

/// A complete switched backbone has an exact up/down language once its
/// terminals are singly attached to leaves and its only transit links join
/// leaves to strictly higher-ranked switches. Count fabric and attachment failures against the same
/// before/after population, including cuts in different attachment placements.
pub fn valley_fabric_cut_loss(
    model: &Model,
    rows: &[TermRows],
    graph: &LocalGraphs,
    intact: &Summary,
    failures: &RouteFailures,
) -> Result<Option<u128>> {
    Ok(valley_fabric_cut_impact(model, rows, graph, intact, failures)?.map(|impact| impact.lost))
}

/// Count both survivors' losses and the original pairs incident to deleted NICs.
pub fn valley_fabric_cut_impact(
    model: &Model,
    rows: &[TermRows],
    graph: &LocalGraphs,
    intact: &Summary,
    failures: &RouteFailures,
) -> Result<Option<FabricCutImpact>> {
    let sites = DeviceSites::of(model)?;
    let Some((edges, failed_nics)) = data_cut_edges(rows, graph, failures) else {
        return Ok(None);
    };
    let Some(removed) = removed_lanes(&sites, graph, &edges, &failed_nics) else {
        return Ok(None);
    };
    let mut checked = BTreeSet::new();
    let mut switched = BTreeMap::<(TermKey, SwitchLink), CutLink>::new();
    for &(term, a, b) in removed.keys() {
        switched.entry((term, switch_link(a, b))).or_default();
    }
    let mut fabric_scope = None;
    let mut detached = Vec::new();
    let mut nics = BTreeSet::new();
    let Some(Backbone {
        cover,
        sites,
        ports,
        components,
    }) = switch_backbone(model, rows, intact, true, |term, a, b, ports| {
        let (ap, bp) = (ports.get(&a.0 .1)?, ports.get(&b.0 .1)?);
        let key = lane(term, a, b);
        let cuts = removed.get(&key);
        if cuts.is_some() && !checked.insert(key) {
            return None;
        }
        let is_attachment = |nic: Port, role: &DevicePorts, anchor: Port, switch: &DevicePorts| {
            role.nics.contains(&nic.1)
                && switch.rank == Some(0)
                && switch.direct.contains(&anchor.1)
        };
        let attachment = if is_attachment(a, ap, b, bp) {
            Some((a, b))
        } else if is_attachment(b, bp, a, ap) {
            Some((b, a))
        } else {
            None
        };
        if let Some((nic, anchor)) = attachment {
            if !nics.insert((term, nic)) {
                return None;
            }
            if let Some(paths) = cuts {
                detached.extend(
                    paths
                        .iter()
                        .map(|(&path, &deleted)| (term, path, anchor.0 .0, deleted)),
                );
            }
            return Some(());
        }
        if !matches!(
            (ap.rank, bp.rank),
            (Some(0), Some(1..)) | (Some(1..), Some(0))
        ) || !ap.direct.contains(&a.1)
            || !bp.direct.contains(&b.1)
        {
            return None;
        }
        if let Some(link) = switched.get_mut(&(term, switch_link(a, b))) {
            if let Some(paths) = cuts {
                let (&path, &deleted) = paths.first_key_value()?;
                if deleted || paths.len() != 1 || fabric_scope.is_some_and(|scope| scope != path) {
                    return None;
                }
                fabric_scope = Some(path);
                link.cut = true;
            } else {
                link.kept = true;
            }
        }
        Some(())
    })?
    else {
        return Ok(None);
    };
    if checked.len() != removed.len() || !closed_network_rows(rows, &ports) {
        return Ok(None);
    }
    let (Some(fabric), Some(attachment)) = (cover.fabric_term, cover.attachment_term) else {
        return Ok(None);
    };
    let topology = Distances::new(graph);
    let scope = fabric_scope.map(Vec::as_slice).or_else(|| {
        let fabric_id = *graph.ids.get(&i64::from(fabric.0))?;
        let (_, path, _, _) = detached.first()?;
        (0..=path.len())
            .map(|depth| &path[..depth])
            .find(|prefix| topology.term_at(prefix) == fabric_id)
    });
    let Some(scope) = scope else { return Ok(None) };
    let Some(origins) = sites.attachment_origins(model, fabric, attachment) else {
        return Ok(None);
    };
    if model.placement_counts.get(&attachment) != Some(&(origins.len() as u128)) {
        return Ok(None);
    }
    let mut local = BTreeMap::<u32, u128>::new();
    for &hub in cover.nics.values() {
        *local.entry(hub).or_default() += 1;
    }
    let mut weights = BTreeMap::new();
    for origin in origins {
        for (&hub, &count) in &local {
            let Some(hub) = origin.checked_add(hub) else {
                return Ok(None);
            };
            let members = Members {
                intact: count,
                surviving: count,
                attached: count,
            };
            if weights.insert(hub, members).is_some() {
                return Ok(None);
            }
        }
    }
    let active_anchors: BTreeSet<_> = components.values().flatten().copied().collect();
    if !weights.keys().copied().eq(active_anchors) {
        return Ok(None);
    }
    let owner = topology.term_at(scope);
    let mut changes = BTreeSet::new();
    for (term, path, anchor, deleted) in detached {
        let Some(relative) = path.strip_prefix(scope) else {
            return Ok(None);
        };
        let Some((origin, actual)) = sites.origin_of(fabric, cells(graph, owner, relative)) else {
            return Ok(None);
        };
        if term != attachment || actual != attachment {
            return Ok(None);
        }
        let Some(anchor) = origin.checked_add(anchor) else {
            return Ok(None);
        };
        let Some(members) = weights.get_mut(&anchor) else {
            return Ok(None);
        };
        let Some(attached) = members.attached.checked_sub(1) else {
            return Ok(None);
        };
        members.attached = attached;
        if deleted {
            let Some(surviving) = members.surviving.checked_sub(1) else {
                return Ok(None);
            };
            members.surviving = surviving;
        }
        changes.insert(anchor);
    }

    let mut surviving = cover.switches;
    let mut intact = BTreeMap::new();
    for ((_, (a, b)), link) in switched {
        if !link.cut || link.kept {
            continue;
        }
        let (anchor, spine) = if weights.contains_key(&a) {
            (a, b)
        } else {
            (b, a)
        };
        changes.insert(anchor);
        intact
            .entry(anchor)
            .or_insert_with(|| surviving[anchor as usize].neighbors.clone());
        let edges = &mut surviving[anchor as usize].neighbors;
        let Ok(index) = edges.binary_search(&spine) else {
            return Ok(None);
        };
        edges.remove(index);
    }
    let mut impact = FabricCutImpact::default();
    for anchors in components.values() {
        for &a in anchors.iter().filter(|id| changes.contains(id)) {
            let left = weights[&a];
            impact.failed += pairs_at_leaf(left.intact) - pairs_at_leaf(left.surviving);
            impact.lost += pairs_at_leaf(left.surviving) - pairs_at_leaf(left.attached);
            for &b in anchors {
                if a == b || a > b && changes.contains(&b) {
                    continue;
                }
                let right = weights[&b];
                let kept = share(
                    &surviving[a as usize].neighbors,
                    &surviving[b as usize].neighbors,
                );
                if kept
                    || share(
                        before(&intact, &surviving, a),
                        before(&intact, &surviving, b),
                    )
                {
                    let survivors = left.surviving * right.surviving;
                    impact.failed += left.intact * right.intact - survivors;
                    impact.lost += survivors
                        - if kept {
                            left.attached * right.attached
                        } else {
                            0
                        };
                }
            }
        }
    }
    Ok(Some(impact))
}

fn pairs_at_leaf(count: u128) -> u128 {
    count * count.saturating_sub(1) / 2
}

fn before<'a>(intact: &'a BTreeMap<u32, Vec<u32>>, rest: &'a [Switch], anchor: u32) -> &'a [u32] {
    intact
        .get(&anchor)
        .unwrap_or(&rest[anchor as usize].neighbors)
}

fn share(a: &[u32], b: &[u32]) -> bool {
    let (mut a, mut b) = (a.iter(), b.iter());
    let (mut left, mut right) = (a.next(), b.next());
    while let (Some(x), Some(y)) = (left, right) {
        match x.cmp(y) {
            std::cmp::Ordering::Less => left = a.next(),
            std::cmp::Ordering::Equal => return true,
            std::cmp::Ordering::Greater => right = b.next(),
        }
    }
    false
}

fn switch_link(((a, _), _): Port, ((b, _), _): Port) -> SwitchLink {
    (a.min(b), a.max(b))
}

fn lane(term: TermKey, a: Port, b: Port) -> Lane {
    (term, a.min(b), a.max(b))
}

fn cells<'a>(
    graph: &'a LocalGraphs,
    mut owner: TermId,
    path: &'a [(usize, u64)],
) -> impl Iterator<Item = Option<u32>> + 'a {
    path.iter().map(move |&(placement, cell)| {
        let slot = graph.cell_of(owner, placement, cell);
        owner = graph.terms[owner].children[placement].term;
        Some(slot)
    })
}

/// The backbone proof excludes links between protected data vertices and
/// other physical vertices. The cut only changes that backbone at known
/// NICs, plain switch ports and plain crossbars.
fn data_cut_edges<'a>(
    rows: &[TermRows],
    graphs: &LocalGraphs,
    failures: &'a RouteFailures,
) -> Option<(Cow<'a, CableEdges>, BTreeSet<Terminal>)> {
    if !failures.scopes.is_empty() {
        return None;
    }
    let mut nics = BTreeSet::new();
    if failures.vertices.is_empty() {
        return Some((Cow::Borrowed(&failures.edges), nics));
    }
    let mut edges = failures.edges.clone();
    let topology = Distances::new(graphs);
    let mut owned = BTreeSet::new();
    let mut terms = BTreeMap::new();
    for (path, vertices) in &failures.vertices {
        for &vertex in vertices {
            let terminal = topology.owned(Terminal {
                path: path.clone(),
                vertex,
            })?;
            if !owned.insert(terminal.clone()) {
                continue;
            }
            let term = topology.term_at(&terminal.path);
            let (row, ports) = match terms.entry(term) {
                std::collections::btree_map::Entry::Occupied(found) => found.into_mut(),
                std::collections::btree_map::Entry::Vacant(slot) => {
                    let row = rows
                        .iter()
                        .find(|row| graphs.ids.get(&row.id) == Some(&term))?;
                    slot.insert((row, DevicePorts::of(row)))
                }
            };
            let pin = row.vertices.get(terminal.vertex as usize)?.pin;
            if pin.is_some_and(|pin| ports.nics.contains(&pin)) {
                add_incident_cable_edges(graphs, &topology, &terminal, false, &mut edges)?;
                nics.insert(terminal);
            } else if ports.crossbar == Some(terminal.vertex) {
                if ports.rank.is_none() {
                    return None;
                }
                for port in row
                    .vertices
                    .iter()
                    .filter(|row| row.pin.is_some_and(|pin| ports.direct.contains(&pin)))
                {
                    let port = Terminal {
                        path: terminal.path.clone(),
                        vertex: port.idx,
                    };
                    if !failures.terminal_failed(&port) {
                        // This port remains physically present. Its data lane
                        // may be cut in the quotient only if it has one peer.
                        add_incident_cable_edges(graphs, &topology, &port, true, &mut edges)?;
                    }
                }
            } else if pin.is_some_and(|pin| ports.direct.contains(&pin)) {
                if ports.rank.is_none() {
                    return None;
                }
                add_incident_cable_edges(graphs, &topology, &terminal, false, &mut edges)?;
            }
        }
    }
    Some((Cow::Owned(edges), nics))
}

fn add_incident_cable_edges(
    graphs: &LocalGraphs,
    topology: &Distances<'_>,
    terminal: &Terminal,
    single_peer: bool,
    edges: &mut CableEdges,
) -> Option<()> {
    let mut peer = None;
    for hop in topology.complete_incidents(terminal)? {
        if graphs.is_cable(topology.term_at(&hop.owner), hop.edge) {
            if single_peer
                && peer
                    .replace(hop.terminal.clone())
                    .is_some_and(|old| old != hop.terminal)
            {
                return None;
            }
            edges.entry(hop.owner).or_default().insert(hop.edge);
        }
    }
    Some(())
}

fn removed_lanes<'a>(
    sites: &DeviceSites,
    graph: &LocalGraphs,
    edges: &'a CableEdges,
    failed_nics: &BTreeSet<Terminal>,
) -> Option<LaneCuts<'a>> {
    let dist = Distances::new(graph);
    let mut lanes = BTreeMap::<_, BTreeMap<_, _>>::new();
    let mut recognized = BTreeSet::new();
    for (path, edges) in edges {
        let owner = dist.term_at(path);
        let term = TermKey(u32::try_from(*graph.ids.iter().find(|(_, id)| **id == owner)?.0).ok()?);
        let port = |at: &Terminal| {
            let slots = cells(graph, owner, at.path.strip_prefix(path.as_slice())?);
            let device = sites.device(term, slots)?;
            let physical = dist.term_at(&at.path);
            Some((device, graph.info[physical].get(at.vertex as usize)?.pin?))
        };
        for &edge in edges {
            if !graph.is_cable(owner, edge) {
                return None;
            }
            let (a, b) = dist.edge_ends(path, edge)?;
            let deleted = match (failed_nics.contains(&a), failed_nics.contains(&b)) {
                (true, true) => return None,
                (true, false) => Some(&a),
                (false, true) => Some(&b),
                _ => None,
            };
            if lanes
                .entry(lane(term, port(&a)?, port(&b)?))
                .or_default()
                .insert(path, deleted.is_some())
                .is_some()
            {
                return None;
            }
            if let Some(at) = deleted {
                if !recognized.insert(at.clone()) {
                    return None;
                }
            }
        }
    }
    (!lanes.is_empty() && recognized == *failed_nics).then_some(lanes)
}

fn scoped_end_misses_network(
    owner: i64,
    end: &RunEnd,
    n: i64,
    outer: i64,
    rows: &BTreeMap<i64, &TermRows>,
    protected: impl Fn(&TermRows, &VertexRow) -> bool,
) -> Option<bool> {
    let span = |base: i64, step: i64, shift: i64| {
        let a = i128::from(step) * i128::from(n.checked_sub(1)?);
        let b = i128::from(shift) * i128::from(outer.checked_sub(1)?);
        let first = usize::try_from(i128::from(base) + a.min(0) + b.min(0)).ok()?;
        let last = usize::try_from(i128::from(base) + a.max(0) + b.max(0)).ok()?;
        Some(first..=last)
    };
    // Independent axis bounds may include unused combinations. This is
    // a conservative exclusion proof over term types, never a placement walk.
    let mut terms = BTreeSet::from([owner]);
    for (axis, &base) in end.path.iter().enumerate() {
        let cells = span(
            base,
            end.pstep.get(axis).copied().unwrap_or(0),
            end.pouter.get(axis).copied().unwrap_or(0),
        )?;
        let mut children = BTreeSet::new();
        for term in terms {
            children.extend(rows.get(&term)?.cells.get(cells.clone())?.iter().copied());
        }
        terms = children;
    }
    let range = span(end.pin, end.vstep, end.vouter)?;
    for term in terms {
        let row = rows.get(&term)?;
        if row
            .vertices
            .get(range.clone())?
            .iter()
            .any(|vertex| protected(row, vertex))
        {
            return Some(false);
        }
    }
    Some(true)
}

fn closed_network_rows(rows: &[TermRows], ports: &BTreeMap<TermKey, DevicePorts>) -> bool {
    let rows_by_id: BTreeMap<_, _> = rows.iter().map(|row| (row.id, row)).collect();
    let protected_pin = |row: &TermRows, pin: u32| {
        let ports = &ports[&TermKey(row.id as u32)];
        ports.nics.contains(&pin) || ports.rank.is_some() && ports.direct.contains(&pin)
    };
    let protected = |row: &TermRows, vertex: &VertexRow| {
        let ports = &ports[&TermKey(row.id as u32)];
        (ports.rank.is_some() && ports.crossbar == Some(vertex.idx))
            || vertex.pin.is_some_and(|pin| protected_pin(row, pin))
    };
    rows.iter().all(|row| {
        let role = &ports[&TermKey(row.id as u32)];
        let protected_vertex = |id: u32| {
            row.vertices
                .get(id as usize)
                .is_some_and(|vertex| protected(row, vertex))
        };
        let protected_end = |end: &InternalEnd| -> Option<bool> {
            Some(match end {
                InternalEnd::Vertex(id) => protected_vertex(*id),
                InternalEnd::Terminal(end) => {
                    let mut at = row;
                    for &cell in &end.path {
                        at = rows_by_id.get(at.cells.get(cell as usize)?)?;
                    }
                    protected_pin(at, end.pin)
                }
            })
        };
        let ordinary_forward = |(a, b)| {
            !(protected_vertex(a) || protected_vertex(b))
                || [a, b].into_iter().any(|bar| {
                    role.crossbar == Some(bar)
                        && role.rank.is_some()
                        && row
                            .vertices
                            .get(if bar == a { b } else { a } as usize)
                            .and_then(|v| v.pin)
                            .is_some_and(|pin| role.direct.contains(&pin))
                })
        };
        row.scoped_forwarding.iter().all(|run| {
            [&run.a, &run.b].into_iter().all(|end| {
                scoped_end_misses_network(row.id, end, run.n, run.outer, &rows_by_id, protected)
                    == Some(true)
            })
        }) && row.forwarding.iter().copied().all(ordinary_forward)
            && row
                .forwarding_runs
                .iter()
                .flat_map(|run| run.rows())
                .all(|(a, b, _)| ordinary_forward((a, b)))
            && row.internal_edges.iter().all(|edge| {
                protected_end(&edge.a) == Some(false) && protected_end(&edge.b) == Some(false)
            })
            && row.vertex_aliases.iter().all(|(end, &vertex)| {
                !protected_vertex(vertex)
                    && protected_end(&InternalEnd::Terminal(end.clone())) == Some(false)
            })
    })
}
