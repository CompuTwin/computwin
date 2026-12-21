//! Split the selected domain's closed chain runs at its physical port members.
use super::{strands_of, Component, PosIndex, Renderer};
use crate::build::{
    constraints::{resolve_from, Whole},
    domains::{ClassBody, Decl, Members},
    flat_order::{FlatVertexKey, VertexOrder},
    hop_runs::{GroupKind, HopRunsOf, LocalClass, Sites, INTERNAL_LINK},
    internal::LocalPin,
    paths::{flat_of, PathSigs},
    routes::{placed_cable_routes, ModelSource},
    wiring::{lane_path, render_chain, Pinned, WireSource},
    BuildCx,
};
use crate::term_graph::{
    connectivity::TermId,
    folds::physical_graph,
    local_graph::{LocalGraphs, Path, PhysicalKind, Relation},
    physical_hops::{Distances, Neighbor, Terminal},
};
use anyhow::Result;
use fabric_graph::{EdgeId, VertexId};
use fabric_model::{identifier_escape::escape, normalized::TermKey};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

/// One addressed hop of the normalized physical graph. Its owning placement
/// and edge ordinal distinguish parallel strands and separately authored links.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct PlacedHop {
    pub owner: Path,
    pub edge: u32,
}

/// A named physical port or internal vertex and its address in the terms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub terminal: Terminal,
    pub name: String,
}

/// A terminal group held directly by a forwarding hub. An exported port can
/// have separate physical internal-link incidences beside its hub attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortGroup {
    pub ordinal: u64,
    pub port: Port,
    pub anchor: Port,
    pub attachment: PlacedHop,
    pub forwarding: bool,
    pub other_internal: Vec<PlacedHop>,
}

/// Which ordered family of the closing term supplied the class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum RunFamily {
    Hubs,
    Terminals,
    Direct,
}

/// A selected class of an existing run and the placement that uses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunClass {
    pub term: TermKey,
    pub base: u32,
    pub family: RunFamily,
    pub ordinal: usize,
    pub class: LocalClass,
}

/// The part of a class between the inserted member(s) and any remaining hub.
/// The ordered strand rows are physical edges of its common cable segment.
/// The unmarked end, when present, still includes its forwarding hop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitChain {
    pub source: RunClass,
    pub members: [Option<u64>; 2],
    pub ports: [Port; 2],
    pub strands: Strands,
    pub far_attachment: Option<PlacedHop>,
}

/// The exact strand range on a proved placed route. The normalized distance
/// graph may retain only one physical incidence for this whole range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Strands {
    pub representative: PlacedHop,
    pub unit: u64,
    pub segments: Vec<String>,
    pub first: VertexId,
    pub second: VertexId,
    pub count: u16,
}

impl Strands {
    pub fn ids(&self) -> impl ExactSizeIterator<Item = EdgeId> + '_ {
        (0..self.count).map(|ordinal| EdgeId::from_vertices(self.first, self.second, ordinal))
    }
}

