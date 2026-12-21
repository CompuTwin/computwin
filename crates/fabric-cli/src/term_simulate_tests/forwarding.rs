//! Small-design oracle. Attach the flat model's specified flow to GraphIR's
//! physical edges, then exhaustively walk from every member of each domain.
use fabric_graph::{FabricGraph, FailureSet};
use fabric_model::conductors::TerminalDirection;
use fabric_model::internal_graph::component_path;
use fabric_model::internal_topology::EdgeFlow;
use fabric_model::FabricDef;
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Forwarding<'a> {
    graph: &'a FabricGraph,
    arcs: Vec<Vec<(u32, u32)>>,
    before: BTreeSet<(u32, u32)>,
}

impl<'a> Forwarding<'a> {
    pub fn new(graph: &'a FabricGraph, fabric: &FabricDef) -> Self {
        let mut directions = BTreeMap::new();
        let mut spoke_directions = BTreeMap::new();
        for inst in &fabric.internal_topology.as_ref().unwrap().instances {
            let owner = &inst.owner_path;
            let mut flows = inst.topology.directed_edges();
            for part in &inst.topology.components {
                let path = component_path(owner, &part.id);
                if let Some(power) = fabric.power_network.parts.get(&path) {
                    part.set_hub_directions(&mut flows, |port| {
                        match power.terminals.get(port)?.direction {
                            TerminalDirection::Input => Some(EdgeFlow::Forward),
                            TerminalDirection::Output => Some(EdgeFlow::Reverse),
                            _ => None,
                        }
                    });
                }
                for port in &part.ports {
                    let key = format!(
                        "{}/net/{}",
                        part.id,
                        fabric_model::identifier_escape::escape(port)
                    );
                    if let Some(&flow) = flows.get(&key) {
                        spoke_directions.insert((path.clone(), port.clone()), flow);
                    }
                }
            }
            directions.extend(flows.into_iter().map(|(k, v)| (format!("{owner}/{k}"), v)));
        }
        let internal = fabric.internal_graph().unwrap();
        // Store the allowed endpoint order explicitly. CSR edge order has no
        // forwarding meaning, and several physical edges may join the same endpoints.
        let mut links = BTreeMap::new();
        for link in internal.links {
            if let Some(&flow) = directions.get(&link.identity) {
                links.insert(link.identity, (link.a, flow));
            }
        }
        let mut spokes = BTreeMap::new();
        for spoke in internal.spokes {
            let port = spoke.a.rsplit('/').next().unwrap();
            if let Some(&flow) = spoke_directions.get(&(spoke.owner, port.to_owned())) {
                spokes.insert((spoke.a, spoke.b), flow);
            }
        }
        let mut arcs = vec![Vec::new(); graph.num_vertices() as usize];
        for edge in graph.edges() {
            let (a, b) = edge.endpoints().unwrap();
            let (forward, flow) = if let Some((from, flow)) =
                edge.internal_link_identity().and_then(|id| links.get(id))
            {
                (from == a.path(), *flow)
            } else if let Some(flow) = spokes.get(&(a.path().to_owned(), b.path().to_owned())) {
                (true, *flow)
            } else if let Some(flow) = spokes.get(&(b.path().to_owned(), a.path().to_owned())) {
                (false, *flow)
            } else {
                (true, EdgeFlow::Both)
            };
            if flow.permits(forward) {
                arcs[a.index() as usize].push((b.index(), edge.index()));
            }
            if flow.permits(!forward) {
                arcs[b.index() as usize].push((a.index(), edge.index()));
            }
        }
        let mut oracle = Self {
            graph,
            arcs,
            before: BTreeSet::new(),
        };
        oracle.before = oracle.pairs(&FailureSet::new());
        oracle
    }

    fn pairs(&self, cut: &FailureSet) -> BTreeSet<(u32, u32)> {
        let mut pairs = BTreeSet::new();
        let scope = self.graph.reachability_scope().unwrap();
        for domain in 0..scope.domain_count() as u32 {
            let members = scope.domain(domain).unwrap();
            for &source in members.iter().filter(|&&m| !cut.is_vertex_failed(m)) {
                let mut seen = BTreeSet::from([source]);
                let mut todo = vec![source];
                while let Some(at) = todo.pop() {
                    for &(next, edge) in &self.arcs[at as usize] {
                        if !cut.is_edge_failed(edge)
                            && !cut.is_vertex_failed(next)
                            && seen.insert(next)
                        {
                            todo.push(next);
                        }
                    }
                }
                for &peer in members
                    .iter()
                    .filter(|&&p| p != source && seen.contains(&p))
                {
                    pairs.insert((source.min(peer), source.max(peer)));
                }
            }
        }
        pairs
    }

    /// The flat command supplies the physical counts and names. Require one
    /// independently calculated forwarding count for each requested failure section.
    pub fn report(&self, flat: super::Ran, cuts: &[FailureSet]) -> super::Ran {
        let text = flat?;
        let mut counts = cuts.iter().map(|cut| {
            let after = self.pairs(cut);
            let mut removed = 0;
            let mut surviving = 0;
            for &(a, b) in self.before.difference(&after) {
                if cut.is_vertex_failed(a) || cut.is_vertex_failed(b) {
                    removed += 1;
                } else {
                    surviving += 1;
                }
            }
            (surviving, removed)
        });
        let mut incident = None;
        let mut lines = Vec::new();
        for line in text.lines() {
            if let Some((label, _)) = line
                .split_once(" (routing: any): ")
                .filter(|(l, _)| *l == "  Lost required in-domain pairs")
            {
                let (lost, removed) = counts.next().expect("unexpected failed unit");
                incident = Some(removed);
                lines.push(format!("{label} (routing: any): {lost}"));
            } else if let Some(rest) =
                line.strip_prefix("  Required pairs lost with the failed vertex: ")
            {
                let (_, explanation) = rest.split_once(' ').unwrap();
                lines.push(format!(
                    "  Required pairs lost with the failed vertex: {} {explanation}",
                    incident.take().unwrap()
                ));
            } else {
                lines.push(line.to_owned());
            }
        }
        assert!(counts.next().is_none(), "missing failure section in {text}");
        Ok(lines.join("\n"))
    }
}
