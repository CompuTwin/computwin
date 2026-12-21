//! The reported paths of the per-term fold (RT-ARCH-814 step 4b.6-1f): the ancestor subgraph of a
//! pair of terminals, and the flat path functions run on it.
//!
//! **L4 (ancestor subgraph).** Let `S` be the vertices on some shortest path (or minimum-hop path,
//! for the least and the most) from a source `x` to a target `y`, and let `T` be any set of
//! vertices that contains `S`. Build the subgraph induced on `T` with
//!
//! * the vertex ids renumbered so that their order is kept, and
//! * each vertex's adjacency kept in its flat slot order (the order of the edge ids), restricted
//!   to `T`.
//!
//! Then `weighted_paths(sub, x).path_to(y)`, `hop_layered_extremes(sub, x).least_path_to(y)` and
//! `most_path_to(y)` are the flat paths, mapped back. Why:
//!
//! * a path of the subgraph is a path of the whole graph, so distances in the subgraph are never
//!   smaller; every shortest path of the whole graph lies in `S`, so they are not larger either:
//!   `d_sub = d` on `S`;
//! * a tight in-neighbour `u` of a vertex `v` in `S` (`d_sub(u) + w = d_sub(v) = d(v)`) has
//!   `d(u) + w <= d(v)`, so `d(u) = d_sub(u)` and `u` is on a shortest path to `v`: it is in `S`.
//!   The same holds for a parent one hop closer in the layers. So the settle order's minimum
//!   (L1, the predecessor with the smallest `(d(u), u)` among the tight ones) and the breadth
//!   first discovery order (L3) are taken over the same candidates in the same relative order;
//! * a vertex of `T` outside `S` is never a candidate, whatever its id: ids outside `S` decide
//!   nothing. That is why the production builder takes a *superset* of `S` from the wiring (every
//!   lane between the two anchors and their common neighbours) and needs no distances.
//!
//! The vertices are ordered by their flat key and the wires by their flat edge key (the order the
//! flat lowering emits them), whatever order the builder met them in.
use super::*;
use fabric_analysis::weighted_paths::{
    hop_layered_extremes, weighted_paths, HopLayeredExtremes, WeightedPaths,
};
use std::sync::Arc;

/// What a wire is.
#[derive(Clone)]
pub(crate) enum WireKind {
    /// A cable edge, with the names of the cables and panels it crosses in the edge's direction.
    Cable { instances: Vec<String> },
    /// The edge from a port to the crossbar of its device.
    Forwarding,
    /// An edge inside a modelled device (a tray port to its chip, a chip to an internal link).
    InternalLink,
}

/// One edge of the ancestor graph. `a` and `b` index the vertices of [`Ancestors`]; for a cable
/// the figure is read from `a` to `b`, for a forwarding edge `a` is the port.
pub(crate) struct Wire<E> {
    pub a: usize,
    pub b: usize,
    pub order: E,
    pub figure: Arc<Figure>,
    pub kind: WireKind,
}

/// The vertices (flat key, path, specification of the device) and the wires of an ancestor graph,
/// in any order.
pub(crate) struct Ancestors<K, E> {
    pub vertices: Vec<(K, String, String)>,
    pub wires: Vec<Wire<E>>,
}

/// The ancestor graph as the flat functions read it: vertices in key order, edges in key order.
pub(crate) struct Mini {
    graph: HopGraph,
    figures: Figures,
    local: Local,
    instances: Instances,
}

impl<K: Ord, E: Ord> Ancestors<K, E> {
    pub(crate) fn build(self) -> Mini {
        let Self {
            vertices,
            mut wires,
        } = self;
        let mut order: Vec<usize> = (0..vertices.len()).collect();
        order.sort_by(|&i, &j| vertices[i].0.cmp(&vertices[j].0));
        let mut new_id = vec![0u32; vertices.len()];
        for (at, &old) in order.iter().enumerate() {
            new_id[old] = at as u32;
        }
        let paths: Vec<String> = order.iter().map(|&i| vertices[i].1.clone()).collect();
        let by_name: HashMap<String, u32> = paths
            .iter()
            .enumerate()
            .map(|(at, name)| (name.clone(), at as u32))
            .collect();
        let ends: Vec<String> = order.iter().map(|&i| vertices[i].2.clone()).collect();
        wires.sort_by(|a, b| a.order.cmp(&b.order));
        let mut edges: Vec<(u32, u32, EdgeKind)> = Vec::with_capacity(wires.len());
        let mut batch_names: Vec<String> = Vec::new();
        let mut instances = Instances::new();
        let mut figures = Figures {
            list: Vec::with_capacity(wires.len()),
            intern: HashMap::new(),
            connection: Vec::new(),
            edge: Vec::with_capacity(wires.len()),
            gap_edges: Vec::new(),
            unstated: Vec::with_capacity(wires.len()),
        };
        for (at, wire) in wires.into_iter().enumerate() {
            let kind = match wire.kind {
                WireKind::Cable { instances: names } => {
                    let ordinal = batch_names.len();
                    // A wire with no cable instance keys on the pin it enters (RT-ARCH-1007): the
                    // empty name says so.
                    batch_names.push(
                        fabric_model::path_order::least_path(&names)
                            .unwrap_or_default()
                            .to_owned(),
                    );
                    instances.insert(ordinal, names);
                    EdgeKind::Cable(ordinal as u32)
                }
                WireKind::Forwarding => EdgeKind::Forwarding,
                WireKind::InternalLink => EdgeKind::InternalLink,
            };
            edges.push((new_id[wire.a], new_id[wire.b], kind));
            let has_gap = !wire.figure.gaps.is_empty();
            figures.list.push(wire.figure);
            figures.edge.push(at as u32);
            figures.unstated.push(has_gap);
            if has_gap {
                figures.gap_edges.push(at as u32);
            }
        }
        let mut graph = HopGraph::synthetic(&paths, &edges);
        graph.set_batch_names(batch_names);
        graph.set_edge_weights(&figures.lower_bounds());
        graph.set_edge_marks(&figures.unstated_edges());
        Mini {
            graph,
            figures,
            local: Local { ends, by_name },
            instances,
        }
    }
}

