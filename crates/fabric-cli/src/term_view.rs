//! `view` on a sealed term model (RT-ARCH-833 piece R4c).
//!
//! An explicit `model.sqlite` serves the term endpoints from the verified pair alone.
//! A directory with a companion GraphIR authenticated by the seal also serves
//! legacy endpoints from that graph.
//!
//! A term project has no flat system-model document and none is rebuilt: the session has no
//! `system_model`, so the viewer answers 404 at `/api/system-model` and serves the fabric itself.
mod topology;

use crate::cmd::{print_text_report, summarize_failed_report, ViewSession};
use crate::term_graph::{
    detached_publication_seal, explicit_term_model_dir, verify_graph_opened, MODEL_FILE, SEAL_FILE,
};
use anyhow::{Context, Result};
use fabric_engine::model_store::{physical, Seal};
use fabric_model::stage_timing::mark;
use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

/// The session of `computwin view <dir|model.sqlite>` for a sealed term model.
///
/// `from_disk` is whether the model was read from a project on disk (`view <dir>`); a model built
/// from sources for this view (`view <design.v>`) is admitted from nowhere, so that line is not
/// printed for it.
pub(crate) fn prepare_term_view(
    input: &Path,
    output_dir: Option<PathBuf>,
    from_disk: bool,
) -> Result<ViewSession> {
    let explicit = explicit_term_model_dir(input);
    let detached = explicit.is_some();
    let dir = explicit.unwrap_or(input);
    let database = dir.join(MODEL_FILE);
    anyhow::ensure!(
        database.is_file(),
        "viewer input has no sealed term model (model.sqlite)"
    );
    let seal_bytes = std::fs::read(dir.join(SEAL_FILE))
        .context("viewer input has no model integrity seal (trust/model.sqlite.json)")?;
    let seal = Seal::from_json(&seal_bytes)?;
    let checked = crate::cmd::claims_checked(input, &seal)?;
    let certificate = checked
        .then(|| crate::cmd::read_certificate(dir))
        .transpose()?;
    let (db, snapshot) = physical::capture(&database, &seal)?;
    let stored = std::sync::Arc::new(physical::load_with_graph_if(&db, |_| checked)?);
    let evidence_level = if let Some(certificate) = certificate {
        crate::cmd::admit_certificate(dir, &seal, &certificate, &stored, None)?;
        crate::cmd::EvidenceLevel::Checked
    } else {
        crate::cmd::EvidenceLevel::DiagnosticOnly
    };
    mark("view_verify_and_load");
    // The design checks shown are the rows the build stored, never derived again from a flat
    // view (RT-ARCH-1039): a model that failed validation is refused here as it is on `validate`.
    let report = stored_report(&stored)?;
    anyhow::ensure!(
        report.passed(),
        "viewer system model failed native validation: {}",
        summarize_failed_report(&report)
    );
    if report.summary().failed_warnings > 0 {
        print_text_report(&report);
    }
    mark("view_design_checks");
    // The seal says whether the directory has a companion graph. An explicit
    // file requests the verified SQLite pair alone.
    let companion = if !detached {
        let graph = verify_graph_opened(dir, &seal)?;
        mark("view_verify_graph");
        graph
            .map(|graph| admit_companion(graph, stored.clone()))
            .transpose()?
    } else {
        None
    };
    let system_model_path = output_dir
        .as_deref()
        .map(|out| export_model_pair(dir, out, &seal, seal_bytes, |path| snapshot.copy_to(path)))
        .transpose()?;
    if from_disk {
        println!(
            "Sealed term model admitted with {} evidence",
            evidence_level.as_str()
        );
    }
    // The terms of the model, for the requests answered by address (RT-ARCH-1039).
    use fabric_viewer::term::TermModel;
    let mut term = TermModel::from_physical_records(stored);
    if let Some(companion) = companion {
        term = term.with_companion(companion);
    }
    let term = std::sync::Arc::new(term);
    Ok(ViewSession {
        term: Some(term),
        expanded_fabric: None,
        system_model_path,
        reachability_scope: None,
        persisted_graph: None,
    })
}

