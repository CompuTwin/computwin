//! Complete saved report replay for supported physical fabric shapes.
pub(super) mod bridges;
pub(super) mod cable_reach;
mod composed_contracts;
pub(super) mod degree;
mod fabric;
mod mapped_cables;
mod mixed_media;
mod nicless_nvlink;
mod nvlink_forwarding;
pub(super) mod powered_direct;
pub(super) mod reachability;
mod routed_optical;
use anyhow::Result;
use fabric_analysis::check_summary as cs;
use fabric_engine::{
    build::rack_hierarchy::{self, RackHierarchy},
    build::routes::{CableRow, CableTypeRow},
    model_store::{SavedReportModel, StoredModel},
    term_graph::{
        classes::CLASS_ENDPOINT,
        derive::{NVLINK_PORT, NVSWITCH_PORT},
        Val,
    },
};
use fabric_model::{
    normalized::{absolutize_str, Model, Table, TermKey, REL},
    CableMedium,
};

/// Compare every saved finding with independently derived facts, after checking
/// the structural certificate. A wider topology stays outside this proof
/// until its other findings can be replayed.
pub fn verify_saved_report(stored: &StoredModel) -> Result<bool> {
    verify_report(stored, None)
}

/// The model and the finite route proof both came from the same sealed database snapshot.
pub fn verify_admitted_saved_report(report: &SavedReportModel) -> Result<bool> {
    verify_report(report.stored(), Some(report))
}

fn verify_report(stored: &StoredModel, proof: Option<&SavedReportModel>) -> Result<bool> {
    let Some(checks) = rederive_checks(stored, proof)? else {
        return Ok(false);
    };
    compare_report(stored, &checks)
}

/// Check a complete optical report from primary physical facts before projecting the graph.
pub fn verify_primary_saved_report(report: &SavedReportModel) -> Result<bool> {
    let stored = report.stored();
    // Scoped budget replay also checks legacy disclosure wording in rederive_checks.
    if fabric_engine::build::power_membership::has_scoped_budgets(stored) {
        return Ok(false);
    }
    RackHierarchy::verify_stored(stored)?;
    let Some(checks) = routed_optical::checks(stored, Some(report), true)? else {
        return Ok(false);
    };
    compare_report(stored, &checks)
}

fn compare_report(stored: &StoredModel, checks: &[fabric_validate::CheckResult]) -> Result<bool> {
    for (index, recomputed) in checks.iter().enumerate() {
        let saved = stored.checks.get(index);
        let expected = serde_json::to_value(recomputed)?;
        anyhow::ensure!(
            saved == Some(&expected),
            "the stored report row {} differs from the independently recomputed finding",
            recomputed.check_name()
        );
    }
    anyhow::ensure!(
        stored.checks.len() == checks.len(),
        "the stored report has additional findings outside the rederived report"
    );
    Ok(true)
}

/// The complete independently computed rows when the normalized proof covers this design.
/// Callers that also verify an archived graph compare these with its saved report in order.
pub fn rederive_saved_report(
    report: &SavedReportModel,
) -> Result<Option<fabric_validate::ValidationReport>> {
    Ok(rederive_checks(report.stored(), Some(report))?
        .map(|checks| fabric_validate::ValidationReport::from_checks(checks, 0)))
}

