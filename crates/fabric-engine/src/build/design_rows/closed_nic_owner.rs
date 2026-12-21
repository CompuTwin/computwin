use super::{
    aligned_full_mesh, cable_reach_row, degree_row, device_vertices, domain_evidence, name_of,
    nic_port_count, nic_vocabulary, placement_row, placements, shared_closed_flat, switch_types,
    DesignRows, DomainEvidence, UnitParts,
};
use crate::build::{
    constraints::{render_chain, Whole},
    domains::{ClassBody, DomainSet, Domains},
    flat_order::{DeviceInfo, FlatVertexKey, Seq},
    placement_runs::chain_at,
    BuildCx, LocalCell,
};
use crate::term_graph::{
    connectivity::{Engine, TermId, KIND_ENDPOINT, KIND_VERTEX},
    folds,
    local_graph::LocalGraphs,
    physical_cuts,
};
use anyhow::Result;
use fabric_analysis::check_summary as cs;
use fabric_model::normalized::{Model, Table, TermKey};
use std::collections::BTreeMap;

/// One closed owner covers every placed NIC and its cabled fabric.
struct Owner {
    term: TermKey,
    copies: u128,
    nic_count: u128,
    evidence: Vec<DomainEvidence>,
    direct: bool,
    graph: LocalGraphs,
    scope: BTreeMap<u32, TermId>,
}

/// Each copy of the closed owner supplies exactly one component and holds
/// all its declared domains. The owner can connect several ordinary hubs.
pub(super) fn rows(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &DomainSet,
) -> Result<Option<DesignRows>> {
    let Some(first) = domains.classes.first() else {
        return Ok(None);
    };
    if first.count <= 1 {
        return Ok(None);
    }
    if let Some(rows) = outside_rows(cx, model, domains)? {
        return Ok(Some(rows));
    }
    if let Some(rows) = shared_island_rows(cx, model, domains)? {
        return Ok(Some(rows));
    }
    if domains
        .classes
        .iter()
        .any(|class| class.context != first.context)
    {
        return Ok(None);
    }
    let Some(owner) = prove(cx, model, domains)? else {
        return Ok(None);
    };
    let switches = switch_types(cx)?;
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let mut size = owner.nic_count;
    if switches.is_empty() {
        return Ok(None);
    }
    for (switch, ports, nvswitch, placed) in switches {
        if ports < 3 || nvswitch || !order.device(switch).is_some_and(ordinary_switch) {
            return Ok(None);
        }
        // All switches are direct children of one owner. The least switch
        // rank of every component follows the same owner-cell order.
        let local = (0..cx.ids().block(owner.term).cells.len())
            .filter(|&cell| cx.ids().child(owner.term, LocalCell(cell as u32)) == switch)
            .count() as u128;
        if local.checked_mul(owner.copies) != Some(placed) {
            return Ok(None);
        }
        let Some(vertices) = local
            .checked_mul(u128::from(ports) + 1)
            .and_then(|vertices| vertices.checked_add(size))
        else {
            return Ok(None);
        };
        size = vertices;
    }
    let Some(vertices) = size.checked_mul(owner.copies) else {
        return Ok(None);
    };
    let components = owner.graph.physical_components();
    if vertices != device_vertices(cx)?
        || components.closed_counts.get(&(KIND_VERTEX, 0)) != Some(&vertices)
        || components.closed_components.get(&(KIND_VERTEX, 0, size)) != Some(&owner.copies)
    {
        return Ok(None);
    }
    let Some(bridges) = owner.bridges()? else {
        return Ok(None);
    };

    complete_rows(
        cx,
        model,
        domains,
        &owner.evidence,
        partitions(cx, domains, owner.copies, u64::try_from(size)?)?,
        bridges,
    )
}