fn export_model_pair(
    source: &Path,
    output: &Path,
    seal: &Seal,
    seal_bytes: Vec<u8>,
    copy_model: impl FnOnce(&Path) -> Result<()>,
) -> Result<PathBuf> {
    let model = output.join(MODEL_FILE);
    let existing = match output.canonicalize() {
        Ok(existing) if existing == source.canonicalize()? => return Ok(model),
        Ok(existing) => Some(existing),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(error).context("Failed to resolve the viewer output directory"),
    };
    let output: PathBuf = output.components().collect();
    let parent = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let stage_parent = existing.as_deref().unwrap_or(parent);
    fs::create_dir_all(stage_parent).with_context(|| {
        format!(
            "Failed to create viewer output directory {}",
            stage_parent.display()
        )
    })?;
    let staged = tempfile::Builder::new()
        .prefix(".computwin-view-")
        .tempdir_in(stage_parent)?;
    fs::create_dir(staged.path().join("trust"))?;
    copy_model(&staged.path().join(MODEL_FILE)).context("Failed to copy model.sqlite")?;
    let seal_bytes = detached_publication_seal(seal, seal_bytes)?;
    fs::write(staged.path().join(SEAL_FILE), &seal_bytes)
        .context("Failed to copy the model seal")?;
    let detached = physical::open_archive(staged.path())?.0;

    if let Some(existing) = existing {
        publish_existing_model_pair(existing.as_path(), staged, &detached, &seal_bytes)?;
    } else {
        crate::cmd::publish_staged_graph_no_replace(staged.path(), &output)?;
    }
    Ok(model)
}

fn existing_pair_entry(path: &Path, directory: bool) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            anyhow::ensure!(
                if directory {
                    metadata.is_dir()
                } else {
                    metadata.is_file()
                },
                "viewer output path '{}' is occupied by a different entry",
                path.display()
            );
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("Failed to inspect {}", path.display())),
    }
}

fn publish_existing_model_pair(
    output: &Path,
    staged: tempfile::TempDir,
    seal: &Seal,
    seal_bytes: &[u8],
) -> Result<()> {
    // Keep concurrent exports into the same directory from interleaving their model and seal.
    #[cfg(unix)]
    let _publication_lock = {
        let directory = fs::File::open(output)?;
        rustix::fs::flock(&directory, rustix::fs::FlockOperation::LockExclusive)?;
        directory
    };
    verify_graph_opened(output, seal)?;
    let model = output.join(MODEL_FILE);
    let previous_model = existing_pair_entry(&model, false)?;
    let seal_path = output.join(SEAL_FILE);
    let trust = seal_path.parent().expect("the seal has a parent directory");
    let previous_trust = existing_pair_entry(trust, true)?;
    existing_pair_entry(&seal_path, false)?;
    if !previous_trust {
        fs::create_dir(trust)?;
    }
    let result = (|| -> Result<()> {
        let mut publication_seal = tempfile::NamedTempFile::new_in(trust)?;
        publication_seal.write_all(seal_bytes)?;
        let backup = staged.path().join("previous-model.sqlite");
        if previous_model {
            fs::hard_link(&model, &backup).context("Failed to retain the previous viewer model")?;
        }
        fs::rename(staged.path().join(MODEL_FILE), &model)
            .context("Failed to publish viewer model.sqlite")?;
        if let Err(error) = publication_seal.persist(&seal_path) {
            let rollback = if previous_model {
                fs::rename(&backup, &model)
            } else {
                fs::remove_file(&model)
            };
            if let Err(rollback) = rollback {
                anyhow::bail!(
                    "Failed to publish the viewer model seal: {error}; restoring the previous viewer model failed: {rollback}; staged data remains at {}",
                    staged.keep().display()
                );
            }
            return Err(error).context("Failed to publish the viewer model seal");
        }
        Ok(())
    })();
    if result.is_err() && !previous_trust {
        let _ = fs::remove_dir(trust);
    }
    result
}

/// The report of the rows the build stored.
fn stored_report(
    stored: &fabric_engine::model_store::StoredModel,
) -> Result<fabric_validate::ValidationReport> {
    let rows = stored
        .checks
        .iter()
        .map(fabric_validate::CheckResult::from_stored_row)
        .collect::<std::result::Result<Vec<_>, _>>()
        .context("the stored report rows are malformed")?;
    Ok(fabric_validate::ValidationReport::from_checks(rows, 0))
}

/// Visit the device rows of their effective placements, including historical named groups.
fn visit_devices<T: serde::de::DeserializeOwned>(
    records: &fabric_engine::scoped_records::ScopedRecords,
    index: &fabric_reconcile::term_runs::PlacementIndex<'_>,
    table: fabric_model::normalized::Table,
    mut visit: impl FnMut(T) -> Result<()>,
) -> Result<()> {
    let model = records.model();
    if let Some(groups) = model.root_facts.get("groups") {
        for group in groups.as_array().context("invalid saved device groups")? {
            for row in group[table.name()]
                .as_array()
                .context("invalid saved device group")?
            {
                visit(serde_json::from_value(row.clone())?)?;
            }
        }
    }
    visit_owned_rows(records, index, table, |row| {
        visit(serde_json::from_value(row)?)
    })
}