fn rederive_checks(
    stored: &StoredModel,
    proof: Option<&SavedReportModel>,
) -> Result<Option<Vec<fabric_validate::CheckResult>>> {
    RackHierarchy::verify_stored(stored)?;
    let scoped_disclosures = if fabric_engine::build::power_membership::has_scoped_budgets(stored) {
        let disclosures = stored.disclosures()?;
        if powered_direct::proved_budgets(stored, &disclosures.power_budgets)?.is_none() {
            return Ok(None);
        }
        Some(disclosures)
    } else {
        None
    };
    let mut summaries = direct_summaries(stored)?;
    if summaries.is_none() {
        summaries = fabric::summaries(stored)?;
    }
    if summaries.is_none() {
        summaries = isolated_compute_summaries(stored)?;
    }
    if summaries.is_none() {
        summaries = nicless_nvlink::summaries(stored)?;
    }
    let mut checks = if let Some(summaries) = summaries {
        fabric_verify::design_validation::composed_design_report(
            &summaries,
            &stored.disclosures()?,
        )?
        .into_display_report()?
        .checks()
        .to_vec()
    } else if let Some(checks) = composed_contracts::checks(stored)? {
        checks
    } else if let Some(checks) = routed_optical::checks(stored, proof, false)? {
        checks
    } else if let Some(checks) = mapped_cables::checks(stored)? {
        checks
    } else if let Some(checks) = mixed_media::checks(stored)? {
        checks
    } else if let Some(checks) = powered_direct::checks(stored)? {
        checks
    } else {
        return Ok(None);
    };
    use fabric_verify::producer_checks::{legacy_power_budget_checks, POWER_BUDGET_NEAR_CAP_CHECK};
    if let Some(disclosures) = scoped_disclosures {
        if let Some(legacy) =
            legacy_power_budget_checks(&stored.checks, &disclosures.power_budgets)?
        {
            for (row, expected) in checks
                .iter_mut()
                .filter(|row| row.check_name() == POWER_BUDGET_NEAR_CAP_CHECK.name())
                .zip(legacy)
            {
                *row = expected;
            }
        }
    }
    Ok(Some(checks))
}

/// `verify_saved_report` independently validates the counted hierarchy recipe.
/// It conveys the same physical rows and adds no design report obligation.
fn report_root_facts(model: &Model) -> impl Iterator<Item = &str> {
    model
        .root_facts
        .keys()
        .map(String::as_str)
        .filter(|key| *key != rack_hierarchy::FACT)
}

/// Reject evidence that would add report rows or change the inferred global scope.
fn unplaced_packet_fabric(stored: &StoredModel, switches: bool) -> Result<bool> {
    Ok(unplaced_without_disclosures(stored, switches)?
        && stored.model.rows.keys().all(|key| {
            matches!(
                key.table,
                Table::CableTypes
                    | Table::Cables
                    | Table::Computes
                    | Table::DeviceHardwareFacts
                    | Table::Faces
                    | Table::GraphHierarchy
                    | Table::Nets
            ) || (switches && matches!(key.table, Table::Switches | Table::DomainDecls))
        }))
}

fn unplaced_without_disclosures(stored: &StoredModel, switch_tiers: bool) -> Result<bool> {
    let model = &stored.model;
    Ok(model.context_overrides.is_empty()
        && model.placement_overrides.is_empty()
        && model.variant_contexts.is_empty()
        && model
            .root_facts
            .get("groups")
            .is_none_or(|groups| groups.as_array().is_some_and(Vec::is_empty))
        && report_root_facts(model).all(|name| {
            matches!(name, "format" | "groups" | "name") || (switch_tiers && name == "switch_tiers")
        })
        && stored.disclosures()? == Default::default())
}