pub(crate) struct SourcePaths {
    pub weighted: WeightedPaths,
    pub hops: HopLayeredExtremes,
}

impl Mini {
    pub(crate) fn source_paths(&self, at: u32) -> SourcePaths {
        SourcePaths {
            weighted: weighted_paths(&self.graph, at),
            hops: hop_layered_extremes(&self.graph, at),
        }
    }

    pub(crate) fn vertex(&self, name: &str) -> Result<u32> {
        self.local
            .by_name
            .get(name)
            .copied()
            .with_context(|| format!("{name} is not in the ancestor graph"))
    }

    fn describe(&self) -> Describe<'_> {
        Describe {
            graph: &self.graph,
            figures: &self.figures,
            inputs: None,
            fabric: None,
            local: Some(&self.local),
        }
    }

    /// A complete physical component containing the members has every path
    /// and every reachable unstated figure needed by the latency tally.
    pub(crate) fn assess(&self, bound: &Bound, members: &[String]) -> Result<LatencyDomain> {
        let terminals = members
            .iter()
            .map(|name| self.vertex(name))
            .collect::<Result<Vec<_>>>()?;
        let describe = self.describe();
        let draft = tally(
            &self.graph,
            &self.figures,
            &describe,
            bound,
            &terminals,
            spread_budget(),
        )?;
        Ok(finish(&describe, &self.instances, draft))
    }

    /// The flat fastest path from `from` to `to`: `weighted_paths(from).path_to(to)`.
    pub(crate) fn fastest(&self, from: &str, to: &str) -> Result<Vec<u32>> {
        Ok(self.fastest_with_weight(from, to)?.1)
    }

    pub(crate) fn fastest_with_weight(&self, from: &str, to: &str) -> Result<(u64, Vec<u32>)> {
        let (f, t) = (self.vertex(from)?, self.vertex(to)?);
        let paths = weighted_paths(&self.graph, f);
        let path = paths
            .path_to(t)
            .with_context(|| format!("{to} is not reachable from {from}"))?;
        Ok((paths.distance[t as usize], path))
    }

    /// The flat least and most paths of the minimum-hop ones: `hop_layered_extremes(from)`.
    pub(crate) fn hop_extremes(&self, from: &str, to: &str) -> Result<(Vec<u32>, Vec<u32>)> {
        let (f, t) = (self.vertex(from)?, self.vertex(to)?);
        let layers = hop_layered_extremes(&self.graph, f);
        let least = layers
            .least_path_to(t)
            .with_context(|| format!("{to} is not reachable from {from}"))?;
        let most = layers
            .most_path_to(t)
            .with_context(|| format!("{to} is not reachable from {from}"))?;
        Ok((least, most))
    }

    #[cfg(test)]
    pub(crate) fn names(&self, path: &[u32]) -> Vec<&str> {
        path.iter().map(|&v| self.graph.path(v)).collect()
    }

    /// The steps along a path, `slowest` taking the slowest of parallel edges.
    pub(crate) fn steps(&self, path: &[u32], slowest: bool) -> Vec<LatencyStep> {
        self.describe().steps_with(path, slowest)
    }

    /// Each component's contribution along a path, in order.
    pub(crate) fn contributions(&self, path: &[u32], slowest: bool) -> Vec<LatencyContribution> {
        self.describe()
            .contributions_with(&self.instances, path, slowest)
    }
}

#[cfg(test)]
#[path = "verilog_latency_paths_tests.rs"]
mod tests;