pub(crate) fn visit_owned_rows(
    records: &fabric_engine::scoped_records::ScopedRecords,
    index: &fabric_reconcile::term_runs::PlacementIndex<'_>,
    table: fabric_model::normalized::Table,
    mut visit: impl FnMut(serde_json::Value) -> Result<()>,
) -> Result<()> {
    visit_row_placements(records, index, table, |at| {
        for row in records.rows_owned_at(at, table)? {
            visit(row)?;
        }
        Ok(())
    })
}

pub(crate) fn visit_row_placements(
    records: &fabric_engine::scoped_records::ScopedRecords,
    index: &fabric_reconcile::term_runs::PlacementIndex<'_>,
    table: fabric_model::normalized::Table,
    mut visit: impl FnMut(&fabric_engine::scoped_records::Placement) -> Result<()>,
) -> Result<()> {
    let families: std::collections::BTreeSet<_> = records
        .model()
        .rows
        .keys()
        .filter(|key| key.table == table)
        .map(|key| index.base(key.term))
        .collect();
    for family in families {
        for rank in 0..index.total(family) {
            let chain = index
                .unrank(rank, family)
                .context("invalid row owner rank")?;
            let at = records.placement(&index.names_of(&chain).join("/"))?;
            visit(&at)?;
        }
    }
    Ok(())
}

/// A placement can contain multiple devices. Attribute each projected hub to the
/// device whose boundary ports it forwards, once, when that device is visited.
fn compare_projected_forwarding(
    comparison: &mut fabric_trust::ForwardingComparison<'_>,
    device: &str,
    projection: &fabric_model::nvlink_projection::NvlinkProjection,
) -> Result<()> {
    for (owner, ports) in &projection.forwarding {
        if ports.len() >= 2 && projection.ports[&ports[0].path].envelope == device {
            comparison.device(owner, ports.iter())?;
        }
    }
    Ok(())
}

