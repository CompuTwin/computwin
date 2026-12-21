//! Failure witnesses for an inferred network of directly matched NICs in one owning term.

use super::{cable_types, nic_vocabulary, BuildCx, LocalCell};
use crate::build::{routes, wiring::WireSource};
use anyhow::{Context, Result};
use fabric_analysis::check_summary as cs;
use fabric_graph::VertexId;
use fabric_model::{
    normalized::{absolutize_str, Model, Table},
    PortDef,
};
use fabric_verilog::specification::ComponentKind;
use std::collections::{BTreeSet, HashMap};

/// Confirm that the uncabled NICs of an internally modeled design are
/// one-vertex components. Use partition adjacency, which includes authored
/// logical links, so a NIC touching another vertex cannot enter this proof.
pub(super) fn isolated_nics(cx: &BuildCx<'_>, model: &Model, nics: u128) -> Result<bool> {
    use crate::term_graph::{folds, network};

    if model.rows.keys().any(|row| row.table == Table::Cables) {
        return Ok(false);
    }
    let (physical, partition) = folds::physical_rows_and_partition_rows(cx, model)?;
    let mut rows = partition.unwrap_or(physical);
    network::mark_inferred_nics(&mut rows);
    let graph = crate::term_graph::local_graph::LocalGraphs::from_owned_rows(
        rows,
        i64::from(model.root.0),
    )?;
    Ok(are_singleton_nic_components(
        &graph.physical_components(),
        nics,
    ))
}

fn are_singleton_nic_components(
    summary: &crate::term_graph::connectivity::Summary,
    nics: u128,
) -> bool {
    use crate::term_graph::connectivity::{KIND_ENDPOINT, KIND_VERTEX};

    summary.closed_counts.get(&(KIND_ENDPOINT, 0)) == Some(&nics)
        && summary.closed_by_counts.keys().all(|counts| {
            counts.get(&(KIND_ENDPOINT, 0)).is_none_or(|&endpoints| {
                endpoints == 1 && counts.get(&(KIND_VERTEX, 0)) == Some(&1)
            })
        })
}

/// Independently ordered report evidence for direct paired NICs and unused NICs.
pub struct DisconnectedDirectNics {
    pub full_mesh: cs::ReachabilitySummary,
    pub fabric_only: cs::ReachabilitySummary,
    pub partitions: cs::PartitionSummary,
    pub attached: u128,
    pub unattached: u128,
    pub nic_coverage_failure: Option<String>,
}

