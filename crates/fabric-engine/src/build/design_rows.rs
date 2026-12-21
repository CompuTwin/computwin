//! The seven design rows of a design too large to expand (RT-ARCH-814 step 7m, part A).
//!
//! Each row is the summary the flat check keeps (`fabric_analysis::check_summary`), built from
//! term facts: the fabric components and degrees of 7f (`graph_fabric`), the bridge facts of 7g
//! (`graph_bridges`) and the counts of 7h (`root_checks`). The words are the flat functions
//! (`fabric_validate::graph::word_*`, `fabric_verify`'s two words), so a composed row is the flat
//! row byte for byte, or the row is *unsupported* with a reason: never a different row.
//!
//! What a summary field would need that no fact holds makes the row unsupported (each reason says
//! what): failing fabric-only rows without ordered pair witnesses, a partly placed design,
//! degree samples that are not located, members that are no NIC
//! port, named witnesses from the connected inferred domain, a located rack, a strand assembly
//! within the cable budget.
//!
//! The partitions and the bridges rows also read the islands of the unit graphs (part C,
//! `unit_graph::unit_parts`): the components of the design are the fabric components, the members
//! no cable reaches and `placements` copies of each island of each unit. Before either row is
//! built the vertices are summed (`vertex_sum`): the components must hold exactly the vertices of
//! the design, which catches what no other guard names.
use super::constraints::Whole;
use super::domains::{DomainSet, Domains};
use super::flat_order::{FlatVertexKey, VertexOrder};
use super::graph_bridges::{analyse, named_fabric_bridges, sample_attachment_bridges, BridgeFacts};
use super::graph_fabric::{
    fabric_components, hub_paths, inferred_component_paths, inferred_lone_paths,
    switch_port_degrees, DegreeGroups, FabricComponents,
};
use super::ids::LocalCell;
use super::paths::{placements, shared_closed_flat};
use super::root_checks::{
    below, cable_cells, cable_reach_counts, cable_type_of, cable_types, cover_keys,
    directly_covered, find_chain, join, least_cable_of, placement_device, CoverageSource, DeviceAt,
    Down, PlacementFold,
};
use super::unit::placements_of;
use super::unit_graph::{Island, UnitParts};
use super::wiring::WireSource;
use super::BuildCx;
use anyhow::{Context, Result};
use fabric_analysis::check_summary as cs;
use fabric_model::domain_words::{MemberKind, Vocabulary};
use fabric_model::normalized::{Model, Table, TermKey};
use fabric_model::schema::NodeKind;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

mod closed_copies;
mod domain_shorts;
pub(super) use domain_shorts::rejected_source_short;
mod closed_nic_owner;
mod declared_nvlink;
mod direct_copies;
mod direct_inferred;
pub use direct_inferred::{disconnected_direct_nics, DisconnectedDirectNics};
mod inferred_components;
mod inferred_topology_cut;
#[cfg(all(test, feature = "verilog"))]
mod scope_tests;

/// Check ids of the seven rows, in report order.
pub const ROW_IDS: [&str; 7] = [
    "graph.full_mesh_reachability",
    "graph.fabric_only_reachability",
    "graph.no_partitions",
    "graph.no_bridges",
    "graph.uniform_degree",
    "verify.CableLengthFeasibility",
    "verify.RackPlacementCoverage",
];

/// The diagnostic budget of the cable reach row (`MAX_ASSESSED_CABLES`).
const CABLE_BUDGET: u128 = fabric_analysis::cable_reach::MAX_ASSESSED_CABLES as u128;
/// The most fabric bridges the row names.
const MAX_FABRIC_BRIDGES: usize = 4096;
/// The most contract components the partitions row lists the size of.
const MAX_COMPONENTS: u128 = 10_000_000;
/// The most island bridges the bridges row names.
const MAX_ISLAND_BRIDGES: u128 = 64;
/// The most listed components of islands a cut names.
const MAX_ISLAND_CUT: u128 = 4096;
/// The most lone members listed one by one.
const LONE_LIST_LIMIT: u128 = 4096;
/// What the author can do where a row would name members of the domain the tool infers.
const DECLARE: &str =
    "; declare the reachability domains (create_network_domain) to compose this row";

const UNCOMPOSED_BRIDGE_REASON: &str = "the stored physical topology does not yet compose cable and internal-link cut units with endpoint and power-feed evidence";

type Row<T> = std::result::Result<T, String>;

/// The seven rows of a design: each a summary or the reason it is not composed.
#[derive(Debug, Clone)]
pub struct DesignRows {
    has_physical_partitions: bool,
    /// True when the bridge summary was composed from physical cuts, including internal links.
    pub bridge_uses_physical_cuts: bool,
    pub full_mesh: Row<cs::ReachabilitySummary>,
    pub fabric_only: Row<cs::ReachabilitySummary>,
    pub partitions: Row<cs::PartitionSummary>,
    pub bridges: Row<cs::BridgeSummary>,
    pub degree: Row<cs::DegreeSummary>,
    pub cable_reach: Row<cs::ComposedCableReach>,
    pub placement: Row<cs::PlacementCoverageSummary>,
}

impl DesignRows {
    /// A diagnostic-only sealed project can carry the exact unavailability of the
    /// bridge row when its other physical graph rows have enough evidence.
    pub(crate) fn report_unavailable_bridges(&mut self) {
        if self.has_physical_partitions && self.bridges.is_err() {
            self.bridges = Ok(cs::BridgeSummary::NotComputed {
                reason: UNCOMPOSED_BRIDGE_REASON.to_owned(),
            });
        }
    }

    /// The seven summaries, or the id and the reason of the first row that is not composed.
    pub fn summaries(self) -> std::result::Result<cs::DesignSummaries, (&'static str, String)> {
        let id = |n: usize| ROW_IDS[n];
        Ok(cs::DesignSummaries {
            full_mesh: self.full_mesh.map_err(|e| (id(0), e))?,
            fabric_only: self.fabric_only.map_err(|e| (id(1), e))?,
            partitions: self.partitions.map_err(|e| (id(2), e))?,
            bridges: self.bridges.map_err(|e| (id(3), e))?,
            degree: self.degree.map_err(|e| (id(4), e))?,
            cable_reach: self.cable_reach.map_err(|e| (id(5), e))?,
            placement: self.placement.map_err(|e| (id(6), e))?,
        })
    }

    /// The rows with their ids, in report order.
    pub fn listed(&self) -> Vec<(&'static str, Option<&String>)> {
        vec![
            (ROW_IDS[0], self.full_mesh.as_ref().err()),
            (ROW_IDS[1], self.fabric_only.as_ref().err()),
            (ROW_IDS[2], self.partitions.as_ref().err()),
            (ROW_IDS[3], self.bridges.as_ref().err()),
            (ROW_IDS[4], self.degree.as_ref().err()),
            (ROW_IDS[5], self.cable_reach.as_ref().err()),
            (ROW_IDS[6], self.placement.as_ref().err()),
        ]
    }
}

/// The seven rows of the design the term model holds.
pub fn design_rows(cx: &BuildCx<'_>, model: &Model) -> Result<DesignRows> {
    design_rows_with_plane_contracts(cx, model, &[])
}

pub(crate) fn design_rows_with_plane_contracts(
    cx: &BuildCx<'_>,
    model: &Model,
    contracts: &[fabric_model::isolation::ContractRecord],
) -> Result<DesignRows> {
    let domains = cx.get::<super::domains::Domains>(Whole)?;
    if domains.is_empty() && nic_port_count(cx)? == 0 {
        return nicless_design_rows(cx, model, &domains);
    }
    if contracts.is_empty() {
        if let Ok(Some(rows)) = closed_nic_owner::rows(cx, model, &domains) {
            return Ok(rows);
        }
        if let Ok(Some(rows)) = separated_domain_rows(cx, model, &domains) {
            return Ok(rows);
        }
    }
    // A specialized proof is optional. Keep the original report and error order
    // whenever it cannot reproduce every row from the closed wiring.
    if domains.is_empty() && contracts.is_empty() {
        if let Ok(Some(rows)) = direct_copies::rows(cx, model) {
            return Ok(rows);
        }
    }
    let fc = fabric_components(cx)?;
    let two_port_islands = super::unit_graph::idle_two_port_switches(cx, model, &fc)?;
    let idle_two_ports = two_port_islands.iter().map(|unit| unit.placements).sum();
    let scope = Scope::new(cx, &fc)?;
    let (mut full_mesh, mut fabric_only) = match &scope {
        Ok(_)
            if fc.lone > 0
                && model.rows.keys().any(|row| {
                    matches!(row.table, Table::TopoInstances | Table::TopoLogicalLinks)
                })
                && !(fc.lone == 1 && nic_port_count(cx)? == 1)
                && !(domains.is_empty()
                    && fc.lone == nic_port_count(cx)?
                    && direct_inferred::isolated_nics(cx, model, fc.lone)?) =>
        {
            // Internal attachments can change inferred membership among several NICs.
            // A design with exactly one NIC has no distinct NIC pair in any topology.
            let why = "the inferred lone members may have internal attachments".to_owned();
            (Err(why.clone()), Err(why))
        }
        Ok(scope) => {
            let full_mesh = scope.full_mesh()?;
            let fabric_only = scope.fabric_only(model, &full_mesh, idle_two_ports)?;
            (full_mesh, fabric_only)
        }
        Err(why) => (Err(why.clone()), Err(why.clone())),
    };
    let degree = degree_row(cx, model)?;
    // The two rows that read the islands: the fabric components, then the islands, then the sum
    // of the vertices over both.
    let (mut partitions, mut bridges, mut bridge_uses_physical_cuts) =
        match islands(cx, model, &fc, two_port_islands)? {
            Ok((parts, sizes)) => {
                let partitions = partitions_row_of(&scope, model, &parts, Some(&sizes))?;
                let (bridges, uses_physical_cuts) =
                    bridges_row_with_contracts(cx, model, &parts, contracts)?;
                (partitions, bridges, uses_physical_cuts)
            }
            Err(why) => (Err(why.clone()), Err(why), false),
        };
    let mut has_physical_partitions = false;
    // The hub skeleton can miss a path that goes through an internal switch
    // topology, including mixed-media management networks. A failed fabric
    // summary can therefore require the same exact physical projection as a
    // partition summary that the skeleton cannot render.
    if partitions.is_err()
        || ((bridges.is_err() || fabric_only.is_err()) && super::internal::has_topology_view(cx)?)
    {
        use crate::term_graph::{
            folds,
            local_graph::{rows_with_logical_cut_names, LocalGraphs},
            network, physical_cuts,
        };
        let component_weights = component_weights_identify_domains(&domains);
        let logical = model
            .rows
            .keys()
            .any(|row| row.table == Table::TopoLogicalLinks)
            && super::power_budget::wiring_variant_terms(model).is_some();
        let try_separated_owners = !component_weights
            && (logical
                || (!model.variant_contexts.is_empty()
                    && !model.present.contains(&Table::TopoLogicalLinks)))
            && domains.classes.iter().any(|class| class.count > 1);
        if component_weights || try_separated_owners {
            let folded = logical
                .then(|| folds::folded_model(cx, model))
                .transpose()?;
            let rows = match &folded {
                Some(stored) => rows_with_logical_cut_names(model, &stored.graph)?,
                None => folds::physical_rows(cx, model)?,
            };
            let (partition, restore_routes) = {
                let graph = LocalGraphs::from_rows(&rows, i64::from(model.root.0))?;
                // A rack may export an unrelated fabric while each of its
                // internal networks stays local. Prove separation on the same
                // graph as the partition counts, including logical incidence.
                let identified = if component_weights {
                    true
                } else if logical {
                    physical_cuts::separated_repeated_domain_scopes(model, &graph, &rows)?.is_some()
                } else {
                    physical_cuts::closed_repeated_domain_placements(model, &graph, &rows)?
                };
                let partition = if identified {
                    internal_partitions(cx, model, &domains, &graph, None, logical)?
                } else {
                    None
                };
                let restore_routes = component_weights
                    && partition.is_some()
                    && bridges.is_err()
                    && has_passive_routes(model)
                    && !physical_cuts::direct_route_units_hold(&graph);
                (partition, restore_routes)
            };
            if let Some(summary) = partition {
                has_physical_partitions = true;
                if partitions.is_err() {
                    partitions = Ok(summary);
                }
                let evidence = domain_evidence(cx, model, &domains)?;
                if !matches!(
                    full_mesh,
                    Ok(cs::ReachabilitySummary {
                        outcome: cs::ReachabilityOutcome::Reachable(_),
                        ..
                    })
                ) {
                    full_mesh = Ok(aligned_full_mesh(cx, &domains, &evidence)?);
                }
                if fabric_only.is_err() {
                    if let Some(checked) = network::connected_nic_graph(cx, model, &rows)? {
                        if let Some(summary) = connected_fabric_only(
                            cx,
                            &domains,
                            &evidence,
                            &checked,
                            try_separated_owners,
                        )? {
                            fabric_only = Ok(summary);
                        }
                    }
                }
                if (component_weights || logical) && bridges.is_err() {
                    // Packed cable-failure units can combine different lane routes
                    // that share a segment. The graph report cuts whole routes.
                    let rows = if let Some(stored) = folded {
                        let mut rows = rows;
                        physical_cuts::restore_route_units(&stored, &mut rows)?.then_some(rows)
                    } else if restore_routes {
                        drop(rows);
                        folds::physical_rows_with_route_units(cx, model)?
                    } else {
                        Some(rows)
                    };
                    if let Some(rows) = rows {
                        if let Some(summary) = physical_bridge_summary(
                            cx, model, &domains, &evidence, rows, None, logical,
                        )? {
                            bridges = Ok(summary);
                            bridge_uses_physical_cuts = true;
                        }
                    }
                }
            }
        }
    }
    // The full-mesh row only needs connected domain membership, not a
    // partition or cable-cut summary. A proved physical hop bound establishes
    // that same connectivity even when a closed scope represents many copies.
    if (full_mesh.is_err() || fabric_only.is_err() || partitions.is_err())
        && domains.classes.iter().any(|class| class.count > 1)
        && super::domain_reps::open_classes(cx)? == 0
    {
        use crate::term_graph::{folds, network};

        let evidence = domain_evidence(cx, model, &domains)?;
        let mut physical_members_proved = false;
        if full_mesh.is_err() {
            match super::hop_bound::first_failure(cx, Some(model)) {
                Ok(None) => {
                    full_mesh = Ok(aligned_full_mesh(cx, &domains, &evidence)?);
                    physical_members_proved = cx
                        .get::<super::hop_bound::HopCheck>(Whole)?
                        .physical_members;
                }
                Ok(Some(_)) => {}
                Err(error) if super::uncomposed::is_uncomposed(&error) => {}
                Err(error) => return Err(error),
            }
        }
        let try_fabric_only = fabric_only.is_err();
        // Every declared instance must already have a connectivity proof.
        // Class-level component weights then prove that no two instances
        // share a component and no switch forms a separate partition.
        let try_partitions = partitions.is_err()
            && matches!(
                full_mesh,
                Ok(cs::ReachabilitySummary {
                    outcome: cs::ReachabilityOutcome::Reachable(_),
                    ..
                })
            );
        let power_scope = (bridges.is_err() && physical_members_proved)
            .then(|| repeated_power_scope(&domains, &evidence))
            .flatten();
        if try_fabric_only || try_partitions || power_scope.is_some() {
            let rows = folds::physical_rows(cx, model)?;
            if try_fabric_only {
                if let Some(checked) = network::connected_nic_graph(cx, model, &rows)? {
                    if let Some(summary) =
                        connected_fabric_only(cx, &domains, &evidence, &checked, false)?
                    {
                        fabric_only = Ok(summary);
                    }
                }
            }
            if try_partitions {
                let graph = crate::term_graph::local_graph::LocalGraphs::from_rows(
                    &rows,
                    i64::from(model.root.0),
                )?;
                if let Some(summary) =
                    internal_partitions(cx, model, &domains, &graph, None, false)?
                {
                    partitions = Ok(summary);
                }
            }
            if let Some(scope) = power_scope {
                if matches!(partitions, Ok(cs::PartitionSummary::Aligned { .. })) {
                    if let Some(summary) = physical_bridge_summary(
                        cx,
                        model,
                        &domains,
                        &evidence,
                        rows,
                        Some(scope),
                        false,
                    )? {
                        bridges = Ok(summary);
                        bridge_uses_physical_cuts = true;
                    }
                }
            }
        }
    }
    if bridges.is_err()
        && contracts.is_empty()
        && domains.classes.iter().any(|class| class.count > 1)
        && (0..domains.classes.len()).all(|class| domains.len(class) == 2)
    {
        use crate::term_graph::{folds, physical_cuts};
        let graph = folds::physical_graph(cx, model)?;
        if let Some(cuts) =
            super::domains::paired_bridges::direct_pair_cuts(model, &graph, cs::BRIDGE_SAMPLE)?
        {
            let evidence = domain_evidence(cx, model, &domains)?;
            if let Some(summary) = physical_cuts::summarize_bridge_facts(&cuts, |domain| {
                evidence
                    .get(domain as usize)
                    .map(|facts| Vocabulary::of(&facts.kinds))
            })? {
                bridges = Ok(summary);
                bridge_uses_physical_cuts = true;
            }
        }
    }
    if bridges.is_err()
        && contracts.is_empty()
        && domains.classes.iter().any(|class| class.count > 1)
        && !model
            .rows
            .keys()
            .any(|row| matches!(row.table, Table::TopoLogicalLinks | Table::PowerParts))
    {
        if let Some(summary) = repeated_physical_bridges(cx, model, &domains)? {
            bridges = Ok(summary);
            bridge_uses_physical_cuts = true;
        }
    }
    if (full_mesh.is_err() || fabric_only.is_err() || partitions.is_err())
        && domains.is_empty()
        && contracts.is_empty()
    {
        if let Some(proved) = closed_copies::rows(cx, model, &fc)? {
            full_mesh = Ok(proved.full_mesh);
            fabric_only = Ok(proved.fabric_only);
            partitions = Ok(proved.partitions);
            has_physical_partitions = true;
        }
    }
    if partitions.is_err() && domains.is_empty() && contracts.is_empty() {
        if let Some(proved) = inferred_components::rows(cx, model, &fc)? {
            full_mesh = Ok(proved.full_mesh);
            fabric_only = Ok(proved.fabric_only);
            partitions = Ok(proved.partitions);
            bridges = Ok(proved.bridges);
            has_physical_partitions = true;
            bridge_uses_physical_cuts = true;
        }
    }
    if (fabric_only.is_err() || partitions.is_err()) && contracts.is_empty() {
        if let (Ok(scope), Ok(full)) = (&scope, &full_mesh) {
            if let cs::ReachabilityOutcome::FullMeshUnreachable(failure) = &full.outcome {
                if let Some((fabric, physical)) =
                    inferred_topology_cut::rows(scope, model, failure)?
                {
                    fabric_only = Ok(fabric);
                    partitions = Ok(physical);
                    has_physical_partitions = true;
                }
            }
        }
    }
    let mut physical_attached_nics = None;
    if partitions.is_err() {
        if let Some(InferredConnectivity {
            partition,
            nics,
            fabric_connected,
        }) = connected_inferred_fabric(cx, model, &fc)?
        {
            physical_attached_nics = Some(nics as u128);
            if let Some(summary) = partition {
                partitions = Ok(summary);
            }
            let pass = |row: cs::ReachabilityRow| {
                let endpoints = cs::DomainFacts {
                    name: None,
                    members: nic_vocabulary().members,
                    count: nics,
                };
                cs::ReachabilitySummary {
                    row,
                    outcome: cs::ReachabilityOutcome::Reachable(cs::ReachablePass {
                        global: true,
                        origin: cs::SummaryOrigin::Inferred,
                        global_endpoints: matches!(row, cs::ReachabilityRow::FullMesh)
                            .then(|| endpoints.clone()),
                        assessed_total: 1,
                        assessed_sample: vec![endpoints],
                        alone_total: 0,
                        alone_members: None,
                        alone_sample_paths: vec![],
                        other_domains_total: 0,
                        other_domains_sample: vec![],
                    }),
                }
            };
            full_mesh = Ok(pass(cs::ReachabilityRow::FullMesh));
            if fabric_connected {
                fabric_only = Ok(pass(cs::ReachabilityRow::FabricOnly));
            }
        }
    }
    if domains.is_empty() && contracts.is_empty() && full_mesh.is_err() && fabric_only.is_err() {
        if let Some(direct) = disconnected_direct_nics(model)? {
            full_mesh = Ok(direct.full_mesh);
            fabric_only = Ok(direct.fabric_only);
            partitions = Ok(direct.partitions);
        }
    }
    if bridges.is_err() {
        if let Some((nics, lone)) = physical_attached_nics
            .map(|nics| (nics, 0))
            .or_else(|| attached_inferred_nics(&fc).map(|nics| (nics, fc.lone)))
        {
            if let Some(summary) = physical_inferred_bridges(cx, model, nics, lone)? {
                bridges = Ok(summary);
                bridge_uses_physical_cuts = true;
            }
        }
    }
    let cable_reach = cable_reach_row(cx, model)?;
    if bridge_uses_physical_cuts && !contracts.is_empty() {
        bridges = Err("plane contracts require complete named bridge witnesses".to_owned());
    }
    Ok(DesignRows {
        has_physical_partitions,
        bridge_uses_physical_cuts,
        full_mesh,
        fabric_only,
        partitions,
        bridges,
        degree,
        cable_reach,
        placement: placement_row(cx, model)?,
    })
}

