//! Adjacency index for graph algorithms that need the individual vertices. Read just
//! the hierarchy, devices, connections, internal edges and domain membership from the
//! sealed database. A query owns its temporary files until it drops the graph.
use anyhow::{ensure, Context, Result};
use fabric_engine::{
    build::domains::{domain_instance_key, domain_members_page, domain_summaries, DomainSummary},
    graph_lowering as emit,
    model_store::StoredModel,
    scoped_records::ScopedRecords,
};
use fabric_graph::{
    EdgeId, EdgeSink, FabricGraph, GraphBuilder, HierarchyNodeId, NodeType, ReachabilityDomain,
    ReachabilityScopeContract, SwitchTierAssignment, TopologyMetadata, VertexAttrs, VertexId,
};
use fabric_model::{
    internal_graph::InternalGraph,
    internal_topology::{InternalTopologyInstance, LogicalInternalLink},
    normalized::Table,
    ComputeDef, GroupDef, SwitchDef, SwitchTierDef,
};
use fabric_reconcile::term_runs::PlacementIndex;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::Arc,
};

use crate::term_view::{visit_owned_rows, visit_row_placements};

#[cfg(test)]
thread_local! {
    static QUERY_ADJACENCY_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn adjacency_builds_on_this_thread() -> usize {
    QUERY_ADJACENCY_BUILDS.get()
}

enum Device {
    Switch(SwitchDef),
    Compute(ComputeDef),
}

impl Device {
    fn path(&self) -> &str {
        match self {
            Self::Switch(s) => &s.path,
            Self::Compute(c) => &c.path,
        }
    }
}

/// Listed placements carry the table's declared ordering. Source-built terms
/// enumerate by family and publish devices, topology owners and logical links by name.
fn ordered_rows<T: serde::de::DeserializeOwned>(
    records: &ScopedRecords,
    index: &PlacementIndex<'_>,
    table: Table,
    name: impl Fn(&T) -> &str,
) -> Result<Vec<T>> {
    let mut rows = Vec::new();
    if records.model().placements.is_empty() {
        visit_owned_rows(records, index, table, |row| {
            rows.push(serde_json::from_value(row)?);
            Ok(())
        })?;
        rows.sort_by(|a, b| name(a).cmp(name(b)));
    } else {
        for (_, row) in fabric_engine::normalize::table_rows(records.model(), table)? {
            rows.push(serde_json::from_value(row)?);
        }
    }
    Ok(rows)
}

fn devices(records: &ScopedRecords, index: &PlacementIndex<'_>) -> Result<(Vec<Device>, usize)> {
    let mut devices = Vec::new();
    if let Some(groups) = records.model().root_facts.get("groups") {
        for group in serde_json::from_value::<Vec<GroupDef>>(groups.clone())? {
            devices.extend(group.switches.into_iter().map(Device::Switch));
            devices.extend(group.computes.into_iter().map(Device::Compute));
        }
    }
    let grouped = devices.len();
    let switches = ordered_rows(records, index, Table::Switches, |s: &SwitchDef| &s.path)?;
    devices.extend(switches.into_iter().map(Device::Switch));
    let computes = ordered_rows(records, index, Table::Computes, |c: &ComputeDef| &c.path)?;
    devices.extend(computes.into_iter().map(Device::Compute));
    Ok((devices, grouped))
}

pub(crate) fn open(stored: Arc<StoredModel>) -> Result<(tempfile::TempDir, FabricGraph)> {
    let dir = tempfile::tempdir()?;
    write_adjacency(stored, dir.path())?;
    let graph = FabricGraph::open(dir.path())?;
    Ok((dir, graph))
}

pub(crate) fn write_adjacency(stored: Arc<StoredModel>, dir: &std::path::Path) -> Result<()> {
    fabric_model::stage_timing::mark("query_index_normalized_adjacency");
    fabric_engine::term_graph::hold_to_derivation(&stored)?;
    fabric_engine::build::paths::hold_cable_map_bindings(&stored)?;
    let records = ScopedRecords::new(stored)?;
    let model = records.model();
    let index = PlacementIndex::new(model);
    #[cfg(test)]
    QUERY_ADJACENCY_BUILDS.set(adjacency_builds_on_this_thread() + 1);
    let (devices, grouped) = devices(&records, &index)?;
    let tiers: Vec<SwitchTierDef> = model
        .root_facts
        .get("switch_tiers")
        .map(serde::Deserialize::deserialize)
        .transpose()?
        .unwrap_or_default();
    let mut assignments = HashMap::new();
    let mut order = Vec::new();
    for device in &devices {
        let auxiliary = records.auxiliary_switch_kind_at(device.path())?;
        let tier = match device {
            Device::Compute(c) => (!c.ports.is_empty()).then_some(fabric_graph::Tier::Compute),
            Device::Switch(s) => {
                let assigned = if auxiliary.is_some() || tiers.is_empty() {
                    None
                } else {
                    let i = tiers
                        .iter()
                        .position(|t| t.name == s.tier)
                        .with_context(|| format!("unknown tier '{}' on {}", s.tier, s.path))?;
                    assignments.insert(
                        s.path.as_str(),
                        SwitchTierAssignment {
                            ordinal: i.try_into()?,
                            name: tiers[i].name.clone(),
                            role: emit::graph_switch_tier_role(tiers[i].role),
                        },
                    );
                    Some(tiers[i].role)
                };
                emit::switch_node_type(assigned, auxiliary.as_ref()).tier()
            }
        };
        order.push((tier, (device, auxiliary)));
    }
    let order = emit::stable_tier_order(order);

    let base = records.ordered_graph_hierarchy()?;
    let hierarchy_paths = base.iter().map(|row| row.path.as_str()).collect();
    let ports: HashSet<_> = devices
        .iter()
        .flat_map(|device| {
            let (data, additional): (&[_], &[_]) = match device {
                Device::Switch(s) => (&s.ports, &[]),
                Device::Compute(c) => (&c.ports, &c.nvlink_ports),
            };
            data.iter().chain(additional).map(|port| port.path.as_str())
        })
        .collect();
    let instances = ordered_rows(
        &records,
        &index,
        Table::TopoInstances,
        |i: &InternalTopologyInstance| &i.owner_path,
    )?;
    // A cable yields its direct lanes in order. Across cables, direct lanes are
    // emitted by cable ID, followed by panel routes in natural start-terminal order.
    let mut connections = Vec::new();
    records.visit_cable_connections(|row| {
        connections.push(row.clone());
        Ok(())
    })?;
    connections.sort_by(|left, right| {
        match (
            left.segment_cable_ids.as_slice(),
            right.segment_cable_ids.as_slice(),
        ) {
            ([a], [b]) => a.cmp(b),
            ([_], _) => std::cmp::Ordering::Less,
            (_, [_]) => std::cmp::Ordering::Greater,
            _ => fabric_model::path_order::compare_paths(&left.src_path, &right.src_path),
        }
    });
    let classes = domain_summaries(model, model)?;
    let mut member_ids = BTreeSet::new();
    let scope = if classes.is_empty() {
        let ports = devices[grouped..]
            .iter()
            .chain(&devices[..grouped])
            .filter_map(|d| match d {
                Device::Compute(c) => Some(&c.ports),
                _ => None,
            })
            .flatten()
            .map(|p| p.path.as_str());
        emit::inferred_nic_scope(ports, &connections)
    } else {
        let mut domains = BTreeMap::new();
        visit_domains(model, &classes, |_, key, names| {
            let ids: Vec<_> = names.iter().map(|name| VertexId::from_path(name)).collect();
            member_ids.extend(ids.iter().copied());
            ensure!(
                domains.insert(key, ReachabilityDomain::new(ids)).is_none(),
                "duplicate domain"
            );
            Ok(())
        })?;
        ReachabilityScopeContract::Domains(domains.into_values().collect())
    };
    let internal = InternalGraph::from_instances(
        &instances,
        &hierarchy_paths,
        |path| ports.contains(path),
        |path| member_ids.contains(&VertexId::from_path(path)),
    )
    .map_err(anyhow::Error::msg)?;
    let hierarchy = internal.lowered_hierarchy(&base);
    let mut scopes = HashMap::new();
    for node in &hierarchy {
        if let Some(role) = records.topology_scope_role_at(&node.path)? {
            scopes.insert(node.path.as_str(), role);
        }
    }
    let hierarchy =
        emit::hierarchy_specs(&hierarchy, |path| scopes.get(path).copied(), &assignments)?;
    let mut sink = GraphBuilder::new(
        dir,
        TopologyMetadata {
            name: model
                .root_facts
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("system")
                .to_owned(),
            num_vertices: 0,
            estimated_edges: 0,
        },
    )?;
    sink.set_typed_identity(hierarchy, scope)?;
    let mut forwarding = Vec::new();
    let mut chip_ports = BTreeMap::new();
    for (device, auxiliary) in order {
        let projection = records
            .device_port_projection(device.path())
            .with_context(|| format!("reading forwarding at {}", device.path()))?;
        for (owner, ports) in &projection.forwarding {
            if ports.len() >= 2 && projection.ports[&ports[0].path].envelope == device.path() {
                ensure!(
                    chip_ports
                        .insert(
                            owner.clone(),
                            ports
                                .iter()
                                .map(|p| VertexId::from_path(&p.path))
                                .collect::<Vec<_>>()
                        )
                        .is_none(),
                    "duplicate forwarding owner {owner}"
                );
            }
        }
        let mut own = Vec::new();
        match device {
            Device::Switch(s) => {
                let role = assignments
                    .get(s.path.as_str())
                    .map(|t| tiers[t.ordinal as usize].role);
                emit::add_switch_ports(
                    s,
                    role,
                    auxiliary.as_ref(),
                    &projection,
                    &mut sink,
                    &mut own,
                )?;
            }
            Device::Compute(c) => emit::add_compute_ports(c, &projection, &mut sink, &mut own)?,
        }
        forwarding.extend(
            own.into_iter()
                .map(|(name, ports)| (name.to_owned(), ports)),
        );
    }
    for (owner, ports) in chip_ports {
        let path = format!("{owner}#crossbar");
        sink.add_vertex(
            VertexId::from_path(&path),
            VertexAttrs::new(NodeType::CrossbarPort, &path).with_parent(&owner),
        )?;
        forwarding.push((owner, ports));
    }
    for v in internal.vertices {
        let id = VertexId::from_path(&v.path);
        sink.add_vertex(
            id,
            VertexAttrs::new(emit::component_vertex_kind(v.hub, v.endpoint), &v.path)
                .with_parent(&v.parent_path),
        )?;
    }
    sink.vertices_complete()?;
    for connection in connections {
        if let Err(error) = emit::write_connection(&connection, &mut sink) {
            if matches!(error, fabric_graph::GraphError::VertexNotFound(_)) {
                for path in [&connection.src_path, &connection.dst_path] {
                    if sink.vertex_index(VertexId::from_path(path)).is_none() {
                        return Err(anyhow::Error::new(error).context(format!(
                            "saved cable connection references undeclared terminal '{path}'"
                        )));
                    }
                }
            }
            return Err(error.into());
        }
    }
    let links = ordered_rows(
        &records,
        &index,
        Table::TopoLogicalLinks,
        |l: &LogicalInternalLink| &l.id,
    )?;
    for link in links {
        sink.add_internal_link(
            VertexId::from_path(&link.from_port),
            VertexId::from_path(&link.to_port),
            HierarchyNodeId::from_stable_name(&link.owner_path),
            &link.id,
        )?;
    }
    for l in internal.links {
        sink.add_internal_link(
            VertexId::from_path(&l.a),
            VertexId::from_path(&l.b),
            HierarchyNodeId::from_stable_name(&l.owner),
            &l.identity,
        )?;
    }
    for (owner, ports) in forwarding {
        emit::write_forwarding(&owner, &ports, &mut sink)?;
    }
    for l in internal.spokes {
        let (a, b) = (VertexId::from_path(&l.a), VertexId::from_path(&l.b));
        sink.add_forwarding_edge(
            EdgeId::from_vertices(a, b, 0),
            a,
            b,
            HierarchyNodeId::from_stable_name(&l.owner),
        )?;
    }
    sink.finish()?;
    Ok(())
}

/// Visit each declared domain in its specific placement. The class records how
/// many members must resolve even when several placements share a definition.
fn visit_domains(
    model: &fabric_model::normalized::Model,
    classes: &[DomainSummary],
    mut visit: impl FnMut(usize, String, Vec<String>) -> Result<()>,
) -> Result<()> {
    for class in classes {
        for ordinal in 0..class.count {
            let key = domain_instance_key(model, model, class.class, ordinal)?;
            let names = domain_members_page(
                model,
                model,
                class.class,
                ordinal,
                0,
                class.members.try_into()?,
            )?;
            ensure!(
                names.len() as u128 == class.members,
                "incomplete membership for {key}"
            );
            visit(class.class, key, names)?;
        }
    }
    Ok(())
}

pub(crate) fn wired_report(
    stored: Arc<StoredModel>,
    proof: Option<&fabric_engine::model_store::SavedReportModel>,
    archived: Option<&fabric_analysis::StaticComponentIndex<'_>>,
) -> Result<Option<fabric_validate::ValidationReport>> {
    let Some(tail) = crate::term_certificate::rederive_wired_findings(&stored, proof)? else {
        return Ok(None);
    };
    let Some(mut rows) = production_checks(stored, archived)? else {
        return Ok(None);
    };
    rows.extend(tail);
    Ok(Some(fabric_validate::ValidationReport::from_checks(
        rows, 0,
    )))
}

/// Default topology findings for an exact adjacency query on a sealed wired model.
fn production_checks(
    stored: Arc<StoredModel>,
    archived: Option<&fabric_analysis::StaticComponentIndex<'_>>,
) -> Result<Option<Vec<fabric_validate::CheckResult>>> {
    use fabric_engine::build::{
        domains::stored_domain_member_kinds, power::PartSource, routes::ModelSource,
    };
    use fabric_validate::domains::DomainDescriptors;
    let records = ScopedRecords::new(stored.clone())?;
    let model = records.model();
    let classes = domain_summaries(model, model)?;
    let descriptors = if classes.is_empty() {
        DomainDescriptors::inferred()
    } else {
        let kinds = stored_domain_member_kinds(&stored)?;
        if classes
            .iter()
            .any(|class| kinds.get(&class.class).and_then(Option::as_ref).is_none())
        {
            return Ok(None);
        }
        let mut domains = BTreeMap::new();
        visit_domains(model, &classes, |class, key, names| {
            let name = key.strip_prefix("domain:").unwrap_or(&key).to_owned();
            let facts = (
                name,
                kinds[&class]
                    .as_ref()
                    .expect("verified domain kinds")
                    .clone(),
                names,
            );
            ensure!(
                domains.insert(key, facts).is_none(),
                "duplicate declared domain"
            );
            Ok(())
        })?;
        DomainDescriptors::declared(domains.into_values())
    };
    let mut sources = BTreeSet::new();
    let index = PlacementIndex::new(model);
    let wiring = ModelSource::new(model, model);
    visit_row_placements(&records, &index, Table::PowerParts, |at| {
        if let Some(part) = wiring.power_part(at.term)?.filter(|part| !part.conductor) {
            for (pin, terminal) in &part.terminals {
                if terminal.direction == fabric_model::conductors::TerminalDirection::Output {
                    sources.insert(format!("{}/{pin}", at.address));
                    sources.insert(format!(
                        "{}/{}",
                        at.address,
                        fabric_model::identifier_escape::escape(pin)
                    ));
                }
            }
        }
        Ok(())
    })?;
    let producer = stored.disclosures()?;
    let checks = fabric_validate::graph::production_graph_checks_for(
        descriptors
            .with_sources(sources)
            .with_accepted_isolation(
                producer
                    .contract_domains
                    .into_iter()
                    .map(|c| (c.contract, c.domains)),
            )
            .with_plane_contracts(producer.plane_contracts),
    );
    let rows = match archived {
        Some(components) => fabric_validate::run_graph_checks_prepared(&checks, components),
        None => {
            let (_files, graph) = open(stored)?;
            let components = fabric_analysis::StaticComponentIndex::build(&graph)?;
            fabric_validate::run_graph_checks_prepared(&checks, &components)
        }
    };
    Ok(Some(rows))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_graph_tests::{copy_dir, design, term_project};
    use fabric_analysis::{FailureSimulator, RoutingPolicy};

    #[test]
    fn direct_report_replays_from_individual_edges_and_sealed_electrical_facts() {
        let input = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/verilog/direct/design.json");
        let (_root, saved) = term_project(&input);
        let (model, _) = crate::term_analyze::load_verified_with_seal(&saved).unwrap();
        let stored = Arc::new(model);
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let checks = wired_report(stored.clone(), None, None)
            .unwrap()
            .expect("direct cable invariants are proved");
        crate::term_validate::hold_stored_to_recomputed(&stored.checks, &checks).unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
    }

    #[test]
    fn a_retained_graph_cannot_replace_the_manufacturing_binding() {
        let source = design("binary-cable-shuffle");
        let (_root, saved) = term_project(&source);
        let (mut stored, _) = crate::term_analyze::load_verified_with_seal(&saved).unwrap();
        let (_graph_dir, graph) = open(Arc::new(stored.clone())).unwrap();
        let term = stored
            .model
            .rows
            .iter()
            .find(|(key, row)| key.table == Table::CableTypes && row["binary_map"].is_object())
            .unwrap()
            .0
            .term;
        assert!(stored.bindings.terms.remove(&term).is_some());
        let error = crate::term_view::check_companion(&graph, Arc::new(stored))
            .err()
            .expect("a retained graph cannot attest to the manufacturing binding");
        assert!(
            error
                .to_string()
                .contains("saved cable type lacks a bound cable specification"),
            "{error:#}"
        );
    }

    #[test]
    fn normalized_adjacency_preserves_vertices_domains_and_cut_witnesses() {
        for name in [
            "minimal-leaf-spine",
            "lane-shuffle-800g",
            "xiao-uart-cluster",
            "rack-to-chip",
            "site-to-die",
            "nvl72-one-rack",
        ] {
            let stage = tempfile::tempdir().unwrap();
            let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            for shared in ["specifications", "libraries"] {
                std::os::unix::fs::symlink(repository.join(shared), stage.path().join(shared))
                    .unwrap();
            }
            let original = design(name);
            let authored = stage.path().join("examples/designs").join(name);
            if name == "site-to-die" {
                copy_dir(original.parent().unwrap(), &authored);
            } else {
                copy_dir(original.parent().unwrap(), &authored);
            }
            let entry = authored.join(original.file_name().unwrap());
            let (_source, saved) = term_project(&entry);
            std::fs::remove_dir_all(&authored).unwrap();

            let (model, _) = crate::term_analyze::load_verified_with_seal(&saved).unwrap();
            let before = fabric_engine::model_store::flat_expansions_on_this_thread();
            let stored = Arc::new(model);
            let (files, held) = open(stored.clone()).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            let (reopened_files, reopened_held) =
                open(stored.clone()).unwrap_or_else(|e| panic!("{name}: {e:#}"));
            crate::term_view::check_companion(&held, stored.clone())
                .unwrap_or_else(|e| panic!("{name}: {e:#}"));
            assert!(held.num_vertices() > 0 && held.num_edges() > 0, "{name}");

            let info = crate::info::served(&saved).unwrap();
            assert!(info.refused.is_empty(), "{name}: {:?}", info.refused);
            assert_eq!(
                info.lines[1],
                format!("  Vertices: {}", held.num_vertices()),
                "{name}"
            );
            assert_eq!(
                info.lines[2],
                format!("  Edges: {}", held.num_edges()),
                "{name}"
            );

            for file in fabric_graph::GRAPH_FORMAT_FILES {
                let column = |dir: &std::path::Path| match std::fs::read(dir.join(file)) {
                    Ok(bytes) => Some(bytes),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    Err(e) => panic!("{name}: cannot read {file}: {e}"),
                };
                assert!(
                    column(files.path()) == column(reopened_files.path()),
                    "{name}: graph column {file} is non-deterministic"
                );
            }
            let paths = |g: &FabricGraph| {
                g.vertices()
                    .map(|v| v.path().to_owned())
                    .collect::<Vec<_>>()
            };
            let vertex_paths = paths(&held);
            assert_eq!(vertex_paths, paths(&reopened_held), "{name}");
            let unique_paths: BTreeSet<_> = vertex_paths.iter().collect();
            assert_eq!(unique_paths.len(), vertex_paths.len(), "{name}");

            if let Some(cuts) = crate::term_analyze::cut_answers(&saved, true, true).unwrap() {
                if let Some(expected_bridges) = cuts.bridges {
                    assert_eq!(
                        crate::cmd::bridge_answer(&held).unwrap(),
                        expected_bridges,
                        "{name}"
                    );
                }
                if let Some(expected_art) = cuts.articulation {
                    assert_eq!(
                        crate::cmd::articulation_answer(&held),
                        expected_art,
                        "{name}"
                    );
                }
            }
            for routing in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
                if let Ok(Some(structural)) =
                    crate::term_analyze::reachability_from_model(&stored, false, routing)
                {
                    let pairs = FailureSimulator::with_routing(&held, routing)
                        .unwrap()
                        .required_pair_counts(&fabric_graph::FailureSet::new())
                        .unwrap();
                    assert_eq!(
                        pairs,
                        (structural.reachable_pairs, structural.required_pairs),
                        "{name} {routing:?}"
                    );
                }
            }
            assert_eq!(
                fabric_engine::model_store::flat_expansions_on_this_thread(),
                before
            );
        }
    }
}
