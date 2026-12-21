//! Preserve the physical connected components without exporting every NIC to the root.
use super::*;
use crate::build::paths::LocatedPairs;
use crate::term_graph::local_graph::DomainRow;

#[derive(Default)]
pub(super) struct PartitionRows {
    edges: BTreeMap<TermKey, Vec<ChainRow>>,
    domains: Vec<DomainRow>,
}

impl PartitionRows {
    pub(super) fn add(
        &mut self,
        model: &Model,
        located: &LocatedPairs,
        fabric: TermKey,
        attachment: TermKey,
        switches: &BTreeMap<TermKey, BTreeSet<u32>>,
        anchors: &BTreeMap<Pinned, Pinned>,
        members: BTreeMap<u32, (u32, u128)>,
    ) -> bool {
        let switch = |owner, site| {
            let (path, term) = located.device_at(model, owner, site)?;
            let pin = *switches.get(&term)?.first()?;
            Some(End { path, pin })
        };
        let mut link = |owner, a, b| {
            let rows = self.edges.entry(owner).or_default();
            rows.push(ChainRow {
                link: rows.len() as u64,
                a,
                b,
                ..Default::default()
            });
        };
        let end = |p: &Pinned| End {
            path: p.chain.iter().map(|c| c.0).collect(),
            pin: p.pin.0,
        };
        for (nic, peer) in anchors {
            link(attachment, end(nic), end(peer));
        }
        // Vertices within each verified switch component can be joined by a tree
        // for component queries. Each placed definition keeps its own tree.
        for (a, b) in located.connected_pairs() {
            let (Some(a), Some(b)) = (switch(fabric, a), switch(fabric, b)) else {
                return false;
            };
            link(fabric, a, b);
        }
        for (domain, (site, weight)) in members {
            let (Some(position), Ok(weight)) = (switch(model.root, site), u64::try_from(weight))
            else {
                return false;
            };
            self.domains.push(DomainRow {
                first: position.path.clone(),
                last: position.path,
                pin: position.pin,
                pin_last: position.pin,
                domain,
                class: domain,
                kind: KIND_ENDPOINT,
                weight,
                protocol: String::new(),
            });
        }
        true
    }

    pub(super) fn graph(mut self, mut rows: Vec<TermRows>, root: TermKey) -> Result<LocalGraphs> {
        for row in &mut rows {
            let term = TermKey(u32::try_from(row.id)?);
            anyhow::ensure!(
                !row.has_any_chains(),
                "device graph already has external cables"
            );
            row.chains = self.edges.remove(&term).unwrap_or_default();
            row.domains = if term == root {
                std::mem::take(&mut self.domains)
            } else {
                Vec::new()
            };
        }
        anyhow::ensure!(
            self.edges.is_empty() && self.domains.is_empty(),
            "unknown physical component scope"
        );
        LocalGraphs::from_owned_rows(rows, i64::from(root.0))
    }
}