/// Every declared device port, including unused ports, must have exactly one graph vertex.
pub(crate) fn check_companion_device_ports(
    records: &fabric_engine::scoped_records::ScopedRecords,
    graph: &fabric_graph::FabricGraph,
) -> Result<std::collections::HashSet<u32>> {
    use fabric_graph::{HierarchyNodeId, NodeType};
    use fabric_model::normalized::Table;

    let index = fabric_reconcile::term_runs::PlacementIndex::new(records.model());
    // Group names and device paths share the same namespace, even for empty groups
    // and devices that have no ports to match against the graph.
    let mut components = std::collections::HashSet::new();
    let mut record_component = |path: &str| -> Result<()> {
        anyhow::ensure!(
            components.insert(path.to_owned()),
            "duplicate semantic identity '{path}'"
        );
        Ok(())
    };
    if let Some(groups) = records.model().root_facts.get("groups") {
        for group in groups.as_array().context("invalid saved device groups")? {
            record_component(group["name"].as_str().context("invalid saved group name")?)?;
        }
    }
    let mut forwarding = fabric_trust::ForwardingComparison::new(graph)?;
    let mut matched = std::collections::HashSet::new();
    let mut resolve = |path: &str| -> Result<_> {
        let vertex = graph
            .vertex_by_path(path)
            .with_context(|| format!("lowering: missing device port '{path}'"))?;
        anyhow::ensure!(
            matched.insert(vertex.index()),
            "lowering: repeated device port '{path}'"
        );
        Ok(vertex)
    };
    visit_devices(
        records,
        &index,
        Table::Computes,
        |compute: fabric_model::ComputeDef| {
            record_component(&compute.path)?;
            fabric_model::check_words::explicit_port_owners(
                std::iter::empty(),
                std::iter::once(&compute),
            )
            .map_err(anyhow::Error::msg)?;
            let owner = HierarchyNodeId::from_stable_name(&compute.path);
            for port in &compute.ports {
                let vertex = resolve(&port.path)?;
                let parent = vertex.parent_device()?;
                anyhow::ensure!(
                    vertex.node_type() == NodeType::ComputeNic
                        && parent.id() == owner
                        && parent.label() == compute.path,
                    "lowering: compute NIC '{}' does not match its declared type and owner '{}'",
                    port.path,
                    compute.path
                );
            }
            if !compute.nvlink_ports.is_empty() {
                let projection = records.device_port_projection(&compute.path)?;
                compare_projected_forwarding(&mut forwarding, &compute.path, &projection)?;
                if !projection.envelopes.contains(&compute.path)
                    && compute.ports.len() + compute.nvlink_ports.len() >= 2
                {
                    forwarding.device(
                        &compute.path,
                        compute.ports.iter().chain(&compute.nvlink_ports),
                    )?;
                }
                for port in &compute.nvlink_ports {
                    let owner = projection
                        .ports
                        .get(&port.path)
                        .map_or(compute.path.as_str(), |chip| chip.path.as_str());
                    let vertex = resolve(&port.path)?;
                    let parent = vertex.parent_device()?;
                    anyhow::ensure!(
                        vertex.node_type() == NodeType::GenericPort
                            && parent.id() == HierarchyNodeId::from_stable_name(owner)
                            && parent.label() == owner,
                        "lowering: NVLink port '{}' differs from its declared type or owner '{}'",
                        port.path,
                        owner
                    );
                }
            }
            Ok(())
        },
    )?;
    let tiers: Vec<fabric_model::SwitchTierDef> = records
        .model()
        .root_facts
        .get("switch_tiers")
        .map(serde::Deserialize::deserialize)
        .transpose()?
        .unwrap_or_default();
    if let Some(mismatch) = fabric_trust::compare_switch_tier_table(&tiers, graph)? {
        return Err(fabric_trust::LowerValidationError::Unmet(vec![mismatch]).into());
    }
    let mut switch_tiers = std::collections::HashMap::new();
    visit_devices(
        records,
        &index,
        Table::Switches,
        |switch: fabric_model::SwitchDef| {
            record_component(&switch.path)?;
            fabric_model::check_words::explicit_port_owners(
                std::iter::once(&switch),
                std::iter::empty(),
            )
            .map_err(anyhow::Error::msg)?;
            let auxiliary = records.auxiliary_switch_kind_at(&switch.path)?;
            anyhow::ensure!(
                switch.tier != "nvlink"
                    || auxiliary == Some(fabric_model::schema::NodeKind::NvSwitch),
                "switch {} carries the reserved nvlink tier without an auxiliary NvSwitch kind",
                switch.path
            );
            let tier = if auxiliary.is_none() {
                Some(
                    tiers
                        .iter()
                        .position(|tier| tier.name == switch.tier)
                        .with_context(|| {
                            format!(
                                "lowering: switch '{}' has unknown tier '{}'",
                                switch.path, switch.tier
                            )
                        })?,
                )
            } else {
                None
            };
            if let Some(ordinal) = tier {
                switch_tiers.insert(switch.path.clone(), u32::try_from(ordinal)?);
            }
            let kind = fabric_trust::expected_switch_node_type(
                tier.map(|i| tiers[i].role),
                auxiliary.as_ref(),
            );
            let projection = if auxiliary == Some(fabric_model::schema::NodeKind::NvSwitch)
                || records.model().present.contains(&Table::TopoInstances)
            {
                records.device_port_projection(&switch.path)?
            } else {
                Default::default()
            };
            compare_projected_forwarding(&mut forwarding, &switch.path, &projection)?;
            if switch.ports.len() >= 2
                && !projection.envelopes.contains(&switch.path)
                && !projection.composites.contains(&switch.path)
            {
                forwarding.device(&switch.path, switch.ports.iter())?;
            }
            for port in &switch.ports {
                let vertex = resolve(&port.path)?;
                let projected = projection.ports.get(&port.path);
                let owner = projected.map_or(switch.path.as_str(), |chip| chip.path.as_str());
                let expected_kind = projected.map_or(kind, |chip| {
                    fabric_trust::expected_switch_node_type(None, Some(&chip.kind))
                });
                let parent = vertex.parent_device()?;
                anyhow::ensure!(
                    vertex.node_type() == expected_kind
                        && parent.id() == HierarchyNodeId::from_stable_name(owner)
                        && parent.label() == owner,
                    "lowering: switch port '{}' does not match its declared type and owner '{}'",
                    port.path,
                    owner
                );
            }
            Ok(())
        },
    )?;
    for node in graph.hierarchy_nodes()? {
        let tier = if node.kind() == fabric_graph::HierarchyKind::Switch {
            switch_tiers.get(node.label()).copied()
        } else {
            None
        };
        anyhow::ensure!(
            node.switch_tier_ordinal() == tier,
            "lowering: hierarchy node '{}' differs from its declared switch tier",
            node.label()
        );
    }
    for vertex in graph
        .vertices()
        .filter(|v| !matches!(v.node_type(), NodeType::Other | NodeType::CrossbarPort))
    {
        anyhow::ensure!(
            matched.contains(&vertex.index()),
            "lowering: undeclared device port '{}' in the historical graph",
            vertex.path()
        );
    }
    let unmet = forwarding.finish();
    if !unmet.is_empty() {
        return Err(fabric_trust::LowerValidationError::Unmet(unmet).into());
    }
    Ok(matched)
}