/// Physically separated declarations can prove all graph rows before the
/// type-only component builder lists individual domain placements.
fn separated_domain_rows(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &DomainSet,
) -> Result<Option<DesignRows>> {
    use crate::term_graph::{folds, local_graph::LocalGraphs, network, physical_cuts};

    if !domains.classes.iter().any(|class| class.count > 1)
        || model.present.contains(&Table::TopoLogicalLinks)
        || model.present.contains(&Table::PowerParts)
        || has_passive_routes(model)
        || super::domain_reps::open_classes(cx)? != 0
        || !stored_domain_classes_match(model, domains)?
    {
        return Ok(None);
    }
    let rows = folds::physical_rows(cx, model)?;
    let graph = LocalGraphs::from_rows(&rows, i64::from(model.root.0))?;
    let Some(scopes) = physical_cuts::separated_repeated_domain_scopes(model, &graph, &rows)?
    else {
        return Ok(None);
    };
    let Some(partitions @ cs::PartitionSummary::Aligned { .. }) =
        internal_partitions(cx, model, domains, &graph, None, false)?
    else {
        return Ok(None);
    };
    let evidence = domain_evidence(cx, model, domains)?;
    if evidence.iter().any(|facts| {
        facts.kinds.is_empty()
            || facts
                .kinds
                .iter()
                .any(|kind| matches!(kind, MemberKind::Protocol(name) if name == "power"))
    }) {
        return Ok(None);
    }
    let Some(packet) = network::connected_nic_graph(cx, model, &rows)? else {
        return Ok(None);
    };
    let Some(fabric_only) = connected_fabric_only(cx, domains, &evidence, &packet, true)? else {
        return Ok(None);
    };
    let Some(cuts) = physical_cuts::scoped_bridge_facts(&graph, cs::BRIDGE_SAMPLE, true, &scopes)
    else {
        return Ok(None);
    };
    let Some(bridges) = physical_cuts::summarize_bridge_facts(&cuts, |domain| {
        evidence
            .get(domain as usize)
            .map(|facts| Vocabulary::of(&facts.kinds))
    })?
    else {
        return Ok(None);
    };
    let report = DesignRows {
        has_physical_partitions: true,
        bridge_uses_physical_cuts: true,
        full_mesh: Ok(aligned_full_mesh(cx, domains, &evidence)?),
        fabric_only: Ok(fabric_only),
        partitions: Ok(partitions),
        bridges: Ok(bridges),
        degree: degree_row(cx, model)?,
        cable_reach: cable_reach_row(cx, model)?,
        placement: placement_row(cx, model)?,
    };
    Ok(report
        .listed()
        .iter()
        .all(|(_, error)| error.is_none())
        .then_some(report))
}

/// Count the members of the inferred scope that share a reachability obligation.
fn attached_inferred_nics(fc: &FabricComponents) -> Option<u128> {
    let [domain] = fc.domains.as_slice() else {
        return None;
    };
    (!domain.declared && domain.unattached == 0).then_some(domain.members)
}

fn global_inferred_nics(fc: &FabricComponents) -> Option<u128> {
    (fc.lone == 0).then(|| attached_inferred_nics(fc)).flatten()
}

struct InferredConnectivity {
    partition: Option<cs::PartitionSummary>,
    nics: usize,
    fabric_connected: bool,
}

/// Prove one component holds every inferred NIC, even when the fabric
/// joins a device interior. A disconnected switching component affects
/// partitions independently of the NIC reachability proof.
fn connected_inferred_fabric(
    cx: &BuildCx<'_>,
    model: &Model,
    fc: &FabricComponents,
) -> Result<Option<InferredConnectivity>> {
    use crate::term_graph::{
        connectivity::{Engine, KIND_ENDPOINT, KIND_SWITCH, KIND_VERTEX},
        folds,
        local_graph::{LocalGraphs, PhysicalKind},
        network,
    };
    // An attached single NIC has the same global inferred scope. Its physical
    // component and the membership of every switching vertex are still proved below.
    let skeleton_nics = global_inferred_nics(fc).filter(|&nics| nics != 0);
    if skeleton_nics.is_none()
        && (fc.unsupported.is_none() || !cx.get::<super::domains::Domains>(Whole)?.is_empty())
    {
        return Ok(None);
    }
    let (mut rows, mut partition_rows) = folds::physical_rows_and_partition_rows(cx, model)?;
    network::mark_inferred_nics(&mut rows);
    if let Some(partition_rows) = &mut partition_rows {
        network::mark_inferred_nics(partition_rows);
    }
    let graph = LocalGraphs::from_rows(
        partition_rows.as_deref().unwrap_or(&rows),
        i64::from(model.root.0),
    )?;
    let nics = match skeleton_nics {
        Some(nics) => nics,
        None => {
            let total = nic_port_count(cx)?;
            let incidence = graph.inferred_nic_incidence();
            if total == 0 || incidence.attached != total || incidence.unattached != 0 {
                return Ok(None);
            }
            total
        }
    };
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let mut terms = graph.physical_terms();
    for (&id, &local) in &graph.ids {
        let key = TermKey(u32::try_from(id)?);
        let base = model.terms[&key].variant_of.unwrap_or(key);
        terms[local]
            .weights
            .retain(|(_, kind, _, _)| *kind != KIND_SWITCH);
        if order
            .device(base)
            .is_some_and(|device| device.seq == super::flat_order::Seq::Switch)
        {
            for (vertex, info) in graph.info[local][..graph.own_vertices[local] as usize]
                .iter()
                .enumerate()
            {
                // A stored pin can also be a non-fabric device terminal (for example,
                // an AC inlet). The private interior vertices have no such pin.
                if info.pin.is_some() || info.physical_kind == PhysicalKind::Crossbar {
                    terms[local]
                        .weights
                        .push((vertex as u32, KIND_SWITCH, 0, 1));
                }
            }
        }
    }
    terms[graph.root].ports.clear();
    let physical = Engine::default().summarize(&terms, graph.root, &[]);
    let mut relevant = None;
    let mut other_switch_component = false;
    let mut idle = 0u128;
    for (counts, &copies) in &physical.closed_by_counts {
        let vertices = counts.get(&(KIND_VERTEX, 0)).copied().unwrap_or(0);
        let endpoints = counts.get(&(KIND_ENDPOINT, 0)).copied().unwrap_or(0);
        if endpoints == 0 {
            if counts.keys().any(|(kind, _)| *kind == KIND_SWITCH) {
                other_switch_component = true;
            } else if vertices != 0 {
                idle += copies;
            }
            continue;
        }
        if relevant.is_some() || vertices == 0 || copies != 1 || endpoints != nics {
            return Ok(None);
        }
        relevant = Some(vertices);
    }
    let Some(vertices) = relevant else {
        return Ok(None);
    };
    let connected = network::connected_nics(cx, model, &rows)?.is_some_and(|net| {
        net.closed_by_counts
            .iter()
            .any(|(weights, count)| *count == 1 && weights.get(&(KIND_ENDPOINT, 0)) == Some(&nics))
    });
    let partition = if other_switch_component {
        None
    } else {
        Some(cs::PartitionSummary::Connected {
            num_components: 1,
            vertices: u64::try_from(vertices)?,
            components_without_endpoints_or_switches: usize::try_from(idle)?,
        })
    };
    Ok(Some(InferredConnectivity {
        partition,
        nics: usize::try_from(nics)?,
        fabric_connected: connected,
    }))
}

/// The inferred empty scope still has a switch reachability subject. Group the physical
/// components that share a switch owner, while the partition row uses physical edges alone.
fn nicless_design_rows(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &super::domains::DomainSet,
) -> Result<DesignRows> {
    use crate::term_graph::{
        connectivity::{Engine, KIND_SWITCH},
        folds,
        local_graph::LocalGraphs,
    };
    use fabric_verilog::specification::ComponentKind;

    let (rows, partition_rows) = folds::physical_rows_and_partition_rows(cx, model)?;
    let root = i64::from(model.root.0);
    let graph = LocalGraphs::from_rows(&rows, root)?;
    let partition_graph = partition_rows
        .map(|rows| LocalGraphs::from_owned_rows(rows, root))
        .transpose()?;
    let partition_view = partition_graph.as_ref().unwrap_or(&graph);
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let counts = placements(cx);
    let mut computes = 0;
    for key in cx.ids().keys() {
        if cx.kind(key)? == Some(ComponentKind::Computer) {
            computes += counts[key.0 as usize];
        }
    }
    let mut grouped = graph.physical_terms();
    let mut ordinary = vec![Vec::new(); graph.terms.len()];
    let mut switching = vec![Vec::new(); graph.terms.len()];
    for (&id, &local) in &graph.ids {
        let key = TermKey(u32::try_from(id)?);
        let base = model.terms[&key].variant_of.unwrap_or(key);
        let term = &mut grouped[local];
        term.weights.retain(|(_, kind, _, _)| *kind != KIND_SWITCH);
        if cx.kind(base)? != Some(ComponentKind::Switch) {
            continue;
        }
        // The physical graph stores a component's interior in its enclosing term. Only the
        // device's own ports and hub belong to the switch in the flat hierarchy.
        use crate::term_graph::local_graph::PhysicalKind;
        switching[local] = graph.info[local][..graph.own_vertices[local] as usize]
            .iter()
            .enumerate()
            .filter(|(_, vertex)| {
                matches!(
                    vertex.physical_kind,
                    PhysicalKind::Port | PhysicalKind::Crossbar
                )
            })
            .map(|(index, _)| index as u32)
            .collect();
        if order.device(base).is_some_and(|device| device.nvswitch) {
            continue;
        }
        let Some((&first, rest)) = switching[local].split_first() else {
            continue;
        };
        ordinary[local] = switching[local].clone();
        term.weights.push((first, KIND_SWITCH, 0, 1));
        term.edges
            .extend(rest.iter().map(|&vertex| (first, vertex, 0)));
    }
    grouped[graph.root].ports.clear();
    let summary = Engine::default().summarize(&grouped, graph.root, &[]);
    drop(grouped);
    let group_count: u128 = summary
        .closed_by_counts
        .iter()
        .filter(|(counts, _)| counts.keys().any(|(kind, _)| *kind == KIND_SWITCH))
        .map(|(_, &n)| n)
        .sum();
    let switch_devices = usize::try_from(
        summary
            .closed_counts
            .get(&(KIND_SWITCH, 0))
            .copied()
            .unwrap_or(0),
    )?;
    let mut partitions = internal_partitions(
        cx,
        model,
        domains,
        partition_view,
        Some(&switching),
        partition_graph.is_some(),
    )?;
    let partition_mismatch = matches!(partitions, Some(cs::PartitionSummary::Mismatch { .. }));
    let components = if group_count > 1 || (partition_mismatch && partition_graph.is_none()) {
        switch_memberships(cx, model, &graph, &ordinary)?
    } else {
        Vec::new()
    };
    let outcome = if group_count > 1 {
        let outcome = cs::nicless_outcome(&components, usize::try_from(computes)?);
        anyhow::ensure!(
            matches!(&outcome, cs::ReachabilityOutcome::NiclessDisconnected { groups, .. }
            if *groups as u128 == group_count),
            "switch memberships disagree with the structural group fold"
        );
        outcome
    } else if switch_devices == 0 && computes == 0 {
        cs::ReachabilityOutcome::NoSubject
    } else if computes != 0 {
        cs::ReachabilityOutcome::NiclessComputeUnassessed {
            compute_devices: usize::try_from(computes)?,
            switch_devices,
        }
    } else {
        cs::ReachabilityOutcome::NiclessConnected { switch_devices }
    };
    if let Some(cs::PartitionSummary::Mismatch { cut, .. }) = &mut partitions {
        let memberships = if partition_graph.is_some() {
            switch_memberships(cx, model, partition_view, &ordinary)?
        } else {
            components
        };
        *cut = nicless_partition_cut(memberships);
    }
    drop(partition_graph);
    drop(graph);
    let bridges = physical_bridge_summary(cx, model, domains, &[], rows, None, false)?;
    Ok(DesignRows {
        has_physical_partitions: partitions.is_some(),
        bridge_uses_physical_cuts: bridges.is_some(),
        full_mesh: Ok(cs::ReachabilitySummary {
            row: cs::ReachabilityRow::FullMesh,
            outcome,
        }),
        fabric_only: Ok(cs::ReachabilitySummary {
            row: cs::ReachabilityRow::FabricOnly,
            outcome: cs::ReachabilityOutcome::NoNicEndpoints,
        }),
        partitions: partitions.ok_or_else(|| {
            "the physical switch partition cut cannot be named from its placement contexts"
                .to_owned()
        }),
        bridges: bridges.ok_or_else(|| "the physical cable cut cannot be composed".to_owned()),
        degree: degree_row(cx, model)?,
        cable_reach: cable_reach_row(cx, model)?,
        placement: placement_row(cx, model)?,
    })
}

/// Project only ordinary switch owners and their physical component memberships for a
/// disconnected report. A term's inner vertices are summarized once, then boundary wires
/// carry component identities to its relevant child placements.
fn switch_memberships(
    cx: &BuildCx<'_>,
    model: &Model,
    graph: &crate::term_graph::local_graph::LocalGraphs,
    ordinary: &[Vec<u32>],
) -> Result<Vec<(String, std::collections::BTreeSet<usize>)>> {
    use crate::term_graph::connectivity::{Engine, TermId};
    use crate::term_graph::local_graph::LocalGraphs;
    use fabric_verilog::identity::HierarchyPath;

    fn contains_switch(
        graph: &LocalGraphs,
        term: TermId,
        ordinary: &[Vec<u32>],
        memo: &mut [Option<bool>],
    ) -> bool {
        if let Some(found) = memo[term] {
            return found;
        }
        let found = !ordinary[term].is_empty()
            || graph.terms[term]
                .children
                .iter()
                .any(|child| contains_switch(graph, child.term, ordinary, memo));
        memo[term] = Some(found);
        found
    }

    struct Walk<'a> {
        cx: &'a BuildCx<'a>,
        base_terms: Vec<TermKey>,
        graph: &'a LocalGraphs,
        ordinary: &'a [Vec<u32>],
        contains: Vec<Option<bool>>,
        roots: Vec<Option<Vec<usize>>>,
        engine: Engine,
        next: usize,
        members: Vec<(HierarchyPath, std::collections::BTreeSet<usize>)>,
    }

    impl Walk<'_> {
        fn visit(&mut self, term: TermId, path: &mut HierarchyPath, exterior: &[Option<usize>]) {
            if !contains_switch(self.graph, term, self.ordinary, &mut self.contains) {
                return;
            }
            let roots = self.roots[term]
                .get_or_insert_with(|| self.engine.local_component_roots(&self.graph.terms, term));
            let local = &self.graph.terms[term];
            let mut component_ids = HashMap::new();
            for (&port, &outside) in local.ports.iter().zip(exterior) {
                if let Some(outside) = outside {
                    let old = component_ids.insert(roots[port as usize], outside);
                    debug_assert!(old.is_none_or(|known| known == outside));
                }
            }
            let mut global_id = |vertex: usize| {
                *component_ids.entry(roots[vertex]).or_insert_with(|| {
                    let id = self.next;
                    self.next += 1;
                    id
                })
            };
            if !self.ordinary[term].is_empty() {
                let component_ids = self.ordinary[term]
                    .iter()
                    .map(|&vertex| global_id(vertex as usize))
                    .collect();
                self.members.push((path.clone(), component_ids));
            }
            let mut children = Vec::new();
            for (index, placement) in local.children.iter().enumerate() {
                if !contains_switch(
                    self.graph,
                    placement.term,
                    self.ordinary,
                    &mut self.contains,
                ) {
                    continue;
                }
                for run in &placement.runs {
                    for offset in 0..run.len {
                        let cell = self.graph.cell_of(term, index, run.start + offset);
                        let exterior: Vec<_> = run
                            .wires
                            .iter()
                            .map(|wire| {
                                wire.map(|w| global_id((w.base + w.step * offset as i64) as usize))
                            })
                            .collect();
                        children.push((placement.term, cell, exterior));
                    }
                }
            }
            for (child, cell, exterior) in children {
                let before = path.0.len();
                path.0.extend_from_slice(
                    self.cx
                        .ids()
                        .paths(self.base_terms[term])
                        .segments(LocalCell(cell)),
                );
                self.visit(child, path, &exterior);
                path.0.truncate(before);
            }
        }
    }

    let len = graph.terms.len();
    let mut base_terms = vec![model.root; len];
    for (&id, &local) in &graph.ids {
        let key = TermKey(u32::try_from(id)?);
        base_terms[local] = model.terms[&key].variant_of.unwrap_or(key);
    }
    let mut walk = Walk {
        cx,
        base_terms,
        graph,
        ordinary,
        contains: vec![None; len],
        roots: vec![None; len],
        engine: Engine::default(),
        next: 0,
        members: Vec::new(),
    };
    walk.visit(graph.root, &mut HierarchyPath::default(), &[]);
    walk.members.sort_by(|(a, _), (b, _)| a.cmp(b));
    Ok(walk
        .members
        .into_iter()
        .map(|(path, components)| (path.canonical(), components))
        .collect())
}

fn nicless_partition_cut(
    owners: Vec<(String, std::collections::BTreeSet<usize>)>,
) -> Option<cs::CutSummary> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut devices = BTreeMap::<usize, BTreeSet<String>>::new();
    for (owner, components) in owners {
        for component in components {
            devices.entry(component).or_default().insert(owner.clone());
        }
    }
    let total = devices.len();
    if total < 2 {
        return None;
    }
    let mut listed: Vec<_> = devices.into_values().collect();
    listed.sort();
    let vocabulary = Vocabulary::of(&BTreeSet::new());
    Some(cs::CutSummary {
        total,
        listed: listed
            .into_iter()
            .take(cs::CUT_COMPONENTS)
            .map(|devices| cs::CutComponent {
                devices: devices.into_iter().collect(),
                member_count: 0,
                member_sample: Vec::new(),
            })
            .collect(),
        devices_word: vocabulary.devices,
        members_word: vocabulary.members,
    })
}

