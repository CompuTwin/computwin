use super::{Builder, Pin, Reporter};
use crate::{
    build::{
        composite_steps::{composite_steps, internal_step, INTERNAL_GAP},
        flat_order::{local_internal_graph, VertexKey},
        hop_runs::Composite,
        internal::TermPhysicalTopology,
    },
    verilog_latency::{
        paths::{Wire, WireKind},
        Figure, Gap,
    },
};
use anyhow::{ensure, Context, Result};
use fabric_model::{internal_graph::InternalGraph, normalized::TermKey};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(super) struct LocalComposite {
    owner: String,
    term: TermKey,
    topology: Arc<Composite>,
    graph: InternalGraph,
    parts: BTreeMap<String, TermKey>,
    spokes: BTreeMap<(String, String), Pin>,
    idle_export_edges: Vec<usize>,
}

impl LocalComposite {
    pub(super) fn new(
        rep: &Reporter<'_, '_, '_>,
        owner: String,
        term: TermKey,
        topology: Arc<Composite>,
    ) -> Result<Self> {
        let cx = rep.cx;
        let universe = cx.get::<TermPhysicalTopology>(term)?;
        let own = universe
            .as_ref()
            .as_ref()
            .context("a composite owns no physical graph")?;
        let instance = own.located(&owner)?;
        ensure!(
            instance.owner_path == owner,
            "the composite graph has a different owner"
        );
        let graph = local_internal_graph(cx, &rep.order, &owner, &instance)?;
        let steps = composite_steps(cx, term)?.context("a composite has no chip/link layout")?;

        let mut links = BTreeSet::new();
        let mut spokes = BTreeMap::new();
        let mut vertices = BTreeSet::new();
        let mut parts = BTreeMap::new();
        let mut idle = BTreeSet::new();
        for (site, chip) in steps.chips.iter().enumerate() {
            let name = format!("{owner}/{chip}");
            parts.insert(name.clone(), steps.chip_terms[site]);
            let net = format!("{name}#net");
            vertices.insert(net.clone());
            for port in &steps.ports[site] {
                let name = format!("{owner}/{port}");
                let pin = rep.pinned(&name)?;
                if crate::build::wiring::lane_path(cx, &pin)?.is_none() {
                    let leaf = crate::build::wiring::canonical(cx, rep.root, &pin)?;
                    ensure!(
                        crate::build::wiring::net_ends(cx, rep.root, &pin)?
                            .is_none_or(|ends| ends.iter().all(|end| end.leaf == leaf)),
                        "a composite export has a peer without a complete cable route"
                    );
                    idle.insert(name.clone());
                }
                links.insert(pair(name, net.clone()));
            }
        }
        for link in &steps.links {
            let owner_path = format!("{owner}/{}", link.link);
            parts.insert(owner_path.clone(), link.link_ends[0].0);
            let net = format!("{owner_path}#net");
            vertices.insert(net.clone());
            for end in 0..2 {
                let chip = format!("{owner}/{}", link.chips[end]);
                let chip_port = format!("{chip}/{}", link.chip_ports[end]);
                let link_port = format!("{owner_path}/{}", link.ports[end]);
                vertices.extend([chip_port.clone(), link_port.clone()]);
                links.insert(pair(link_port.clone(), chip_port.clone()));
                for (port, net, pin) in [
                    (chip_port, format!("{chip}#net"), link.chip_ends[end]),
                    (link_port, net.clone(), link.link_ends[end]),
                ] {
                    ensure!(
                        spokes.insert((port, net), pin).is_none(),
                        "a composite forwarding port occurs twice"
                    );
                }
            }
        }

        let actual_vertices = graph
            .vertices
            .iter()
            .map(|v| &v.path)
            .collect::<BTreeSet<_>>();
        let actual_links = graph
            .links
            .iter()
            .map(|edge| pair(edge.a.clone(), edge.b.clone()))
            .collect::<BTreeSet<_>>();
        let actual_spokes = graph
            .spokes
            .iter()
            .map(|edge| (edge.a.clone(), edge.b.clone()))
            .collect::<BTreeSet<_>>();
        ensure!(
            actual_vertices.len() == graph.vertices.len()
                && actual_vertices.into_iter().eq(vertices.iter())
                && actual_links.len() == graph.links.len()
                && actual_links == links
                && actual_spokes.len() == graph.spokes.len()
                && actual_spokes.iter().eq(spokes.keys()),
            "the held composite paths do not cover its complete physical graph"
        );
        // A port with only its chip link is a leaf. It cannot be on a path between
        // the held groups, but its actual link contributes a reachable figure gap.
        let idle_export_edges = graph
            .links
            .iter()
            .enumerate()
            .filter_map(|(index, edge)| {
                (idle.contains(&edge.a) || idle.contains(&edge.b)).then_some(index)
            })
            .collect();
        Ok(Self {
            owner,
            term,
            topology,
            graph,
            parts,
            spokes,
            idle_export_edges,
        })
    }