/// Check physical collections whose identities are independent of graph vertices.
fn check_physical_identities(
    records: &fabric_engine::scoped_records::ScopedRecords,
    index: &fabric_reconcile::term_runs::PlacementIndex<'_>,
) -> Result<()> {
    use fabric_model::normalized::Table;

    let facts = &records.model().root_facts;
    let fixed_inputs = facts
        .get(fabric_engine::build::fixed_routes_terms::STORED_FACT)
        .map(|routes| {
            routes["inputs"]
                .as_object()
                .context("invalid stored fixed route inputs")
        })
        .transpose()?;
    // apply_stored replaces both pathway collections, including when an input list is empty.
    let route_fact = |field: &str| match fixed_inputs {
        Some(inputs) => inputs.get(field),
        None => facts.get(field),
    };
    let mut root = fabric_model::FabricDef::default();
    if let Some(rows) = facts.get("power_domains") {
        root.power_domains = serde_json::from_value(rows.clone())?;
    }
    if let Some(rows) = route_fact("pathways") {
        root.pathways = serde_json::from_value(rows.clone())?;
    }
    if let Some(rows) = route_fact("route_policies") {
        root.route_policies = serde_json::from_value(rows.clone())?;
    }
    fabric_model::codec::validate_runtime_fabric_identities(
        &root,
        fabric_model::codec::DocumentContext::new("saved physical identities", "1"),
    )?;

    for (table, field) in [
        (Table::Bundles, "name"),
        (Table::Panels, "id"),
        (Table::Transceivers, "id"),
    ] {
        let mut seen = std::collections::HashSet::new();
        visit_owned_rows(records, index, table, |row| {
            let id = row[field]
                .as_str()
                .with_context(|| format!("missing {} {field}", table.name()))?;
            anyhow::ensure!(
                seen.insert(id.to_owned()),
                "duplicate semantic identity '{id}' in {}",
                table.name()
            );
            Ok(())
        })?;
    }
    Ok(())
}