/// Compose physical partitions through the same typed internal links used by saved readers.
fn internal_partitions(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &super::domains::DomainSet,
    graph: &crate::term_graph::local_graph::LocalGraphs,
    nicless_switch_vertices: Option<&[Vec<u32>]>,
    logical_incidence_complete: bool,
) -> Result<Option<cs::PartitionSummary>> {
    use crate::term_graph::connectivity::{Engine, KIND_ENDPOINT, KIND_SWITCH, KIND_VERTEX};
    use fabric_verilog::specification::ComponentKind;

    let mut terms = graph.physical_terms();
    let mut owned_switch_vertices = Vec::new();
    for (&id, &local) in &graph.ids {
        let key = TermKey(u32::try_from(id)?);
        let base = model.terms[&key].variant_of.unwrap_or(key);
        if cx.kind(base)? != Some(ComponentKind::Switch) {
            continue;
        }
        // The flat partition subject is the owner of a vertex. A switch's power terminal can
        // be in another component than its network crossbar without ceasing to be a switch port.
        terms[local]
            .weights
            .retain(|(_, kind, _, _)| *kind != KIND_SWITCH);
        let mut mark = |vertex| -> Result<()> {
            if nicless_switch_vertices.is_some() {
                terms[local].weights.push((vertex, KIND_SWITCH, 0, 1));
                return Ok(());
            }
            owned_switch_vertices.push(key);
            let marker = u32::try_from(owned_switch_vertices.len())?;
            terms[local].weights.push((vertex, KIND_SWITCH, marker, 1));
            Ok(())
        };
        if let Some(owned) = nicless_switch_vertices {
            for &vertex in &owned[local] {
                mark(vertex)?;
            }
        } else {
            for vertex in 0..graph.own_vertices[local] {
                mark(vertex)?;
            }
        }
    }
    terms[graph.root].ports.clear();
    let summary = Engine::default().summarize(&terms, graph.root, &[]);
    let mut sizes = Vec::new();
    let mut idle = 0;
    let mut domain_components = vec![(0u128, 0u128); domains.classes.len()];
    let mut components = Vec::new();
    let mut all_contract_components_align = true;
    for (counts, n) in summary.closed_by_counts {
        let vertices = counts.get(&(KIND_VERTEX, 0)).copied().unwrap_or(0);
        let mut endpoints = counts
            .iter()
            .filter(|((kind, _), _)| *kind == KIND_ENDPOINT);
        let endpoint = endpoints
            .next()
            .map(|((_, domain), &count)| (*domain as usize, count));
        let has_switch = counts.keys().any(|(kind, _)| *kind == KIND_SWITCH);
        if !has_switch && endpoint.is_none() {
            if vertices != 0 {
                idle += n;
            }
            continue;
        }
        if vertices == 0
            || endpoints.next().is_some()
            || (!domains.is_empty() && sizes.len() as u128 + n > MAX_COMPONENTS)
        {
            return Ok(None);
        }
        all_contract_components_align &= endpoint.is_some();
        if let Some((domain, count)) = endpoint {
            if domain >= domain_components.len() || count > domains.len(domain) {
                return Ok(None);
            }
            domain_components[domain].0 += n;
            domain_components[domain].1 += n * count;
        }
        sizes.extend(std::iter::repeat_n(
            u64::try_from(vertices)?,
            usize::try_from(n)?,
        ));
        components.push((counts, n, endpoint));
    }
    if domain_components
        .iter()
        .enumerate()
        .any(|(d, &(_, count))| count != domains.len(d) * domains.classes[d].count)
    {
        return Ok(None);
    }
    let components_without_endpoints_or_switches = usize::try_from(idle)?;
    if sizes.len() <= 1 {
        return Ok(Some(cs::PartitionSummary::Connected {
            num_components: sizes.len(),
            vertices: sizes.iter().sum(),
            components_without_endpoints_or_switches,
        }));
    }
    if domain_components
        .iter()
        .zip(&domains.classes)
        .any(|(&(n, _), class)| n != class.count)
    {
        return Ok(None);
    }
    let declared_domains = usize::try_from(
        domains
            .classes
            .iter()
            .map(|class| class.count)
            .sum::<u128>(),
    )?;
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    if domains.is_empty() {
        return Ok(Some(cs::PartitionSummary::Mismatch {
            global: true,
            num_components: sizes.len(),
            component_sizes: sizes,
            declared_domains: 1, // The persisted inferred global scope has one empty domain.
            origin: cs::SummaryOrigin::Inferred,
            components_without_endpoints_or_switches,
            // The NIC-less caller names affected switch owners by physical component.
            cut: None,
        }));
    }
    if !all_contract_components_align {
        if declared_domains != domains.classes.len() {
            return Ok(None);
        }
        let cut =
            match named_partition_cut(cx, model, domains, &owned_switch_vertices, &components)? {
                Some(cut) => Some(cut),
                None => declared_nvlink::cut(
                    cx,
                    model,
                    domains,
                    graph,
                    &terms,
                    &owned_switch_vertices,
                    &components,
                    logical_incidence_complete,
                )?,
            };
        let Some(cut) = cut else {
            return Ok(None);
        };
        return Ok(Some(cs::PartitionSummary::Mismatch {
            global: false,
            num_components: sizes.len(),
            component_sizes: sizes,
            declared_domains,
            origin: cs::SummaryOrigin::Authored,
            components_without_endpoints_or_switches,
            cut: Some(cut),
        }));
    }
    Ok(Some(cs::PartitionSummary::Aligned {
        num_components: sizes.len(),
        component_sizes: sizes,
        declared_domains,
        origin: cs::SummaryOrigin::Authored,
        named_sample: partition_domain_sample(cx, domains),
        alone_domains: usize::try_from(
            (0..domains.classes.len())
                .filter(|&d| domains.len(d) < 2)
                .map(|d| domains.classes[d].count)
                .sum::<u128>(),
        )?,
        components_without_endpoints_or_switches,
    }))
}

fn partition_domain_sample(cx: &BuildCx<'_>, domains: &super::domains::DomainSet) -> Vec<String> {
    let mut named_sample = Vec::new();
    for index in 0..domains.classes.len() {
        named_sample.extend(
            domains
                .text_sample(cx, index, cs::PARTITION_SAMPLE_DOMAINS)
                .into_iter()
                .map(|ordinal| domains.instance_key(cx, index, ordinal)),
        );
    }
    named_sample.sort_unstable();
    named_sample
        .into_iter()
        .take(cs::PARTITION_SAMPLE_DOMAINS)
        .map(|key| name_of(&key))
        .collect()
}

/// Name partitions that hold an entire domain or only switches. A marker stands for one local
/// switch vertex. Its presence at every placement of the vertex's term identifies the complete
/// switch owner set without expanding the graph.
fn named_partition_cut(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &super::domains::DomainSet,
    owned_switch_vertices: &[TermKey],
    components: &[(
        crate::term_graph::connectivity::Counts,
        u128,
        Option<(usize, u128)>,
    )],
) -> Result<Option<cs::CutSummary>> {
    named_component_cut(
        cx,
        model,
        owned_switch_vertices,
        components,
        || {
            let evidence = domain_evidence(cx, model, domains)?;
            Ok(Vocabulary::of(
                &evidence.first().context("partition has no domain")?.kinds,
            ))
        },
        |domain, count| {
            (0..count)
                .map(|position| domains.member_at(cx, domain, 0, position))
                .collect()
        },
    )
}

fn named_component_cut(
    cx: &BuildCx<'_>,
    model: &Model,
    owned_switch_vertices: &[TermKey],
    components: &[(
        crate::term_graph::connectivity::Counts,
        u128,
        Option<(usize, u128)>,
    )],
    vocabulary: impl FnOnce() -> Result<Vocabulary>,
    member_paths: impl Fn(usize, u128) -> Result<Vec<String>>,
) -> Result<Option<cs::CutSummary>> {
    use crate::term_graph::connectivity::KIND_SWITCH;
    use std::collections::BTreeSet;

    let mut paths: HashMap<TermKey, Vec<String>> = HashMap::new();
    let mut listed = Vec::new();
    let limit = MAX_ISLAND_CUT as usize + 1;
    for (counts, n, endpoint) in components {
        if *n != 1 {
            return Ok(None);
        }
        let mut devices = BTreeSet::new();
        for (&(kind, marker), &count) in counts {
            if kind != KIND_SWITCH {
                continue;
            }
            let Some(term) = marker
                .checked_sub(1)
                .and_then(|m| owned_switch_vertices.get(m as usize))
            else {
                return Ok(None);
            };
            let names = match paths.entry(*term) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(placements_of(cx, model, *term, limit)?)
                }
            };
            if names.len() >= limit || names.len() as u128 != count {
                return Ok(None);
            }
            devices.extend(names.iter().cloned());
        }
        let (member_count, member_sample) = if let Some((domain, count)) = *endpoint {
            let members = member_paths(domain, count.min(cs::CUT_MEMBER_DETAILS as u128))?;
            (usize::try_from(count)?, members)
        } else {
            (0, Vec::new())
        };
        listed.push(cs::CutComponent {
            devices: devices.into_iter().collect(),
            member_count,
            member_sample,
        });
    }
    listed.sort_by(|a, b| {
        b.member_count
            .cmp(&a.member_count)
            .then_with(|| a.devices.cmp(&b.devices))
    });
    let total = listed.len();
    listed.truncate(cs::CUT_COMPONENTS);
    let vocabulary = vocabulary()?;
    Ok(Some(cs::CutSummary {
        total,
        listed,
        devices_word: vocabulary.devices,
        members_word: vocabulary.members,
    }))
}

#[derive(Default)]
struct DomainEvidence {
    kinds: std::collections::BTreeSet<MemberKind>,
    nics: u128,
    lone_nic: Option<String>,
}

/// Resolve domain vocabulary and NIC counts from typed terminal runs.
fn domain_evidence(
    cx: &BuildCx<'_>,
    model: &Model,
    set: &super::domains::DomainSet,
) -> Result<Vec<DomainEvidence>> {
    use super::{domains, parts, wiring::Structure};
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let mut domains: Vec<_> = (0..set.classes.len())
        .map(|_| DomainEvidence::default())
        .collect();
    for row in domains::domain_pin_table(model, model)? {
        let at = row.levels.last().map_or(row.term, |hop| {
            model.child(hop.parent, LocalCell(hop.run.start))
        });
        if cx.kind(at)? == Some(fabric_verilog::specification::ComponentKind::Computer)
            && order
                .device(at)
                .is_some_and(|d| d.slots.get(&row.tail).is_some_and(|slot| *slot < d.ports))
        {
            let facts = &mut domains[row.domain];
            let count = super::placement_runs::count(&row.levels);
            if facts.nics == 0 && count == 1 && set.len(row.domain) != 1 {
                facts.lone_nic = Some(domains::relative_domain_box_member(model, &row));
            } else {
                facts.lone_nic = None;
            }
            facts.kinds.insert(MemberKind::Nic);
            facts.nics += count;
            continue;
        }
        let bound = cx.get::<parts::Bound>(at)?;
        if let Some(bound) = parts::bound_of(&bound) {
            let protocols = crate::verilog_hops::terminal_protocol_names(bound, &row.tail)?;
            domains[row.domain]
                .kinds
                .extend(protocols.into_iter().map(MemberKind::Protocol));
        }
    }
    Ok(domains)
}

fn aligned_full_mesh(
    cx: &BuildCx<'_>,
    set: &super::domains::DomainSet,
    evidence: &[DomainEvidence],
) -> Result<cs::ReachabilitySummary> {
    let mut assessed = Vec::new();
    let mut alone = Vec::new();
    let mut assessed_total = 0u128;
    let mut alone_total = 0u128;
    for (index, class) in set.classes.iter().enumerate() {
        let (total, sample, limit) = match set.len(index) {
            0 => continue,
            1 => (&mut alone_total, &mut alone, cs::REACHABILITY_SAMPLE_ALONE),
            _ => (
                &mut assessed_total,
                &mut assessed,
                cs::REACHABILITY_SAMPLE_DOMAINS,
            ),
        };
        *total += class.count;
        sample.extend(
            set.text_sample(cx, index, limit)
                .into_iter()
                .map(|ordinal| (set.instance_key(cx, index, ordinal), index, ordinal)),
        );
    }
    let order = |a: &(String, usize, u128), b: &(String, usize, u128)| a.0.cmp(&b.0);
    assessed.sort_by(order);
    alone.sort_by(order);
    Ok(cs::ReachabilitySummary {
        row: cs::ReachabilityRow::FullMesh,
        outcome: cs::ReachabilityOutcome::Reachable(cs::ReachablePass {
            global: false,
            origin: cs::SummaryOrigin::Authored,
            global_endpoints: None,
            assessed_total: usize::try_from(assessed_total)?,
            assessed_sample: assessed
                .into_iter()
                .take(cs::REACHABILITY_SAMPLE_DOMAINS)
                .map(|(key, index, _)| {
                    Ok(cs::DomainFacts {
                        name: Some(name_of(&key)),
                        members: Vocabulary::of(&evidence[index].kinds).members,
                        count: usize::try_from(set.len(index))?,
                    })
                })
                .collect::<Result<_>>()?,
            alone_total: usize::try_from(alone_total)?,
            alone_members: alone
                .first()
                .map(|(_, index, _)| Vocabulary::of(&evidence[*index].kinds).members),
            alone_sample_paths: alone
                .iter()
                .take(cs::REACHABILITY_SAMPLE_ALONE)
                .map(|&(_, index, ordinal)| set.member_at(cx, index, ordinal, 0))
                .collect::<Result<_>>()?,
            other_domains_total: 0,
            other_domains_sample: Vec::new(),
        }),
    })
}

// Multiple members of a repeated open domain could be grouped with the
// wrong placement. One member per declaration makes the placed membership
// unambiguous whenever each physical component holds one whole domain.
fn component_weights_identify_domains(domains: &super::domains::DomainSet) -> bool {
    !domains.is_empty()
        && domains
            .classes
            .iter()
            .enumerate()
            .all(|(i, class)| class.count == 1 || domains.len(i) == 1)
}

fn connected_fabric_only(
    cx: &BuildCx<'_>,
    set: &super::domains::DomainSet,
    evidence: &[DomainEvidence],
    graph: &crate::term_graph::local_graph::LocalGraphs,
    separated_physical_owners: bool,
) -> Result<Option<cs::ReachabilitySummary>> {
    use crate::term_graph::connectivity::{Engine, KIND_ENDPOINT};
    let mut engine = Engine::default();
    let summary = engine.summarize(&graph.terms, graph.root, &[]);
    let copies = placements(cx);
    let row = cs::ReachabilityRow::FabricOnly;
    let mut assessed = Vec::new();
    let mut alone = Vec::new();
    let mut other = Vec::new();
    let mut assessed_total = 0u128;
    let mut alone_total = 0u128;
    let mut other_total = 0u128;
    let mut connected = vec![(0u128, 0u128); evidence.len()];
    for (counts, n) in &summary.closed_by_counts {
        for (&(kind, domain), &count) in counts {
            if kind == KIND_ENDPOINT {
                connected[domain as usize].0 += n;
                connected[domain as usize].1 += n * count;
            }
        }
    }
    let nic_members = nic_vocabulary().members;
    for (i, ((class, facts), &(components, nics))) in
        set.classes.iter().zip(evidence).zip(&connected).enumerate()
    {
        let per_owner = facts.nics;
        if per_owner.checked_mul(class.count) != Some(nics)
            || (nics > 0 && components != class.count)
        {
            return Ok(None);
        }
        // Equal component sizes at the root alone do not prove which placement
        // contributed each NIC. All members of a repeated declaration must close
        // together in its own physical fabric component before crossing the owner.
        if !separated_physical_owners && class.count > 1 && per_owner > 0 && set.len(i) != 1 {
            let super::domains::ClassBody::Decl(decl) = class.body else {
                return Ok(None);
            };
            let decl = &set.decls[decl];
            let Some(&owner) = graph.ids.get(&i64::from(decl.term.0)) else {
                return Ok(None);
            };
            if decl.scope.is_some() || copies[decl.term.0 as usize] != class.count {
                return Ok(None);
            }
            let local = engine.summarize(&graph.terms, owner, &[]);
            let domain = u32::try_from(i)?;
            if local.closed_counts.get(&(KIND_ENDPOINT, domain)) != Some(&per_owner)
                || local
                    .closed_components
                    .get(&(KIND_ENDPOINT, domain, per_owner))
                    != Some(&1)
            {
                return Ok(None);
            }
        }
        if per_owner >= 2 {
            assessed_total += class.count;
            for ordinal in set.text_sample(cx, i, cs::REACHABILITY_SAMPLE_DOMAINS) {
                let key = set.instance_key(cx, i, ordinal);
                let facts = cs::DomainFacts {
                    name: Some(name_of(&key)),
                    members: nic_members.clone(),
                    count: usize::try_from(per_owner)?,
                };
                assessed.push((key, facts));
            }
        } else if per_owner == 1 {
            alone_total += class.count;
            alone.extend(
                set.text_sample(cx, i, cs::REACHABILITY_SAMPLE_ALONE)
                    .into_iter()
                    .map(|ordinal| (set.instance_key(cx, i, ordinal), i, ordinal)),
            );
        } else {
            other_total += class.count;
            other.extend(
                set.text_sample(cx, i, cs::REACHABILITY_SAMPLE_OTHER_DOMAINS)
                    .into_iter()
                    .map(|ordinal| set.instance_key(cx, i, ordinal)),
            );
        }
    }
    if assessed.is_empty() && alone.is_empty() {
        return Ok(Some(cs::ReachabilitySummary {
            row,
            outcome: cs::ReachabilityOutcome::NoNicEndpoints,
        }));
    }
    // Flat reports use the authored graph's domain-key order.
    assessed.sort_by(|a, b| a.0.cmp(&b.0));
    alone.sort_by(|a, b| a.0.cmp(&b.0));
    other.sort_unstable();
    Ok(Some(cs::ReachabilitySummary {
        row,
        outcome: cs::ReachabilityOutcome::Reachable(cs::ReachablePass {
            global: false,
            origin: cs::SummaryOrigin::Authored,
            global_endpoints: None,
            assessed_total: usize::try_from(assessed_total)?,
            assessed_sample: assessed
                .into_iter()
                .take(cs::REACHABILITY_SAMPLE_DOMAINS)
                .map(|(_, facts)| facts)
                .collect(),
            alone_total: usize::try_from(alone_total)?,
            alone_members: (!alone.is_empty()).then_some(nic_members),
            alone_sample_paths: alone
                .into_iter()
                .take(cs::REACHABILITY_SAMPLE_ALONE)
                .map(|(_, index, ordinal)| {
                    if set.len(index) == 1 {
                        return set.member_at(cx, index, ordinal, 0);
                    }
                    let nic = evidence[index]
                        .lone_nic
                        .as_deref()
                        .context("a mixed domain with one NIC has no typed member path")?;
                    let chain =
                        super::placement_runs::chain_at(&set.classes[index].context, ordinal);
                    let placement = super::constraints::render_chain(cx.ids(), &chain);
                    Ok(if placement.is_empty() {
                        nic.to_owned()
                    } else {
                        format!("{placement}/{nic}")
                    })
                })
                .collect::<Result<_>>()?,
            other_domains_total: usize::try_from(other_total)?,
            other_domains_sample: other
                .into_iter()
                .take(cs::REACHABILITY_SAMPLE_OTHER_DOMAINS)
                .map(|key| name_of(&key))
                .collect(),
        }),
    }))
}

/// Count cut losses within each declaring placement using its actual routed cables.
fn repeated_physical_bridges(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &super::domains::DomainSet,
) -> Result<Option<cs::BridgeSummary>> {
    // Direct route identities survive an inherited wiring change. The
    // general family-restoration proof may decline a placed variant.
    let direct = if !model.variant_contexts.is_empty() && !has_passive_routes(model) {
        repeated_physical_bridge_cuts(cx, model, domains, cs::BRIDGE_SAMPLE, true)?
    } else {
        None
    };
    let Some((cuts, evidence)) = (match direct {
        Some(proof) => Some(proof),
        None => repeated_physical_bridge_cuts(cx, model, domains, cs::BRIDGE_SAMPLE, false)?,
    }) else {
        return Ok(None);
    };
    crate::term_graph::physical_cuts::summarize_bridge_facts(&cuts, |domain| {
        evidence
            .get(domain as usize)
            .map(|facts| Vocabulary::of(&facts.kinds))
    })
}

