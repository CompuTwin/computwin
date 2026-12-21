//! A cable-cut neighborhood opened from the addressed vertices of the sealed model.
use super::{cable_labels, join, RouteLabels};
use crate::term_graph::connectivity::{CutTarget, TermId};
use crate::term_graph::local_graph::{LocalGraphs, Path, Relation};
use crate::term_graph::physical_hops::{Distances, Terminal};
use fabric_analysis::cable_cuts::{cable_connectivity_from_neighbors, CableNeighborhood};
use fabric_analysis::{CableCut, CableCutError};
use std::collections::{BTreeMap, BTreeSet};

/// A connected terminal with exactly one incident cable route has a one-unit
/// minimum cut at the source. Recover that route from its authored pins and
/// retain the complete shared-segment warning for the rest of the model.
pub fn single_attachment_cut(
    stored: &crate::model_store::StoredModel,
    graph: &LocalGraphs,
    source: &Terminal,
    target: &Terminal,
) -> anyhow::Result<Option<(CableCut, u128)>> {
    use crate::build::{
        internal::LocalPin,
        paths::prove_shared_cable_segments,
        routes::ModelSource,
        wiring::{lane_path, Pinned},
        LocalCell,
    };
    use crate::term_graph::physical_hops::connected;

    let distances = Distances::new(graph);
    if distances.equivalents(source).contains(target) {
        return Ok(None);
    }
    let Some(incident) = distances.complete_incidents(source) else {
        return Ok(None);
    };
    let [attachment] = incident.as_slice() else {
        return Ok(None);
    };
    if !graph.is_cable(distances.term_at(&attachment.owner), attachment.edge) {
        return Ok(None);
    }
    let pinned = |terminal: &Terminal| -> Option<Pinned> {
        let terminal = distances.owned(terminal.clone())?;
        let mut term = graph.root;
        let mut chain = Vec::with_capacity(terminal.path.len());
        for (placement, offset) in terminal.path {
            let cell = graph.cell_of(term, placement, offset);
            chain.push(LocalCell(cell));
            term = graph.cell_child[term][cell as usize];
        }
        Some(Pinned {
            chain,
            pin: LocalPin(graph.info[term].get(terminal.vertex as usize)?.pin?),
        })
    };
    let (Some(pin), Some(peer)) = (pinned(source), pinned(&attachment.terminal)) else {
        return Ok(None);
    };
    let wiring = ModelSource::new(&stored.model, &stored.model);
    let Ok(Some(route)) = lane_path(&wiring, &pin) else {
        return Ok(None);
    };
    if route.end != peer {
        return Ok(None);
    }
    let segments: BTreeSet<_> = route
        .cables()
        .map(|path| {
            let cells = path
                .iter()
                .map(|cell| i64::from(cell.0))
                .collect::<Vec<_>>();
            graph.spell(graph.root, &cells)
        })
        .collect();
    if segments.is_empty() {
        return Ok(None);
    }
    let Some(shared) = prove_shared_cable_segments(stored)? else {
        return Ok(None);
    };
    if !connected(graph, source, target) {
        // Distinct lanes of a common cable route can join extra nodes after
        // contraction. A failed physical walk alone cannot prove a zero cut.
        return Ok(None);
    }
    Ok(Some((
        CableCut {
            count: 1,
            cut: vec![segments.into_iter().collect::<Vec<_>>().join(" -> ")],
        },
        shared,
    )))
}

struct Routes<'a> {
    graph: &'a LocalGraphs,
    distances: Distances<'a>,
    labels: RouteLabels,
    other_keys: BTreeMap<(TermId, u64), Vec<u64>>,
    // One representative per reached forwarding component and the units on its boundary.
    node_of: BTreeMap<Terminal, Terminal>,
    incident: BTreeMap<Terminal, Vec<(Path, CutTarget)>>,
}

impl Routes<'_> {
    fn contract(&mut self, start: Terminal) -> Option<Terminal> {
        if let Some(node) = self.node_of.get(&start) {
            return Some(node.clone());
        }
        let mut members = BTreeSet::new();
        let mut pending = vec![start];
        let mut units = BTreeSet::new();
        while let Some(vertex) = pending.pop() {
            if !members.insert(vertex.clone()) {
                continue;
            }
            // Aliases may have two owned names. Both identify the same node.
            members.extend(self.distances.equivalents(&vertex));
            for hop in self.distances.complete_incidents(&vertex)? {
                let term = self.distances.term_at(&hop.owner);
                let target = if let Some(unit) = self.graph.unit_of(term, hop.edge) {
                    CutTarget::Unit(*self.labels.representatives[term].get(&unit)?)
                } else if self.graph.edge_attrs[term]
                    .get(&hop.edge)
                    .and_then(|attrs| attrs.relation)
                    == Some(Relation::InternalLink)
                {
                    CutTarget::Edge(hop.edge)
                } else if !self.graph.is_cable(term, hop.edge) {
                    pending.push(hop.terminal);
                    continue;
                } else {
                    return None;
                };
                units.insert((hop.owner, target));
            }
        }
        let node = members.first()?.clone();
        self.node_of
            .extend(members.into_iter().map(|member| (member, node.clone())));
        self.incident
            .insert(node.clone(), units.into_iter().collect());
        Some(node)
    }
}