/// Compare the identity, parent and physical kind of every declared hierarchy node.
pub(crate) fn check_companion_physical_hierarchy(
    records: &fabric_engine::scoped_records::ScopedRecords,
    graph: &fabric_graph::FabricGraph,
) -> Result<()> {
    use fabric_graph::HierarchyNodeId;
    use fabric_model::normalized::Table;

    let mut matched = std::collections::HashSet::new();
    let mut compare_node = |path: &str,
                            parent: Option<&str>,
                            kind: fabric_graph::HierarchyKind,
                            kind_name: &str,
                            flags: fabric_graph::HierarchyKindFlags,
                            plane: Option<u32>|
     -> Result<()> {
        let node = graph
            .hierarchy_node(HierarchyNodeId::from_stable_name(path))?
            .with_context(|| format!("lowering: missing physical hierarchy node '{path}'"))?;
        anyhow::ensure!(
            node.label() == path && node.kind() == kind && node.kind_name() == kind_name
                && node.kind_flags() == flags
                && node.parent().map(|p| p.label()) == parent
                && node.parent().map(|p| p.id()) == parent.map(HierarchyNodeId::from_stable_name)
                && node.logical_plane_ordinal() == plane,
            "lowering: physical hierarchy node '{path}' differs from its declared kind, parent or plane"
        );
        anyhow::ensure!(
            matched.insert(node.id()),
            "lowering: repeated hierarchy node '{path}'"
        );
        Ok(())
    };
    let index = fabric_reconcile::term_runs::PlacementIndex::new(records.model());
    check_physical_identities(records, &index)?;
    let physical = records.ordered_graph_hierarchy()?;
    let mut scopes = std::collections::BTreeMap::new();
    let mut ordinals = std::collections::BTreeMap::new();
    for table in [
        Table::TopologyScopes,
        Table::DedicatedLeafRowOrdinals,
        Table::DeviceGeometry,
    ] {
        visit_row_placements(records, &index, table, |at| {
            for (key, value) in records.entries_owned_at(at, table)? {
                let path = key.context("missing key for physical model record")?;
                match table {
                    Table::TopologyScopes => {
                        anyhow::ensure!(
                            scopes
                                .insert(path.clone(), serde_json::from_value(value)?)
                                .is_none(),
                            "repeated topology scope '{path}'"
                        );
                    }
                    Table::DedicatedLeafRowOrdinals => {
                        anyhow::ensure!(
                            ordinals
                                .insert(path.clone(), serde_json::from_value(value)?)
                                .is_none(),
                            "repeated dedicated leaf-row ordinal for '{path}'"
                        );
                    }
                    Table::DeviceGeometry => {
                        let geometry: fabric_model::device_geometry::DeviceGeometry =
                            serde_json::from_value(value)?;
                        geometry.validate().map_err(|error| {
                            anyhow::anyhow!(
                                "{}",
                                fabric_model::check_words::device_geometry_invalid(&path, &error)
                            )
                        })?;
                    }
                    _ => unreachable!(),
                }
            }
            Ok(())
        })?;
    }
    for node in &physical {
        let kind = fabric_trust::expected_hierarchy_kind(&node.kind, scopes.get(&node.path))
            .with_context(|| {
                format!("lowering: missing topology scope role for '{}'", node.path)
            })?;
        compare_node(
            &node.path,
            node.parent_path.as_deref(),
            kind,
            kind.name(),
            kind.capabilities(),
            node.logical_plane_ordinal,
        )?;
    }
    let mut components = fabric_model::internal_graph::InternalGraph::default();
    let mut parts = records.local_part_reader();
    visit_row_placements(records, &index, Table::TopoInstances, |at| {
        let internal = parts
            .read(at)?
            .internal_graph()
            .map_err(anyhow::Error::msg)?;
        for node in &internal.nodes {
            let (kind, flags) =
                fabric_trust::expected_component_kind(node.name, node.forwarding_owner);
            compare_node(
                &node.path,
                node.parent_path.as_deref(),
                kind,
                node.name,
                flags,
                None,
            )?;
        }
        components.nodes.extend(internal.nodes);
        Ok(())
    })?;
    for node in graph.hierarchy_nodes()? {
        anyhow::ensure!(
            matched.contains(&node.id()),
            "lowering: undeclared hierarchy node '{}'",
            node.label()
        );
    }
    let topology =
        fabric_model::check_words::PhysicalRowTopology::from_rows(&physical, &scopes, &ordinals)
            .map_err(anyhow::Error::msg)?;
    let mut racks = std::collections::HashSet::new();
    visit_owned_rows(records, &index, Table::Racks, |row| {
        let rack: fabric_model::RackDef = serde_json::from_value(row)?;
        anyhow::ensure!(
            racks.insert(rack.id.clone()),
            "duplicate semantic identity '{}' in racks",
            rack.id
        );
        topology.check_racks(&[rack]).map_err(anyhow::Error::msg)
    })?;
    for node in components.lowered_hierarchy(&physical) {
        let id = HierarchyNodeId::from_stable_name(&node.path);
        let archived = graph
            .hierarchy_node(id)?
            .context("missing ordered hierarchy node")?;
        anyhow::ensure!(
            (archived.sibling_order(), archived.traversal_order()) == (node.sibling_order, node.traversal_order),
            "lowering: hierarchy order differs at '{}' (expected sibling {}, traversal {}; archived sibling {}, traversal {})",
            node.path, node.sibling_order, node.traversal_order, archived.sibling_order(), archived.traversal_order()
        );
    }
    Ok(())
}

/// Verify each cable strand and its physical facts against the normalized route.
pub(crate) fn check_companion_strands(
    records: &fabric_engine::scoped_records::ScopedRecords,
    graph: &fabric_graph::FabricGraph,
) -> Result<()> {
    let declared_ports = check_companion_device_ports(records, graph)?;
    let index = fabric_reconcile::term_runs::PlacementIndex::new(records.model());
    let mut fabric_terminals = std::collections::HashSet::new();
    visit_owned_rows(
        records,
        &index,
        fabric_model::normalized::Table::TopoInstances,
        |row| {
            let instance: fabric_model::internal_topology::InternalTopologyInstance =
                serde_json::from_value(row)?;
            for terminal in &instance.fabric_terminals {
                if let Some(path) = instance.fabric_terminal_path(terminal) {
                    fabric_terminals.insert(path);
                }
            }
            Ok(())
        },
    )?;
    records.check_bound_cable_types()?;
    let mut comparison = fabric_trust::PhysicalStrandComparison::new(graph)?;
    let mut identities = std::collections::HashSet::new();
    records.visit_cable_connections(|connection| {
        for path in [&connection.src_path, &connection.dst_path] {
            anyhow::ensure!(
                fabric_terminals.contains(path)
                    || graph
                        .vertex_by_path(path)
                        .is_some_and(|vertex| declared_ports.contains(&vertex.index())),
                "connection references undeclared port '{path}'"
            );
        }
        anyhow::ensure!(
            connection.src_path != connection.dst_path,
            "connection joins port '{}' to itself",
            connection.src_path
        );
        let identity = connection.canonical_cable_identity();
        anyhow::ensure!(
            !identities.contains(&identity),
            "duplicate connection identity '{identity}'"
        );
        identities.insert(identity);
        connection.validate_length().map_err(anyhow::Error::msg)?;
        comparison.connection(connection)
    })?;
    comparison.finish()
}