fn strands(
    cx: &BuildCx<'_>,
    source: &ModelSource<'_>,
    graph: &LocalGraphs,
    distances: &Distances<'_>,
    ports: [&Port; 2],
    pin: LocalPin,
    expected: u64,
) -> Result<Option<Strands>> {
    let [left, right] = ports;
    let Some(from) = resolve_from(cx, cx.ids().root(), &left.name)? else {
        return Ok(None);
    };
    let start = Pinned {
        chain: from.chain.iter().map(|(_, cell)| *cell).collect(),
        pin,
    };
    let Some(walk) = lane_path(cx, &start)? else {
        return Ok(None);
    };
    let Some(cable) = walk.cables().next() else {
        return Ok(None);
    };
    let path = render_chain(cx, cx.ids().root(), cable);
    let route = placed_cable_routes(source, cable, &path, &BTreeSet::new())?;
    let mut candidates = route.connections.iter().filter(|row| {
        (row.src_path == left.name && row.dst_path == right.name)
            || (row.src_path == right.name && row.dst_path == left.name)
    });
    let Some(row) = candidates.next() else {
        return Ok(None);
    };
    if candidates.next().is_some() || row.positions == 0 || u64::from(row.positions) != expected {
        return Ok(None);
    }
    let Some(adjacent) = distances.complete_incidents(&left.terminal) else {
        return Ok(None);
    };
    let mut rows = BTreeMap::new();
    let mut unit = None;
    for incident in adjacent
        .iter()
        .filter(|edge| edge.terminal == right.terminal)
    {
        let term = key_of(graph, &incident.owner);
        let Some(lane) = graph.strand_of(term, incident.edge) else {
            continue;
        };
        let Some(actual) = graph.unit_of(term, incident.edge) else {
            return Ok(None);
        };
        let key = (&incident.owner, actual);
        if unit.is_some_and(|prior| prior != key) || rows.insert(lane, hop(incident)).is_some() {
            return Ok(None);
        }
        unit = Some(key);
    }
    let Some((_, unit)) = unit else {
        return Ok(None);
    };
    if rows.len() != 1 && !rows.keys().copied().eq(0..u32::from(row.positions)) {
        return Ok(None);
    }
    Ok(rows.remove(&0).map(|representative| Strands {
        representative,
        unit,
        segments: row.segment_cable_ids.clone(),
        first: VertexId::from_path(&row.src_path),
        second: VertexId::from_path(&row.dst_path),
        count: row.positions,
    }))
}

type End = (TermKey, u32);
type Wanted = BTreeMap<u32, BTreeMap<String, Vec<(usize, u64)>>>;

fn needs_port(order: &VertexOrder, owner: TermKey, tail: &str, topology: bool) -> bool {
    order.device(owner).is_some_and(|device| {
        if device.slots.contains_key(tail) {
            device.has_crossbar(topology, device.composite)
        } else {
            topology
        }
    })
}

/// Mark the declarations that can contribute an interior port. Each typed
/// member box has one owner type and terminal name at every placement.
fn relevant_declarations(
    cx: &BuildCx<'_>,
    order: &VertexOrder,
    topology: bool,
    decls: &[Decl],
) -> Vec<bool> {
    let mut needed = vec![false; decls.len()];
    let mut parents = vec![Vec::new(); decls.len()];
    let mut pending = Vec::new();
    for (id, decl) in decls.iter().enumerate() {
        if decl.interleaved {
            continue;
        }
        for (_, child) in &decl.includes {
            parents[*child].push(id);
        }
        if decl.own.boxes().iter().any(|(tail, levels)| {
            let owner = levels.last().map_or(decl.term, |hop| hop.parent.child);
            // A hierarchical tail may identify a child device. Let the placed
            // resolver interpret it, including names shared by a pin and cell.
            !matches!(resolve_from(cx, owner, tail), Ok(None))
                || needs_port(order, owner, tail, topology)
        }) {
            pending.push(id);
        }
    }
    while let Some(id) = pending.pop() {
        if !std::mem::replace(&mut needed[id], true) {
            pending.extend(&parents[id]);
        }
    }
    needed
}

fn device_port(
    cx: &BuildCx<'_>,
    order: &VertexOrder,
    name: &str,
    topology: bool,
) -> Result<Option<(u32, String)>> {
    let Some(resolved) = resolve_from(cx, cx.ids().root(), name)? else {
        return Ok(None);
    };
    let mut base = 0u64;
    let mut at = cx.ids().root();
    for (parent, cell) in resolved.chain {
        let sites = cx.get::<Sites>(parent)?;
        let Some(offset) = sites.offset.get(cell.index()) else {
            return Ok(None);
        };
        base += offset;
        at = cx.ids().child(parent, cell);
    }
    if !needs_port(order, at, &resolved.tail, topology) {
        return Ok(None);
    }
    Ok(Some((u32::try_from(base)?, resolved.tail)))
}

