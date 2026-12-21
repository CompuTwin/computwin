//! Certify a minimum cable cut at a switch from its ports and those of the target.
//! One distinct route on each side of a common forwarding crossbar gives a disjoint path.
use crate::build::{
    internal::LocalPin,
    paths::prove_shared_cable_segments,
    routes::ModelSource,
    wiring::{lane_path, terms_along, Pinned, WireSource},
    LocalCell,
};
use crate::model_store::StoredModel;
use crate::term_graph::{
    local_graph::{LocalGraphs, PhysicalKind, Relation},
    physical_hops::{Distances, Neighbor, Terminal},
};
use fabric_analysis::CableCut;
use fabric_model::normalized::Model;
use fabric_verilog::specification::ComponentKind;
use std::collections::{BTreeMap, BTreeSet};

type Segments = Vec<String>;
type Ports = BTreeMap<Terminal, BTreeSet<Segments>>;

struct Neighborhood<'a> {
    model: &'a Model,
    graph: &'a LocalGraphs,
    distances: Distances<'a>,
    wiring: ModelSource<'a>,
}

impl Neighborhood<'_> {
    fn pinned(&self, terminal: &Terminal) -> Option<Pinned> {
        let mut term = self.graph.root;
        let mut chain = Vec::with_capacity(terminal.path.len());
        for &(placement, offset) in &terminal.path {
            let cell = self.graph.cell_of(term, placement, offset);
            chain.push(LocalCell(cell));
            term = self.graph.cell_child[term][cell as usize];
        }
        Some(Pinned {
            chain,
            pin: LocalPin(self.graph.info[term].get(terminal.vertex as usize)?.pin?),
        })
    }

    fn physical_kind(&self, terminal: &Terminal) -> Option<PhysicalKind> {
        let term = self.distances.term_at(&terminal.path);
        Some(
            self.graph.info[term]
                .get(terminal.vertex as usize)?
                .physical_kind,
        )
    }

    fn forwarding(&self, hop: &Neighbor) -> bool {
        let term = self.distances.term_at(&hop.owner);
        !self.graph.is_cable(term, hop.edge)
            && self.graph.edge_attrs[term]
                .get(&hop.edge)
                .and_then(|attrs| attrs.relation)
                != Some(Relation::InternalLink)
    }

    fn routes(&self, hub: &Terminal) -> Option<Ports> {
        let term = self.distances.term_at(&hub.path);
        let mut ports = BTreeSet::new();
        for hop in self.distances.complete_incidents(hub)? {
            if !self.forwarding(&hop) || hop.terminal.path != hub.path {
                return None;
            }
            ports.insert(hop.terminal);
        }
        // Every device port must be in this very forwarding component. The
        // plain-cable proof below then excludes any hidden incidence of its routes.
        if !(0..self.graph.own_vertices[term]).all(|vertex| {
            vertex == hub.vertex
                || ports.contains(&Terminal {
                    path: hub.path.clone(),
                    vertex,
                })
        }) {
            return None;
        }
        // Only device terminals occur in the proved route tuples. All pins of
        // this endpoint must terminate on the selected physical switch.
        let first = self.pinned(ports.first()?)?;
        let device = *terms_along(&self.wiring, self.model.root, &first.chain).last()?;
        if self.wiring.kind(device).ok()? != Some(ComponentKind::Switch) {
            return None;
        }
        let mut routes = Ports::new();
        for port in ports {
            for hop in self.distances.complete_incidents(&port)? {
                if self.forwarding(&hop) && &hop.terminal == hub {
                    continue;
                }
                let owner = self.distances.term_at(&hop.owner);
                if !self.graph.is_cable(owner, hop.edge) {
                    return None;
                }
                let far = &hop.terminal;
                let far_edges = self.distances.complete_incidents(far)?;
                if !far_edges.iter().any(|other| {
                    other.owner == hop.owner && other.edge == hop.edge && other.terminal == port
                }) {
                    return None;
                }
                let mut onward = far_edges
                    .iter()
                    .filter(|other| other.owner != hop.owner || other.edge != hop.edge);
                let Some(next) = onward.next() else {
                    // Every lane of this tuple ends on this device pair. All
                    // of its far terminals will be checked from this switch.
                    continue;
                };
                if onward.next().is_some()
                    || !self.forwarding(next)
                    || next.terminal.path != far.path
                    || self.physical_kind(&next.terminal)? != PhysicalKind::Crossbar
                {
                    return None;
                }
                let lane = lane_path(&self.wiring, &self.pinned(&port)?).ok()??;
                if lane.end != self.pinned(far)? {
                    return None;
                }
                let segments: BTreeSet<_> = lane
                    .cables()
                    .map(|cells| {
                        let path: Vec<_> = cells.iter().map(|cell| i64::from(cell.0)).collect();
                        self.graph.spell(self.graph.root, &path)
                    })
                    .collect();
                if segments.is_empty() {
                    return None;
                }
                routes
                    .entry(next.terminal.clone())
                    .or_default()
                    .insert(segments.into_iter().collect());
            }
        }
        Some(routes)
    }
}