/// A declared domain covers every compute NIC. Its other members must be terminal vertices
/// of the internal topology or switch ports attached to a physical strand.
fn check_domain_ports(
    records: &fabric_engine::scoped_records::ScopedRecords,
    index: &fabric_reconcile::term_runs::PlacementIndex<'_>,
    graph: &fabric_graph::FabricGraph,
    domains: &fabric_graph::ReachabilityScopeView<'_>,
) -> Result<()> {
    use fabric_graph::{EdgeRelationKind, NodeType};
    let mut switch_ports = std::collections::HashSet::new();
    for vertex in graph.vertices() {
        let member = domains.domain_of(vertex.index()).is_some();
        match vertex.node_type() {
            NodeType::ComputeNic => anyhow::ensure!(
                member,
                "explicit reachability domains omit NIC terminal '{}'",
                vertex.path()
            ),
            NodeType::Other if member => anyhow::ensure!(
                vertex.kind_name() == fabric_model::internal_graph::ENDPOINT_TERMINAL_KIND,
                "invalid internal reachability terminal '{}'",
                vertex.path()
            ),
            _ if member => {
                anyhow::ensure!(
                    graph
                        .neighbors_with_edges(vertex.index())
                        .filter_map(|(_, index)| graph.edge(index))
                        .any(|edge| edge.relation_kind() == EdgeRelationKind::PhysicalCable),
                    "reachability terminal '{}' has no physical strand",
                    vertex.path()
                );
                switch_ports.insert(vertex.path());
            }
            _ => {}
        }
    }
    if !switch_ports.is_empty() {
        visit_devices(
            records,
            index,
            fabric_model::normalized::Table::Switches,
            |switch: fabric_model::SwitchDef| {
                for port in switch.ports {
                    switch_ports.remove(port.path.as_str());
                }
                Ok(())
            },
        )?;
        anyhow::ensure!(switch_ports.is_empty(), "explicit reachability domain contains a terminal outside the declared switch and device ports");
    }
    Ok(())
}