    pub(super) fn idle_export_gaps(&self) -> impl Iterator<Item = &str> {
        self.idle_export_edges
            .iter()
            .map(|&local| self.graph.links[local].a.as_str())
    }

    pub(super) fn counts(&self) -> (usize, usize) {
        (self.topology.chips.len(), self.topology.links.len())
    }

    pub(super) fn chip_name(&self, site: u64) -> Result<String> {
        let chip = self
            .topology
            .chips
            .get(usize::try_from(site)?)
            .context("no forwarding chip at the site")?;
        Ok(format!("{}/{chip}#net", self.owner))
    }

    pub(super) fn port_site(&self, port: &str) -> Result<u32> {
        self.topology
            .port_site
            .get(port)
            .copied()
            .with_context(|| format!("{port} belongs to no held chip"))
    }

    /// Number of this owner's actual chip links in one held pair, whose six
    /// edges were each checked at construction.
    pub(super) fn links_between(&self, lo: u32, hi: u32) -> usize {
        self.topology
            .links
            .iter()
            .filter(|&&(a, b)| (a, b) == (lo, hi))
            .count()
    }

    pub(super) fn append(&self, builder: &mut Builder<'_, '_, '_, '_>) -> Result<()> {
        for (local, vertex) in self.graph.vertices.iter().enumerate() {
            let term = *self
                .parts
                .get(&vertex.parent_path)
                .context("a composite vertex has no held part")?;
            let key = self.key(local);
            ensure!(
                builder
                    .index
                    .insert(vertex.path.clone(), builder.vertices.len())
                    .is_none(),
                "a composite vertex was emitted twice"
            );
            builder
                .vertices
                .push((key, vertex.path.clone(), builder.spec(term)));
        }
        let internal = Arc::new(Figure {
            gaps: vec![Gap {
                component: INTERNAL_GAP.0.to_owned(),
                term: INTERNAL_GAP.1,
            }],
            steps: vec![internal_step()],
            ..Default::default()
        });
        for (local, edge) in self.graph.links.iter().enumerate() {
            let a = builder.vertex(&edge.a, self.term)?;
            let b = builder.vertex(&edge.b, self.term)?;
            builder.wires.push(Wire {
                a,
                b,
                order: (2, Some(self.key(local)), 0, 0),
                figure: Arc::clone(&internal),
                kind: WireKind::InternalLink,
            });
        }
        for (local, edge) in self.graph.spokes.iter().enumerate() {
            let a = builder.index[&edge.a];
            let b = builder.index[&edge.b];
            let pin = self.spokes[&(edge.a.clone(), edge.b.clone())];
            // An internal spoke's forwarding figure uses its own terminal mode.
            // The independent graph does not select one from a cable configuration.
            builder.wires.push(Wire {
                a,
                b,
                order: (3, Some(self.key(local)), 0, 0),
                figure: builder.rep.forwarding.figure(pin),
                kind: WireKind::Forwarding,
            });
        }
        Ok(())
    }

    fn key(&self, local: usize) -> VertexKey {
        VertexKey::Internal {
            owner: self.owner.clone(),
            local: local as u32,
        }
    }
}

fn pair(a: String, b: String) -> (String, String) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}