/// Each repeated ancestor holds one connected component. Render the
/// named short rows from that shared graph before asking for any full claims.
fn shared_island_rows(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &DomainSet,
) -> Result<Option<DesignRows>> {
    use crate::{build::domains::SharedIsland, term_graph::network};

    let Some(first) = domains.classes.first() else {
        return Ok(None);
    };
    if first.context.len() < 2 || !model.variant_contexts.is_empty() {
        return Ok(None);
    }
    let evidence = domain_evidence(cx, model, domains)?;
    if evidence
        .iter()
        .enumerate()
        .any(|(i, held)| held.nics == 0 || held.nics != domains.len(i))
        || !super::stored_domain_classes_match(model, domains)?
    {
        return Ok(None);
    }
    let Some((attached, true)) = attachments(cx)? else {
        return Ok(None);
    };
    if attached != nic_port_count(cx)? {
        return Ok(None);
    }
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let switches = switch_types(cx)?;
    if switches.is_empty()
        || switches
            .iter()
            .any(|&(term, _, _, _)| !order.device(term).is_some_and(ordinary_switch))
    {
        return Ok(None);
    }
    let rows = folds::physical_rows(cx, model)?;
    let graph = LocalGraphs::from_rows(&rows, i64::from(model.root.0))?;
    let Some(island) = SharedIsland::prove(model, &graph)? else {
        return Ok(None);
    };
    if !island.matches_counts(device_vertices(cx)?, attached) {
        return Ok(None);
    }
    let Some(packet) = network::connected_nic_graph(cx, model, &rows)? else {
        return Ok(None);
    };
    if !island.packet_connected(&packet) {
        return Ok(None);
    }
    let Some(bridges) = closed_bridge_summary(
        island.cuts(model, &rows, cs::BRIDGE_SAMPLE)?,
        attached,
        true,
    )?
    else {
        return Ok(None);
    };
    complete_rows(
        cx,
        model,
        domains,
        &evidence,
        island.partitions(model)?,
        bridges,
    )
}

fn outside_rows(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &DomainSet,
) -> Result<Option<DesignRows>> {
    if model.terms.values().any(|term| term.variant_of.is_some())
        || !model.context_overrides.is_empty()
        || !model.placement_overrides.is_empty()
    {
        return Ok(None);
    }
    let mut copies = 0;
    let mut total = 0;
    for (index, class) in domains.classes.iter().enumerate() {
        let ClassBody::Decl(decl) = class.body else {
            return Ok(None);
        };
        if domains.decls[decl].scope.is_some()
            || super::super::domain_reps::island(cx, domains.decls[decl].term)?
            || !super::super::domain_reps::outside_groups_cover(cx, &class.context)
        {
            return Ok(None);
        }
        let per_copy = domains.len(index);
        let Some(count) = per_copy.checked_mul(class.count) else {
            return Ok(None);
        };
        if per_copy == 0 {
            return Ok(None);
        }
        total = u128::checked_add(total, count)
            .ok_or_else(|| anyhow::anyhow!("outside domain endpoint count overflow"))?;
        copies += class.count;
    }
    let evidence = domain_evidence(cx, model, domains)?;
    if evidence
        .iter()
        .enumerate()
        .any(|(i, e)| e.nics != domains.len(i))
        || nic_port_count(cx)? != total
        || attachments(cx)? != Some((total, true))
    {
        return Ok(None);
    }
    let graph = folds::physical_graph(cx, model)?;
    let components = graph.physical_components();
    let vertices = device_vertices(cx)?;
    if components.closed_counts.get(&(KIND_VERTEX, 0)) != Some(&vertices) {
        return Ok(None);
    }
    for (index, class) in domains.classes.iter().enumerate() {
        let marker = u32::try_from(index)?;
        let members = domains.len(index);
        if components.closed_counts.get(&(KIND_ENDPOINT, marker)) != Some(&(class.count * members))
            || components
                .closed_components
                .get(&(KIND_ENDPOINT, marker, members))
                != Some(&class.count)
        {
            return Ok(None);
        }
    }
    let vertex_sizes =
        || {
            components.closed_components.iter().rev().filter_map(
                |(&(kind, domain, size), &count)| {
                    (kind == KIND_VERTEX && domain == 0).then_some((size, count))
                },
            )
        };
    if vertex_sizes().map(|(_, count)| count).sum::<u128>() != copies {
        return Ok(None);
    }
    // Other copies are physically disjoint. A cut cannot include terminals
    // from another declaration placement, even though the marker is per class.
    let Some(bridges) = closed_bridge_summary(
        physical_cuts::direct_bridge_facts(&graph, cs::BRIDGE_SAMPLE),
        total,
        true,
    )?
    else {
        return Ok(None);
    };
    // The public report orders sizes by decreasing vertex count, so the
    // normalized physical histogram supplies the complete unequal sizes.
    let mut sizes = Vec::with_capacity(usize::try_from(copies)?);
    for (size, count) in vertex_sizes() {
        sizes.extend(std::iter::repeat_n(
            u64::try_from(size)?,
            usize::try_from(count)?,
        ));
    }
    complete_rows(
        cx,
        model,
        domains,
        &evidence,
        aligned_partitions(cx, domains, sizes),
        bridges,
    )
}