/// The source routes constitute an upper bound once its pendant ports are included
/// on the source side. Pair them injectively with target routes at their common
/// forwarding nodes. Equality proves both the cut size and the residual source cut.
pub fn switch_pair_cut(
    stored: &StoredModel,
    graph: &LocalGraphs,
    source: &Terminal,
    target: &Terminal,
) -> anyhow::Result<Option<(CableCut, u128)>> {
    let is_bar = |at: &Terminal| {
        let term = at.path.iter().fold(graph.root, |term, &(place, offset)| {
            graph.cell_child[term][graph.cell_of(term, place, offset) as usize]
        });
        graph.info[term]
            .get(at.vertex as usize)
            .is_some_and(|v| v.physical_kind == PhysicalKind::Crossbar)
    };
    if source.path == target.path || !is_bar(source) || !is_bar(target) {
        return Ok(None);
    }
    let view = Neighborhood {
        model: &stored.model,
        graph,
        distances: Distances::new(graph),
        wiring: ModelSource::new(&stored.model, &stored.model),
    };
    let (Some(left), Some(right)) = (view.routes(source), view.routes(target)) else {
        return Ok(None);
    };
    let Some(cut) = covered_source_cut(source, target, &left, &right) else {
        return Ok(None);
    };
    // Whole cable faces and the complete, authenticated closed lanes prove
    // that every physical segment tuple joins a single pair of devices.
    let Some(shared) = prove_shared_cable_segments(stored)? else {
        return Ok(None);
    };
    Ok(Some((cut, shared)))
}

fn covered_source_cut(
    source: &Terminal,
    target: &Terminal,
    left: &Ports,
    right: &Ports,
) -> Option<CableCut> {
    // A composite switch may have multiple isolated crossbars. A route tuple
    // identifies the device pair, so only use a relay when its observed device
    // endpoints all contract to the same crossbar.
    let mut relays = BTreeMap::new();
    for hub in left.keys().chain(right.keys()).chain([source, target]) {
        if relays
            .insert(&hub.path, hub.vertex)
            .is_some_and(|previous| previous != hub.vertex)
        {
            return None;
        }
    }
    if left.contains_key(source) || right.contains_key(target) {
        return None;
    }
    let mut labels = BTreeSet::new();
    for (relay, units) in left {
        if relay == target {
            if right.get(source) != Some(units) {
                return None;
            }
        } else if right
            .get(relay)
            .is_none_or(|peers| peers.len() < units.len())
        {
            return None;
        }
        labels.extend(units);
    }
    let count = labels.len().try_into().ok()?;
    let mut cut: Vec<_> = labels
        .into_iter()
        .map(|segments: &Segments| segments.join(" -> "))
        .collect();
    cut.sort();
    Some(CableCut { count, cut })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_source_route_needs_a_distinct_target_route_at_the_same_relay() {
        let hub = |cell| Terminal {
            path: vec![(0, cell)],
            vertex: 7,
        };
        let units = |names: &[&str]| names.iter().map(|s| vec![s.to_string()]).collect();
        let (source, target, a, b) = (hub(0), hub(1), hub(2), hub(3));
        let left = Ports::from([(a.clone(), units(&["p", "q"])), (b.clone(), units(&["r"]))]);
        let mut right = Ports::from([(a.clone(), units(&["x"])), (b.clone(), units(&["y", "z"]))]);
        // Same total degree on each side, but one source route cannot use
        // either surplus route at the other relay.
        assert!(covered_source_cut(&source, &target, &left, &right).is_none());
        right.insert(a, units(&["x", "w"]));
        let cut = covered_source_cut(&source, &target, &left, &right).unwrap();
        assert_eq!(cut.count, 3);
        assert_eq!(cut.cut, ["p", "q", "r"]);
        right.insert(
            Terminal {
                path: b.path,
                vertex: 9,
            },
            units(&["split"]),
        );
        assert!(covered_source_cut(&source, &target, &left, &right).is_none());
    }
}