fn stored_domain_classes_match(model: &Model, domains: &DomainSet) -> Result<bool> {
    let stored = super::domains::domain_summaries(model, model)?;
    Ok(stored.len() == domains.classes.len()
        && stored.iter().zip(&domains.classes).all(|(stored, source)| {
            stored.first_key == source.first_key
                && stored.count == source.count
                && stored.members == domains.len(stored.class)
        }))
}

fn repeated_physical_bridge_cuts(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &super::domains::DomainSet,
    sample: usize,
    direct: bool,
) -> Result<Option<(crate::term_graph::physical_cuts::Cuts, Vec<DomainEvidence>)>> {
    use crate::term_graph::{folds, local_graph::LocalGraphs, physical_cuts};

    if !stored_domain_classes_match(model, domains)? {
        return Ok(None);
    }
    let evidence = domain_evidence(cx, model, domains)?;
    if evidence.iter().any(|domain| {
        domain.kinds.is_empty()
            || domain
                .kinds
                .contains(&MemberKind::Protocol("power".to_owned()))
    }) {
        return Ok(None);
    }
    let rows = if direct {
        if evidence
            .iter()
            .enumerate()
            .any(|(index, kind)| kind.nics != domains.len(index))
        {
            return Ok(None);
        }
        folds::physical_rows(cx, model)?
    } else {
        let Some(rows) = folds::physical_rows_with_route_units(cx, model)? else {
            return Ok(None);
        };
        rows
    };
    let graph = LocalGraphs::from_rows(&rows, i64::from(model.root.0))?;
    let Some(scopes) = physical_cuts::bridge_domain_scopes(model, &graph, &rows)? else {
        return Ok(None);
    };
    Ok(
        physical_cuts::scoped_bridge_facts(&graph, sample, direct, &scopes)
            .map(|cuts| (cuts, evidence)),
    )
}

/// Reuse the exact physical cut fold for a sample whose complete attachment
/// count agrees with the legacy analysis. Routes with unstated local unit
/// identity stay with the existing route walker.
pub(super) fn direct_attachment_sample(
    cx: &BuildCx<'_>,
    model: &Model,
    attachments: u128,
    sample: usize,
) -> Result<Option<Vec<String>>> {
    if attachments == 0 {
        return Ok(Some(Vec::new()));
    }
    let domains = cx.get::<super::domains::Domains>(Whole)?;
    if !domains.classes.iter().any(|class| class.count > 1)
        || has_passive_routes(model)
        || model.rows.keys().any(|key| {
            matches!(
                key.table,
                Table::TopoInstances | Table::TopoLogicalLinks | Table::PowerParts
            )
        })
        || model.terms.values().any(|term| term.variant_of.is_some())
    {
        return Ok(None);
    }
    let Some((cuts, _)) = repeated_physical_bridge_cuts(cx, model, &domains, sample, true)? else {
        return Ok(None);
    };
    if cuts.attachment != attachments
        || cuts.attachment_sample.len() as u128 != attachments.min(sample as u128)
    {
        return Ok(None);
    }
    Ok(Some(
        cuts.attachment_sample
            .iter()
            .map(|cut| cut.label())
            .collect(),
    ))
}

/// One power contract repeated in a declaring term already proved physically
/// isolated. Other power contracts could retain a feed and need joint witnesses.
fn repeated_power_scope(
    domains: &super::domains::DomainSet,
    evidence: &[DomainEvidence],
) -> Option<TermKey> {
    use super::domains::ClassBody;
    let mut power = domains
        .classes
        .iter()
        .zip(evidence)
        .filter(|(_, facts)| Vocabulary::of(&facts.kinds).conductor == "power cord");
    let (class, _) = power.next()?;
    let ClassBody::Decl(decl) = class.body else {
        return None;
    };
    let decl = &domains.decls[decl];
    (power.next().is_none() && class.count > 1 && decl.scope.is_none()).then_some(decl.term)
}

/// A bounded set of representative power witnesses for the bridge wording. The
/// check needs every member behind a sampled cut to distinguish dual-fed loads.
fn power_bridge_members(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &super::domains::DomainSet,
    evidence: &[DomainEvidence],
    witness_rows: &mut crate::term_graph::local_graph::TermRows,
    relative: bool,
) -> Result<Option<Vec<crate::term_graph::physical_cuts::PowerMember>>> {
    use crate::term_graph::{
        local_graph::{DomainRow, End},
        physical_cuts::{PowerMember, POWER_WITNESS},
    };
    use fabric_model::conductors::TerminalDirection;
    let power_domains: Vec<_> = evidence
        .iter()
        .enumerate()
        .filter_map(|(i, facts)| {
            (Vocabulary::of(&facts.kinds).conductor == "power cord").then_some(i)
        })
        .collect();
    if power_domains.iter().map(|&i| domains.len(i)).sum::<u128>() > 256 {
        return Ok(None);
    }
    let mut witnesses = Vec::new();
    for domain in power_domains {
        for position in 0..domains.len(domain) {
            let path = domains.member_at(cx, domain, 0, position)?;
            let Some(resolved) = super::constraints::resolve_from(cx, model.root, &path)? else {
                return Ok(None);
            };
            let part = resolved
                .chain
                .last()
                .map_or(model.root, |&(term, cell)| cx.ids().child(term, cell));
            let tail = &resolved.tail;
            let Some(pin) = model
                .rows_of(part, Table::Faces)
                .find(|(id, _)| super::domains::terminal_id_matches(id, tail))
                .and_then(|(_, row)| row["pin"].as_u64())
            else {
                return Ok(None);
            };
            let power = cx.get::<super::power::PowerPart>(part)?;
            let Some(power) = power.as_ref() else {
                return Ok(None);
            };
            let Some((_, terminal)) = power
                .terminals
                .iter()
                .find(|(id, _)| super::domains::terminal_id_matches(id, tail))
            else {
                return Ok(None);
            };
            let depth = if relative {
                domains.classes[domain].context.len()
            } else {
                0
            };
            let Some((prefix, local)) = resolved.chain.split_at_checked(depth) else {
                return Ok(None);
            };
            let relative_path;
            let path = if relative {
                relative_path = super::constraints::render_chain(cx.ids(), prefix);
                path.strip_prefix(&relative_path)
                    .and_then(|tail| tail.strip_prefix('/'))
                    .context("power witness is outside its declaring scope")?
            } else {
                &path
            };
            let end = End {
                path: local.iter().map(|(_, c)| c.0).collect(),
                pin: u32::try_from(pin)?,
            };
            let last = end.path.first().copied().unwrap_or(0);
            witness_rows.domains.push(DomainRow::run(
                end,
                last,
                witnesses.len() as u32,
                POWER_WITNESS,
                1,
                "",
            ));
            witnesses.push(PowerMember {
                domain: u32::try_from(domain)?,
                device: path
                    .rsplit_once('/')
                    .map_or(&path[..], |(device, _)| device)
                    .to_owned(),
                is_source: !power.conductor && terminal.direction == TerminalDirection::Output,
            });
        }
    }
    Ok(Some(witnesses))
}

/// Replay the physical bridge fold for a bounded set of power-domain witnesses.
/// Class ordinals come from the same stored declarations that derive graph domain rows.
pub fn saved_power_bridge_summary(
    stored: &crate::model_store::StoredModel,
    domains: &[super::domains::DomainSummary],
    kinds: &BTreeMap<usize, Option<BTreeSet<fabric_model::domain_words::MemberKind>>>,
    mut rows: Vec<crate::term_graph::local_graph::TermRows>,
) -> Result<Option<cs::BridgeSummary>> {
    use super::power::PartSource;
    use crate::term_graph::{
        local_graph::{DomainRow, End, LocalGraphs},
        physical_cuts::{self, PowerMember, POWER_WITNESS},
    };
    use fabric_model::conductors::TerminalDirection;
    const WITNESS_LIMIT: usize = 256;

    let model = &stored.model;
    if super::power_budget::conductor_variant_terms(model).is_none() {
        return Ok(None);
    }
    let power: Vec<_> = domains
        .iter()
        .filter(|domain| {
            kinds
                .get(&domain.class)
                .and_then(Option::as_ref)
                .is_some_and(|kinds| Vocabulary::of(kinds).conductor == "power cord")
        })
        .collect();
    if power.is_empty()
        || power.iter().map(|domain| domain.members).sum::<u128>() > WITNESS_LIMIT as u128
    {
        return Ok(None);
    }
    let root = i64::from(model.root.0);
    let witness_rows = rows
        .iter_mut()
        .find(|row| row.id == root)
        .context("the saved physical graph has no root for power witnesses")?;
    let source = super::routes::ModelSource::new(model, model);
    let names = super::root_checks::PlacementNames::new(model);
    let mut witnesses = Vec::new();
    for domain in power {
        if domain.count != 1 {
            return Ok(None);
        }
        let paths = super::domains::domain_members_page(
            model,
            model,
            domain.class,
            0,
            0,
            domain.members as usize,
        )?;
        if paths.len() as u128 != domain.members {
            return Ok(None);
        }
        for path in paths {
            let Some((device, tail)) = path.rsplit_once('/') else {
                return Ok(None);
            };
            let Some(chain) = names.find(device)? else {
                return Ok(None);
            };
            let Some(&(parent, child)) = chain.last() else {
                return Ok(None);
            };
            let part = super::wiring::Structure::child(model, parent, child);
            let mut pins = model
                .rows_of(part, Table::Faces)
                .filter(|(id, _)| super::domains::terminal_id_matches(id, tail));
            let Some(pin) = pins.next().and_then(|(_, row)| row["pin"].as_u64()) else {
                return Ok(None);
            };
            if pins.next().is_some() {
                return Ok(None);
            }
            let Some(power) = source.power_part(part)? else {
                return Ok(None);
            };
            let mut terminals = power
                .terminals
                .iter()
                .filter(|(id, _)| super::domains::terminal_id_matches(id, tail));
            let Some((_, terminal)) = terminals.next() else {
                return Ok(None);
            };
            if terminals.next().is_some() {
                return Ok(None);
            }
            let end = End {
                path: chain.iter().map(|(_, cell)| cell.0).collect(),
                pin: u32::try_from(pin)?,
            };
            let last = end.path.first().copied().unwrap_or(0);
            witness_rows.domains.push(DomainRow::run(
                end,
                last,
                witnesses.len() as u32,
                POWER_WITNESS,
                1,
                "",
            ));
            witnesses.push(PowerMember {
                domain: u32::try_from(domain.class)?,
                device: device.to_owned(),
                is_source: !power.conductor && terminal.direction == TerminalDirection::Output,
            });
        }
    }

    let graph = LocalGraphs::from_owned_rows(rows, root)?;
    let Some(facts) = physical_cuts::bridge_facts(&graph, WITNESS_LIMIT, &witnesses) else {
        return Ok(None);
    };
    physical_cuts::summarize_bridge_facts(&facts, |domain| {
        kinds
            .get(&(domain as usize))
            .and_then(Option::as_ref)
            .map(Vocabulary::of)
    })
}

fn physical_bridge_summary(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &super::domains::DomainSet,
    evidence: &[DomainEvidence],
    mut rows: Vec<crate::term_graph::local_graph::TermRows>,
    power_scope: Option<TermKey>,
    logical_cuts_complete: bool,
) -> Result<Option<cs::BridgeSummary>> {
    use crate::term_graph::{local_graph::LocalGraphs, physical_cuts};
    const POWER_JUDGEMENTS: usize = 256;
    let has_contracts = cx
        .scoped()
        .is_some_and(|constraints| !constraints.root.contracts.is_empty());
    if logical_cuts_complete && (has_contracts || !component_weights_identify_domains(domains)) {
        if !stored_domain_classes_match(model, domains)? {
            return Ok(None);
        }
        return physical_cuts::logical_attachment_bridges(model, &rows);
    }
    if has_contracts {
        return Ok(None);
    }
    // Logical incidence can change what a realized cable or conductor cut
    // disconnects. With no such cut units, the physical fold can prove the
    // same empty bridge set without treating an authored link as a cable.
    if !logical_cuts_complete
        && model
            .rows
            .keys()
            .any(|row| row.table == Table::TopoLogicalLinks)
        && (model.rows.keys().any(|row| row.table == Table::Cables)
            || rows.iter().any(|term| {
                term.has_any_chains()
                    || !term.internal_edges.is_empty()
                    || !term.conductors.is_empty()
            }))
    {
        return Ok(None);
    }
    let root = i64::from(model.root.0);
    let witness_term = power_scope.map_or(root, |scope| i64::from(scope.0));
    let witness_rows = rows
        .iter_mut()
        .find(|r| r.id == witness_term)
        .context("the physical graph has no power-witness term")?;
    let Some(power_members) = power_bridge_members(
        cx,
        model,
        domains,
        evidence,
        witness_rows,
        power_scope.is_some(),
    )?
    else {
        return Ok(None);
    };
    let graph = LocalGraphs::from_owned_rows(rows, root)?;
    if logical_cuts_complete && !crate::term_graph::local_graph::separated_nvlink(model, &graph)? {
        return Ok(None);
    }
    fabric_model::stage_timing::mark("physical_bridge_decode");
    let power_scope = power_scope.map(|scope| graph.ids[&i64::from(scope.0)]);
    let Some(facts) = physical_cuts::bridge_facts_in_power_scope(
        &graph,
        POWER_JUDGEMENTS,
        &power_members,
        power_scope,
    ) else {
        return Ok(None);
    };
    physical_cuts::summarize_bridge_facts(&facts, |domain| {
        evidence
            .get(domain as usize)
            .map(|domain| Vocabulary::of(&domain.kinds))
    })
}

/// The canonical diagnostic row emitted before rack-unit context replay.
/// Its exact old wording can be reproduced for source replay, and its
/// archive cannot use that row to acquire checked authority.
pub fn legacy_rack_unit_bridge_row<'a>(
    model: &Model,
    evidence_level: &str,
    checks: &'a [serde_json::Value],
) -> Option<&'a serde_json::Value> {
    if evidence_level != "diagnostic_only"
        || model.context_overrides.is_empty()
        || !super::power_budget::rack_unit_contexts_preserve_wiring(model)
    {
        return None;
    }
    let row = serde_json::json!({
        "check_name": "graph.no_bridges",
        "severity": "warning",
        "passed": false,
        "message": format!("not computed: {UNCOMPOSED_BRIDGE_REASON}"),
        "details": {"reason": UNCOMPOSED_BRIDGE_REASON, "status": "not_computed"},
        "stage": "graph"
    });
    checks.iter().find(|candidate| **candidate == row)
}

/// Complete a routed packet contract's previously unproved bridge row from
/// the actual route units. The saved reader uses the same cut and word rules.
pub(super) fn complete_routed_contract_bridges(
    cx: &BuildCx<'_>,
    model: &Model,
    contracts: &[fabric_model::isolation::ContractRecord],
    report: &mut DesignRows,
) -> Result<()> {
    use crate::term_graph::{folds, local_graph::LocalGraphs, physical_cuts};

    if report.bridges.is_ok() || contracts.is_empty() {
        return Ok(());
    }
    let passive = has_passive_routes(model);
    let direct_contexts = !passive && super::terminal_ends::switch_topology_varies(model);
    let partitions_hold = matches!(report.partitions, Ok(cs::PartitionSummary::Aligned { .. }))
        || (direct_contexts
            && report.has_physical_partitions
            && matches!(report.partitions, Ok(cs::PartitionSummary::Mismatch { .. })));
    if !partitions_hold
        || !super::power_budget::rack_unit_contexts_preserve_wiring(model)
        || !model.placement_overrides.is_empty()
        || (!direct_contexts && (!model.variant_contexts.is_empty() || !passive))
        || model.rows.keys().any(|key| {
            matches!(
                key.table,
                Table::PowerParts | Table::TopoLogicalLinks | Table::TopoDeviceForwarding
            ) || (!direct_contexts && key.table == Table::TopoInstances)
        })
    {
        return Ok(());
    }
    if passive && super::routes::saved_passive_routes_are_inactive(model)? {
        return Ok(());
    }
    let domains = cx.get::<super::domains::Domains>(Whole)?;
    if !component_weights_identify_domains(&domains) {
        return Ok(());
    }
    let evidence = domain_evidence(cx, model, &domains)?;
    if evidence
        .iter()
        .any(|domain| domain.kinds.len() != 1 || !domain.kinds.contains(&MemberKind::Nic))
    {
        return Ok(());
    }
    let rows = if direct_contexts {
        folds::physical_rows(cx, model)?
    } else {
        let Some(rows) = folds::physical_rows_with_route_units(cx, model)? else {
            return Ok(());
        };
        rows
    };
    let graph = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
    let sample = cs::BRIDGE_SAMPLE.max(contracts.iter().map(|contract| contract.cuts.len()).sum());
    let additional = contracts
        .iter()
        .flat_map(|contract| &contract.cuts)
        .filter(|cut| matches!(cut.element_kind.as_str(), "assembly" | "cable"))
        .count();
    let direct = physical_cuts::direct_bridge_facts(
        &graph,
        sample.max(cs::BRIDGE_SAMPLE.saturating_add(additional)),
    )
    .filter(|cuts| cuts.shared_segments == 0);
    let is_direct = direct.is_some();
    let Some(mut cuts) = direct.or_else(|| {
        (!direct_contexts)
            .then(|| physical_cuts::bridge_facts(&graph, sample, &[]))
            .flatten()
    }) else {
        return Ok(());
    };
    cuts.attachment_sample.truncate(cs::BRIDGE_SAMPLE);
    let summary = if is_direct {
        saved_direct_contract_bridge_summary(&cuts, contracts)?
    } else {
        saved_contract_bridge_summary(&cuts, contracts)?
    };
    if let Some(summary) = summary {
        report.bridges = Ok(summary);
        report.bridge_uses_physical_cuts = true;
    }
    Ok(())
}

fn has_passive_routes(model: &Model) -> bool {
    model
        .rows
        .keys()
        .any(|key| matches!(key.table, Table::Panels | Table::PassiveMaps))
}

/// A physical cut is judged against the inferred scope once both models agree
/// on the member count. An isolated singleton has no possible cable cut loss.
fn physical_inferred_bridges(
    cx: &BuildCx<'_>,
    model: &Model,
    attached: u128,
    lone: u128,
) -> Result<Option<cs::BridgeSummary>> {
    use crate::term_graph::{
        connectivity::KIND_ENDPOINT, folds, local_graph::LocalGraphs, network, physical_cuts,
    };
    let domains = cx.get::<super::domains::Domains>(Whole)?;
    if !domains.is_empty() {
        return Ok(None);
    }
    let mut rows = if has_passive_routes(model) {
        let Some(rows) = folds::physical_rows_with_route_units(cx, model)? else {
            return Ok(None);
        };
        rows
    } else {
        folds::physical_rows(cx, model)?
    };
    network::mark_inferred_nics(&mut rows);
    fabric_model::stage_timing::mark("inferred_bridge_rows");
    let graph = LocalGraphs::from_rows(&rows, i64::from(model.root.0))?;
    fabric_model::stage_timing::mark("inferred_bridge_graph");
    let members = graph
        .closed_weight_total(KIND_ENDPOINT, 0)?
        .unwrap_or_else(|| {
            graph
                .physical_components()
                .closed_counts
                .get(&(KIND_ENDPOINT, 0))
                .copied()
                .unwrap_or(0)
        });
    fabric_model::stage_timing::mark("inferred_bridge_members");
    if members != attached + lone
        || (lone > 0 && !physical_cuts::inferred_nics_are_isolated(&graph))
    {
        return Ok(None);
    }
    let evidence = DomainEvidence {
        kinds: [MemberKind::Nic].into_iter().collect(),
        nics: members,
        lone_nic: None,
    };
    physical_bridge_summary(cx, model, &domains, &[evidence], rows, None, false)
}

