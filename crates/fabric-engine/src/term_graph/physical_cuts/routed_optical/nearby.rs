//! Exact short routes from device forwarding and the physical lanes at the queried ports.
use super::*;
use crate::build::wiring::render_terminal;
use crate::term_graph::physical_hops::{connected, Distances, Terminal, LOCAL_BALL_LIMIT};

fn terminal(graph: &LocalGraphs, name: &str) -> Option<Terminal> {
    let (path, _, vertex) = graph.resolve_terminal(name)?;
    Some(Terminal { path, vertex })
}

impl WiredComponents {
    /// Return a graph sufficient for an intact, unrestricted path query. Partition
    /// edges can establish disconnection but must never serve as a cable witness.
    pub fn nearby_route_graph(
        &self,
        stored: &StoredModel,
        from: &str,
        to: &str,
    ) -> Result<Option<LocalGraphs>> {
        let g = &self.graph;
        let (Some(a), Some(b)) = (terminal(g, from), terminal(g, to)) else {
            return Ok(None);
        };
        let model = &stored.model;
        let mut rows = crate::term_graph::derive::device_rows(stored)?;
        if !connected(g, &a, &b) {
            // The device-only subgraph retains the address and node type of both ends.
            return Ok(Some(crate::term_graph::derive::device_graph_from_rows(
                rows, model.root,
            )?));
        }
        let distances = Distances::new(g);
        let wires = ModelSource::new(model, model);
        let mut links = BTreeSet::new();
        let mut frontier = BTreeSet::from([a, b]);
        let mut seen = BTreeSet::new();
        // Every path of at most four hops lies in the union of the two complete
        // radius-two balls. Use real cable endpoints throughout both balls.
        for _ in 0..2 {
            let mut next = BTreeSet::new();
            for at in frontier {
                if !seen.insert(at.clone()) {
                    continue;
                }
                let Some(steps) = distances.complete_incidents(&at) else {
                    return Ok(None);
                };
                next.extend(
                    steps
                        .into_iter()
                        .filter(|hop| !g.is_cable(distances.term_at(&hop.owner), hop.edge))
                        .map(|hop| hop.terminal),
                );
                for address in distances.equivalents(&at) {
                    let term = distances.term_at(&address.path);
                    if address.vertex >= g.own_vertices[term] {
                        continue;
                    }
                    let Some(pin) = g.info[term][address.vertex as usize].pin else {
                        continue;
                    };
                    if address.path.is_empty() {
                        return Ok(None);
                    }
                    let mut owner = g.root;
                    let chain = address
                        .path
                        .iter()
                        .map(|&(placement, index)| {
                            let cell = g.cell_of(owner, placement, index);
                            owner = g.cell_child[owner][cell as usize];
                            LocalCell(cell)
                        })
                        .collect();
                    let start = Pinned {
                        chain,
                        pin: LocalPin(pin),
                    };
                    let Some(lane) = lane_path_from(&wires, model.root, &start)? else {
                        continue;
                    };
                    let peer = render_terminal(&wires, model.root, &lane.end)?;
                    let Some(peer) = terminal(g, &peer) else {
                        return Ok(None);
                    };
                    next.insert(peer);
                    let mut segments: Vec<_> = lane.cables().cloned().collect();
                    segments.sort_unstable();
                    let mut ends = [start, lane.end];
                    ends.sort_unstable();
                    links.insert((ends, segments));
                }
                if next.len() > 2 * LOCAL_BALL_LIMIT {
                    return Ok(None);
                }
            }
            frontier = next;
        }
        let root = rows
            .iter_mut()
            .find(|r| r.id == i64::from(model.root.0))
            .context("missing root device rows")?;
        let end = |p: Pinned| End {
            path: p.chain.into_iter().map(|c| c.0).collect(),
            pin: p.pin.0,
        };
        for (index, ([a, b], _)) in links.into_iter().enumerate() {
            root.chains.push(ChainRow {
                link: index as u64,
                a: end(a),
                b: end(b),
                ..Default::default()
            });
        }
        let graph = crate::term_graph::derive::device_graph_from_rows(rows, model.root)?;
        let (Some(from), Some(to)) = (terminal(&graph, from), terminal(&graph, to)) else {
            return Ok(None);
        };
        let mut distances = Distances::new(&graph);
        if distances.nearby_distances_to(&from, &to, 2).is_none() {
            return Ok(None);
        }
        // The full graph supplies the published order when several shortest
        // alternatives tie. A single witness has the same order in either graph.
        let paths = distances.shortest_paths(&from, &to, 1);
        Ok((paths.complete && paths.paths.len() == 1).then_some(graph))
    }
}