/// One isolated NIC per compute placement. Internal inventory adds no component
/// when the only vertex template is the external port and there are no links.
fn isolated_compute_summaries(stored: &StoredModel) -> Result<Option<cs::DesignSummaries>> {
    let model = &stored.model;
    let graph = &stored.graph;
    if ["tg_domain", "tg_edge", "tg_chain", "tg_internal_link"]
        .iter()
        .any(|table| graph.row_count(table) != 0)
        || !unplaced_without_disclosures(stored, false)?
        || !model.rows.iter().all(|(key, row)| match key.table {
            Table::Computes
            | Table::DeviceHardwareFacts
            | Table::Faces
            | Table::GraphHierarchy
            | Table::Nets
            | Table::TopoHierarchy => true,
            Table::TopoInstances => row["topology"]["links"]
                .as_array()
                .is_some_and(Vec::is_empty),
            _ => false,
        })
    {
        return Ok(None);
    }
    let [vertex] = graph.rows("tg_vertex") else {
        return Ok(None);
    };
    let [Val::Int(term), _, Val::Text(kind), _, Val::Int(0), _, Val::Int(flags)] =
        vertex.as_slice()
    else {
        return Ok(None);
    };
    let mut computes = model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Computes);
    let Some((key, compute)) = computes.next() else {
        return Ok(None);
    };
    if computes.next().is_some()
        || kind != "port"
        || flags & CLASS_ENDPOINT == 0
        || flags & (NVLINK_PORT | NVSWITCH_PORT) != 0
        || compute["num_nics"].as_u64() != Some(1)
        || compute["num_nvlink_ports"].as_u64().unwrap_or(0) != 0
        || !compute["location"].is_null()
        || !compute["position_3d"].is_null()
    {
        return Ok(None);
    }
    let Some([port]) = compute["ports"].as_array().map(Vec::as_slice) else {
        return Ok(None);
    };
    let Some(path) = port["path"].as_str() else {
        return Ok(None);
    };
    let vertex_term = TermKey(u32::try_from(*term)?);
    let Some(&copies) = model.placement_counts.get(&key.term) else {
        return Ok(None);
    };
    if copies == 0 || model.placement_counts.get(&vertex_term) != Some(&copies) {
        return Ok(None);
    }
    // Inventory may live on the module that places the device. Bind its port
    // to one concrete child in the template. Equal multiplicity then accounts
    // for every placement of the vertex term, including nested repetitions.
    if key.term != vertex_term {
        let Some(device) = compute["path"].as_str() else {
            return Ok(None);
        };
        let local = if key.term == model.root {
            device
        } else {
            let Some(local) = device.strip_prefix(REL).and_then(|s| s.strip_prefix('/')) else {
                return Ok(None);
            };
            local
        };
        let Some(child) = model
            .cells_of(key.term)
            .iter()
            .find(|cell| cell.name == local)
        else {
            return Ok(None);
        };
        let face = path.strip_prefix(device).and_then(|s| s.strip_prefix('/'));
        if child.child != vertex_term
            || !model.rows.iter().any(|(key, row)| {
                key.term == vertex_term
                    && key.table == Table::Faces
                    && Some(key.key.as_str()) == face
                    && row["pin"].as_u64() == Some(0)
                    && row["fabric_port"].as_bool() == Some(true)
            })
        {
            return Ok(None);
        }
    }
    if copies > 1 && !path.starts_with(REL) || model.contexts.count(key.term.0, 0)? != copies {
        return Ok(None);
    }
    let devices = usize::try_from(copies)?;
    let mut paths = Vec::new();
    for chain in model
        .contexts
        .chains(key.term.0, 0)
        .take(cs::REACHABILITY_SAMPLE_ALONE)
    {
        paths.push(absolutize_str(path, &model.chain_path(&chain)?));
    }
    let scope = cs::ReachablePass {
        global: false,
        global_endpoints: None,
        alone_total: devices,
        alone_sample_paths: paths,
        ..inferred_scope(1)
    };
    let partitions = if devices == 1 {
        cs::PartitionSummary::Connected {
            num_components: 1,
            vertices: 1,
            components_without_endpoints_or_switches: 0,
        }
    } else {
        // v1 exposes one size per component in this finding.
        let mut sizes = Vec::new();
        sizes.try_reserve_exact(devices)?;
        sizes.resize(devices, 1);
        cs::PartitionSummary::Aligned {
            num_components: devices,
            component_sizes: sizes,
            declared_domains: devices,
            origin: cs::SummaryOrigin::Inferred,
            named_sample: Vec::new(),
            alone_domains: devices,
            components_without_endpoints_or_switches: 0,
        }
    };
    Ok(Some(summaries(
        reachable_pair(scope),
        partitions,
        devices,
        attachment_bridge_summary(Vec::new()),
        0,
        None,
        0,
    )))
}

