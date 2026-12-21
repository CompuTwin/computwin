//! Report proof for packet fabrics with realized optical links.
use anyhow::{Context, Result};
use fabric_analysis::check_summary as cs;
use fabric_engine::{
    build::{
        domains::{domain_summaries, inspect_domain, stored_domain_member_kinds, DomainListing},
        routes::{CableRow, CableTypeRow},
    },
    model_store::StoredModel,
    term_graph::{
        connected_inferred_saved_nics, connected_saved_nics,
        connectivity::{Summary, KIND_ENDPOINT, KIND_VERTEX},
        local_graph::{
            rows_with_logical_incidence, LocalGraphs, PhysicalKind, PortNode, TermRows, VClass,
        },
        physical_cuts::{
            direct_bridge_facts, inferred_direct_bridge_facts, inferred_routed_bridge_analysis,
            summarize_bridge_facts, Cuts,
        },
    },
};
use fabric_model::{
    domain_words::{MemberKind, Vocabulary},
    normalized::{Model, Table, TermKey},
    CableMedium,
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn summaries(stored: &StoredModel) -> Result<Option<cs::DesignSummaries>> {
    if !super::unplaced_packet_fabric(stored, true)? {
        return Ok(None);
    }
    let model = &stored.model;
    if !model.rows.keys().any(|key| key.table == Table::Switches)
        || model.rows.iter().any(|(key, row)| {
            matches!(key.table, Table::Computes | Table::Switches)
                && (!row["location"].is_null() || !row["position_3d"].is_null())
        })
        || stored.graph.row_count("tg_internal_link") != 0
    {
        return Ok(None);
    }
    let Some((cables, first)) = cable_reach(stored)? else {
        return Ok(None);
    };
    let rows = rows_with_logical_incidence(model, &stored.graph)?;
    let root = i64::from(model.root.0);
    let graph = LocalGraphs::from_rows(&rows, root)?;
    let switches_only = !model.rows.keys().any(|key| key.table == Table::Computes);
    for (index, info) in graph.info.iter().enumerate() {
        let own = &info[..graph.own_vertices[index] as usize];
        for vertex in own {
            if vertex.node != PortNode::Plain
                || !matches!(
                    (vertex.physical_kind, vertex.class),
                    (PhysicalKind::Port, VClass::Endpoint)
                        | (
                            PhysicalKind::Port | PhysicalKind::Crossbar,
                            VClass::Switching
                        )
                )
                || (switches_only && vertex.class != VClass::Switching)
                || (vertex.class == VClass::Switching && vertex.tier.is_none())
            {
                return Ok(None);
            }
        }
    }
    let incidence = graph.inferred_nic_incidence();
    if incidence.unattached != 0 || (incidence.attached == 0 && !switches_only) {
        return Ok(None);
    }

    let devices = device_count(model)?;
    if switches_only {
        let crossbars = graph.ids.iter().try_fold(0u128, |total, (&term, &index)| {
            let term = TermKey(u32::try_from(term)?);
            let count = graph.info[index][..graph.own_vertices[index] as usize]
                .iter()
                .filter(|vertex| vertex.physical_kind == PhysicalKind::Crossbar)
                .count();
            let placed = copies(model, term)
                .checked_mul(count as u128)
                .context("switch forwarding population overflow")?;
            total
                .checked_add(placed)
                .context("switch forwarding population overflow")
        })?;
        if crossbars != devices {
            return Ok(None);
        }
    }
    let devices = usize::try_from(devices)?;
    let Some((scope, partitions, cuts)) =
        packet_scope(stored, rows, &graph, incidence.attached, devices)?
    else {
        return Ok(None);
    };
    if cuts.shared_segments != 0 || !graph.uniform_cabled_switch_degree()? {
        return Ok(None);
    }
    let nic = Vocabulary::of(&BTreeSet::from([MemberKind::Nic]));
    let Some(bridges) = summarize_bridge_facts(&cuts, |_| Some(nic.clone()))? else {
        return Ok(None);
    };
    Ok(Some(super::summaries(
        scope,
        partitions,
        devices,
        bridges,
        u64::try_from(cables.count)?,
        Some(first),
        u64::try_from(cables.unknown)?,
    )))
}

fn device_count(model: &Model) -> Result<u128> {
    model
        .rows
        .keys()
        .filter(|key| matches!(key.table, Table::Computes | Table::Switches))
        .try_fold(0u128, |total, key| {
            total.checked_add(copies(model, key.term))
        })
        .context("device population overflow")
}

/// Replay the global NIC contract from its physical components, usable
/// forwarding paths and exact saved route units. The caller verifies cable
/// geometry, connector invariants and switch degree against the same archive.
pub(super) fn inferred_optical_checks(
    stored: &StoredModel,
) -> Result<
    Option<(
        Vec<fabric_validate::CheckResult>,
        fabric_validate::CheckResult,
        LocalGraphs,
        Option<(u128, String)>,
    )>,
> {
    let model = &stored.model;
    if stored.graph.row_count("tg_domain") != 0
        || model.rows.iter().any(|(key, value)| {
            matches!(
                key.table,
                Table::DomainDecls | Table::TopoLogicalLinks | Table::TopoDeviceForwarding
            ) || (key.table == Table::CableTypes
                && (!value["harness"].is_null() || !value["binary_map"].is_null()))
        })
    {
        return Ok(None);
    }
    let rows = rows_with_logical_incidence(model, &stored.graph)?;
    let root = i64::from(model.root.0);
    let passive = model
        .rows
        .keys()
        .any(|key| matches!(key.table, Table::Panels | Table::PassiveMaps));
    let (graph, routed_cuts) = if passive {
        if !model.variant_contexts.is_empty() || !model.context_overrides.is_empty() {
            return Ok(None);
        }
        let Some((graph, cuts)) =
            inferred_routed_bridge_analysis(stored, rows.clone(), cs::BRIDGE_SAMPLE)?
        else {
            return Ok(None);
        };
        (graph, Some(cuts))
    } else {
        (LocalGraphs::from_rows(&rows, root)?, None)
    };
    let nics = graph.inferred_nic_incidence();
    if nics.attached == 0 {
        return Ok(None);
    }
    let mut nic_coverage_failure = None;
    let ([full, fabric], partitions) = if nics.unattached == 0 {
        let Some(scope) = inferred_packet_scope(
            stored,
            &rows,
            &graph,
            nics.attached,
            usize::try_from(device_count(model)?)?,
        )?
        else {
            return Ok(None);
        };
        scope
    } else {
        let Some(pairs) = fabric_engine::build::design_rows::disconnected_direct_nics(model)?
        else {
            return Ok(None);
        };
        if (pairs.attached, pairs.unattached) != (nics.attached, nics.unattached) {
            return Ok(None);
        }
        nic_coverage_failure = pairs
            .nic_coverage_failure
            .map(|message| (pairs.unattached, message));
        (
            [pairs.full_mesh.outcome, pairs.fabric_only.outcome],
            pairs.partitions,
        )
    };
    let cuts = match routed_cuts {
        Some(cuts) => Some(cuts),
        None => inferred_direct_bridge_facts(rows, root, cs::BRIDGE_SAMPLE)?,
    };
    let Some(cuts) = cuts else { return Ok(None) };
    if !passive && cuts.shared_segments != 0 {
        return Ok(None);
    }
    let nic = Vocabulary::of(&BTreeSet::from([MemberKind::Nic]));
    let Some(bridges) = summarize_bridge_facts(&cuts, |_| Some(nic.clone()))? else {
        return Ok(None);
    };
    use fabric_validate::graph::{word_no_bridges, word_no_partitions, word_reachability};
    let mut checks = Vec::from(
        [
            (cs::ReachabilityRow::FullMesh, full),
            (cs::ReachabilityRow::FabricOnly, fabric),
        ]
        .map(|(row, outcome)| word_reachability(&cs::ReachabilitySummary { row, outcome })),
    );
    checks.push(word_no_partitions(&partitions));
    Ok(Some((
        checks,
        word_no_bridges(&bridges),
        graph,
        nic_coverage_failure,
    )))
}

/// Derive reachability, partitions and physical cuts against the saved scope.
type PacketScope = ([cs::ReachabilityOutcome; 2], cs::PartitionSummary, Cuts);

fn inferred_packet_scope(
    stored: &StoredModel,
    rows: &[TermRows],
    graph: &LocalGraphs,
    attached: u128,
    devices: usize,
) -> Result<Option<([cs::ReachabilityOutcome; 2], cs::PartitionSummary)>> {
    let model = &stored.model;
    let components = graph.physical_components();
    let physical: Vec<_> = components
        .closed_by_counts
        .iter()
        .filter_map(|(weights, &copies)| {
            let vertices = weights.get(&(KIND_VERTEX, 0)).copied().unwrap_or(0);
            (vertices != 0).then_some((vertices, copies))
        })
        .collect();
    let partitions = match physical.as_slice() {
        [(vertices, 1)] => cs::PartitionSummary::Connected {
            num_components: 1,
            vertices: u64::try_from(*vertices)?,
            components_without_endpoints_or_switches: 0,
        },
        _ => match super::reachability::single_active_inferred_partition(stored, attached)? {
            Some(partition) => partition,
            None => return Ok(None),
        },
    };
    if attached == 0 {
        return Ok(Some((
            [
                cs::ReachabilityOutcome::NiclessConnected {
                    switch_devices: devices,
                },
                cs::ReachabilityOutcome::NoNicEndpoints,
            ],
            partitions,
        )));
    }
    let Some(network) = connected_inferred_saved_nics(model, rows.to_vec())? else {
        return Ok(None);
    };
    if !connected(&network, &BTreeMap::from([(0, (attached, 1))])) {
        return Ok(None);
    }
    let scope = super::reachable_pair(super::inferred_scope(usize::try_from(attached)?));
    Ok(Some((scope, partitions)))
}

fn packet_scope(
    stored: &StoredModel,
    rows: Vec<TermRows>,
    graph: &LocalGraphs,
    attached: u128,
    devices: usize,
) -> Result<Option<PacketScope>> {
    let model = &stored.model;
    if !model.rows.keys().any(|key| key.table == Table::DomainDecls) {
        if stored.graph.row_count("tg_domain") != 0 {
            return Ok(None);
        }
        let Some((scope, partitions)) =
            inferred_packet_scope(stored, &rows, graph, attached, devices)?
        else {
            return Ok(None);
        };
        let cuts = if attached == 0 {
            direct_bridge_facts(graph, cs::BRIDGE_SAMPLE)
        } else {
            inferred_direct_bridge_facts(rows, i64::from(model.root.0), cs::BRIDGE_SAMPLE)?
        };
        return Ok(cuts.map(|cuts| (scope, partitions, cuts)));
    }

    let Some((scope, partitions)) = declared_packet_scope(stored, &rows, graph, attached)? else {
        return Ok(None);
    };
    let Some(cuts) = direct_bridge_facts(graph, cs::BRIDGE_SAMPLE) else {
        return Ok(None);
    };
    Ok(Some((scope, partitions, cuts)))
}

pub(super) fn declared_packet_scope(
    stored: &StoredModel,
    rows: &[TermRows],
    graph: &LocalGraphs,
    attached: u128,
) -> Result<Option<([cs::ReachabilityOutcome; 2], cs::PartitionSummary)>> {
    let model = &stored.model;
    let components = graph.physical_components();
    let domains = domain_summaries(model, model)?;
    if domains.is_empty() {
        return Ok(None);
    }
    let kinds = stored_domain_member_kinds(stored)?;
    let nic = Some(BTreeSet::from([MemberKind::Nic]));
    let variant_placements = model
        .contexts
        .terms
        .iter()
        .any(|contexts| contexts.len() > 1);
    let mut expected = BTreeMap::new();
    let mut members = 0u128;
    let mut declared = 0usize;
    let mut alone = 0usize;
    for domain in domains {
        if domain.members == 0
            || kinds.get(&domain.class) != Some(&nic)
            || !domain.first_key.starts_with("domain:")
        {
            return Ok(None);
        }
        // Multiple members under an open owner could be grouped with the
        // wrong declaring placement. A singleton only needs proof that its
        // component contains exactly one member of exactly one domain.
        if domain.count > 1
            && (variant_placements
                || domain.count != copies(model, domain.term)
                || (domain.members > 1
                    && graph
                        .ids
                        .get(&i64::from(domain.term.0))
                        .is_none_or(|&id| !graph.terms[id].ports.is_empty())))
        {
            return Ok(None);
        }
        expected.insert(u32::try_from(domain.class)?, (domain.members, domain.count));
        let population = domain
            .members
            .checked_mul(domain.count)
            .context("declared NIC population overflow")?;
        members = members
            .checked_add(population)
            .context("declared NIC population overflow")?;
        let count = usize::try_from(domain.count)?;
        declared = declared
            .checked_add(count)
            .context("declared domain population overflow")?;
        if domain.members == 1 {
            alone += count;
        }
    }
    if members != attached {
        return Ok(None);
    }
    let Some(network) = connected_saved_nics(model, rows)? else {
        return Ok(None);
    };
    if !connected(&network, &expected) {
        return Ok(None);
    }
    let catalog = DomainListing::for_report(model)?;
    let domain_name = |key: &str| {
        key.strip_prefix("domain:")
            .map(str::to_owned)
            .context("missing declared domain name")
    };
    let named_sample = catalog
        .first_matching(model, cs::PARTITION_SAMPLE_DOMAINS, |_| true)?
        .into_iter()
        .map(|entry| domain_name(&entry.reference.name))
        .collect::<Result<Vec<_>>>()?;
    let Some(partitions) =
        declared_partitions(&components, &expected, declared, alone, named_sample)?
    else {
        return Ok(None);
    };
    let mut alone_sample_paths = Vec::new();
    for entry in
        catalog.first_matching(model, cs::REACHABILITY_SAMPLE_ALONE, |members| members == 1)?
    {
        let Some((_, members)) = inspect_domain(model, model, &entry.reference.name, 1)? else {
            return Ok(None);
        };
        let [member] = members.as_slice() else {
            return Ok(None);
        };
        alone_sample_paths.push(member.clone());
    }
    let assessed_sample = catalog
        .first_matching(model, cs::REACHABILITY_SAMPLE_DOMAINS, |members| {
            members > 1
        })?
        .into_iter()
        .map(|entry| {
            Ok(cs::DomainFacts {
                name: Some(domain_name(&entry.reference.name)?),
                members: "NICs".to_owned(),
                count: usize::try_from(entry.members)?,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let scope = cs::ReachablePass {
        global: false,
        origin: cs::SummaryOrigin::Authored,
        global_endpoints: None,
        assessed_total: declared - alone,
        assessed_sample,
        alone_total: alone,
        alone_members: (alone != 0).then(|| "NICs".to_owned()),
        alone_sample_paths,
        other_domains_total: 0,
        other_domains_sample: Vec::new(),
    };
    Ok(Some((super::reachable_pair(scope), partitions)))
}

pub(super) fn connected(network: &Summary, domains: &BTreeMap<u32, (u128, u128)>) -> bool {
    network
        .closed_components
        .iter()
        .filter(|((kind, _, _), _)| *kind == KIND_ENDPOINT)
        .map(|((_, domain, members), copies)| (*domain, *members, *copies))
        .eq(domains
            .iter()
            .map(|(&domain, &(members, copies))| (domain, members, copies)))
}

/// Every physical component corresponds to exactly one whole declared domain.
pub(super) fn domain_component_sizes(
    components: &Summary,
    domains: &BTreeMap<u32, (u128, u128)>,
) -> Result<Option<BTreeMap<u64, usize>>> {
    let mut seen = BTreeMap::<u32, u128>::new();
    let mut sizes = BTreeMap::<u64, usize>::new();
    for (weights, &copies) in &components.closed_by_counts {
        let vertices = weights.get(&(KIND_VERTEX, 0)).copied().unwrap_or(0);
        let mut endpoints = weights
            .iter()
            .filter(|((kind, _), _)| *kind == KIND_ENDPOINT);
        let first = endpoints.next();
        if vertices == 0 && first.is_none() {
            continue;
        }
        let Some((&(_, domain), &members)) = first else {
            return Ok(None);
        };
        let Some(&(expected_members, expected_copies)) = domains.get(&domain) else {
            return Ok(None);
        };
        let observed = seen.entry(domain).or_default();
        if vertices == 0
            || endpoints.next().is_some()
            || members != expected_members
            || copies > expected_copies.saturating_sub(*observed)
        {
            return Ok(None);
        }
        *observed += copies;
        *sizes.entry(u64::try_from(vertices)?).or_default() += usize::try_from(copies)?;
    }
    if !domains
        .iter()
        .all(|(domain, (_, copies))| seen.get(domain) == Some(copies))
    {
        return Ok(None);
    }
    Ok(Some(sizes))
}

/// Every physical component must correspond to exactly one whole domain.
pub(super) fn declared_partitions(
    components: &Summary,
    domains: &BTreeMap<u32, (u128, u128)>,
    declared_domains: usize,
    alone_domains: usize,
    named_sample: Vec<String>,
) -> Result<Option<cs::PartitionSummary>> {
    let Some(sizes) = domain_component_sizes(components, domains)? else {
        return Ok(None);
    };
    if declared_domains == 1 {
        return Ok(Some(cs::PartitionSummary::Connected {
            num_components: 1,
            vertices: *sizes.first_key_value().context("missing component size")?.0,
            components_without_endpoints_or_switches: 0,
        }));
    }
    // The report's v1 detail is one numeric size per component, in
    // descending order. Only this output column unfolds the histogram.
    let component_sizes = sizes
        .into_iter()
        .rev()
        .flat_map(|(size, copies)| std::iter::repeat_n(size, copies))
        .collect();
    Ok(Some(cs::PartitionSummary::Aligned {
        num_components: declared_domains,
        component_sizes,
        declared_domains,
        origin: cs::SummaryOrigin::Authored,
        named_sample,
        alone_domains,
        components_without_endpoints_or_switches: 0,
    }))
}

#[derive(Clone, Default)]
struct Inventory {
    count: u128,
    unknown: u128,
    first: Option<(String, TermKey)>,
}

impl Inventory {
    fn consider(&mut self, path: String, ty: TermKey) {
        if self
            .first
            .as_ref()
            .is_none_or(|(first, _)| fabric_model::path_order::compare_paths(&path, first).is_lt())
        {
            self.first = Some((path, ty));
        }
    }
}

/// Count physical cable cells once per declaring term, using the placement DAG
/// for both multiplicity and the least full cable path.
fn cable_reach(stored: &StoredModel) -> Result<Option<(Inventory, cs::FirstCable)>> {
    let model = &stored.model;
    let mut types = BTreeMap::new();
    for (key, row) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::CableTypes)
    {
        let ty: CableTypeRow = serde_json::from_value(row.clone())?;
        if ty.medium != CableMedium::Fiber
            || ty.ends.len() != 2
            || ty
                .ends
                .iter()
                .any(|end| end.connector != "LcDuplex" || end.pins.len() != 1)
            || ty.positions != 2
            || ty.lane_positions != 2
            || ty.lane_map != [0]
            || ty.binary_map.is_some()
            || ty.harness.is_some()
            || !ty.service_resources.is_empty()
            || types.insert(key.term, ty).is_some()
        {
            return Ok(None);
        }
    }
    let mut local = BTreeMap::<TermKey, Inventory>::new();
    let mut slots = BTreeSet::new();
    for (key, row) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Cables)
    {
        let cable: CableRow = serde_json::from_value(row.clone())?;
        let Some(cell) = model.cells_of(key.term).get(cable.cell as usize) else {
            return Ok(None);
        };
        let Some(ty) = types.get(&cell.child) else {
            return Ok(None);
        };
        if key.key != cell.name
            || !slots.insert((key.term, cable.cell))
            || cable.ends.len() != 2
            || cable.ends.iter().any(|lanes| lanes.len() != 1)
        {
            return Ok(None);
        }
        let held = local.entry(key.term).or_default();
        held.count += 1;
        held.unknown += u128::from(ty.length_nm.is_none());
        held.consider(cell.name.clone(), cell.child);
    }

    let cable_inventory = rollup(model, model.root, &local, &mut BTreeMap::new())?;
    let mut closed = 0u128;
    for chain in stored.graph.packed("tg_chain").iter() {
        let Ok(lanes) = chain.chain_count() else {
            return Ok(None);
        };
        if lanes == 0 {
            return Ok(None);
        }
        let term = TermKey(u32::try_from(chain.int("term")?)?);
        let count = lanes
            .checked_mul(copies(model, term))
            .context("closed cable population overflow")?;
        closed = closed
            .checked_add(count)
            .context("closed cable population overflow")?;
    }
    // The subsequent direct cut fold proves a one-segment identity for each
    // closed link. Reconcile that population with the physical cable cells.
    if closed != cable_inventory.count {
        return Ok(None);
    }
    let Some((path, ty)) = cable_inventory.first.as_ref() else {
        return Ok(None);
    };
    let ty = &types[ty];
    let stock_nm = ty
        .length_nm
        .map(|length| i64::try_from(length.nm()))
        .transpose()?;
    let first = super::first_cable(path, &ty.ends[0].name, stock_nm);
    Ok(Some((cable_inventory, first)))
}

fn copies(model: &Model, term: TermKey) -> u128 {
    model.placement_counts.get(&term).copied().unwrap_or(0)
}

fn rollup(
    model: &Model,
    term: TermKey,
    local: &BTreeMap<TermKey, Inventory>,
    memo: &mut BTreeMap<TermKey, Inventory>,
) -> Result<Inventory> {
    if let Some(inventory) = memo.get(&term) {
        return Ok(inventory.clone());
    }
    let mut inventory = local.get(&term).cloned().unwrap_or_default();
    for cell in model.cells_of(term) {
        let child = rollup(model, cell.child, local, memo)?;
        inventory.count = inventory
            .count
            .checked_add(child.count)
            .context("physical cable population overflow")?;
        inventory.unknown = inventory
            .unknown
            .checked_add(child.unknown)
            .context("unknown-stock cable population overflow")?;
        if let Some((suffix, ty)) = child.first {
            inventory.consider(format!("{}/{suffix}", cell.name), ty);
        }
    }
    memo.insert(term, inventory.clone());
    Ok(inventory)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_unlocated_cable_follows_natural_mate_key_order() {
        let mut inventory = Inventory::default();
        for (index, cable) in [
            (10, "left_link"),
            (2, "right_link"),
            (6, "left_link"),
            (2, "left_link"),
        ] {
            inventory.consider(format!("pair_copy[{index}]/unit/{cable}"), TermKey(index));
        }
        assert_eq!(
            inventory.first,
            Some(("pair_copy[2]/unit/left_link".into(), TermKey(2)))
        );
    }
}