/// The islands of the design's units, when the fabric components and the sum of the vertices
/// allow the rows that read them.
fn islands(
    cx: &BuildCx<'_>,
    model: &Model,
    fc: &FabricComponents,
    two_port_islands: Vec<super::unit_graph::UnitIslands>,
) -> Result<Row<(UnitParts, Vec<u64>)>> {
    if let Some(why) = &fc.unsupported {
        return Ok(Err(why.clone()));
    }
    let parts = match super::unit_graph::unit_parts_with_fabric(cx, model, fc, two_port_islands)? {
        Ok(parts) => parts,
        Err(why) => return Ok(Err(why)),
    };
    // The size of each fabric component is read by the vertex sum and by the partitions row: it
    // is computed once.
    let sizes = component_sizes(cx, fc)?;
    let sum = vertex_sum_of(cx, model, fc, &parts, &sizes)?;
    Ok(sum.map(|()| (parts, sizes)))
}

// ---------------------------------------------------------------------------------------------
// The scope: the domains as the flat graph sees them

/// One reachability domain as the rows count it.
struct Dom {
    /// Its index among the declared domains; `None` for the one the tool infers.
    declared: Option<usize>,
    name: Option<String>,
    members: u128,
    /// The key of the domain in `FabricComponent.members`.
    key: usize,
    /// The components it is attached in, with the members it has in each.
    comps: Vec<(usize, u128)>,
    /// Members no cable reaches.
    lone: u128,
}