fn direct_summaries(stored: &StoredModel) -> Result<Option<cs::DesignSummaries>> {
    let model = &stored.model;
    if !unplaced_packet_fabric(stored, false)? {
        return Ok(None);
    }

    let root = model.root;
    let cells = model.cells_of(root);
    if cells.len() != 3
        || cells
            .iter()
            .any(|cell| !model.cells_of(cell.child).is_empty())
    {
        return Ok(None);
    }
    let mut cables = model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Cables);
    let Some((key, cable)) = cables.next() else {
        return Ok(None);
    };
    if cables.next().is_some() {
        return Ok(None);
    }
    let cable: CableRow = serde_json::from_value(cable.clone())?;
    if key.term != root
        || cells
            .get(cable.cell as usize)
            .map(|cell| cell.name.as_str())
            != Some(key.key.as_str())
    {
        return Ok(None);
    }
    let cable_cell = &cells[cable.cell as usize];
    let mut types = model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::CableTypes);
    let Some((type_key, ty)) = types.next() else {
        return Ok(None);
    };
    if type_key.term != cable_cell.child || types.next().is_some() {
        return Ok(None);
    }
    let ty: CableTypeRow = serde_json::from_value(ty.clone())?;
    if ty.medium != CableMedium::Fiber
        || ty.ends.len() != 2
        || ty.harness.is_some()
        || ty.binary_map.is_some()
        || ty.lane_map != [0]
        || !ty.service_resources.is_empty()
    {
        return Ok(None);
    }

    let mut endpoints = std::collections::BTreeMap::new();
    for index in (0..cells.len()).filter(|&index| index != cable.cell as usize) {
        endpoints.insert(index as u32, &cells[index]);
    }
    if cable.ends.len() != 2 {
        return Ok(None);
    }
    let mut mated = std::collections::BTreeSet::new();
    for lanes in &cable.ends {
        let [lane] = lanes.as_slice() else {
            return Ok(None);
        };
        let Some((path, 0)) = &lane.terminal else {
            return Ok(None);
        };
        let [cell] = path.as_slice() else {
            return Ok(None);
        };
        if !lane.exits.is_empty() || !endpoints.contains_key(cell) || !mated.insert(*cell) {
            return Ok(None);
        }
    }
    let mut computes = std::collections::BTreeSet::new();
    for (key, row) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Computes)
    {
        let Some(path) = row["path"].as_str() else {
            return Ok(None);
        };
        if key.term != root
            || row["num_nics"].as_u64() != Some(1)
            || row["num_nvlink_ports"].as_u64().unwrap_or(0) != 0
            || !row["ports"]
                .as_array()
                .is_some_and(|ports| ports.len() == 1)
            || row["nvlink_ports"]
                .as_array()
                .is_some_and(|ports| !ports.is_empty())
            || !row["position_3d"].is_null()
            || !row["location"].is_null()
            || !computes.insert(path)
        {
            return Ok(None);
        }
    }
    let devices: std::collections::BTreeSet<_> =
        endpoints.values().map(|cell| cell.name.as_str()).collect();
    if computes != devices {
        return Ok(None);
    }

    // The certificate already held these derived graph rows to the primary
    // rows. Here they independently establish that only the two reachable
    // compute ports are in the partition and there is one closed lane.
    if stored.graph.row_count("tg_domain") != 0
        || stored.graph.row_count("tg_internal_link") != 0
        || stored.graph.row_count("tg_chain") != 1
    {
        return Ok(None);
    }
    let chains = stored.graph.packed("tg_chain");
    let chain = chains.iter().next().expect("one closed chain");
    if chain.int("term")? != i64::from(root.0)
        || chain.val("n") != &Val::Int(1)
        || chain.int("outer")? != 1
    {
        return Ok(None);
    }
    let mut vertex_counts = std::collections::BTreeMap::new();
    for row in stored.graph.rows("tg_vertex") {
        let [Val::Int(term), _, Val::Text(kind), _, Val::Int(0), _, Val::Int(flags)] =
            row.as_slice()
        else {
            return Ok(None);
        };
        if kind != "port"
            || flags & CLASS_ENDPOINT == 0
            || flags & (NVLINK_PORT | NVSWITCH_PORT) != 0
        {
            return Ok(None);
        }
        *vertex_counts.entry(*term).or_insert(0u32) += 1;
    }
    if endpoints
        .values()
        .any(|cell| vertex_counts.get(&i64::from(cell.child.0)) != Some(&1))
        || vertex_counts.keys().any(|term| {
            !endpoints
                .values()
                .any(|cell| i64::from(cell.child.0) == *term)
        })
    {
        return Ok(None);
    }

    let stock_nm = ty
        .length_nm
        .map(|length| i64::try_from(length.nm()))
        .transpose()?;
    Ok(Some(summaries(
        reachable_pair(inferred_scope(2)),
        cs::PartitionSummary::Connected {
            num_components: 1,
            vertices: 2,
            components_without_endpoints_or_switches: 0,
        },
        2,
        attachment_bridge_summary(vec![key.key.clone()]),
        1,
        Some(first_cable(&key.key, &ty.ends[0].name, stock_nm)),
        u64::from(stock_nm.is_none()),
    )))
}