fn complete_rows(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &DomainSet,
    evidence: &[DomainEvidence],
    partitions: cs::PartitionSummary,
    bridges: cs::BridgeSummary,
) -> Result<Option<DesignRows>> {
    let full_mesh = aligned_full_mesh(cx, domains, evidence)?;
    let mut fabric_only = full_mesh.clone();
    fabric_only.row = cs::ReachabilityRow::FabricOnly;
    Ok(Some(DesignRows {
        has_physical_partitions: false,
        bridge_uses_physical_cuts: true,
        full_mesh: Ok(full_mesh),
        fabric_only: Ok(fabric_only),
        partitions: Ok(partitions),
        bridges: Ok(bridges),
        degree: degree_row(cx, model)?,
        cable_reach: cable_reach_row(cx, model)?,
        placement: placement_row(cx, model)?,
    }))
}

fn aligned_partitions(
    cx: &BuildCx<'_>,
    domains: &DomainSet,
    component_sizes: Vec<u64>,
) -> cs::PartitionSummary {
    let num_components = component_sizes.len();
    cs::PartitionSummary::Aligned {
        num_components,
        component_sizes,
        declared_domains: num_components,
        origin: cs::SummaryOrigin::Authored,
        named_sample: super::partition_domain_sample(cx, domains),
        alone_domains: domains
            .classes
            .iter()
            .enumerate()
            .filter(|(index, _)| domains.len(*index) == 1)
            .map(|(_, class)| class.count as usize)
            .sum(),
        components_without_endpoints_or_switches: 0,
    }
}

fn partitions(
    cx: &BuildCx<'_>,
    domains: &DomainSet,
    copies: u128,
    vertices: u64,
) -> Result<cs::PartitionSummary> {
    let num_components = usize::try_from(copies)?;
    if domains.classes.len() == 1 {
        return Ok(aligned_partitions(
            cx,
            domains,
            vec![vertices; num_components],
        ));
    }
    let mut by_key: Vec<_> = (0..domains.classes.len()).collect();
    by_key.sort_by_key(|&class| domains.key_at(class, ""));
    let declared_domains = num_components
        .checked_mul(by_key.len())
        .ok_or_else(|| anyhow::anyhow!("the number of declared domains does not fit"))?;
    let context = &domains.classes[0].context;
    let mut shorts = Vec::new();
    shorts.try_reserve_exact(num_components)?;
    // Each component has the same set of direct tiered switches, so its
    // first GraphIR vertex follows owner cell order. Emit exactly one required
    // public short per owner, using only its first member of each domain.
    for instance in 0..copies {
        let placement = render_chain(cx.ids(), &chain_at(context, instance));
        let named = by_key
            .iter()
            .map(|&class| {
                Ok((
                    name_of(&domains.key_at(class, &placement)),
                    domains.member_at(cx, class, instance, 0)?,
                ))
            })
            .collect::<Result<_>>()?;
        shorts.push(cs::PartitionShort {
            domains: named,
            vertices,
            accepted_by_plane_contract: None,
        });
    }
    Ok(cs::PartitionSummary::Shorts {
        num_components,
        declared_domains,
        shorts,
    })
}

/// Fold the cable attachments without constructing a skeleton component for
/// each placement, even when the rest of the component report needs one.
pub(super) fn bridges(
    cx: &BuildCx<'_>,
    model: &Model,
    parts: &UnitParts,
) -> Result<Option<cs::BridgeSummary>> {
    if parts
        .units
        .iter()
        .flat_map(|unit| &unit.islands)
        .any(|island| !island.bridges.is_empty())
    {
        return Ok(None);
    }
    let set = cx.get::<Domains>(Whole)?;
    match prove(cx, model, &set)? {
        Some(owner) => owner.bridges(),
        None => Ok(None),
    }
}

fn ordinary_switch(device: &DeviceInfo) -> bool {
    device.seq == Seq::Switch && device.ports >= 2 && device.tier.is_some() && !device.composite
}