impl Dom {
    fn parts(&self) -> u128 {
        self.comps.len() as u128 + self.lone
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CutProjection {
    FullMesh,
    FabricAttachments,
    Partitions,
}

struct Scope<'a, 'b> {
    cx: &'a BuildCx<'b>,
    set: Arc<DomainSet>,
    fc: &'a FabricComponents,
    /// The design declares its domains.
    declared: bool,
    /// The scope is the global contract: nothing declared and every NIC cabled.
    global: bool,
    doms: Vec<Dom>,
    /// One-member domains of the inferred scope (a NIC no cable reaches), after `doms`.
    extra: u128,
    vocab: Vocabulary,
}

fn nic_vocabulary() -> Vocabulary {
    Vocabulary::of(&std::iter::once(MemberKind::Nic).collect())
}

fn name_of(key: &str) -> String {
    key.strip_prefix("domain:").unwrap_or(key).to_owned()
}

impl<'a, 'b> Scope<'a, 'b> {
    fn new(cx: &'a BuildCx<'b>, fc: &'a FabricComponents) -> Result<Row<Self>> {
        Self::with_proved_small_switches(cx, fc, false)
    }

    fn with_proved_small_switches(
        cx: &'a BuildCx<'b>,
        fc: &'a FabricComponents,
        proved: bool,
    ) -> Result<Row<Self>> {
        if let Some(why) = &fc.unsupported {
            return Ok(Err(why.clone()));
        }
        if let Some(why) = members_are_nics(cx)? {
            return Ok(Err(why));
        }
        if !proved {
            if let Some(why) = small_switch(cx, fc)? {
                return Ok(Err(why));
            }
        }
        let set = cx.get::<Domains>(Whole)?;
        let declared = !set.is_empty();
        let mut doms = Vec::new();
        let kind_of = |key: usize| {
            fc.components
                .iter()
                .enumerate()
                .filter_map(|(c, comp)| comp.members.get(&key).map(|n| (c, *n)))
                .collect::<Vec<_>>()
        };
        if declared {
            for (d, reach) in fc.domains.iter().enumerate() {
                doms.push(Dom {
                    declared: Some(d),
                    name: Some(name_of(&reach.name)),
                    members: reach.members,
                    key: d,
                    comps: kind_of(d),
                    lone: reach.unattached,
                });
            }
        } else if let Some(reach) = fc.domains.first() {
            doms.push(Dom {
                declared: None,
                name: None,
                members: reach.members,
                key: 0,
                comps: kind_of(0),
                lone: 0,
            });
        }
        let extra = if declared { 0 } else { fc.lone };
        let members: u128 = doms.iter().map(|d| d.members).sum::<u128>() + extra;
        if members == 0 {
            return Ok(Err("the design has no reachability member".to_owned()));
        }
        Ok(Ok(Self {
            cx,
            set,
            fc,
            declared,
            global: !declared && fc.lone == 0,
            doms,
            extra,
            vocab: nic_vocabulary(),
        }))
    }

    fn origin(&self) -> cs::SummaryOrigin {
        if self.declared {
            cs::SummaryOrigin::Authored
        } else {
            cs::SummaryOrigin::Inferred
        }
    }

    fn domain_total(&self) -> usize {
        self.doms.len() + self.extra as usize
    }

    fn total_members(&self) -> u128 {
        self.doms.iter().map(|d| d.members).sum::<u128>() + self.extra
    }

    fn facts(&self, dom: &Dom, count: u128) -> cs::DomainFacts {
        cs::DomainFacts {
            name: dom.name.clone(),
            members: self.vocab.members.clone(),
            count: count as usize,
        }
    }

    /// The member at `position` of a declared domain.
    fn member(&self, dom: &Dom, position: u128) -> Row<String> {
        match dom.declared {
            Some(d) => {
                let key = &self.fc.domains[d].name;
                self.set
                    .member_at_key(self.cx, key, position)
                    .map_err(|e| format!("{e:#}"))?
                    .ok_or_else(|| format!("domain {key} has no declared placement"))
            }
            None => Err(format!(
                "the members of the inferred domain are not listed{DECLARE}"
            )),
        }
    }

    // -----------------------------------------------------------------------------------
    // graph.full_mesh_reachability

    fn full_mesh(&self) -> Result<Row<cs::ReachabilitySummary>> {
        let outcome = match self.full_mesh_outcome() {
            Ok(outcome) => outcome,
            Err(why) => return Ok(Err(why)),
        };
        Ok(Ok(cs::ReachabilitySummary {
            row: cs::ReachabilityRow::FullMesh,
            outcome,
        }))
    }

    fn failing(&self) -> Vec<&Dom> {
        self.doms.iter().filter(|d| d.parts() > 1).collect()
    }

    fn pass(&self) -> Row<cs::ReachablePass> {
        let assessed: Vec<&Dom> = self.doms.iter().filter(|d| d.members >= 2).collect();
        let alone: Vec<&Dom> = self.doms.iter().filter(|d| d.members < 2).collect();
        let alone_total = alone.len() + self.extra as usize;
        // Only domain-scoped reports list singleton paths. Inferred singletons follow the
        // domain of the connected NICs.
        let mut paths = Vec::new();
        for dom in alone
            .iter()
            .filter(|_| !self.global)
            .take(cs::REACHABILITY_SAMPLE_ALONE)
        {
            paths.push(self.member(dom, 0)?);
        }
        if self.extra > 0 {
            paths.extend(
                inferred_lone_paths(
                    self.cx,
                    self.fc,
                    cs::REACHABILITY_SAMPLE_ALONE - paths.len(),
                )
                .map_err(|error| format!("{error:#}"))?,
            );
        }
        Ok(cs::ReachablePass {
            global: self.global,
            origin: self.origin(),
            global_endpoints: self
                .global
                .then(|| self.facts(&self.doms[0], self.total_members())),
            assessed_total: assessed.len(),
            assessed_sample: assessed
                .iter()
                .take(cs::REACHABILITY_SAMPLE_DOMAINS)
                .map(|d| self.facts(d, d.members))
                .collect(),
            alone_total,
            alone_members: (alone_total > 0).then(|| self.vocab.members.clone()),
            alone_sample_paths: paths,
            other_domains_total: 0,
            other_domains_sample: Vec::new(),
        })
    }

    fn full_mesh_outcome(&self) -> Row<cs::ReachabilityOutcome> {
        let failing = self.failing();
        if failing.is_empty() {
            return Ok(cs::ReachabilityOutcome::Reachable(self.pass()?));
        }
        let mut unreachable = 0u128;
        let mut affected = 0u128;
        let pairs = |n: u128| n * n.saturating_sub(1) / 2;
        for dom in &failing {
            let inside: u128 = dom.comps.iter().map(|(_, n)| pairs(*n)).sum();
            unreachable += pairs(dom.members) - inside;
            affected += dom.members;
        }
        let sample = self.witnesses(&failing)?;
        let cut = self.cut(
            &failing,
            CutProjection::FullMesh,
            &UnitParts::default(),
            None,
        )?;
        Ok(cs::ReachabilityOutcome::FullMeshUnreachable(
            cs::FullMeshUnreachable {
                origin: self.origin(),
                global: self.global,
                domain_count: self.domain_total(),
                unreachable_count: u64::try_from(unreachable)
                    .map_err(|_| "the unreachable pairs exceed u64".to_owned())?,
                affected_compute_vertices: u64::try_from(affected)
                    .map_err(|_| "the affected members exceed u64".to_owned())?,
                total_compute: self.total_members() as usize,
                failing_members: vec![self.vocab.members.clone()],
                sample,
                cut,
            },
        ))
    }

    /// The first witnesses: per failing domain its member 0 against each later member that is
    /// not in its component.
    fn witnesses(&self, failing: &[&Dom]) -> Row<Vec<cs::FullMeshWitness>> {
        let mut out = Vec::new();
        for dom in failing {
            if dom.declared.is_none() && self.global {
                let ordered = self.inferred_witness_members(dom)?;
                let (component, source) = &ordered[0];
                out.extend(
                    ordered
                        .iter()
                        .filter(|(other, _)| other != component)
                        .take(cs::REACHABILITY_SAMPLE_WITNESSES)
                        .map(|(_, path)| cs::FullMeshWitness {
                            domain: 0,
                            source_path: Some(source.clone()),
                            unreachable_path: Some(path.clone()),
                        }),
                );
                break;
            }
            let d = dom.declared.ok_or_else(|| {
                format!("the members of the inferred domain are not listed{DECLARE}")
            })?;
            let source = self.member(dom, 0)?;
            // The positions of the component of member 0.
            let own: Vec<(u64, u64)> = dom
                .comps
                .iter()
                .filter_map(|(c, _)| self.fc.components[*c].intervals.get(&d))
                .flatten()
                .copied()
                .filter(|(lo, _)| *lo == 0)
                .collect();
            let skip: &[(u64, u64)] = &own;
            let mut position = 1u128;
            while position < dom.members && out.len() < cs::REACHABILITY_SAMPLE_WITNESSES {
                if let Some((_, hi)) = skip
                    .iter()
                    .find(|(lo, hi)| u128::from(*lo) <= position && position <= u128::from(*hi))
                {
                    position = u128::from(*hi) + 1;
                    continue;
                }
                out.push(cs::FullMeshWitness {
                    domain: d,
                    source_path: Some(source.clone()),
                    unreachable_path: Some(self.member(dom, position)?),
                });
                position += 1;
            }
            if out.len() >= cs::REACHABILITY_SAMPLE_WITNESSES {
                break;
            }
        }
        Ok(out)
    }

    /// The first witnesses need only a bounded prefix of each component.
    /// A later member of a component has the same possible other components.
    fn inferred_witness_members(&self, domain: &Dom) -> Row<Vec<(usize, String)>> {
        let rank = || -> Result<_> {
            let order = self.cx.get::<FlatVertexKey>(Whole)?;
            let mut members = Vec::new();
            for &(component, _) in &domain.comps {
                for path in inferred_component_paths(
                    self.cx,
                    self.fc,
                    component,
                    cs::REACHABILITY_SAMPLE_WITNESSES + 1,
                )? {
                    let key = order
                        .key(self.cx, &path, false)?
                        .context("an inferred member has no flat vertex rank")?;
                    members.push((key, component, path));
                }
            }
            members.sort_unstable_by(|(left, _, _), (right, _, _)| left.cmp(right));
            anyhow::ensure!(
                !members.is_empty() && members.windows(2).all(|pair| pair[0].0 != pair[1].0),
                "inferred component members do not form an ordered sample"
            );
            Ok(members
                .into_iter()
                .map(|(_, component, path)| (component, path))
                .collect())
        };
        rank().map_err(|error| format!("{error:#}"))
    }

    /// Where a cut lies: the components that hold a member of `domains` (with
    /// `with_switch_only`, every component), by what is in them.
    ///
    /// With `with_switch_only` the islands of `parts` that hold a switch node are components with
    /// no member too (`model` names their placements).
    fn cut(
        &self,
        domains: &[&Dom],
        projection: CutProjection,
        parts: &UnitParts,
        model: Option<&Model>,
    ) -> Row<Option<cs::CutSummary>> {
        use super::wiring::{lane_path, render_chain, Locator};

        struct Entity {
            devices: Vec<String>,
            count: u128,
            sample: Vec<String>,
            first_nic: Option<super::flat_order::VertexKey>,
        }
        let with_switch_only = projection == CutProjection::Partitions;
        let mut fabric: Vec<Entity> = Vec::new();
        let mut locator = None;
        for (c, comp) in self.fc.components.iter().enumerate() {
            if projection == CutProjection::FabricAttachments
                && comp.hubs == 0
                && comp.direct_peer_ports == 0
            {
                continue;
            }
            let count: u128 = domains
                .iter()
                .map(|d| comp.members.get(&d.key).copied().unwrap_or(0))
                .sum();
            if count == 0 && !with_switch_only {
                continue;
            }
            let mut devices = hub_paths(self.cx, comp).map_err(|e| format!("{e:#}"))?;
            let mut sample = Vec::new();
            'sample: for dom in domains {
                if self.global && dom.declared.is_none() {
                    sample.extend(
                        inferred_component_paths(self.cx, self.fc, c, cs::CUT_MEMBER_DETAILS)
                            .map_err(|error| format!("{error:#}"))?,
                    );
                    continue;
                }
                let Some(list) = comp.intervals.get(&dom.key) else {
                    continue;
                };
                for (lo, hi) in list {
                    for position in *lo..=*hi {
                        if sample.len() == cs::CUT_MEMBER_DETAILS {
                            break 'sample;
                        }
                        sample.push(self.member(dom, u128::from(position))?);
                    }
                }
            }
            if self.global && comp.direct_peer_ports != 0 {
                // The single-member direct component has a proved one-port switch
                // peer. It has no forwarding hub, but its owner belongs in the cut.
                let mut peer = || -> Result<_> {
                    let [member] = sample.as_slice() else {
                        anyhow::bail!("a direct switch component has no unique member");
                    };
                    let (owner, port) = member
                        .rsplit_once('/')
                        .context("a direct member must name its owning device")?;
                    let locator = locator.get_or_insert_with(|| Locator::new(self.cx));
                    let terminal = locator.terminal(&locator.locate(owner)?, port)?;
                    let path = lane_path(self.cx, &terminal)?
                        .context("a direct member has no proved path to its peer")?;
                    Ok(render_chain(self.cx, self.cx.ids().root(), &path.end.chain))
                };
                devices.push(peer().map_err(|error| format!("{error:#}"))?);
            }
            fabric.push(Entity {
                devices,
                count,
                sample,
                first_nic: None,
            });
        }
        // The members no cable reaches, each a component of its own with no device.
        let lone_declared: u128 = domains.iter().map(|d| d.lone).sum();
        let extra = if with_switch_only { self.extra } else { 0 };
        let mut lone: Vec<(String, Entity)> = Vec::new();
        if lone_declared > 0 {
            if lone_declared > LONE_LIST_LIMIT {
                return Err(format!(
                    "{lone_declared} members have no cable and are too many to list in a cut"
                ));
            }
            let order = self
                .cx
                .get::<FlatVertexKey>(Whole)
                .map_err(|e| format!("{e:#}"))?;
            for dom in domains {
                for position in self.lone_positions(dom)? {
                    let path = self.member(dom, position)?;
                    lone.push((
                        path.clone(),
                        Entity {
                            devices: Vec::new(),
                            count: 1,
                            sample: vec![path],
                            first_nic: None,
                        },
                    ));
                }
            }
            let mut keyed = Vec::with_capacity(lone.len());
            for (path, entity) in lone {
                let key = order
                    .key(self.cx, &path, false)
                    .map_err(|e| format!("{e:#}"))?;
                keyed.push((key, entity));
            }
            keyed.sort_by(|a, b| a.0.cmp(&b.0));
            lone = keyed.into_iter().map(|(_, e)| (String::new(), e)).collect();
        }
        // The islands that hold a switch node, `placements` of each: a component with no member.
        let island_total: u128 = if with_switch_only {
            parts
                .units
                .iter()
                .map(|u| {
                    u.placements
                        * u.islands
                            .iter()
                            .filter(|i| !i.switch_nodes.is_empty())
                            .count() as u128
                })
                .sum()
        } else {
            0
        };
        let total = fabric.len() as u128 + lone.len() as u128 + u128::from(extra) + island_total;
        if total < 2 {
            return Ok(None);
        }
        let total = usize::try_from(total).map_err(|_| "the components exceed usize".to_owned())?;
        let mut listed: Vec<Entity> = fabric;
        listed.extend(lone.into_iter().map(|(_, e)| e));
        // They enter the first components only when fewer than that hold a member.
        if island_total > 0 && listed.iter().filter(|e| e.count > 0).count() < cs::CUT_COMPONENTS {
            if island_total > MAX_ISLAND_CUT {
                return Err(format!(
                    "{island_total} components of internal parts are more than the {MAX_ISLAND_CUT} listed in a cut"
                ));
            }
            let model =
                model.ok_or_else(|| "the placements of the units are not known".to_owned())?;
            for unit in &parts.units {
                let nodes: Vec<&Island> = unit
                    .islands
                    .iter()
                    .filter(|i| !i.switch_nodes.is_empty())
                    .collect();
                if nodes.is_empty() {
                    continue;
                }
                let at = unit
                    .placement_paths(self.cx, model, MAX_ISLAND_CUT as usize + 1)
                    .map_err(|e| format!("{e:#}"))?;
                if at.len() as u128 != unit.placements {
                    return Err(format!(
                        "the placements of {} are not listed",
                        model.terms[&unit.term].label
                    ));
                }
                for place in &at {
                    for island in &nodes {
                        listed.push(Entity {
                            devices: island
                                .switch_nodes
                                .iter()
                                .map(|rel| {
                                    if rel.is_empty() {
                                        place.clone()
                                    } else if place.is_empty() {
                                        rel.clone()
                                    } else {
                                        format!("{place}/{rel}")
                                    }
                                })
                                .collect(),
                            count: 0,
                            sample: Vec::new(),
                            first_nic: None,
                        });
                    }
                }
            }
        }
        // Rank equal-sized cuts by the same lexical device sets as the flat report.
        for entity in &mut listed {
            entity.devices.sort_unstable();
            entity.devices.dedup();
        }
        // With no forwarding device, an inferred NIC component starts at its first
        // NIC vertex. The skeleton can discover the cable of that component later.
        if self.global && domains.iter().all(|d| d.declared.is_none()) {
            let order = self
                .cx
                .get::<FlatVertexKey>(Whole)
                .map_err(|e| format!("{e:#}"))?;
            for entity in listed.iter_mut().filter(|entity| entity.devices.is_empty()) {
                if let Some(path) = entity.sample.first() {
                    entity.first_nic = Some(
                        order
                            .key(self.cx, path, false)
                            .map_err(|e| format!("{e:#}"))?
                            .ok_or_else(|| format!("inferred member {path} has no vertex rank"))?,
                    );
                }
            }
        }
        listed.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| a.devices.cmp(&b.devices))
                .then_with(|| a.first_nic.cmp(&b.first_nic))
        });
        if extra > 0 && listed.iter().filter(|e| e.count >= 2).count() < cs::CUT_COMPONENTS {
            return Err(format!(
                "the NICs no cable reaches are listed in a cut and have no member list{DECLARE}"
            ));
        }
        Ok(Some(cs::CutSummary {
            total,
            listed: listed
                .into_iter()
                .take(cs::CUT_COMPONENTS)
                .map(|e| cs::CutComponent {
                    devices: e.devices,
                    member_count: e.count as usize,
                    member_sample: e.sample,
                })
                .collect(),
            devices_word: self.vocab.devices.clone(),
            members_word: self.vocab.members.clone(),
        }))
    }

    /// The positions of the members of a declared domain that no cable reaches, ascending.
    fn lone_positions(&self, dom: &Dom) -> Row<Vec<u128>> {
        let d = dom
            .declared
            .ok_or_else(|| format!("the members of the inferred domain are not listed{DECLARE}"))?;
        let mut held: Vec<(u64, u64)> = self
            .fc
            .components
            .iter()
            .filter_map(|c| c.intervals.get(&d))
            .flatten()
            .copied()
            .collect();
        held.sort_unstable();
        let mut out = Vec::new();
        let mut next = 0u128;
        for (lo, hi) in held {
            out.extend(next..u128::from(lo));
            next = next.max(u128::from(hi) + 1);
        }
        out.extend(next..dom.members);
        Ok(out)
    }

    // -----------------------------------------------------------------------------------
    // graph.fabric_only_reachability

    fn fabric_only(
        &self,
        model: &Model,
        full_mesh: &Row<cs::ReachabilitySummary>,
        idle_two_ports: u128,
    ) -> Result<Row<cs::ReachabilitySummary>> {
        let mut pass = match full_mesh {
            Ok(cs::ReachabilitySummary {
                outcome: cs::ReachabilityOutcome::Reachable(pass),
                ..
            }) => pass.clone(),
            Err(why) => return Ok(Err(why.clone())),
            Ok(cs::ReachabilitySummary {
                outcome: cs::ReachabilityOutcome::FullMeshUnreachable(failure),
                ..
            }) if self.global => {
                return self.inferred_fabric_failure(model, failure, idle_two_ports)
            }
            _ => {
                return Ok(Err(
                    "the failing form lists pairs in graph vertex order".to_owned()
                ));
            }
        };
        if let Some(why) = nvswitch_hub(self.cx, self.fc, idle_two_ports)? {
            return Ok(Err(why));
        }
        pass.global_endpoints = None;
        Ok(Ok(cs::ReachabilitySummary {
            row: cs::ReachabilityRow::FabricOnly,
            outcome: cs::ReachabilityOutcome::Reachable(pass),
        }))
    }

    fn inferred_fabric_failure(
        &self,
        model: &Model,
        failure: &cs::FullMeshUnreachable,
        idle_two_ports: u128,
    ) -> Result<Row<cs::ReachabilitySummary>> {
        use crate::term_graph::{
            connectivity::KIND_ENDPOINT, folds, local_graph::LocalGraphs, network,
        };
        let refused = || {
            Ok(Err(
                "the failing form lists pairs in graph vertex order".to_owned()
            ))
        };
        if nvswitch_hub(self.cx, self.fc, idle_two_ports)?.is_some()
            || model
                .rows
                .keys()
                .any(|row| row.table == Table::TopoLogicalLinks)
        {
            return refused();
        }
        let mut composite = false;
        for (key, value) in model
            .rows
            .iter()
            .filter(|(key, _)| key.table == Table::TopoInstances)
        {
            use fabric_model::{
                internal_topology::{ComponentKind as InternalKind, InternalTopologyInstance},
                normalized::REL,
            };

            let term = model.terms[&key.term].variant_of.unwrap_or(key.term);
            let instance: InternalTopologyInstance = serde_json::from_value(value.clone())?;
            if self.cx.kind(term)? != Some(fabric_verilog::specification::ComponentKind::Switch)
                || instance.owner_path.strip_prefix(REL) != Some("")
                || !instance.has_composite_chips()
                || !instance.fabric_terminals.is_empty()
                || instance.topology.components.iter().any(|part| {
                    part.parent_component.is_some()
                        || !matches!(
                            part.kind,
                            InternalKind::NetworkAsic | InternalKind::InternalLink
                        )
                        || part.is_nvlink_chip()
                })
            {
                return refused();
            }
            composite = true;
        }
        let mut rows = folds::physical_rows(self.cx, model)?;
        network::mark_inferred_nics(&mut rows);
        let Some(usable) = network::connected_nics(self.cx, model, &rows)? else {
            return refused();
        };
        let physical =
            LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?.physical_components();
        // The usable graph suppresses edges on the same vertices. Equal component
        // counts prove that it has not split any physical component.
        if physical.closed_by_counts.values().sum::<u128>()
            != usable.closed_by_counts.values().sum::<u128>()
        {
            return refused();
        }
        // The retained usable edges cannot merge physical components. For a
        // packet composite, verify the closed marked membership as well as
        // the full component count before reusing its physical witness cut.
        let members = (KIND_ENDPOINT, 0);
        let nic_groups = |(key, _): &(&(u8, u32, u128), &u128)| (key.0, key.1) == members;
        if composite
            && (!physical.classes.is_empty()
                || !usable.classes.is_empty()
                || physical.closed_counts.get(&members).copied() != Some(self.total_members())
                || !physical
                    .closed_components
                    .iter()
                    .filter(nic_groups)
                    .eq(usable.closed_components.iter().filter(nic_groups)))
        {
            return refused();
        }
        // A direct NIC peer is usable for that pair, but contributes no
        // attachment to the interior fabric cut. Exclude route-only components
        // before ranking and limiting the reported names.
        let cut = if self
            .fc
            .components
            .iter()
            .any(|part| part.hubs == 0 && part.direct_peer_ports == 0)
        {
            match self.cut(
                &[&self.doms[0]],
                CutProjection::FabricAttachments,
                &UnitParts::default(),
                None,
            ) {
                Ok(cut) => cut,
                Err(why) => return Ok(Err(why)),
            }
        } else {
            failure.cut.clone()
        };
        Ok(self.inferred_fabric_unreachable(cut))
    }

    fn inferred_fabric_unreachable(
        &self,
        cut: Option<cs::CutSummary>,
    ) -> Row<cs::ReachabilitySummary> {
        let ordered = self.inferred_witness_members(&self.doms[0])?;
        let witnesses = ordered
            .iter()
            .enumerate()
            .flat_map(|(left, (component, source))| {
                ordered[left + 1..]
                    .iter()
                    .filter(move |(other, _)| other != component)
                    .map(move |(_, member)| cs::FabricOnlyWitness {
                        domain: 0,
                        source: Some(fabric_graph::VertexId::from_path(source).to_string()),
                        unreachable: Some(fabric_graph::VertexId::from_path(member).to_string()),
                        source_path: Some(source.clone()),
                        unreachable_path: Some(member.clone()),
                    })
            })
            .take(cs::REACHABILITY_SAMPLE_WITNESSES)
            .collect::<Vec<_>>();
        Ok(cs::ReachabilitySummary {
            row: cs::ReachabilityRow::FabricOnly,
            outcome: cs::ReachabilityOutcome::FabricOnlyUnreachable(cs::FabricOnlyUnreachable {
                origin: cs::SummaryOrigin::Inferred,
                global: true,
                pairs_found: witnesses.len(),
                witnesses,
                cut,
            }),
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Guards on the design

/// The cells of the block types by their rendered names, kept after the first use.
struct Names<'a> {
    structure: &'a dyn super::wiring::Structure,
    by_term: std::cell::RefCell<
        std::collections::HashMap<TermKey, Arc<std::collections::HashMap<String, LocalCell>>>,
    >,
}

impl<'a> Names<'a> {
    fn new(structure: &'a dyn super::wiring::Structure) -> Self {
        Self {
            structure,
            by_term: Default::default(),
        }
    }

    fn of(&self, term: TermKey) -> Arc<std::collections::HashMap<String, LocalCell>> {
        let mut map = self.by_term.borrow_mut();
        Arc::clone(map.entry(term).or_insert_with(|| {
            Arc::new(
                (0..self.structure.cell_count(term))
                    .map(|c| {
                        (
                            self.structure.render_cell(term, LocalCell(c as u32)),
                            LocalCell(c as u32),
                        )
                    })
                    .collect(),
            )
        }))
    }

    /// The term of the device at `path` below the block `start`: at each step the cell whose
    /// rendered name is the longest prefix of the rest.
    fn device(&self, start: TermKey, path: &str) -> Option<TermKey> {
        let mut at = start;
        let mut rest = path;
        while !rest.is_empty() {
            let names = self.of(at);
            let mut cuts: Vec<usize> = rest.match_indices('/').map(|(i, _)| i).collect();
            cuts.push(rest.len());
            let (cell, used) = cuts
                .iter()
                .rev()
                .find_map(|&end| names.get(&rest[..end]).map(|cell| (*cell, end)))?;
            at = self.structure.child(at, cell);
            rest = rest[used..].trim_start_matches('/');
        }
        Some(at)
    }
}

/// Whether the terminal at `path` (relative to the block `start`) is a NIC port of a computer.
fn is_nic_port(
    cx: &BuildCx<'_>,
    names: &Names<'_>,
    order: &VertexOrder,
    start: TermKey,
    path: &str,
) -> Result<bool> {
    let (owner, tail) = path.rsplit_once('/').unwrap_or(("", path));
    let Some(at) = names.device(start, owner) else {
        return Ok(false);
    };
    // A computer's NIC ports come first (`ports` counts them, the NVLink ports follow): the
    // terminal is one when its slot is below `ports`.
    Ok(
        cx.kind(at)? == Some(fabric_verilog::specification::ComponentKind::Computer)
            && order
                .device(at)
                .is_some_and(|d| d.slots.get(tail).is_some_and(|slot| *slot < d.ports)),
    )
}

/// Why a member of a declared domain is no NIC port, per declaration (and per member of a listed
/// domain); `None` when every member is one.
fn members_are_nics(cx: &BuildCx<'_>) -> Result<Option<String>> {
    use super::domains::ClassBody;
    let set = cx.get::<super::domains::Domains>(Whole)?;
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let names = Names::new(cx);
    let mut seen_decls = std::collections::HashSet::new();
    // Per class, never per instance: every instance of a class has the members of its declaration.
    for class in &set.classes {
        let name = name_of(&class.first_key);
        match &class.body {
            ClassBody::Listed(list) => {
                for path in list {
                    if !is_nic_port(cx, &names, &order, cx.ids().root(), path)? {
                        return Ok(Some(format!(
                            "domain {name} names {path}, which is no NIC port"
                        )));
                    }
                }
            }
            ClassBody::Decl(decl) => {
                let mut todo = vec![*decl];
                while let Some(at) = todo.pop() {
                    if !seen_decls.insert(at) {
                        continue;
                    }
                    let d = &set.decls[at];
                    for own in d.own.ordered_paths() {
                        if !is_nic_port(cx, &names, &order, d.term, &own)? {
                            return Ok(Some(format!(
                                "domain {name} names {own}, which is no NIC port"
                            )));
                        }
                    }
                    todo.extend(d.includes.iter().map(|(_, c)| *c));
                }
            }
        }
    }
    Ok(None)
}

/// The device types that are switches with their ports, over the placed ones (a composite switch
/// as its chips).
fn switch_types(cx: &BuildCx<'_>) -> Result<Vec<(TermKey, u32, bool, u128)>> {
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let counts = placements(cx);
    let mut out = Vec::new();
    for term in cx.ids().keys() {
        if counts[term.0 as usize] == 0
            || !cx.kind(term)?.is_some_and(|kind| kind.forwards_network())
        {
            continue;
        }
        let Some(info) = order.device(term) else {
            continue;
        };
        // A composite switch (RT-ARCH-1003) has no crossbar: each of its chips is a hub of the fabric
        // components, and its ports are theirs. It counts as its chips, each a hub of three or more
        // ports, never as a switch with few ports.
        if info.composite {
            let chips =
                super::hop_runs::composite_of(cx, term)?.map_or(1, |c| c.chips.len() as u128);
            out.push((term, 3, false, counts[term.0 as usize] * chips));
            continue;
        }
        out.push((term, info.ports, info.nvswitch, counts[term.0 as usize]));
    }
    Ok(out)
}

/// A switch without a crossbar requires direct incidence evidence.
fn small_switch(cx: &BuildCx<'_>, fc: &FabricComponents) -> Result<Option<String>> {
    for (term, ports, nvswitch, placements) in switch_types(cx)? {
        let proved = ports == 1 && fc.direct_switch_ports.get(&term) == Some(&placements);
        if (ports < 2 || (ports == 2 && nvswitch)) && !proved {
            return Ok(Some(format!(
                "{} is a switch with {ports} port(s): its ports are not in a fabric component",
                cx.ids().name(term)
            )));
        }
    }
    Ok(None)
}

/// Whether an NVLink switch is a hub of the fabric components: the hubs are the switches with
/// at least two ports that are no NVLink envelope.
fn nvswitch_hub(
    cx: &BuildCx<'_>,
    fc: &FabricComponents,
    idle_two_ports: u128,
) -> Result<Option<String>> {
    let hubs: u128 = fc.components.iter().map(|c| c.hubs as u128).sum();
    let plain: u128 = switch_types(cx)?
        .iter()
        .filter(|(_, ports, nvswitch, _)| *ports >= 2 && !nvswitch)
        .map(|(_, _, _, n)| *n)
        .sum();
    if hubs + idle_two_ports == plain {
        return Ok(None);
    }
    Ok(Some(format!(
        "{hubs} fabric hubs and {plain} switches that are no NVLink switch: an NVLink switch may be a hub"
    )))
}

// ---------------------------------------------------------------------------------------------
// G-sum: the components hold the vertices of the design

/// The vertices of the design by its devices: per device term, its placements times its ports
/// and its `#crossbar` (the rule of `graph_lowering.rs`: a switch or a computer with NVLink ports
/// that is no NVLink envelope).
fn device_vertices(cx: &BuildCx<'_>) -> Result<u128> {
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let counts = placements(cx);
    let view = super::internal::has_topology_view(cx)?;
    let mut total = 0u128;
    for term in cx.ids().keys() {
        let placed = counts[term.0 as usize];
        let Some(info) = order.device(term) else {
            continue;
        };
        if placed == 0 {
            continue;
        }
        let compute = info.seq == super::flat_order::Seq::Compute;
        let ports = u128::from(info.ports)
            + if compute {
                u128::from(info.nvlink_ports)
            } else {
                0
            };
        let envelope = info.nvswitch || (info.nvlink_envelope && view) || info.composite;
        let crossbar =
            !envelope && ports >= 2 && if compute { info.nvlink_ports > 0 } else { true };
        total += placed * (ports + u128::from(crossbar));
    }
    Ok(total)
}

/// G-sum: the vertices of the fabric components, of the members no cable reaches, of the NIC
/// ports in no domain and of every island (`placements` of each) are exactly the vertices of the
/// design: those of its devices and the units' vertices that belong to no device. It catches what
/// no other guard names, such as an uncabled switch outside every fabric component.
pub fn vertex_sum(
    cx: &BuildCx<'_>,
    model: &Model,
    fc: &FabricComponents,
    parts: &UnitParts,
) -> Result<Row<()>> {
    let sizes = component_sizes(cx, fc)?;
    vertex_sum_of(cx, model, fc, parts, &sizes)
}

/// The vertices of every fabric component, in order.
fn component_sizes(cx: &BuildCx<'_>, fc: &FabricComponents) -> Result<Vec<u64>> {
    let order = cx.get::<FlatVertexKey>(Whole)?;
    (0..fc.components.len())
        .map(|c| component_size(cx, &order, fc, c))
        .collect()
}

/// [`vertex_sum`] with the sizes of the fabric components already computed.
fn vertex_sum_of(
    cx: &BuildCx<'_>,
    _model: &Model,
    fc: &FabricComponents,
    parts: &UnitParts,
    sizes: &[u64],
) -> Result<Row<()>> {
    let mut sum = u128::from(fc.lone_members());
    for size in sizes {
        sum += u128::from(*size);
    }
    // The NIC ports that belong to no domain are components of one vertex each.
    let members = member_total(fc);
    let nic_ports = nic_port_count(cx)?;
    sum += nic_ports.saturating_sub(members);
    let mut whole = device_vertices(cx)?;
    for unit in &parts.units {
        sum += unit.placements
            * unit
                .islands
                .iter()
                .map(|i| u128::from(i.vertices))
                .sum::<u128>();
        whole += unit.placements * u128::from(unit.non_device_vertices);
    }
    if sum != whole {
        return Ok(Err(format!(
            "the components hold {sum} vertices, the design {whole}"
        )));
    }
    Ok(Ok(()))
}

// ---------------------------------------------------------------------------------------------
// graph.no_partitions

/// The vertices of a fabric component: its members and the vertices of each switching site.
fn component_size(
    cx: &BuildCx<'_>,
    order: &VertexOrder,
    fc: &FabricComponents,
    c: usize,
) -> Result<u64> {
    let comp = &fc.components[c];
    let mut size: u128 = comp.members.values().sum::<u128>() + u128::from(comp.direct_peer_ports);
    let root = cx.ids().root();
    for &site in &comp.hub_sites {
        let (chain, local_site) = super::hop_runs::decode_site(cx, root, u64::from(site))?;
        let term = chain
            .last()
            .map_or(root, |&(parent, cell)| cx.ids().child(parent, cell));
        if let Some(composite) = super::hop_runs::composite_of(cx, term)? {
            let vertices = composite.site_vertices[usize::try_from(local_site)?];
            size += u128::from(vertices);
        } else {
            let device = order.device(term).with_context(|| {
                let path = super::constraints::render_chain(cx.ids(), &chain);
                format!("{path} is no device")
            })?;
            size += u128::from(device.ports) + 1;
        }
    }
    Ok(u64::try_from(size)?)
}

/// The first emitted vertex of a short. GraphIR writes the tier-grouped device ports before
/// forwarding and internal vertices. The scope has already proved that its members are NICs,
/// which are emitted after all switch ports. A composite chip contributes only its own exports.
fn first_short_vertex(
    cx: &BuildCx<'_>,
    order: &VertexOrder,
    scope: &Scope<'_, '_>,
    component: &super::graph_fabric::FabricComponent,
) -> Result<Row<super::flat_order::VertexKey>> {
    let root = cx.ids().root();
    let mut first = None;
    for &site in &component.hub_sites {
        let (chain, local_site) = super::hop_runs::decode_site(cx, root, u64::from(site))?;
        let term = chain
            .last()
            .map_or(root, |&(parent, cell)| cx.ids().child(parent, cell));
        let owner = super::constraints::render_chain(cx.ids(), &chain);
        let Some(device) = order.device(term) else {
            return Ok(Err(format!("short hub {owner} has no device vertex order")));
        };
        if device.seq != super::flat_order::Seq::Switch {
            return Ok(Err(format!("short hub {owner} is not a switch")));
        }
        let composite = super::hop_runs::composite_of(cx, term)?;
        let (pin, _) = match device
            .slots
            .iter()
            .filter(|(pin, slot)| {
                **slot < device.ports
                    && composite.as_ref().is_none_or(|chip| {
                        chip.port_site
                            .get(pin.as_str())
                            .is_some_and(|site| u64::from(*site) == local_site)
                    })
            })
            .min_by_key(|(_, slot)| **slot)
        {
            Some(port) => port,
            // A chip with no export only has internal vertices, after any of the member NICs.
            None if composite.is_some() => continue,
            None => return Ok(Err(format!("short hub {owner} has no lowered port"))),
        };
        let path = join(&owner, pin);
        let Some(key) = order.key(cx, &path, false)? else {
            return Ok(Err(format!("short switch port {path} has no vertex order")));
        };
        first = first.into_iter().chain([key]).min();
    }
    if let Some(vertex) = first {
        return Ok(Ok(vertex));
    }
    // A direct component with no lowered switch port starts at its least NIC. Its first
    // declared member is still the separately reported domain witness.
    for (&domain, intervals) in &component.intervals {
        for &(lo, hi) in intervals {
            for position in lo..=hi {
                let path = match scope.member(&scope.doms[domain], u128::from(position)) {
                    Ok(path) => path,
                    Err(why) => return Ok(Err(why)),
                };
                let Some(key) = order.key(cx, &path, false)? else {
                    return Ok(Err(format!("short member {path} has no vertex order")));
                };
                first = first.into_iter().chain([key]).min();
            }
        }
    }
    Ok(first.ok_or_else(|| "no lowered vertex orders this partition short".to_owned()))
}

/// The NIC ports of the design's computers (a computer's `ports` count its NIC ports).
fn nic_port_count(cx: &BuildCx<'_>) -> Result<u128> {
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let counts = placements(cx);
    let mut nic_ports = 0u128;
    for term in cx.ids().keys() {
        if counts[term.0 as usize] == 0
            || cx.kind(term)? != Some(fabric_verilog::specification::ComponentKind::Computer)
        {
            continue;
        }
        let Some(info) = order.device(term) else {
            continue;
        };
        nic_ports += counts[term.0 as usize] * u128::from(info.ports);
    }
    Ok(nic_ports)
}

/// The members of every domain, each counted once per domain (the inferred domain's lone members
/// too).
fn member_total(fc: &FabricComponents) -> u128 {
    fc.domains.iter().map(|d| d.members).sum::<u128>() + fc.lone
}

/// The partitions row: the contract components are the fabric components, the members no cable
/// reaches and the switching islands of the units, `placements` of each.
pub fn partitions_row(
    cx: &BuildCx<'_>,
    model: &Model,
    fc: &FabricComponents,
    parts: &UnitParts,
) -> Result<Row<cs::PartitionSummary>> {
    partitions_row_of(&Scope::new(cx, fc)?, model, parts, None)
}

/// Share the established reachability scope and component sizes with the partition check.
fn partitions_row_of(
    scope: &Row<Scope<'_, '_>>,
    model: &Model,
    parts: &UnitParts,
    known: Option<&[u64]>,
) -> Result<Row<cs::PartitionSummary>> {
    let scope = match scope {
        Ok(scope) => scope,
        Err(why) => return Ok(Err(why.clone())),
    };
    let cx = scope.cx;
    let fc = scope.fc;
    let order = cx.get::<FlatVertexKey>(Whole)?;
    // A switch no domain reaches is a component of its own: not in the fabric components. An
    // NVLink switch is no hub: it is inside an island.
    let hubs: u128 = switch_types(cx)?
        .iter()
        .filter(|(_, ports, nvswitch, _)| *ports >= 2 && !nvswitch)
        .map(|(_, _, _, n)| *n)
        .sum();
    let in_components: u128 = fc.components.iter().map(|c| c.hubs as u128).sum();
    let idle_two_ports: u128 = parts
        .units
        .iter()
        .map(|unit| unit.idle_two_port_count())
        .sum();
    if hubs != in_components + idle_two_ports {
        return Ok(Err(format!(
            "{} switches are outside every fabric component",
            hubs.abs_diff(in_components + idle_two_ports)
        )));
    }
    let members = scope.total_members();
    let nic_ports = nic_port_count(cx)?;
    let Some(isolated) = nic_ports.checked_sub(members) else {
        return Ok(Err(format!(
            "the domains hold {members} members and the design {nic_ports} NIC ports"
        )));
    };
    // The islands: a switching one is a contract component, any other a component with no
    // endpoint and no switch.
    let mut island_components = 0u128;
    let mut island_idle = 0u128;
    for unit in &parts.units {
        for island in &unit.islands {
            if island.switching {
                island_components += unit.placements;
            } else {
                island_idle += unit.placements;
            }
        }
    }
    let isolated = isolated + island_idle;
    let lone = fc.lone_members();
    let listed = fc.components.len() as u128 + lone + island_components;
    if listed > MAX_COMPONENTS {
        return Ok(Err(format!("the component list would hold {listed} sizes")));
    }
    let mut sizes: Vec<u64> = Vec::with_capacity(listed as usize);
    match known {
        Some(known) => sizes.extend_from_slice(known),
        None => {
            for c in 0..fc.components.len() {
                sizes.push(component_size(cx, &order, fc, c)?);
            }
        }
    }
    sizes.extend(std::iter::repeat_n(1u64, lone as usize));
    for unit in &parts.units {
        for island in unit.islands.iter().filter(|i| i.switching) {
            sizes.extend(std::iter::repeat_n(
                island.vertices,
                unit.placements as usize,
            ));
        }
    }
    sizes.sort_unstable_by(|a, b| b.cmp(a));
    let count = sizes.len();
    let isolated = usize::try_from(isolated)?;
    let origin = scope.origin();
    // A short: one component that holds members of two domains.
    if scope.declared && !scope.global {
        let mut shorts: Vec<usize> = (0..fc.components.len())
            .filter(|c| fc.components[*c].members.len() > 1)
            .collect();
        if shorts.len() > 1 {
            let mut ranked = Vec::with_capacity(shorts.len());
            for component in shorts {
                let first = match first_short_vertex(cx, &order, scope, &fc.components[component])?
                {
                    Ok(first) => first,
                    Err(why) => return Ok(Err(why)),
                };
                ranked.push((first, component));
            }
            ranked.sort_unstable_by(|(a, _), (b, _)| a.cmp(b));
            if ranked.windows(2).any(|pair| pair[0].0 == pair[1].0) {
                return Ok(Err(
                    "distinct partition shorts name the same first vertex".to_owned()
                ));
            }
            shorts = ranked.into_iter().map(|(_, component)| component).collect();
        }
        if !shorts.is_empty() {
            let mut listed = Vec::with_capacity(shorts.len());
            for c in shorts {
                let mut named = Vec::new();
                for key in fc.components[c].members.keys() {
                    let dom = &scope.doms[*key];
                    let first = fc.components[c].intervals[key][0].0;
                    let path = match scope.member(dom, u128::from(first)) {
                        Ok(path) => path,
                        Err(why) => return Ok(Err(why)),
                    };
                    named.push((
                        dom.name.clone().unwrap_or_else(|| format!("domain {key}")),
                        path,
                    ));
                }
                listed.push(cs::PartitionShort {
                    domains: named,
                    vertices: component_size(cx, &order, fc, c)?,
                    accepted_by_plane_contract: None,
                });
            }
            return Ok(Ok(cs::PartitionSummary::Shorts {
                num_components: count,
                declared_domains: scope.domain_total(),
                shorts: listed,
            }));
        }
    }
    if count <= 1 {
        return Ok(Ok(cs::PartitionSummary::Connected {
            num_components: count,
            vertices: sizes.iter().sum(),
            components_without_endpoints_or_switches: isolated,
        }));
    }
    let aligned = !scope.global
        && count == scope.domain_total()
        && scope.doms.iter().all(|d| d.parts() == 1)
        && fc.components.iter().all(|c| c.members.len() == 1);
    if aligned {
        let names: Vec<String> = scope.doms.iter().filter_map(|d| d.name.clone()).collect();
        let named_sample = if names.len() == scope.domain_total() && !names.is_empty() {
            names
                .iter()
                .take(cs::PARTITION_SAMPLE_DOMAINS)
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let alone_domains =
            scope.doms.iter().filter(|d| d.members < 2).count() + scope.extra as usize;
        return Ok(Ok(cs::PartitionSummary::Aligned {
            num_components: count,
            component_sizes: sizes,
            declared_domains: scope.domain_total(),
            origin,
            named_sample,
            alone_domains,
            components_without_endpoints_or_switches: isolated,
        }));
    }
    let all: Vec<&Dom> = scope.doms.iter().collect();
    let cut = match scope.cut(&all, CutProjection::Partitions, parts, Some(model)) {
        Ok(cut) => cut,
        Err(why) => return Ok(Err(why)),
    };
    Ok(Ok(cs::PartitionSummary::Mismatch {
        global: scope.global,
        num_components: count,
        component_sizes: sizes,
        declared_domains: scope.domain_total(),
        origin,
        components_without_endpoints_or_switches: isolated,
        cut,
    }))
}

// ---------------------------------------------------------------------------------------------
// graph.no_bridges

/// The bridges row from the facts of 7g and the bridges inside the islands of the units.
pub fn bridges_row(
    cx: &BuildCx<'_>,
    model: &Model,
    facts: &BridgeFacts,
    parts: &UnitParts,
) -> Result<Row<cs::BridgeSummary>> {
    bridges_row_from_facts(cx, model, facts, parts, &[], || {
        sample_attachment_bridges(cx, cs::BRIDGE_SAMPLE)
    })
}

fn bridges_row_from_facts(
    cx: &BuildCx<'_>,
    model: &Model,
    facts: &BridgeFacts,
    parts: &UnitParts,
    contracts: &[fabric_model::isolation::ContractRecord],
    attachment_sample: impl FnOnce() -> Result<Vec<String>>,
) -> Result<Row<cs::BridgeSummary>> {
    if let Some(why) = &facts.unsupported {
        return Ok(Err(why.clone()));
    }
    if facts.fabric_bridges.len() > MAX_FABRIC_BRIDGES {
        return Ok(Err(format!(
            "{} fabric bridges are more than the {MAX_FABRIC_BRIDGES} named",
            facts.fabric_bridges.len()
        )));
    }
    if facts.inferred && facts.attachment_bridges > 0 {
        return Ok(Err(
            format!("the attachment bridges of the inferred domain are not named: it has no member list{DECLARE}"),
        ));
    }
    let island_labels = match island_bridge_labels(cx, model, parts)? {
        Ok(labels) => labels,
        Err(reason) => return Ok(Err(reason)),
    };
    let attachment_total = match usize::try_from(facts.attachment_bridges) {
        Ok(n) => n,
        Err(_) => return Ok(Err("the attachment bridges exceed usize".to_owned())),
    };
    let attachment_sample = if attachment_total > 0 {
        attachment_sample()?
    } else {
        Vec::new()
    };
    let shared_risk_segments = match usize::try_from(facts.shared_segments) {
        Ok(n) => n,
        Err(_) => return Ok(Err("the shared segments exceed usize".to_owned())),
    };
    bridge_summary(
        named_fabric_bridges(cx, model, facts)?,
        island_labels,
        attachment_total,
        attachment_sample,
        shared_risk_segments,
        contracts,
    )
}

fn island_bridge_labels(
    cx: &BuildCx<'_>,
    model: &Model,
    parts: &UnitParts,
) -> Result<Row<Vec<String>>> {
    // The bridges between switching parts of one island lose no pair: harmless fabric bridges.
    let island_total: u128 = parts
        .units
        .iter()
        .map(|u| {
            u.placements
                * u.islands
                    .iter()
                    .map(|i| i.bridges.len() as u128)
                    .sum::<u128>()
        })
        .sum();
    if island_total > MAX_ISLAND_BRIDGES {
        return Ok(Err(format!(
            "{island_total} internal links are bridges between switching parts"
        )));
    }
    let mut island_labels = Vec::new();
    for unit in &parts.units {
        if unit.islands.iter().all(|i| i.bridges.is_empty()) {
            continue;
        }
        let at = unit.placement_paths(cx, model, MAX_ISLAND_BRIDGES as usize + 1)?;
        anyhow::ensure!(
            at.len() as u128 == unit.placements,
            "the placements of {} are not listed",
            model.terms[&unit.term].label
        );
        for place in &at {
            for label in unit.islands.iter().flat_map(|i| &i.bridges) {
                let rest = label.strip_prefix(&unit.at).ok_or_else(|| {
                    anyhow::anyhow!("the bridge {label} does not start with {}", unit.at)
                })?;
                island_labels.push(format!("{place}{rest}"));
            }
        }
    }
    Ok(Ok(island_labels))
}

fn bridge_summary(
    named: Vec<super::graph_bridges::NamedBridge>,
    island_labels: Vec<String>,
    attachment_total: usize,
    attachment_sample: Vec<String>,
    shared_risk_segments: usize,
    contracts: &[fabric_model::isolation::ContractRecord],
) -> Result<Row<cs::BridgeSummary>> {
    bridge_summary_with_omitted(
        named,
        island_labels,
        attachment_total,
        attachment_sample,
        shared_risk_segments,
        contracts,
        (0, 0),
    )
}

fn bridge_summary_with_omitted(
    named: Vec<super::graph_bridges::NamedBridge>,
    island_labels: Vec<String>,
    attachment_total: usize,
    attachment_sample: Vec<String>,
    shared_risk_segments: usize,
    contracts: &[fabric_model::isolation::ContractRecord],
    (omitted_fabric, omitted_losing): (usize, usize),
) -> Result<Row<cs::BridgeSummary>> {
    let to_u64 =
        |n: u128, what: &str| u64::try_from(n).map_err(|_| format!("the {what} exceed u64"));
    let mut fabric: Vec<_> = named
        .into_iter()
        .map(|bridge| {
            let pairs = bridge
                .by_domain
                .iter()
                .map(|(_, pairs)| pairs)
                .sum::<u128>();
            (std::cmp::Reverse(pairs), bridge.label, bridge.by_domain)
        })
        .collect();
    fabric.extend(
        island_labels
            .into_iter()
            .map(|label| (std::cmp::Reverse(0u128), label, Vec::new())),
    );
    fabric.sort();
    let sample = cs::BRIDGE_SAMPLE;
    let mut fabric_sample_lost_pairs = Vec::new();
    for (pairs, _, _) in fabric.iter().take(sample) {
        match to_u64(pairs.0, "lost pairs") {
            Ok(p) => fabric_sample_lost_pairs.push(p),
            Err(why) => return Ok(Err(why)),
        }
    }
    let vocab = nic_vocabulary();
    use fabric_model::isolation::{ContractRecord, Standing};
    let cut = |label: &str| fabric_validate::domains::contract_cut_for_bridge(contracts, label);
    let losing = fabric.iter().filter(|(p, _, _)| p.0 > 0);
    let (degraded, losing): (Vec<_>, Vec<_>) = losing.partition(|(_, label, _)| {
        cut(label).is_some_and(|(_, cut)| ContractRecord::standing(cut) == Standing::Degraded)
    });
    let critical_judged = losing
        .iter()
        .filter(|(_, label, _)| cut(label).is_some())
        .count();
    let contract_names = contracts
        .iter()
        .map(|record| record.contract.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let degraded_cuts: Vec<_> = degraded
        .iter()
        .filter_map(|(_, label, _)| cut(label))
        .collect();
    let degraded_sample_pairs = degraded_cuts
        .iter()
        .take(sample)
        .map(|(_, cut)| cut.pairs_affected)
        .collect();
    let degraded_max_pairs = degraded_cuts
        .iter()
        .map(|(_, cut)| cut.pairs_affected)
        .max()
        .unwrap_or(0);
    let degraded_contracts: std::collections::BTreeSet<_> = degraded_cuts
        .iter()
        .map(|(record, _)| record.contract.clone())
        .collect();
    let context = |label: &str| match cut(label) {
        Some((record, cut)) => cs::BridgeContext::Judged {
            contract: record.contract.clone(),
            pairs_below_min: cut.pairs_below_min,
            min_planes: record.effective_min_planes(),
            local: cut.local,
        },
        None if !contracts.is_empty() => cs::BridgeContext::Unjudged {
            contract_names: contract_names.clone(),
        },
        None => cs::BridgeContext::None,
    };
    let fabric_total = fabric.len() + omitted_fabric;
    let losing_total = losing.len() + omitted_losing;
    let power = if losing_total == 0 {
        None
    } else {
        let mut remaining_sample = Vec::new();
        for &(_, ref label, ref lost) in losing.iter().take(sample) {
            let mut domains = Vec::new();
            for &(_, pairs) in lost {
                match to_u64(pairs, "lost pairs") {
                    Ok(pairs) => domains.push(cs::LostDomain {
                        conductor: vocab.conductor.clone(),
                        members: vocab.members.clone(),
                        pairs,
                    }),
                    Err(why) => return Ok(Err(why)),
                }
            }
            remaining_sample.push(cs::LosingBridge {
                label: label.clone(),
                lost: domains,
                effect: None,
                context: context(label),
            });
        }
        Some(cs::PowerSection {
            covered_total: 0,
            covered_sample: Vec::new(),
            remaining_total: losing_total,
            remaining_sample,
            judged: false,
        })
    };
    Ok(Ok(cs::BridgeSummary::Assessed(cs::BridgeFacts {
        hints: contracts
            .iter()
            .filter_map(ContractRecord::authoring_hint)
            .collect(),
        fabric_total,
        losing_total,
        attachment_total,
        harmless_total: fabric_total - losing_total - degraded.len(),
        fabric_sample: fabric.iter().take(sample).map(|b| b.1.clone()).collect(),
        fabric_sample_lost_pairs,
        attachment_sample,
        shared_risk_segments,
        degraded_total: degraded.len(),
        degraded_sample: degraded
            .iter()
            .take(sample)
            .map(|(_, label, _)| label.clone())
            .collect(),
        degraded_sample_pairs,
        degraded_contracts: degraded_contracts.into_iter().collect(),
        degraded_max_pairs,
        critical_judged,
        unjudged: if contracts.is_empty() {
            0
        } else {
            losing_total - critical_judged
        },
        power,
    })))
}

/// Judge exact saved physical cable cuts against independently replayed plane contracts.
pub fn saved_contract_bridge_summary(
    cuts: &crate::term_graph::physical_cuts::Cuts,
    contracts: &[fabric_model::isolation::ContractRecord],
) -> Result<Option<cs::BridgeSummary>> {
    saved_contract_bridge_summary_with_counts(cuts, contracts, false)
}

/// Replay direct, unshared bridge units with an independently folded census.
/// Only units that match a real contract cable or assembly can alter the
/// judgement. Once those labels are present, other names are only samples.
pub fn saved_direct_contract_bridge_summary(
    cuts: &crate::term_graph::physical_cuts::Cuts,
    contracts: &[fabric_model::isolation::ContractRecord],
) -> Result<Option<cs::BridgeSummary>> {
    saved_contract_bridge_summary_with_counts(cuts, contracts, true)
}

fn saved_contract_bridge_summary_with_counts(
    cuts: &crate::term_graph::physical_cuts::Cuts,
    contracts: &[fabric_model::isolation::ContractRecord],
    direct: bool,
) -> Result<Option<cs::BridgeSummary>> {
    let attachment = usize::try_from(cuts.attachment)?;
    if cuts.attachment_sample.len() != attachment.min(cs::BRIDGE_SAMPLE)
        || cuts
            .fabric_sample
            .iter()
            .any(|bridge| bridge.power_effect.is_some())
    {
        return Ok(None);
    }
    let complete = cuts.fabric == cuts.fabric_sample.len() as u128;
    let omitted = if complete {
        (0, 0)
    } else {
        let names: std::collections::BTreeSet<_> = cuts
            .fabric_sample
            .iter()
            .map(|bridge| bridge.label())
            .collect();
        if !direct
            || cuts.shared_segments != 0
            || cuts.fabric_sample.len() < cs::BRIDGE_SAMPLE
            || names.iter().any(|name| name.contains(" -> "))
            || contracts.iter().flat_map(|record| &record.cuts).any(|cut| {
                matches!(cut.element_kind.as_str(), "assembly" | "cable")
                    && !names.contains(&cut.element)
            })
        {
            return Ok(None);
        }
        let sampled_losing = cuts
            .fabric_sample
            .iter()
            .filter(|bridge| bridge.pairs() > 0);
        let unretained_losing = cuts
            .losing
            .checked_sub(sampled_losing.clone().count() as u128)
            .context("sampled losing bridge count exceeds the folded count")?;
        if unretained_losing != 0
            && sampled_losing
                .filter(|bridge| {
                    fabric_validate::domains::contract_cut_for_bridge(contracts, &bridge.label())
                        .is_none_or(|(_, cut)| {
                            fabric_model::isolation::ContractRecord::standing(cut)
                                != fabric_model::isolation::Standing::Degraded
                        })
                })
                .count()
                < cs::BRIDGE_SAMPLE
        {
            return Ok(None);
        }
        let unretained_fabric = cuts
            .fabric
            .checked_sub(cuts.fabric_sample.len() as u128)
            .context("sampled fabric bridge count exceeds the folded count")?;
        if unretained_losing > unretained_fabric {
            anyhow::bail!("losing bridge count exceeds the fabric bridge count");
        }
        (
            usize::try_from(unretained_fabric)?,
            usize::try_from(unretained_losing)?,
        )
    };
    let cuts_named = cuts
        .fabric_sample
        .iter()
        .map(|bridge| super::graph_bridges::NamedBridge {
            label: bridge.label(),
            by_domain: bridge
                .pairs_by_domain
                .iter()
                .map(|&(domain, pairs)| (domain as usize, pairs))
                .collect(),
        })
        .collect();
    let attachment_sample = cuts
        .attachment_sample
        .iter()
        .map(|bridge| bridge.label())
        .collect();
    Ok(bridge_summary_with_omitted(
        cuts_named,
        Vec::new(),
        attachment,
        attachment_sample,
        usize::try_from(cuts.shared_segments)?,
        contracts,
        omitted,
    )?
    .ok())
}

/// The bridge facts of the design and its row (the facts are 7g's).
pub fn bridges_row_of(
    cx: &BuildCx<'_>,
    model: &Model,
    parts: &UnitParts,
) -> Result<Row<cs::BridgeSummary>> {
    Ok(bridges_row_with_contracts(cx, model, parts, &[])?.0)
}

fn bridges_row_with_contracts(
    cx: &BuildCx<'_>,
    model: &Model,
    parts: &UnitParts,
    contracts: &[fabric_model::isolation::ContractRecord],
) -> Result<(Row<cs::BridgeSummary>, bool)> {
    if let Some(harness) = super::harness_bridges::for_design(cx)? {
        let harness = match harness {
            Ok(harness) => harness,
            Err(reason) => return Ok((Err(reason), false)),
        };
        let islands = match island_bridge_labels(cx, model, parts)? {
            Ok(labels) => labels,
            Err(reason) => return Ok((Err(reason), false)),
        };
        let total = harness.attachments.len();
        let sample = harness
            .attachments
            .into_iter()
            .take(cs::BRIDGE_SAMPLE)
            .collect();
        let summary = bridge_summary(
            harness.fabric,
            islands,
            total,
            sample,
            harness.shared_segments,
            contracts,
        )?;
        return Ok((summary, false));
    }
    // Keep the existing bridge analysis in charge of refusals when the
    // closed-component proof cannot establish the complete row.
    if contracts.is_empty() {
        if let Ok(Some(summary)) = closed_nic_owner::bridges(cx, model, parts) {
            return Ok((Ok(summary), true));
        }
    }
    let analysis = match analyse(cx)? {
        Ok(analysis) => analysis,
        Err(why) => return Ok((Err(why), false)),
    };
    let facts = analysis.facts();
    Ok((
        bridges_row_from_facts(cx, model, &facts, parts, contracts, || {
            super::graph_bridges::sample_attachment_bridges_with_model(
                cx,
                model,
                &analysis,
                cs::BRIDGE_SAMPLE,
            )
        })?,
        false,
    ))
}

// ---------------------------------------------------------------------------------------------
// graph.uniform_degree

fn degree_row(cx: &BuildCx<'_>, model: &Model) -> Result<Row<cs::DegreeSummary>> {
    let groups: DegreeGroups = switch_port_degrees(cx)?;
    let order = cx.get::<FlatVertexKey>(Whole)?;
    let counts = placements(cx);
    let mut non_uniform = Vec::new();
    for tier in groups.non_uniform() {
        let mut distribution = Vec::new();
        for (degree, count) in &tier.degrees {
            // The pins of this tier with this degree, and the switch types that hold them.
            let pins: Vec<_> = groups
                .pins
                .iter()
                .filter(|p| p.tier == tier.ordinal && p.degree == *degree)
                .collect();
            let mut candidates: Vec<String> = Vec::new();
            for pin in &pins {
                let rows = groups
                    .pins
                    .iter()
                    .filter(|p| p.switch_type == pin.switch_type && p.pin == pin.pin)
                    .count();
                if rows > 1 {
                    return Ok(Err(format!(
                        "pin {} of {} has ports of several degrees: its ports are not located",
                        pin.pin, pin.switch_type
                    )));
                }
                let term = cx
                    .ids()
                    .keys()
                    .find(|t| cx.ids().name(*t) == pin.switch_type)
                    .ok_or_else(|| anyhow::anyhow!("no type {}", pin.switch_type))?;
                let placed = counts[term.0 as usize];
                if pin.ports < placed {
                    if let Some(chains) = super::routes::locally_cabled_pin_samples(
                        model,
                        term,
                        &pin.pin,
                        pin.ports,
                        cs::DEGREE_SAMPLE_PORTS,
                    )? {
                        for chain in chains {
                            candidates.push(format!("{}/{}", model.chain_path(&chain)?, pin.pin));
                        }
                        continue;
                    }
                    return Ok(Err(format!(
                        "pin {} of {} is cabled on {} of its {placed} placements: its ports are not located",
                        pin.pin, pin.switch_type, pin.ports
                    )));
                }
                for path in placements_of(cx, model, term, cs::DEGREE_SAMPLE_PORTS)? {
                    candidates.push(format!("{path}/{}", pin.pin));
                }
            }
            let mut keyed = Vec::with_capacity(candidates.len());
            for path in candidates {
                let key = order.key(cx, &path, false)?;
                keyed.push((key, path));
            }
            keyed.sort();
            keyed.dedup();
            distribution.push(cs::DegreeCount {
                degree: *degree as usize,
                count: *count as usize,
                sample_ports: keyed
                    .into_iter()
                    .take(cs::DEGREE_SAMPLE_PORTS)
                    .map(|(_, p)| p)
                    .collect(),
            });
        }
        non_uniform.push(cs::TierDegrees {
            tier: tier.name.clone(),
            ordinal: tier.ordinal,
            cabled_ports: tier.ports as usize,
            distribution,
        });
    }
    Ok(Ok(cs::DegreeSummary::Tiers { non_uniform }))
}

// ---------------------------------------------------------------------------------------------
// verify.CableLengthFeasibility, verify.RackPlacementCoverage

fn cable_reach_row(cx: &BuildCx<'_>, model: &Model) -> Result<Row<cs::ComposedCableReach>> {
    let counts = cable_reach_counts(cx, model)?;
    let cables = counts.connectors / 2 + counts.assemblies_without_members;
    let within = cables <= CABLE_BUDGET;
    let types = cable_types(model)?;
    let cells = cable_cells(cx, model, &types)?;
    let ids = cx.ids();
    let mut unknown_stock = 0u128;
    for (term, list) in &cells {
        for (_, ty) in list {
            if ty.harness.is_none() && ty.length_nm.is_none() {
                unknown_stock += ids.block(*term).placements;
            }
        }
    }
    let first = if within {
        // The flat row records the two-ended cables first (by mate key), then the strand
        // assemblies in path order: the first cable is the least plain one, else the least
        // assembly.
        match counts
            .first_cable
            .clone()
            .or_else(|| least_cable_of(cx, &cells, false))
        {
            Some(path) => {
                let ty = cable_type_of(cx, &cells, &path)?
                    .ok_or_else(|| anyhow::anyhow!("no type row for the cable {path}"))?;
                let end = ty
                    .ends
                    .first()
                    .map(|e| fabric_verilog::identity::escape(&e.name))
                    .unwrap_or_default();
                Some(cs::FirstCable {
                    first_end_id: format!("{path}/{end}"),
                    label: path.clone(),
                    mate_key: path,
                    stock_nm: ty.length_nm.map(|l| l.nm() as i64),
                    assembly_reason: None,
                })
            }
            None => match least_cable_of(cx, &cells, true) {
                Some(path) if counts.assemblies_without_members > 0 => {
                    let ty = cable_type_of(cx, &cells, &path)?
                        .ok_or_else(|| anyhow::anyhow!("no type row for the cable {path}"))?;
                    let chain = find_chain(cx, &path)?
                        .ok_or_else(|| anyhow::anyhow!("no placement for the cable {path}"))?;
                    let cells: Vec<_> = chain.iter().map(|(_, cell)| *cell).collect();
                    let source = super::routes::ModelSource::new(model, cx);
                    let why = super::assemblies::unlocated_reason(&source, &cells)?;
                    Some(cs::FirstCable {
                        first_end_id: String::new(),
                        label: path.clone(),
                        mate_key: path,
                        stock_nm: ty.length_nm.map(|l| l.nm() as i64),
                        assembly_reason: Some(why),
                    })
                }
                _ => None,
            },
        }
    } else {
        None
    };
    let mut racks = 0u128;
    for term in ids.keys() {
        let rows = model.rows_of(term, Table::Racks).count() as u128;
        racks += rows * ids.block(term).placements;
    }
    let has_connections = !shared_closed_flat(cx)?.is_empty();
    // Placed and enveloped racks locate the ends of cables (RT-ARCH-1021): the located form of the
    // row tallies every cable by what its ends know, within the diagnostic budget.
    let located = if counts.located_racks > 0 && within {
        super::rack_reach::tally(cx, model, CABLE_BUDGET)?
    } else {
        None
    };
    Ok(Ok(cs::ComposedCableReach {
        connector_ends: counts.connectors as u64,
        strand_assemblies: counts.assemblies_without_members as u64,
        cables: cables as u64,
        unknown_stock: unknown_stock as u64,
        racks: racks as u64,
        has_connections,
        first,
        located,
        positioned: None,
    }))
}

fn placement_row(cx: &BuildCx<'_>, model: &Model) -> Result<Row<cs::PlacementCoverageSummary>> {
    placement_row_with_work(cx, model).map(|(row, _)| row)
}

/// The work of the placement coverage row: the states the walk that finds the first unplaced
/// devices visited. It does not grow with the placement count.
pub fn placement_work(cx: &BuildCx<'_>, model: &Model) -> Result<usize> {
    placement_row_with_work(cx, model).map(|(_, work)| work)
}

fn placement_row_with_work(
    cx: &BuildCx<'_>,
    model: &Model,
) -> Result<(Row<cs::PlacementCoverageSummary>, usize)> {
    placement_row_from(CoverageSource::Source(cx), model, &|term| {
        placement_device(cx, term)
    })
}

/// Recompute placement coverage from the saved structure and component bindings.
pub fn saved_placement_row(
    stored: &crate::model_store::StoredModel,
) -> Result<Row<cs::PlacementCoverageSummary>> {
    use fabric_verilog::specification::ComponentSpecification;
    let mut devices = HashSet::new();
    let mut kinds = HashMap::new();
    for (term, binding) in &stored.bindings.terms {
        let binding = stored
            .bindings
            .bindings
            .get(binding)
            .context("a stored term has no placement binding")?;
        let id = binding["specification_id"]
            .as_str()
            .context("a stored placement binding has no specification id")?;
        let device = match kinds.entry(id) {
            std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let spec = stored
                    .bindings
                    .specifications
                    .get(id)
                    .context("a stored placement binding has no component specification")?;
                let spec: ComponentSpecification = serde_json::from_value(spec.clone())?;
                *entry.insert(
                    crate::verilog::hierarchy_node_kind(&spec).is_some_and(|kind| kind.is_device()),
                )
            }
        };
        if device {
            devices.insert(*term);
        }
    }
    let model = &stored.model;
    placement_row_from(CoverageSource::Saved(model), model, &|term| {
        Ok(devices.contains(&term))
    })
    .map(|(row, _)| row)
}

fn placement_row_from<'a>(
    source: CoverageSource<'a>,
    model: &'a Model,
    device_at: &DeviceAt<'a>,
) -> Result<(Row<cs::PlacementCoverageSummary>, usize)> {
    let ranked = super::rack_hierarchy::RackHierarchy::from_model(model)?;
    let structure = source.structure();
    let mut fold = PlacementFold::new(source, model, device_at, ranked.as_ref());
    let counts = fold.count()?;
    if counts.placed == 0 || counts.placed == counts.top_level_devices {
        return Ok((
            Ok(cs::PlacementCoverageSummary {
                placed: counts.placed as usize,
                unplaced_total: (counts.top_level_devices - counts.placed) as usize,
                unplaced_sample: Vec::new(),
            }),
            0,
        ));
    }
    let unplaced = counts.top_level_devices - counts.placed;
    let mut walk = Unplaced {
        structure,
        model,
        fold,
        ranked: ranked.as_ref(),
        nodes: HashMap::new(),
        out: Vec::new(),
    };
    walk.visit(structure.root(), 0, "", &Down::default())?;
    let wanted = (unplaced as usize).min(cs::PLACEMENT_DETAIL_SAMPLE);
    let work = walk.fold.work() + walk.nodes.len();
    if walk.out.len() != wanted {
        return Ok((
            Err(format!(
                "{unplaced} of {} devices are outside a placed rack and {} of the first {wanted} were found",
                counts.top_level_devices,
                walk.out.len()
            )),
            work,
        ));
    }
    Ok((
        Ok(cs::PlacementCoverageSummary {
            placed: counts.placed as usize,
            unplaced_total: unplaced as usize,
            unplaced_sample: walk.out,
        }),
        work,
    ))
}

/// The walk that finds the first unplaced top-level devices in the order of the flat hierarchy
/// (`normalize::order_items`, `Order::Traversal`): the rows of a placement in order, and after a
/// row that names a child placement, that placement's subtree. A subtree with no unplaced device
/// (`PlacementFold::cover`, memoized by term, context and what reaches it) is not entered. The walk is
/// keyed by the context of each term (a context that is a variant holds its variant's rows), so
/// no placement of a variant is listed and no walk is bounded by a count.
struct Unplaced<'a> {
    structure: &'a dyn super::wiring::Structure,
    model: &'a Model,
    fold: PlacementFold<'a>,
    ranked: Option<&'a super::rack_hierarchy::RackHierarchy<'a>>,
    /// The nodes met so far by absolute path: kind and parent.
    nodes: HashMap<String, (NodeKind, Option<String>)>,
    out: Vec<cs::UnplacedDevice>,
}

impl Unplaced<'_> {
    /// The cells from `term` down to the placement a row path names (it may pass placements that
    /// own no row): at each step the cell whose rendered name is the longest prefix of the rest.
    fn hops(&self, term: TermKey, rel: &str) -> Result<Option<Vec<LocalCell>>> {
        let mut at = term;
        let mut rest = rel;
        let mut out = Vec::new();
        while !rest.is_empty() {
            let Some((cell, used)) = self
                .fold
                .matching(at, rest)?
                .into_iter()
                .max_by_key(|&(cell, used)| (used, cell))
            else {
                return Ok(None);
            };
            out.push(cell);
            at = self.structure.child(at, cell);
            rest = rest[used..].trim_start_matches('/');
        }
        Ok(Some(out))
    }

    /// The term and context the cells `hops` lead to from `term` in its context `context`.
    fn follow(&self, term: TermKey, context: u32, hops: &[LocalCell]) -> (TermKey, u32) {
        let (mut term, mut context) = (term, context);
        for cell in hops {
            let child = self.structure.child(term, *cell);
            context = self.fold.index.child_context(term, context, *cell, child);
            term = child;
        }
        (term, context)
    }

    /// Enter the placement the cells `hops` lead to from `term` (in `context`) at `prefix`.
    fn enter(
        &mut self,
        term: TermKey,
        context: u32,
        hops: &[LocalCell],
        prefix: &str,
        down: &Down,
    ) -> Result<()> {
        let (mut term, mut context, mut prefix, mut down) =
            (term, context, prefix.to_owned(), down.clone());
        for cell in hops {
            let name = self.structure.render_cell(term, *cell);
            prefix = join(&prefix, &name);
            (term, context, down) = self.fold.descend(term, context, *cell, &down)?;
        }
        let (top, placed) = self.fold.cover(term, context, down.clone())?;
        if top > placed {
            self.visit(term, context, &prefix, &down)?;
        }
        Ok(())
    }

    fn visit(&mut self, term: TermKey, context: u32, prefix: &str, down: &Down) -> Result<()> {
        use super::root_checks::Frontier;
        if let Some(ranked) = self.ranked {
            if down.frontier == Frontier::Device && !down.covered {
                self.out.push(cs::UnplacedDevice {
                    path: prefix.to_owned(),
                    rack: None,
                });
                return Ok(());
            }
            if down.frontier == Frontier::Rack {
                self.nodes.insert(
                    prefix.to_owned(),
                    (NodeKind::Rack, Some(ranked.parent().to_owned())),
                );
            }
            if down.at_ranked_parent(term, ranked) {
                let spans = self.fold.unplaced_spans(term, context, down)?;
                for cell in ranked.frontier_cells_in_spans(term, spans) {
                    if self.out.len() >= cs::PLACEMENT_DETAIL_SAMPLE {
                        break;
                    }
                    self.enter(term, context, &[cell], prefix, down)?;
                }
                return Ok(());
            }
        }
        let rows_term = self.fold.index.rows_term(term, context);
        let absolute = |rel: &str| {
            if rel.is_empty() {
                prefix.to_owned()
            } else {
                join(prefix, rel)
            }
        };
        let mut rows: Vec<(String, NodeKind, Option<String>)> = Vec::new();
        for (_, row) in self.model.rows_of(rows_term, Table::GraphHierarchy) {
            let Some(kind) = row
                .get("kind")
                .and_then(|k| serde_json::from_value::<NodeKind>(k.clone()).ok())
            else {
                continue;
            };
            rows.push((
                below(row["path"].as_str().unwrap_or_default()),
                kind,
                row["parent_path"].as_str().map(below),
            ));
        }
        let covered: HashSet<String> = cover_keys(self.model, rows_term)
            .into_iter()
            .chain(down.pending.iter().cloned())
            .collect();
        let local: HashMap<String, (NodeKind, Option<String>)> = rows
            .iter()
            .map(|(rel, kind, parent)| (rel.clone(), (kind.clone(), parent.clone())))
            .collect();
        if rows.is_empty() {
            for index in 0..self.structure.cell_count(term) {
                if self.out.len() >= cs::PLACEMENT_DETAIL_SAMPLE {
                    return Ok(());
                }
                self.enter(term, context, &[LocalCell(index as u32)], prefix, down)?;
            }
            return Ok(());
        }
        for (rel, kind, parent) in &rows {
            if self.out.len() >= cs::PLACEMENT_DETAIL_SAMPLE {
                return Ok(());
            }
            let path = absolute(rel);
            self.nodes.insert(
                path.clone(),
                (kind.clone(), parent.as_deref().map(absolute)),
            );
            let hops = if rel.is_empty() {
                None
            } else {
                self.hops(term, rel)?
            };
            if kind.is_device() {
                let (mut device, mut cover) = (down.device, down.covered || covered.contains(rel));
                // The placement row of the device's own term (its variant's, at a variant).
                if let Some(hops) = &hops {
                    let (own, own_context) = self.follow(term, context, hops);
                    let own = self.fold.index.rows_term(own, own_context);
                    cover |= directly_covered(self.model, own);
                }
                let mut at = parent.clone();
                while let Some(p) = at {
                    let Some((k, up)) = local.get(&p) else { break };
                    device |= k.is_device();
                    cover |= covered.contains(&p);
                    at = up.clone();
                }
                if !device && !cover {
                    // The nearest rack among the ancestors, across the terms.
                    let mut rack = None;
                    let mut up = self.nodes[&path].1.clone();
                    while let Some(p) = up {
                        let Some((k, next)) = self.nodes.get(&p) else {
                            break;
                        };
                        if *k == NodeKind::Rack {
                            rack = Some(p);
                            break;
                        }
                        up = next.clone();
                    }
                    self.out.push(cs::UnplacedDevice { path, rack });
                }
            }
            if let Some(hops) = &hops {
                self.enter(term, context, hops, prefix, down)?;
            }
        }
        Ok(())
    }
}
