//! Ordinary two-port crossbars left outside the cabled fabric.
use super::{terms_inside, topology_owners, Island, UnitIslands};
use crate::build::{
    constraints::Whole,
    flat_order::FlatVertexKey,
    graph_fabric::FabricComponents,
    hop_runs::{decode_site, Sites},
    paths::placements,
    wiring::{render_chain, WireSource},
    BuildCx, LocalCell,
};
use anyhow::{ensure, Result};
use fabric_model::normalized::{Model, Table, TermKey};
use fabric_verilog::specification::ComponentKind;
use std::collections::BTreeMap;

pub(in crate::build) fn idle_two_port_switches(
    cx: &BuildCx<'_>,
    model: &Model,
    fabric: &FabricComponents,
) -> Result<Vec<UnitIslands>> {
    // The fabric has proved the complete cabled lane census. Topology
    // owners already census their islands. Other logical incidence needs
    // its own disconnection proof.
    if fabric.unsupported.is_some()
        || model.present.contains(&Table::TopoLogicalLinks)
        || model.present.contains(&Table::PowerParts)
        || !model.variant_contexts.is_empty()
    {
        return Ok(Vec::new());
    }
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let ids = cx.ids();
    let counts = placements(cx);
    let mut types = BTreeMap::<TermKey, Vec<u32>>::new();
    for term in ids.keys() {
        if counts[term.0 as usize] != 0
            && order.device(term).is_some_and(|device| {
                device.ports == 2
                    && !device.nvswitch
                    && device.has_crossbar(false, device.composite)
            })
            && cx.kind(term)? == Some(ComponentKind::Switch)
            && ids.block(term).cells.is_empty()
        {
            types.insert(term, Vec::new());
        }
    }
    if types.is_empty() {
        return Ok(Vec::new());
    }
    let owners = topology_owners(model);
    let inside = terms_inside(cx, &owners);
    types.retain(|term, _| !owners.contains(term) && !inside.contains(term));
    if types.is_empty() {
        return Ok(Vec::new());
    }
    let root = ids.root();
    // The site hierarchy stops at devices. A nested inventory outside
    // that hierarchy cannot contribute an idle site by subtraction.
    let mut site_counts = vec![0u128; ids.len()];
    site_counts[root.0 as usize] = 1;
    for level in ids.levels().iter().rev() {
        for &term in level {
            let at = site_counts[term.0 as usize];
            if at == 0 || cx.kind(term)?.is_some_and(|kind| kind.is_device()) {
                continue;
            }
            for index in 0..ids.block(term).cells.len() {
                let child = ids.child(term, LocalCell(index as u32));
                site_counts[child.0 as usize] += at;
            }
        }
    }
    types.retain(|term, _| site_counts[term.0 as usize] == counts[term.0 as usize]);
    if types.is_empty() {
        return Ok(Vec::new());
    }
    for &site in fabric.components.iter().flat_map(|part| &part.hub_sites) {
        let (chain, local) = decode_site(cx, root, u64::from(site))?;
        let term = chain
            .last()
            .map_or(root, |&(parent, cell)| ids.child(parent, cell));
        if let Some(active) = types.get_mut(&term) {
            if local != 0 {
                return Ok(Vec::new());
            }
            active.push(site);
        }
    }
    let mut islands = Vec::new();
    for (term, mut active) in types {
        active.sort_unstable();
        active.dedup();
        let Some(idle) = counts[term.0 as usize].checked_sub(active.len() as u128) else {
            return Ok(Vec::new());
        };
        if idle != 0 {
            islands.push(UnitIslands {
                term,
                context: None,
                at: String::new(),
                placements: idle,
                non_device_vertices: 0,
                islands: vec![Island {
                    vertices: 3,
                    terminals: 2,
                    forwarding: 2,
                    internal_links: 0,
                    switching: true,
                    switch_nodes: vec![String::new()],
                    bridges: Vec::new(),
                }],
                exposed: None,
                active_two_port_sites: Some(active),
            });
        }
    }
    Ok(islands)
}

/// The missing sites of a single type, in the same order as Sites. The
/// number of covered sites under a cell lets the sample skip its subtree.
pub(super) fn idle_paths(
    cx: &BuildCx<'_>,
    target: TermKey,
    active: &[u32],
    limit: usize,
) -> Result<Vec<String>> {
    let ids = cx.ids();
    let mut counts = vec![0u128; ids.len()];
    for level in ids.levels() {
        for &term in level {
            counts[term.0 as usize] = if term == target {
                1
            } else {
                cx.get::<Sites>(term)?
                    .order
                    .iter()
                    .map(|&(_, cell)| counts[ids.child(term, LocalCell(cell)).0 as usize])
                    .sum()
            };
        }
    }
    struct Sample<'a, 'b> {
        cx: &'a BuildCx<'b>,
        target: TermKey,
        counts: &'a [u128],
        limit: usize,
        paths: Vec<String>,
        chain: Vec<LocalCell>,
    }
    impl Sample<'_, '_> {
        fn visit(&mut self, term: TermKey, start: u64, active: &[u32]) -> Result<()> {
            if self.paths.len() == self.limit
                || self.counts[term.0 as usize] == active.len() as u128
            {
                return Ok(());
            }
            if term == self.target {
                ensure!(active.is_empty(), "an idle switch site is already active");
                self.paths
                    .push(render_chain(self.cx, self.cx.ids().root(), &self.chain));
                return Ok(());
            }
            let sites = self.cx.get::<Sites>(term)?;
            for (at, &(first, cell)) in sites.order.iter().enumerate() {
                let next = sites
                    .order
                    .get(at + 1)
                    .map_or(sites.count, |&(next, _)| next);
                let active_lo = active.partition_point(|&site| u64::from(site) < start + first);
                let active_hi = active.partition_point(|&site| u64::from(site) < start + next);
                let cell = LocalCell(cell);
                self.chain.push(cell);
                self.visit(
                    self.cx.ids().child(term, cell),
                    start + first,
                    &active[active_lo..active_hi],
                )?;
                self.chain.pop();
                if self.paths.len() == self.limit {
                    break;
                }
            }
            Ok(())
        }
    }
    let mut sample = Sample {
        cx,
        target,
        counts: &counts,
        limit,
        paths: Vec::new(),
        chain: Vec::new(),
    };
    sample.visit(ids.root(), 0, active)?;
    Ok(sample.paths)
}