enum RefineMembers<'a> {
    Listed(&'a [String]),
    Declared { decl: usize, prefix: String },
}

fn wanted_members(
    cx: &BuildCx<'_>,
    domains: &super::SkeletonDomains<'_, '_>,
    components: &[Component],
) -> Result<Wanted> {
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let topology = crate::build::internal::has_topology_view(cx)?;
    let (ordinals, decls) = match domains {
        super::SkeletonDomains::Claims(set) => (Some(PosIndex::new(set)), set.decls.as_slice()),
        super::SkeletonDomains::Classes { set, .. } => (None, set.decls.as_slice()),
    };
    let needed = relevant_declarations(cx, &order, topology, decls);
    let mut wanted: Wanted = BTreeMap::new();
    for component in components {
        if component.unsupported.is_some() {
            continue;
        }
        let (members, placed) = match domains {
            super::SkeletonDomains::Claims(set) => {
                let Some(domain) = set.domains.get(component.domain) else {
                    continue;
                };
                let members = match &domain.members {
                    Members::Listed(members) => RefineMembers::Listed(members),
                    Members::Composed { decl, prefix } | Members::Scoped { decl, prefix, .. } => {
                        RefineMembers::Declared {
                            decl: *decl,
                            prefix: prefix.clone(),
                        }
                    }
                };
                (members, None)
            }
            super::SkeletonDomains::Classes { set, .. } => {
                let Some((class, occurrence)) = set.instance_at_key(cx, &component.key)? else {
                    continue;
                };
                let definition = &set.classes[class];
                let members = match &definition.body {
                    ClassBody::Listed(paths) => RefineMembers::Listed(paths),
                    ClassBody::Decl(decl) => {
                        let chain =
                            crate::build::placement_runs::chain_at(&definition.context, occurrence);
                        let prefix = crate::build::constraints::render_chain(cx.ids(), &chain);
                        RefineMembers::Declared {
                            decl: *decl,
                            prefix,
                        }
                    }
                };
                (members, Some((set, class, occurrence)))
            }
        };
        let mut add = |name: &str| -> Result<()> {
            let Some((site, tail)) = device_port(cx, &order, name, topology)? else {
                return Ok(());
            };
            let ordinal = if let Some((set, class, occurrence)) = placed {
                set.report_member_position(cx, class, occurrence, name)?
            } else {
                ordinals
                    .as_ref()
                    .expect("explicit domains use their known ordinal index")
                    .position(component.domain, name)?
            };
            if let Some(ordinal) = ordinal {
                wanted
                    .entry(site)
                    .or_default()
                    .entry(tail)
                    .or_default()
                    .push((component.domain, u64::try_from(ordinal)?));
            }
            Ok(())
        };
        match members {
            RefineMembers::Listed(members) => {
                for name in members {
                    add(name)?;
                }
            }
            RefineMembers::Declared { decl, prefix } => {
                let mut pending = vec![(decl, prefix)];
                while let Some((decl, prefix)) = pending.pop() {
                    let declaration = &decls[decl];
                    if !needed[decl] {
                        continue;
                    }
                    for (tail, levels) in declaration.own.boxes() {
                        let name = |ordinal| {
                            let path = declaration.own.path_at(tail, levels, ordinal);
                            join(&prefix, &path)
                        };
                        // All cells on the same member axis share their type.
                        let first = name(0);
                        if device_port(cx, &order, &first, topology)?.is_none() {
                            continue;
                        }
                        add(&first)?;
                        for ordinal in 1..crate::build::placement_runs::count(levels) {
                            add(&name(ordinal))?;
                        }
                    }
                    pending.extend(
                        declaration
                            .includes
                            .iter()
                            .map(|(scope, child)| (*child, join(&prefix, scope))),
                    );
                }
            }
        }
    }
    Ok(wanted)
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}/{name}")
    }
}