fn first_cable(cable: &str, first_end: &str, stock_nm: Option<i64>) -> cs::FirstCable {
    let first_end = fabric_model::identifier_escape::escape(first_end);
    cs::FirstCable {
        label: cable.to_owned(),
        mate_key: cable.to_owned(),
        first_end_id: format!("{cable}/{first_end}"),
        stock_nm,
        assembly_reason: None,
    }
}

fn inferred_scope(nics: usize) -> cs::ReachablePass {
    cs::ReachablePass {
        global: true,
        origin: cs::SummaryOrigin::Inferred,
        global_endpoints: Some(cs::DomainFacts {
            name: None,
            members: "NICs".to_owned(),
            count: nics,
        }),
        assessed_total: usize::from(nics >= 2),
        assessed_sample: Vec::new(),
        alone_total: usize::from(nics == 1),
        alone_members: (nics == 1).then(|| "NICs".to_owned()),
        alone_sample_paths: Vec::new(),
        other_domains_total: 0,
        other_domains_sample: Vec::new(),
    }
}

fn reachable_pair(scope: cs::ReachablePass) -> [cs::ReachabilityOutcome; 2] {
    [
        cs::ReachabilityOutcome::Reachable(scope.clone()),
        cs::ReachabilityOutcome::Reachable(scope),
    ]
}

fn attachment_bridge_summary(attachment_sample: Vec<String>) -> cs::BridgeSummary {
    cs::BridgeSummary::Assessed(cs::BridgeFacts {
        hints: Vec::new(),
        fabric_total: 0,
        losing_total: 0,
        attachment_total: attachment_sample.len(),
        harmless_total: 0,
        fabric_sample: Vec::new(),
        fabric_sample_lost_pairs: Vec::new(),
        attachment_sample,
        shared_risk_segments: 0,
        degraded_total: 0,
        degraded_sample: Vec::new(),
        degraded_sample_pairs: Vec::new(),
        degraded_contracts: Vec::new(),
        degraded_max_pairs: 0,
        critical_judged: 0,
        unjudged: 0,
        power: None,
    })
}

fn summaries(
    [full_mesh, fabric_only]: [cs::ReachabilityOutcome; 2],
    partitions: cs::PartitionSummary,
    devices: usize,
    bridges: cs::BridgeSummary,
    cables: u64,
    first: Option<cs::FirstCable>,
    unknown_stock: u64,
) -> cs::DesignSummaries {
    cs::DesignSummaries {
        full_mesh: cs::ReachabilitySummary {
            row: cs::ReachabilityRow::FullMesh,
            outcome: full_mesh,
        },
        fabric_only: cs::ReachabilitySummary {
            row: cs::ReachabilityRow::FabricOnly,
            outcome: fabric_only,
        },
        partitions,
        bridges,
        degree: cs::DegreeSummary::Tiers {
            non_uniform: Vec::new(),
        },
        cable_reach: cs::ComposedCableReach {
            connector_ends: 2 * cables,
            strand_assemblies: 0,
            cables,
            unknown_stock,
            racks: 0,
            has_connections: cables != 0,
            first,
            located: None,
            positioned: None,
        },
        placement: cs::PlacementCoverageSummary {
            placed: 0,
            unplaced_total: devices,
            unplaced_sample: Vec::new(),
        },
    }
}