impl CableNeighborhood for Routes<'_> {
    type Node = Terminal;
    type Unit = (Path, CutTarget);

    fn incident_units(&mut self, node: &Terminal) -> Option<Vec<Self::Unit>> {
        self.incident.get(node).cloned()
    }

    fn incident_nodes(&mut self, (owner, target): &Self::Unit) -> Option<Vec<Terminal>> {
        let term = self.distances.term_at(owner);
        let edges = match target {
            CutTarget::Edge(id) => vec![*id],
            CutTarget::Unit(representative) => std::iter::once(representative)
                .chain(
                    self.other_keys
                        .get(&(term, *representative))
                        .into_iter()
                        .flatten(),
                )
                .flat_map(|&raw| self.graph.edges_of_unit(term, raw))
                .collect(),
            CutTarget::Vertex(_) => return None,
        };
        let mut nodes = BTreeSet::new();
        for edge in edges {
            let (a, b) = self.distances.edge_ends(owner, edge)?;
            nodes.insert(self.contract(a)?);
            nodes.insert(self.contract(b)?);
        }
        Some(nodes.into_iter().collect())
    }

    fn label(&self, (owner, target): &Self::Unit) -> Option<String> {
        let term = self.distances.term_at(owner);
        let scope = self.graph.name_of(owner);
        match *target {
            CutTarget::Unit(unit) => Some(
                self.labels.names[term]
                    .get(&unit)?
                    .iter()
                    .map(|path| join(&scope, path))
                    .collect::<Vec<_>>()
                    .join(" -> "),
            ),
            CutTarget::Edge(edge) => {
                let attrs = self.graph.edge_attrs[term].get(&edge)?;
                let name = join(
                    attrs.owner.as_deref().unwrap_or(""),
                    attrs.link_identity.as_deref()?,
                );
                Some(join(&scope, &name))
            }
            CutTarget::Vertex(_) => None,
        }
    }
}

pub fn edge_connectivity(
    graph: &LocalGraphs,
    source: Terminal,
    target: Terminal,
    direct_only: bool,
) -> Result<Option<(CableCut, u128)>, CableCutError> {
    fabric_model::stage_timing::mark("edge_connectivity_route_labels");
    let Some(labels) = cable_labels(graph, direct_only) else {
        return Ok(None);
    };
    // The printed shared-segment warning counts every placement, including
    // those outside the requested pair's component. Fold it once per term.
    fn shared(
        graph: &LocalGraphs,
        labels: &RouteLabels,
        term: TermId,
        memo: &mut [Option<u128>],
    ) -> Option<u128> {
        if let Some(total) = memo[term] {
            return Some(total);
        }
        let mut total = labels.shared[term] as u128;
        for child in &graph.terms[term].children {
            total = total.checked_add(
                u128::from(child.cells).checked_mul(shared(graph, labels, child.term, memo)?)?,
            )?;
        }
        memo[term] = Some(total);
        Some(total)
    }
    let Some(shared) = shared(
        graph,
        &labels,
        graph.root,
        &mut vec![None; graph.terms.len()],
    ) else {
        return Ok(None);
    };
    let mut other_keys = BTreeMap::<_, Vec<_>>::new();
    for (term, units) in labels.representatives.iter().enumerate() {
        for (&raw, &representative) in units {
            if raw != representative {
                other_keys
                    .entry((term, representative))
                    .or_default()
                    .push(raw);
            }
        }
    }
    fabric_model::stage_timing::mark("edge_connectivity_contract");
    let mut view = Routes {
        graph,
        distances: Distances::new(graph),
        labels,
        other_keys,
        node_of: BTreeMap::new(),
        incident: BTreeMap::new(),
    };
    let (Some(source), Some(target)) = (view.contract(source), view.contract(target)) else {
        return Ok(None);
    };
    fabric_model::stage_timing::mark("edge_connectivity_flow");
    Ok(cable_connectivity_from_neighbors(&mut view, source, target)?.map(|cut| (cut, shared)))
}