fn key_of(graph: &LocalGraphs, path: &Path) -> TermId {
    path.iter().fold(graph.root, |at, &(placement, _)| {
        graph.terms[at].children[placement].term
    })
}

fn hop(incident: &Neighbor) -> PlacedHop {
    PlacedHop {
        owner: incident.owner.clone(),
        edge: incident.edge,
    }
}

type Attachment = (Port, PlacedHop, bool);
type Incidences = (Vec<Attachment>, Vec<PlacedHop>);

#[derive(Default)]
pub(super) struct Refinement {
    pub(super) groups: Vec<PortGroup>,
    pub(super) chains: Vec<SplitChain>,
}

fn attachments(
    graph: &LocalGraphs,
    distances: &Distances<'_>,
    terminal: &Terminal,
) -> Option<Incidences> {
    let mut anchors = Vec::new();
    let mut other = Vec::new();
    for neighbor in distances.complete_incidents(terminal)? {
        let term = key_of(graph, &neighbor.owner);
        if graph.strand_of(term, neighbor.edge).is_some() {
            continue;
        }
        let relation = graph.edge_attrs[term]
            .get(&neighbor.edge)
            .and_then(|attr| attr.relation);
        let kind = graph.info[key_of(graph, &neighbor.terminal.path)]
            [neighbor.terminal.vertex as usize]
            .physical_kind;
        let forwarding = kind == PhysicalKind::Crossbar
            && (relation == Some(Relation::Forwarding)
                || graph.is_own_forwarding(term, neighbor.edge));
        let internal_anchor = kind == PhysicalKind::Net
            && relation == Some(Relation::InternalLink)
            && distances.neighbors(&neighbor.terminal).len() >= 2;
        if forwarding || internal_anchor {
            anchors.push((
                Port {
                    name: distances.name(&neighbor.terminal)?,
                    terminal: neighbor.terminal.clone(),
                },
                hop(&neighbor),
                forwarding,
            ));
        } else if relation == Some(Relation::InternalLink) {
            other.push(hop(&neighbor));
        }
    }
    Some((anchors, other))
}