/// The caller has proved the scope was inferred. Require ordinary NICs, directly
/// cabled into disjoint pairs, with no internal links or forwarding owners.
pub fn disconnected_direct_nics(model: &Model) -> Result<Option<DisconnectedDirectNics>> {
    let source = routes::ModelSource::new(model, model);
    let mut region = model.root;
    let mut prefix = String::new();
    let mut placement = Vec::new();
    while let [child] = model.cells_of(region) {
        if source.kind(region)?.is_some() || source.kind(child.child)?.is_some() {
            break;
        }
        prefix = super::join(&prefix, &child.name);
        placement.push(LocalCell(0));
        region = child.child;
    }
    if !model.variant_contexts.is_empty()
        || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
        || model.rows.keys().any(|row| match row.table {
            Table::CableTypes | Table::Faces | Table::Nets => false,
            // These describe the provenance and completeness of hardware facts.
            // The direct-link proof below checks the actual ports and wiring.
            Table::ComponentStandIns | Table::ComponentOmissions => false,
            Table::GraphHierarchy => row.term != model.root && row.term != region,
            Table::Cables | Table::Computes | Table::DeviceHardwareFacts => row.term != region,
            _ => true,
        })
        || source.kind(region)?.is_some()
    {
        return Ok(None);
    }
    let types = cable_types(model)?;
    let mut owners = HashMap::new();
    let mut cables = Vec::new();
    for (index, cell) in model.cells_of(region).iter().enumerate() {
        if !model.cells_of(cell.child).is_empty() {
            return Ok(None);
        }
        match source.kind(cell.child)? {
            Some(ComponentKind::Computer) => {
                owners.insert(super::join(&prefix, &cell.name), index);
            }
            Some(ComponentKind::Cable)
                if types.get(&cell.child).is_some_and(|t| t.harness.is_none()) =>
            {
                cables.push((LocalCell(u32::try_from(index)?), &cell.name));
            }
            _ => return Ok(None),
        }
    }
    if cables.len() < 2 || cables.len() as u128 > super::MAX_COMPONENTS {
        return Ok(None);
    }

    let mut ordered = Vec::new();
    for (_, row) in model.rows_of(region, Table::Computes) {
        let owner = row["path"]
            .as_str()
            .context("a Computes row names its device")?;
        let Some(owner_order) = owners.remove(&absolutize_str(owner, &prefix)) else {
            return Ok(None);
        };
        if row["num_nvlink_ports"].as_u64().unwrap_or(0) != 0 {
            return Ok(None);
        }
        let ports: Vec<PortDef> = serde_json::from_value(row["ports"].clone())?;
        if Some(ports.len() as u64) != row["num_nics"].as_u64() {
            return Ok(None);
        }
        for port in ports {
            if !port
                .path
                .rsplit_once('/')
                .is_some_and(|(device, _)| device == owner)
            {
                return Ok(None);
            }
            ordered.push((
                (owner_order, port.index),
                absolutize_str(&port.path, &prefix),
            ));
        }
    }
    if !owners.is_empty()
        || ordered.len() / 2 < cables.len()
        || (ordered.len() - cables.len()) as u128 > super::MAX_COMPONENTS
    {
        return Ok(None);
    }
    // Without any switches or forwarding parts, GraphIR visits the owning term's cells
    // in source order, then the NICs of each compute in its configured order.
    ordered.sort_unstable_by(|(left, _), (right, _)| left.cmp(right));
    if ordered.windows(2).any(|pair| pair[0].0 == pair[1].0) {
        return Ok(None);
    }
    let paths: Vec<_> = ordered.into_iter().map(|(_, path)| path).collect();
    let index: HashMap<_, _> = paths
        .iter()
        .enumerate()
        .map(|(i, path)| (path.as_str(), i))
        .collect();
    if index.len() != paths.len() {
        return Ok(None);
    }
    let panels = BTreeSet::new();
    let pairs = cables.len();
    let mut partners = vec![None; paths.len()];
    for (cell, name) in cables {
        let name = super::join(&prefix, name);
        placement.push(cell);
        let routes = routes::placed_cable_routes(&source, &placement, &name, &panels)?;
        placement.pop();
        let [route] = routes.connections.as_slice() else {
            return Ok(None);
        };
        if route.positions == 0
            || !routes.terminal_ends.is_empty()
            || !matches!(route.segment_cable_ids.as_slice(), [segment] if segment == &name)
        {
            return Ok(None);
        }
        let (Some(&left), Some(&right)) = (
            index.get(route.src_path.as_str()),
            index.get(route.dst_path.as_str()),
        ) else {
            return Ok(None);
        };
        if left == right || partners[left].is_some() || partners[right].is_some() {
            return Ok(None);
        }
        partners[left] = Some(right);
        partners[right] = Some(left);
    }
    Ok(Some(summarize(&paths, &partners, pairs, paths.len())?))
}

