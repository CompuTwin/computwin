use super::{switch_backbone, switch_domains, DevicePorts, LocalGraphs, PortNode, Summary, VClass};
use anyhow::Result;
use std::collections::BTreeMap;

/// Histogram of (domain population, reachable peer count) for NICs attached
/// to a ranked backbone. The physical partition must assign one complete
/// declared domain to each backbone component. Local NIC fanout then gives
/// each attachment switch its weight without listing domain members.
pub fn valley_peer_groups(
    stored: &crate::model_store::StoredModel,
    graph: &LocalGraphs,
    partitions: &Summary,
) -> Result<Option<BTreeMap<(u64, u64), u64>>> {
    use crate::term_graph::local_graph::{rows_from_model, separated_saved_packet_incidence};

    if !separated_saved_packet_incidence(stored, graph)? {
        return Ok(None);
    }
    let rows = rows_from_model(&stored.model, &stored.graph)?;
    for row in &rows {
        if !row.scoped_forwarding.is_empty()
            || !row.internal_edges.is_empty()
            || !row.vertex_aliases.is_empty()
        {
            return Ok(None);
        }
        let ports = DevicePorts::of(row);
        let plain = row
            .vertices
            .iter()
            .filter(|v| v.node == PortNode::Plain && v.class != VClass::Blocked)
            .count();
        let spokes = row
            .forwarding_runs
            .iter()
            .try_fold(row.forwarding.len() as u64, |n, run| {
                n.checked_add(run.count.checked_mul(run.outer)?)
            });
        if !ports.nics.is_empty() {
            if plain != ports.nics.len() || spokes != Some(0) {
                return Ok(None);
            }
        } else if plain != 0
            && (ports.rank.is_none()
                || ports.direct.len() + 1 != row.vertices.len()
                || spokes != Some(ports.direct.len() as u64))
        {
            return Ok(None);
        }
    }
    // A shared port can join other cables before reaching the ranked bar.
    if crate::term_graph::network::distinct_cable_ports(graph).is_none() {
        return Ok(None);
    }
    let Some(backbone) =
        switch_backbone(
            &stored.model,
            &rows,
            partitions,
            true,
            |_, _, _, _| Some(()),
        )?
    else {
        return Ok(None);
    };
    let mut fanouts = BTreeMap::new();
    for anchor in backbone.cover.nics.values() {
        *fanouts.entry(anchor).or_insert(0u64) += 1;
    }
    let Some(&fanout) = fanouts.values().next() else {
        return Ok(None);
    };
    if fanouts.values().any(|&n| n != fanout) {
        return Ok(None);
    }
    let Some(copies) = backbone
        .cover
        .attachment_term
        .and_then(|term| stored.model.placement_counts.get(&term))
    else {
        return Ok(None);
    };
    let anchors: usize = backbone.components.values().map(Vec::len).sum();
    if (fanouts.len() as u128).checked_mul(*copies) != Some(anchors as u128) {
        return Ok(None);
    }
    let neighbors: Vec<Vec<_>> = backbone
        .cover
        .switches
        .iter()
        .map(|hub| hub.neighbors.iter().map(|&n| n as usize).collect())
        .collect();
    let mut ranks = vec![0; neighbors.len()];
    for (i, hub) in backbone.cover.switches.iter().enumerate() {
        if !hub.neighbors.is_empty() {
            let Some(rank) = hub.kind.and_then(|kind| backbone.ports.get(&kind)?.rank) else {
                return Ok(None);
            };
            ranks[i] = rank;
        }
    }
    peer_groups(&neighbors, &ranks, backbone.components.values(), fanout)
}

fn peer_groups<'a>(
    neighbors: &[Vec<usize>],
    ranks: &[u8],
    components: impl Iterator<Item = &'a Vec<u32>>,
    fanout: u64,
) -> Result<Option<BTreeMap<(u64, u64), u64>>> {
    let mut groups = BTreeMap::new();
    for component in components {
        let size = u64::try_from(component.len())?
            .checked_mul(fanout)
            .ok_or_else(|| anyhow::anyhow!("switch domain population overflow"))?;
        for &anchor in component {
            let Some(field) =
                switch_domains::switch_distances(neighbors, Some(ranks), anchor as usize)
            else {
                return Ok(None);
            };
            let reached = component
                .iter()
                .filter(|&&target| field[target as usize] != [u32::MAX; 2])
                .count() as u64;
            let peers = reached * fanout - 1;
            let population = groups.entry((size, peers)).or_insert(0u64);
            *population = population
                .checked_add(fanout)
                .ok_or_else(|| anyhow::anyhow!("ranked peer population overflow"))?;
        }
    }
    Ok(Some(groups))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weighted_valley_census_counts_nontransitive_peer_sets() {
        // Three leaves in a line linked by two spines. A to C would need
        // to ascend again after reaching the center leaf.
        let links = vec![vec![3], vec![3, 4], vec![4], vec![0, 1], vec![1, 2]];
        let anchors = vec![0, 1, 2];
        let census = |ranks: &[u8]| {
            peer_groups(&links, ranks, std::iter::once(&anchors), 10)
                .unwrap()
                .unwrap()
        };
        assert_eq!(
            census(&[0, 0, 0, 1, 1]),
            BTreeMap::from([((30, 19), 20), ((30, 29), 10)])
        );
        assert_eq!(census(&[0, 1, 0, 1, 1]), BTreeMap::from([((30, 29), 30)]));
    }
}