/// Check the authored owner, terminals and identity of every non-cable internal connection.
pub(crate) fn check_companion_internal_links(
    records: &fabric_engine::scoped_records::ScopedRecords,
    graph: &fabric_graph::FabricGraph,
) -> Result<()> {
    use fabric_graph::{EdgeRelationRef, HierarchyNodeId, NodeType};
    use fabric_model::normalized::Table;

    let index = fabric_reconcile::term_runs::PlacementIndex::new(records.model());
    let mut matched = std::collections::HashSet::new();
    let mut check = |a: &str, b: &str, owner: &str, identity: Option<&str>| -> Result<()> {
        let vertex = |path: &str| {
            graph
                .vertex_by_path(path)
                .filter(|node| node.path() == path)
                .with_context(|| {
                    format!("lowering: missing terminal '{path}' of internal connection")
                })
        };
        let (a_node, b_node) = (vertex(a)?, vertex(b)?);
        let (start, end) = if a_node.degree() <= b_node.degree() {
            (a_node, b_node)
        } else {
            (b_node, a_node)
        };
        let owner_id = HierarchyNodeId::from_stable_name(owner);
        for (neighbor, edge) in graph.neighbors_with_edges(start.index()) {
            if neighbor != end.index() {
                continue;
            }
            let edge = graph
                .edge(edge)
                .context("missing internal adjacency edge")?;
            let agrees = match edge.relation_ref() {
                EdgeRelationRef::InternalLink {
                    owner,
                    identity: id,
                } => owner == owner_id && identity == Some(id),
                EdgeRelationRef::InternalForwarding { owner } => {
                    owner == owner_id && identity.is_none()
                }
                EdgeRelationRef::PhysicalCable => false,
            };
            if agrees && matched.insert(edge.index()) {
                return Ok(());
            }
        }
        anyhow::bail!("lowering: missing internal connection between '{a}' and '{b}' owned by '{owner}' with identity {identity:?}")
    };
    visit_owned_rows(records, &index, Table::TopoLogicalLinks, |row| {
        let link: fabric_model::internal_topology::LogicalInternalLink =
            serde_json::from_value(row)?;
        check(
            &link.from_port,
            &link.to_port,
            &link.owner_path,
            Some(&link.id),
        )
    })?;
    let domains = fabric_engine::build::domains::check_companion_domains(records.model(), graph)?;
    if let Some(scope) = &domains {
        check_domain_ports(records, &index, graph, scope)?;
    }
    let mut vertices = std::collections::HashSet::new();
    let mut parts = records.local_part_reader();
    visit_row_placements(records, &index, Table::TopoInstances, |at| {
        let part = parts.read(at)?;
        part.validate_cable_lengths().map_err(anyhow::Error::msg)?;
        let internal = part.internal_graph().map_err(anyhow::Error::msg)?;
        for source in internal.vertices {
            use fabric_model::internal_graph::{ENDPOINT_TERMINAL_KIND, NET_KIND, TERMINAL_KIND};
            let vertex = graph.vertex_by_path(&source.path).with_context(|| {
                format!("lowering: missing internal terminal '{}'", source.path)
            })?;
            let parent = vertex.parent_device()?;
            // Domain membership was compared with the normalized declarations above.
            let endpoint = !source.hub
                && domains
                    .as_ref()
                    .and_then(|d| d.domain_of(vertex.index()))
                    .is_some();
            let kind = if source.hub {
                NET_KIND
            } else if endpoint {
                ENDPOINT_TERMINAL_KIND
            } else {
                TERMINAL_KIND
            };
            anyhow::ensure!(
                vertex.path() == source.path && vertex.node_type() == NodeType::Other && vertex.kind_name() == kind
                && parent.id() == HierarchyNodeId::from_stable_name(&source.parent_path) && parent.label() == source.parent_path
                && vertex.kind_flags().endpoint == endpoint && vertex.kind_flags().forwarding_hub == source.hub,
                "lowering: internal terminal '{}' differs from its declared owner, kind or capabilities", source.path
            );
            anyhow::ensure!(
                vertices.insert(vertex.index()),
                "lowering: repeated internal terminal '{}'",
                source.path
            );
        }
        for link in internal.links {
            check(&link.a, &link.b, &link.owner, Some(&link.identity))?;
        }
        for spoke in internal.spokes {
            check(&spoke.a, &spoke.b, &spoke.owner, None)?;
        }
        Ok(())
    })?;
    for vertex in graph
        .vertices()
        .filter(|v| v.node_type() == NodeType::Other)
    {
        anyhow::ensure!(
            vertices.contains(&vertex.index()),
            "lowering: undeclared internal terminal '{}'",
            vertex.path()
        );
    }
    for edge in graph.edges() {
        match edge.relation_ref() {
            EdgeRelationRef::PhysicalCable => continue,
            EdgeRelationRef::InternalForwarding { .. } => {
                let (a, b) = edge.endpoints().context("missing forwarding ends")?;
                if a.node_type() == NodeType::CrossbarPort
                    || b.node_type() == NodeType::CrossbarPort
                {
                    continue;
                }
            }
            EdgeRelationRef::InternalLink { .. } => {}
        }
        anyhow::ensure!(
            matched.contains(&edge.index()),
            "lowering: undeclared internal connection {}",
            edge.id()
        );
    }
    topology::validate(records, graph)
}

/// Prove that the retained archive columns realize the normalized system model.
pub(crate) fn check_companion<'graph>(
    graph: &'graph fabric_graph::FabricGraph,
    stored: std::sync::Arc<fabric_engine::model_store::StoredModel>,
) -> Result<(
    fabric_engine::scoped_records::ScopedRecords,
    fabric_analysis::StaticComponentIndex<'graph>,
)> {
    fabric_engine::build::origins::check_saved_locations(&stored.model, &stored.sources)?;
    stored.disclosures()?;
    let records = fabric_engine::scoped_records::ScopedRecords::new(stored)?;
    check_companion_physical_hierarchy(&records, graph)?;
    check_companion_strands(&records, graph)?;
    check_companion_internal_links(&records, graph)?;
    // The session displays the build's checked report. The archived graph supplies route
    // evidence once its identities, physical strands and topology agree with that same model.
    let components = fabric_analysis::StaticComponentIndex::build(graph)
        .context("failed to build exact shared GraphIR component index")?;
    graph
        .verify_retained_files_unchanged()
        .context("the archived graph changed during normalized model admission")?;
    Ok((records, components))
}

/// Validate and retain the historical graph as route evidence for the normalized session.
fn admit_companion(
    graph: fabric_graph::FabricGraph,
    stored: std::sync::Arc<fabric_engine::model_store::StoredModel>,
) -> Result<fabric_viewer::term::HistoricalCompanion> {
    let (records, _) = check_companion(&graph, stored)?;
    let panel_names = crate::term_simulate::HistoricalPanels::names(&records)?;
    Ok(fabric_viewer::term::HistoricalCompanion {
        graph: std::sync::Arc::new(graph),
        panel_names,
    })
}