pub(super) fn refine(
    cx: &BuildCx<'_>,
    domains: &super::SkeletonDomains<'_, '_>,
    runs: &[Arc<HopRunsOf>],
    placed: &[(u32, u32)],
    renderer: &Renderer,
    components: &[Component],
) -> Result<Vec<Refinement>> {
    let wanted = wanted_members(cx, domains, components)?;
    if wanted.is_empty() {
        return Ok(Vec::new());
    }
    let mut refined: Vec<_> = (0..components.len())
        .map(|_| Refinement::default())
        .collect();
    let model = crate::build::term_lower(cx)?;
    let graph = physical_graph(cx, &model)?;
    let source = ModelSource::new(&model, cx);
    let distances = Distances::new(&graph);
    let component_at: HashMap<_, _> = components
        .iter()
        .enumerate()
        .map(|(index, component)| (component.domain, index))
        .collect();
    let port_at = |name: String| {
        let (path, _, vertex) = graph.resolve_terminal(&name)?;
        Some(Port {
            terminal: Terminal { path, vertex },
            name,
        })
    };
    for (&site, pins) in &wanted {
        for (name, members) in pins {
            let Some(port) = port_at(renderer.path(u64::from(site), Some(name))) else {
                continue;
            };
            let Some((anchors, other)) = attachments(&graph, &distances, &port.terminal) else {
                continue;
            };
            for &(domain, ordinal) in members {
                for (anchor, attachment, forwarding) in &anchors {
                    refined[component_at[&domain]].groups.push(PortGroup {
                        ordinal,
                        port: port.clone(),
                        anchor: anchor.clone(),
                        attachment: attachment.clone(),
                        forwarding: *forwarding,
                        other_internal: other.clone(),
                    });
                }
            }
        }
    }
    for component in &mut refined {
        component.groups.sort_by(|a, b| {
            (a.ordinal, &a.anchor.name, &a.attachment).cmp(&(
                b.ordinal,
                &b.anchor.name,
                &b.attachment,
            ))
        });
    }

    let table = cx.get::<PathSigs>(Whole)?;
    let mut end_names: HashMap<End, String> = HashMap::new();
    for &(term, base) in placed {
        let key = TermKey(term);
        let site_end = u64::from(base) + cx.get::<Sites>(key)?.count;
        if !wanted
            .range(base..)
            .next()
            .is_some_and(|(&site, _)| u64::from(site) < site_end)
        {
            continue;
        }
        let runs = &runs[term as usize];
        let classes = runs
            .classes()
            .enumerate()
            .map(|(ordinal, class)| (RunFamily::Hubs, ordinal, class));
        let terminals = runs
            .terminal_runs
            .iter()
            .filter(|(kind, _)| *kind != GroupKind::SelfEnd)
            .flat_map(|(kind, run)| {
                let family = if *kind == GroupKind::Direct {
                    RunFamily::Direct
                } else {
                    RunFamily::Terminals
                };
                run.expand().map(move |class| (family, class))
            })
            .enumerate()
            .map(|(ordinal, (family, class))| (family, ordinal, class));
        for (family, ordinal, class) in classes.chain(terminals) {
            if class.link == INTERNAL_LINK {
                continue;
            }
            let sites = [base + class.lo, base + class.hi];
            let [a, b] = sites;
            let mut selected: BTreeMap<usize, [Option<u64>; 2]> = BTreeMap::new();
            if !wanted.contains_key(&a) && !wanted.contains_key(&b) {
                continue;
            }
            let signature = table.link_sig(class.link);
            let ends = [
                table.half_sig(signature.a).end,
                table.half_sig(signature.b).end,
            ];
            let mut names = [String::new(), String::new()];
            for (i, (site, end)) in sites.into_iter().zip(ends).enumerate() {
                if !end_names.contains_key(&end) {
                    end_names.insert(end, escape(&cx.terminal_id(end.0, LocalPin(end.1))?));
                }
                names[i].clone_from(&end_names[&end]);
                if let Some(members) = wanted.get(&site).and_then(|pins| pins.get(&names[i])) {
                    for &(domain, pos) in members {
                        selected.entry(domain).or_default()[i] = Some(pos);
                    }
                }
            }
            if selected.is_empty() {
                continue;
            }
            let [Some(left), Some(right)] = std::array::from_fn(|i| {
                port_at(renderer.path(u64::from(sites[i]), Some(&names[i])))
            }) else {
                continue;
            };
            let expected = u64::from(strands_of(cx, &flat_of(&table, &signature))?) * class.lanes;
            let Some(strands) = strands(
                cx,
                &source,
                &graph,
                &distances,
                [&left, &right],
                LocalPin(ends[0].1),
                expected,
            )?
            else {
                continue;
            };
            for (domain, members) in selected {
                // A named port without an owning hub still stops the cable;
                // an unnamed end retains its one forwarding hop when present.
                let away = match members {
                    [Some(_), None] => Some(&right),
                    [None, Some(_)] => Some(&left),
                    _ => None,
                };
                let far_attachment = away.and_then(|port| {
                    let (anchors, _) = attachments(&graph, &distances, &port.terminal)?;
                    match anchors.as_slice() {
                        [(_, hop, _)] => Some(hop.clone()),
                        _ => None,
                    }
                });
                refined[component_at[&domain]].chains.push(SplitChain {
                    source: RunClass {
                        term: key,
                        base,
                        family,
                        ordinal,
                        class,
                    },
                    members,
                    ports: [left.clone(), right.clone()],
                    strands: strands.clone(),
                    far_attachment,
                });
            }
        }
    }
    for component in &mut refined {
        component.chains.sort_by_key(|row| {
            (
                row.source.term,
                row.source.base,
                row.source.family,
                row.source.ordinal,
            )
        });
    }
    Ok(refined)
}