pub(super) fn summarize(
    paths: &[String],
    partners: &[Option<usize>],
    pairs: usize,
    total_paths: usize,
) -> Result<DisconnectedDirectNics> {
    let attached = 2 * pairs;
    let unattached = total_paths - attached;
    let global = unattached == 0;
    let domains = 1 + unattached;
    let vocabulary = nic_vocabulary();
    let component = |indices: &[usize]| cs::CutComponent {
        devices: Vec::new(),
        member_count: indices.len(),
        member_sample: indices.iter().map(|&index| paths[index].clone()).collect(),
    };
    // Component ties are ordered by the first emitted vertex. The partition
    // adds the isolated NICs after the pairs, in that same vertex order.
    let mut cut = cs::CutSummary {
        total: pairs,
        listed: partners
            .iter()
            .copied()
            .enumerate()
            .filter_map(|(first, peer)| peer.filter(|&peer| first < peer).map(|peer| [first, peer]))
            .take(cs::CUT_COMPONENTS)
            .map(|indices| component(&indices))
            .collect(),
        devices_word: vocabulary.devices,
        members_word: vocabulary.members.clone(),
    };
    let first = partners
        .iter()
        .position(Option::is_some)
        .context("no direct pair")?;
    let nics = attached as u128;
    let full_mesh = cs::ReachabilitySummary {
        row: cs::ReachabilityRow::FullMesh,
        outcome: cs::ReachabilityOutcome::FullMeshUnreachable(cs::FullMeshUnreachable {
            origin: cs::SummaryOrigin::Inferred,
            global,
            domain_count: domains,
            unreachable_count: u64::try_from(nics * (nics - 1) / 2 - pairs as u128)?,
            affected_compute_vertices: u64::try_from(nics)?,
            total_compute: total_paths,
            failing_members: vec![vocabulary.members],
            sample: (first + 1..paths.len())
                .filter(|&peer| partners[peer].is_some() && Some(peer) != partners[first])
                .take(cs::REACHABILITY_SAMPLE_WITNESSES)
                .map(|peer| cs::FullMeshWitness {
                    domain: 0,
                    source_path: Some(paths[first].clone()),
                    unreachable_path: Some(paths[peer].clone()),
                })
                .collect(),
            cut: Some(cut.clone()),
        }),
    };
    let witnesses: Vec<_> = partners
        .iter()
        .copied()
        .enumerate()
        .filter(|(_, peer)| peer.is_some())
        .flat_map(|(left, partner)| {
            (left + 1..paths.len())
                .filter(move |&right| partners[right].is_some() && Some(right) != partner)
                .map(move |right| (left, right))
        })
        .take(cs::REACHABILITY_SAMPLE_WITNESSES)
        .map(|(left, right)| cs::FabricOnlyWitness {
            domain: 0,
            source: Some(VertexId::from_path(&paths[left]).to_string()),
            unreachable: Some(VertexId::from_path(&paths[right]).to_string()),
            source_path: Some(paths[left].clone()),
            unreachable_path: Some(paths[right].clone()),
        })
        .collect();
    let fabric_only = cs::ReachabilitySummary {
        row: cs::ReachabilityRow::FabricOnly,
        outcome: cs::ReachabilityOutcome::FabricOnlyUnreachable(cs::FabricOnlyUnreachable {
            origin: cs::SummaryOrigin::Inferred,
            global,
            pairs_found: witnesses.len(),
            witnesses,
            cut: None,
        }),
    };
    cut.total += unattached;
    cut.listed.extend(
        partners
            .iter()
            .enumerate()
            .filter(|(_, peer)| peer.is_none())
            .take(cs::CUT_COMPONENTS - cut.listed.len())
            .map(|(index, _)| component(&[index])),
    );
    let mut sizes = vec![2; pairs];
    sizes.resize(pairs + unattached, 1);
    let partitions = cs::PartitionSummary::Mismatch {
        global,
        num_components: sizes.len(),
        component_sizes: sizes,
        declared_domains: domains,
        origin: cs::SummaryOrigin::Inferred,
        components_without_endpoints_or_switches: 0,
        cut: Some(cut),
    };
    let nic_coverage_failure = (unattached != 0).then(|| {
        use fabric_model::check_words::{nics_not_connected, NIC_NAMES_LISTED};
        let sample = partners
            .iter()
            .zip(paths)
            .filter(|(peer, _)| peer.is_none())
            .take(NIC_NAMES_LISTED)
            .map(|(_, path)| path.as_str())
            .collect::<Vec<_>>();
        nics_not_connected(unattached, &sample)
    });
    Ok(DisconnectedDirectNics {
        full_mesh,
        fabric_only,
        partitions,
        attached: nics,
        unattached: unattached as u128,
        nic_coverage_failure,
    })
}

#[cfg(test)]
mod tests {
    use super::are_singleton_nic_components;
    use crate::term_graph::{
        local_graph::{LocalGraphs, TermRows, VClass, VertexRow},
        network::mark_inferred_nics,
    };

    #[test]
    fn an_internal_path_between_inferred_nics_is_not_an_island_proof() {
        let mut rows = vec![TermRows {
            id: 1,
            vertices: (0..3)
                .map(|idx| VertexRow {
                    idx,
                    pin: Some(idx),
                    class: if idx == 1 {
                        VClass::Blocked
                    } else {
                        VClass::Endpoint
                    },
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }];
        mark_inferred_nics(&mut rows);
        let summarize = |rows: &[TermRows]| {
            LocalGraphs::from_rows(rows, 1)
                .unwrap()
                .physical_components()
        };
        assert!(are_singleton_nic_components(&summarize(&rows), 2));
        assert!(!are_singleton_nic_components(&summarize(&rows), 1));
        rows[0].forwarding.push((0, 1));
        assert!(!are_singleton_nic_components(&summarize(&rows), 2));
        rows[0].forwarding.push((1, 2));
        assert!(!are_singleton_nic_components(&summarize(&rows), 2));
    }
}