fn prove(cx: &BuildCx<'_>, model: &Model, set: &DomainSet) -> Result<Option<Owner>> {
    let Some(first) = set.classes.first() else {
        return Ok(None);
    };
    let ClassBody::Decl(declaration) = first.body else {
        return Ok(None);
    };
    let owner = set.decls[declaration].term;
    let copies = placements(cx)[owner.0 as usize];
    if copies <= 1
        || model.terms.values().any(|term| term.variant_of.is_some())
        || model
            .rows
            .keys()
            .any(|key| matches!(key.table, Table::TopoInstances | Table::TopoLogicalLinks))
    {
        return Ok(None);
    }

    // Every class must cover all placements of that same owner, with its own
    // membership and lost-pair rank. The multi-domain proof uses local named
    // declarations, so mixed ownership through included scopes still falls back.
    let mut members = Vec::with_capacity(set.classes.len());
    for (index, class) in set.classes.iter().enumerate() {
        let ClassBody::Decl(declaration) = class.body else {
            return Ok(None);
        };
        let declaration = &set.decls[declaration];
        let count = set.len(index);
        if declaration.term != owner
            || declaration.scope.is_some()
            || class.count != copies
            || (set.classes.len() > 1 && !declaration.includes.is_empty())
            || count == 0
        {
            return Ok(None);
        }
        members.push(count);
    }
    let Some(total) = members
        .iter()
        .try_fold(0u128, |sum, &count| sum.checked_add(count))
        .and_then(|sum| sum.checked_mul(copies))
    else {
        return Ok(None);
    };
    let evidence = domain_evidence(cx, model, set)?;
    if total != nic_port_count(cx)?
        || evidence
            .iter()
            .zip(&members)
            .any(|(evidence, &members)| evidence.nics != members)
    {
        return Ok(None);
    }

    let Some((attached, direct)) = attachments(cx)? else {
        return Ok(None);
    };
    if attached != total {
        return Ok(None);
    }
    let graph = if direct {
        folds::physical_graph(cx, model)?
    } else {
        let Some(rows) = folds::physical_rows_with_route_units(cx, model)? else {
            return Ok(None);
        };
        LocalGraphs::from_rows(&rows, i64::from(model.root.0))?
    };
    let Some(&term) = graph.ids.get(&i64::from(owner.0)) else {
        return Ok(None);
    };
    if !graph.terms[term].ports.is_empty() {
        return Ok(None);
    }
    let local = Engine::default().summarize(&graph.terms, term, &[]);
    let mut scope = BTreeMap::new();
    for (domain, &count) in members.iter().enumerate() {
        let domain = u32::try_from(domain)?;
        if graph.closed_weight_total(KIND_ENDPOINT, domain)? != Some(copies * count)
            || local.closed_counts.get(&(KIND_ENDPOINT, domain)) != Some(&count)
            || local.closed_components.get(&(KIND_ENDPOINT, domain, count)) != Some(&1)
        {
            return Ok(None);
        }
        scope.insert(domain, term);
    }
    Ok(Some(Owner {
        term: owner,
        copies,
        nic_count: total / copies,
        evidence,
        direct,
        graph,
        scope,
    }))
}

/// Count the complete NIC attachments and determine whether every physical
/// route is already represented by a single cable.
fn attachments(cx: &BuildCx<'_>) -> Result<Option<(u128, bool)>> {
    // One end of each attachment lane is a NIC. The other lanes join two
    // ordinary switches.

    let order = cx.get::<FlatVertexKey>(Whole)?;
    let nic = |device: &DeviceInfo| device.seq == Seq::Compute && device.nvlink_ports == 0;
    let mut attachments = 0u128;
    let mut direct = true;
    for (path, &copies) in shared_closed_flat(cx)?.iter() {
        let (Some(a), Some(b)) = (order.device(path.a.0), order.device(path.b.0)) else {
            return Ok(None);
        };
        if !path.steps.iter().any(|step| step.cable) {
            return Ok(None);
        }
        direct &= matches!(path.steps.as_slice(), [step] if step.cable);
        if ordinary_switch(a) && ordinary_switch(b) {
            continue;
        }
        if !(nic(a) && ordinary_switch(b) || ordinary_switch(a) && nic(b)) {
            return Ok(None);
        }
        let Some(count) = attachments.checked_add(copies) else {
            return Ok(None);
        };
        attachments = count;
    }
    Ok(Some((attachments, direct)))
}

impl Owner {
    fn bridges(&self) -> Result<Option<cs::BridgeSummary>> {
        closed_bridge_summary(
            physical_cuts::scoped_bridge_facts(
                &self.graph,
                cs::BRIDGE_SAMPLE,
                self.direct,
                &self.scope,
            ),
            self.nic_count * self.copies,
            self.direct,
        )
    }
}

fn closed_bridge_summary(
    cuts: Option<physical_cuts::Cuts>,
    attachment: u128,
    direct: bool,
) -> Result<Option<cs::BridgeSummary>> {
    let Some(cuts) = cuts else {
        return Ok(None);
    };
    let sample = cs::BRIDGE_SAMPLE as u128;
    if cuts.attachment != attachment
        || (direct && cuts.shared_segments != 0)
        || cuts.fabric_sample.len() as u128 != cuts.fabric.min(sample)
        || cuts.attachment_sample.len() as u128 != cuts.attachment.min(sample)
        || cuts
            .fabric_sample
            .iter()
            .any(|cut| cut.power_effect.is_some())
    {
        return Ok(None);
    }
    physical_cuts::summarize_bridge_facts(&cuts, |_| Some(nic_vocabulary()))
}
