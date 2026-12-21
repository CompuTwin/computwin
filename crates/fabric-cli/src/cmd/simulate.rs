use super::*;
use fabric_engine::model_store::{physical, StoredModel};
use std::sync::Arc;

pub(crate) fn cmd_simulate(
    graph_path: Option<PathBuf>,
    workspace_path: Option<PathBuf>,
    fail_cable: Vec<String>,
    fail_vertex: Option<String>,
    fail_scope: Vec<String>,
    find_critical: Option<String>,
    max_critical: usize,
    routing: fabric_analysis::RoutingPolicy,
    verbose: bool,
    json: bool,
) -> Result<()> {
    anyhow::ensure!(
        graph_path.is_none() || workspace_path.is_none(),
        "Specify either <GRAPH> or --workspace, not both"
    );
    let sealed = graph_path
        .as_deref()
        .map(term_model_input_dir)
        .transpose()?
        .flatten();
    anyhow::ensure!(
        !json || sealed.is_some(),
        "--json requires a sealed model directory or its model.sqlite"
    );
    let graph_path = sealed.or(graph_path.as_deref());
    let mut normalized_model = None;
    let mut view = ContractView::default();
    let mut historical_panels = None;
    let model_graph = if let Some(dir) = sealed {
        fabric_model::stage_timing::mark("simulate_begin");
        let (seal, db) =
            crate::term_graph::verify_model_pair_with(dir, "simulate", physical::open_sealed)?;
        let graph = crate::term_graph::verify_graph_opened(dir, &seal)?;
        let stored = Arc::new(physical::load_for_graph(&db)?);
        // A companion authenticates physical incidence but cannot express one-way
        // forwarding. Check its wiring before using the normalized model's directions.
        let graph = match graph {
            Some(graph)
                if json
                    || fabric_engine::term_graph::local_graph::has_declared_directions(
                        &stored.model,
                    )? =>
            {
                crate::term_view::check_companion(&graph, stored.clone())?;
                None
            }
            other => other,
        };
        let Some(graph) = graph else {
            let ranked = find_critical
                .as_deref()
                .map(|tier| {
                    crate::term_simulate::prepare_ranked(
                        stored.clone(),
                        tier,
                        max_critical,
                        routing,
                    )
                })
                .transpose()?;
            if !fail_cable.is_empty() || !fail_scope.is_empty() || fail_vertex.is_some() {
                crate::term_simulate::simulate_physical_cuts(
                    &stored,
                    &unique_fail_cables(&fail_cable),
                    &fail_scope,
                    fail_vertex.as_deref(),
                    routing,
                    verbose,
                    json.then_some(seal.model_id.as_str()),
                )?;
            }
            if let Some(print) = ranked {
                print();
            }
            return Ok(());
        };
        if !fail_scope.is_empty() {
            historical_panels = Some(crate::term_simulate::HistoricalPanels::new(stored.clone())?);
        }
        view = ContractView::from_records(stored.disclosures()?.plane_contracts);
        if find_critical.is_some() {
            view.index_term_port_segments(stored.clone(), &graph)?;
        }
        normalized_model = Some(stored);
        Some(graph)
    } else {
        None
    };
    // Build or open graph from one of two sources
    let _temp_dir; // keep tempdir alive while graph is open
    let mut observed_fabric: Option<fabric_model::FabricDef> = None;
    let graph = match (graph_path, workspace_path) {
        (Some(gp), None) => {
            _temp_dir = None;
            match model_graph {
                Some(graph) => graph,
                None => open_graph(gp)?,
            }
        }
        (None, Some(ws_path)) => {
            info!(
                "Building simulation graph from observed state in {:?}",
                ws_path
            );
            let ws = Workspace::open(&ws_path).context("Failed to open workspace")?;
            let observed: ObservedTopology = ws
                .load_latest_observed()
                .context("Failed to load observed state")?
                .ok_or_else(|| anyhow::anyhow!("No observed state found. Run 'gather' first."))?;

            let fabric = observed_to_fabric_def(&observed).context(
                "Failed to convert observed state to an exact simulation graph; record explicit device tiers, connector types, and cable lengths",
            )?;
            println!(
                "Built FabricDef from observed: {} switches, {} computes, {} connections",
                fabric.switches.len(),
                fabric.computes.len(),
                fabric.connections.len(),
            );

            let td = tempfile::tempdir().context("Failed to create temp dir")?;
            let cardinality = fabric_engine::graph_lowering_cardinality(&fabric)
                .context("failed to compute exact GraphIR cardinality")?;
            let metadata = TopologyMetadata {
                name: fabric.name.clone(),
                num_vertices: cardinality.num_vertices,
                estimated_edges: cardinality.num_edges,
            };
            let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
                td.path(),
                metadata,
                cardinality.num_cables,
            )
            .context("Failed to create graph builder")?;
            fabric_engine::lower_fabric_to_graph(
                &fabric,
                fabric_graph::ReachabilityScopeContract::Global,
                &mut builder,
            )
            .context("Failed to lower observed topology to GraphIR")?;
            builder.finish().context("Failed to finalize graph")?;

            let g = FabricGraph::open(td.path()).context("Failed to open temp graph")?;
            _temp_dir = Some(td);
            observed_fabric = Some(fabric);
            g
        }
        (Some(_), Some(_)) => {
            anyhow::bail!("Specify either <GRAPH> or --workspace, not both");
        }
        (None, None) => {
            anyhow::bail!("Specify a graph path or --workspace");
        }
    };

    let fabric = observed_fabric.as_ref();
    let protocols = domain_source_protocols(&graph, normalized_model.as_deref())?;
    run_simulation(
        &graph,
        &protocols,
        &view,
        |path| match &historical_panels {
            Some(panels) => panels.fail_scope(&graph, path),
            None => Ok(graph.fail_scope(fabric, path)?),
        },
        fail_cable,
        fail_vertex,
        fail_scope,
        find_critical,
        max_critical,
        routing,
        verbose,
    )
}

/// The `--fail-cable` names in first-use order, each once (XIAO w3). A
/// repeated name fails the same cable, so it is dropped with a note instead
/// of being echoed and counted twice.
pub(super) fn unique_fail_cables(names: &[String]) -> Vec<String> {
    let mut seen = std::collections::BTreeSet::new();
    let mut repeated = std::collections::BTreeSet::new();
    let mut unique = Vec::with_capacity(names.len());
    for name in names {
        if seen.insert(name.as_str()) {
            unique.push(name.clone());
        } else if repeated.insert(name.as_str()) {
            eprintln!("note: --fail-cable '{name}' is repeated; it is failed once");
        }
    }
    unique
}

/// The vertices `--fail-vertex PATH` removes: the vertex at `PATH`, or, when `PATH` names a
/// device (a PDU, a regulator, a board, a package, a die, a computer), every vertex the device
/// and its parts own. A device is the same thing at every scale, so one rule serves them all.
fn vertices_failed_by_path(graph: &FabricGraph, path: &str) -> Result<Vec<fabric_graph::VertexId>> {
    if let Some(vertex) = graph.vertex_by_path(path) {
        return Ok(vec![vertex.id()]);
    }
    let device_vertices = graph
        .hierarchy_node_by_path(path)
        .ok()
        .flatten()
        .map(|node| {
            node.subtree_vertices()
                .iter()
                .map(|vertex| vertex.id())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if device_vertices.is_empty() {
        return Err(vertex_not_found(path));
    }
    Ok(device_vertices)
}

pub(crate) fn vertex_not_found(path: &str) -> anyhow::Error {
    anyhow::anyhow!(
        "Vertex not found: {path}. A passive part (a shuffle part, a breakout cassette), a scope without devices or a cable has no vertex; fail it as a unit with `--fail-scope {path}`"
    )
}

/// How many lost members `--fail-vertex` lists before it summarizes the rest.
const LOST_LISTED: usize = 32;

use fabric_engine::term_graph::cable_impact::sources::terminal_source_protocol;

/// Resolve only the owners of domain terminals. Repeat placements share their
/// specification, while the protocol is determined by each terminal's own modes.
fn domain_source_protocols(
    graph: &FabricGraph,
    stored: Option<&StoredModel>,
) -> Result<BTreeMap<u32, String>> {
    let mut sources = BTreeMap::new();
    let Some(stored) = stored else {
        return Ok(sources);
    };
    let index = fabric_reconcile::term_runs::PlacementIndex::new(&stored.model);
    let scope = graph.reachability_scope()?;
    for domain in 0..scope.domain_count() as u32 {
        for &member in scope.domain(domain).unwrap_or_default() {
            let Some(vertex) = graph.vertex(member) else {
                continue;
            };
            let Some((owner, terminal)) = vertex.path().rsplit_once('/') else {
                continue;
            };
            let at = index.resolve(owner);
            if !at.rest.is_empty() {
                continue;
            }
            let spec = stored.term_specification(index.term_of(&at.chain));
            if let Some(protocol) = spec.and_then(|s| terminal_source_protocol(s, terminal)) {
                sources.insert(member, protocol);
            }
        }
    }
    Ok(sources)
}

/// The devices a failure touches, judged per device and per reachability domain.
#[derive(Default)]
pub(crate) struct LostDevices {
    /// Devices with a member of a domain that lost every supplier it had and no other member of
    /// that domain left to depend on: device -> the terminals that lost it. These are cut off.
    pub(crate) cut_off: BTreeMap<String, Vec<String>>,
    /// Devices that lost some members but keep another member of the same domain that still
    /// reaches its suppliers: device -> (terminals lost, terminals that still reach).
    pub(crate) degraded: BTreeMap<String, (Vec<String>, Vec<String>)>,
    /// Devices the failure removes whole (every vertex failed): they are the failed part, not a
    /// device that lost something, so neither list above names them.
    pub(crate) failed: Vec<String>,
}

/// What the failure loses, per device. A member of a reachability domain is lost when it reached
/// a supplier before the failure and reaches none after it (the loads of a power domain that lost
/// their source, the NICs of a data domain left alone). A device is cut off when every member it
/// has in that domain, that is no source and did not fail, is lost; it is degraded when it lost
/// some members and another one still reaches (a server that lost the NIC on one switch and keeps
/// the NIC on the other).
fn lost_devices(
    graph: &FabricGraph,
    simulator: &FailureSimulator,
    failure: &fabric_graph::FailureSet,
    protocols: &BTreeMap<u32, String>,
) -> LostDevices {
    let lost = simulator.lost_members(failure, |vertex| protocols.contains_key(&vertex));
    let Ok(scope) = graph.reachability_scope() else {
        return LostDevices::default();
    };
    let split = |vertex: u32| -> (String, String) {
        let path = graph
            .vertex(vertex)
            .map(|vertex| vertex.path().to_string())
            .unwrap_or_default();
        match path.rsplit_once('/') {
            Some((device, terminal)) => (device.to_owned(), terminal.to_owned()),
            None => (path, String::new()),
        }
    };
    let lost_set: std::collections::BTreeSet<u32> = lost.iter().copied().collect();
    // A domain with a source (a power feed) says what its members are supplied by, and a device
    // fed from two such domains of the same protocol (a server with one power input on each feed)
    // keeps its supply while any of them still reaches: source-fed domains of one protocol are
    // judged together. A domain of another protocol (a die's JTAG chain) or without a source (the
    // NICs of a data network) is judged on its own.
    let domain_count = scope.domain_count() as u32;
    let supply_of = |domain: u32| -> Option<String> {
        let mut kinds: Vec<&str> = scope
            .domain(domain)
            .unwrap_or_default()
            .iter()
            .filter_map(|member| protocols.get(member).map(String::as_str))
            .collect();
        if kinds.is_empty() {
            return None;
        }
        kinds.sort();
        kinds.dedup();
        Some(kinds.join(","))
    };
    let supplies: BTreeMap<u32, String> = (0..domain_count)
        .filter_map(|domain| supply_of(domain).map(|kind| (domain, kind)))
        .collect();
    // Group ids: a domain judged alone keeps its id; pooled supplies get ids past the domains.
    let mut pooled: BTreeMap<String, u32> = BTreeMap::new();
    for kind in supplies.values() {
        let next = domain_count + pooled.len() as u32;
        pooled.entry(kind.clone()).or_insert(next);
    }
    let judged_with = |domain: u32| match supplies.get(&domain) {
        Some(kind) => pooled[kind],
        None => domain,
    };
    // (device, judged group) -> the lost terminals of the device in it.
    let mut groups: BTreeMap<(String, u32), Vec<String>> = BTreeMap::new();
    for &member in &lost {
        let Some(domain) = scope.domain_of(member) else {
            continue;
        };
        let (device, terminal) = split(member);
        groups
            .entry((device, judged_with(domain)))
            .or_default()
            .push(terminal);
    }
    // The members that keep a device alive in a group: not lost, not a source, not failed.
    let mut kept: BTreeMap<(String, u32), Vec<String>> = BTreeMap::new();
    let judged: std::collections::BTreeSet<u32> = groups.keys().map(|(_, group)| *group).collect();
    for group in judged {
        let domains: Vec<u32> = if group >= domain_count {
            supplies
                .iter()
                .filter(|(_, kind)| pooled[*kind] == group)
                .map(|(domain, _)| *domain)
                .collect()
        } else {
            vec![group]
        };
        for domain in domains {
            for &member in scope.domain(domain).unwrap_or_default() {
                if lost_set.contains(&member)
                    || protocols.contains_key(&member)
                    || failure.is_vertex_failed(member)
                {
                    continue;
                }
                let (device, terminal) = split(member);
                if groups.contains_key(&(device.clone(), group)) {
                    kept.entry((device, group)).or_default().push(terminal);
                }
            }
        }
    }
    let mut report = LostDevices::default();
    for ((device, group), terminals) in groups {
        match kept.remove(&(device.clone(), group)) {
            Some(still) => {
                let entry = report.degraded.entry(device).or_default();
                entry.0.extend(terminals);
                entry.1.extend(still);
            }
            None => report.cut_off.entry(device).or_default().extend(terminals),
        }
    }
    // A device cut off in one domain is cut off, whatever else it keeps.
    report
        .degraded
        .retain(|device, _| !report.cut_off.contains_key(device));
    // The failed devices are the cause, not a result: name them once, apart from the lost lists.
    let mut owners = std::collections::BTreeSet::new();
    for vertex in failure.vertices.iter() {
        let path = graph
            .vertex(vertex)
            .map(|vertex| vertex.path().to_string())
            .unwrap_or_default();
        if let Some(device) = owning_device_path(graph, &path) {
            owners.insert(device);
        }
    }
    // Only the outermost failed devices: a board that fails takes its die with it.
    let outermost: Vec<String> = owners
        .iter()
        .filter(|device| {
            !owners
                .iter()
                .any(|other| device.starts_with(&format!("{other}/")))
        })
        .cloned()
        .collect();
    for device in outermost {
        // A failed conductor is a failed connection, reported as a cut cable is: by what it
        // cuts, not as a failed part (RT-ARCH-799).
        if matches!(graph.hierarchy_node_by_path(&device), Ok(Some(node))
            if fabric_model::internal_graph::is_conductor_kind_name(node.kind_name()))
        {
            continue;
        }
        let whole = matches!(graph.hierarchy_node_by_path(&device), Ok(Some(node))
            if graph.fail_vertices(node.subtree_vertices().iter().map(|vertex| vertex.id())).vertices.is_subset(&failure.vertices));
        if whole {
            report.cut_off.remove(&device);
            report.degraded.remove(&device);
            report.failed.push(device);
        }
    }
    report
}

fn print_device_list(devices: Vec<(String, String)>) {
    println!("{} device(s)", devices.len());
    for (device, detail) in devices.iter().take(LOST_LISTED) {
        println!("    {device}: {detail}");
    }
    if devices.len() > LOST_LISTED {
        println!("    ... and {} more", devices.len() - LOST_LISTED);
    }
}

pub(crate) fn print_device_impact(lost: &LostDevices) {
    if lost.cut_off.is_empty() {
        println!(
            "  No device is cut off: {} device(s) lost redundancy and stay connected.",
            lost.degraded.len()
        );
    } else {
        println!(
            "  Result: {} device(s) cut off, {} device(s) lost some redundancy and stay connected.",
            lost.cut_off.len(),
            lost.degraded.len()
        );
    }
    let members = lost
        .cut_off
        .iter()
        .chain(lost.degraded.iter().map(|(part, (gone, _))| (part, gone)));
    let count: usize = members.clone().map(|(_, pins)| pins.len()).sum();
    println!("  Domain members that lost every member they depended on: {count}");
    for (part, pin) in members
        .flat_map(|(part, pins)| pins.iter().map(move |pin| (part, pin)))
        .take(LOST_LISTED)
    {
        println!("    {part}/{pin}");
    }
    if count > LOST_LISTED {
        println!("    ... and {} more", count - LOST_LISTED);
    }
    if !lost.failed.is_empty() {
        println!(
            "  Failed part: {} (not counted in the lists below).",
            lost.failed.join(", ")
        );
    }
    print!("  Devices that lost every member they depended on: ");
    print_device_list(
        lost.cut_off
            .iter()
            .map(|(device, terminals)| (device.clone(), terminals.join(", ")))
            .collect(),
    );
    print!(
        "  Devices that lost some members but stay connected through others (redundancy lost): "
    );
    print_device_list(
        lost.degraded
            .iter()
            .map(|(device, (gone, still))| {
                (
                    device.clone(),
                    format!("lost {}; still has {}", gone.join(", "), still.join(", ")),
                )
            })
            .collect(),
    );
}

pub(crate) fn print_lost_pair_count(routing: fabric_analysis::RoutingPolicy, lost: u128) {
    println!(
        "  Secondary counts, in pairs and not devices: a pair is two terminals of one reachability domain (two NICs, for a data domain), counted per NIC, so a server that keeps another NIC adds lost pairs and is still connected."
    );
    println!(
        "  Lost required in-domain pairs (routing: {}): {lost}",
        routing.name()
    );
}

pub(crate) struct CableGraphCounts {
    pub isolated: u128,
    pub removed: u128,
    pub lost_pairs: u128,
    pub before: u128,
    pub after: u128,
    pub split: bool,
    pub total_vertices: u128,
}

pub(crate) fn print_cable_graph_counts(counts: CableGraphCounts, time: std::time::Duration) {
    println!("  Graph counts (GraphIR vertices and pairs, not devices):");
    if counts.removed > 0 {
        println!("  Failed physical vertices: {}", counts.removed);
    }
    println!(
        "  Newly isolated surviving GraphIR vertices: {}",
        counts.isolated
    );
    println!("  Lost graph-vertex pairs: {}", counts.lost_pairs);
    println!("  Global graph components before: {}", counts.before);
    println!("  Global graph components after: {}", counts.after);
    println!(
        "  Splits a previously connected GraphIR component: {}",
        counts.split
    );
    let fraction = if counts.total_vertices == 0 {
        0.0
    } else {
        counts.isolated as f64 / counts.total_vertices as f64
    };
    println!("  Newly isolated vertex fraction: {fraction:.4}");
    println!("  Time: {:.2}s", time.as_secs_f64());
}

pub(crate) fn print_scope_graph_counts(
    isolated: u128,
    lost_pairs: u128,
    split: bool,
    time: std::time::Duration,
) {
    println!("  Graph counts (GraphIR vertices and pairs, not devices):");
    println!("  Newly isolated surviving GraphIR vertices: {isolated}");
    println!("  Lost graph-vertex pairs: {lost_pairs}");
    println!("  Splits a previously connected GraphIR component: {split}");
    println!("  Time: {:.2}s", time.as_secs_f64());
}

pub(crate) fn print_failed_vertex_pairs(pairs: u128) {
    println!(
        "  Required pairs lost with the failed vertex: {pairs} (pairs that had a terminal on the failed vertex itself; the count above is only pairs between surviving terminals that lost their path, so the two do not overlap)"
    );
}

pub(crate) fn print_vertex_graph_counts(
    isolated: u128,
    lost_pairs: u128,
    removed: u128,
    split: bool,
    total_vertices: u128,
    time: std::time::Duration,
) {
    println!("  Graph counts (GraphIR vertices and pairs, not devices):");
    println!("  Newly isolated surviving GraphIR vertices: {isolated}");
    println!("  Lost graph-vertex pairs: {lost_pairs}");
    println!("  Failed GraphIR vertices: {removed}");
    println!("  Splits a previously connected GraphIR component: {split}");
    let fraction = if total_vertices == 0 {
        0.0
    } else {
        isolated as f64 / total_vertices as f64
    };
    println!("  Newly isolated vertex fraction: {fraction:.4}");
    println!("  Time: {:.2}s", time.as_secs_f64());
}

pub(crate) fn print_failed_member_devices(paths: impl IntoIterator<Item = String>) {
    let mut devices: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for path in paths {
        let (device, terminal) = path.rsplit_once('/').unwrap_or((&path, ""));
        devices
            .entry(device.to_owned())
            .or_default()
            .push(terminal.to_owned());
    }
    if !devices.is_empty() {
        print!("  Devices that failed with it and so lost their source: ");
        print_device_list(
            devices
                .into_iter()
                .map(|(device, mut terminals)| {
                    terminals.sort_unstable();
                    (device, terminals.join(", "))
                })
                .collect(),
        );
    }
}

/// What the failure loses, led by the device-level answer: the devices cut off (nothing left to
/// depend on in a domain) and the devices that only lost redundancy. With `failed_too`, also the
/// ones the failure removes itself, which lost their source as surely as one it cuts off.
fn print_lost_devices(
    graph: &FabricGraph,
    simulator: &FailureSimulator,
    failure: &fabric_graph::FailureSet,
    failed_too: bool,
    protocols: &BTreeMap<u32, String>,
) {
    let lost = lost_devices(graph, simulator, failure, protocols);
    print_device_impact(&lost);
    if failed_too {
        // A load that the failure removes itself (a die's supply pin when its board fails) lost
        // its source as surely as one the failure cuts off, so it is listed apart from the others.
        let with_failed =
            simulator.lost_with_failed_members(failure, |vertex| protocols.contains_key(&vertex));
        print_failed_member_devices(with_failed.into_iter().map(|index| {
            graph
                .vertex(index)
                .map(|vertex| vertex.path().to_string())
                .unwrap_or_default()
        }));
    }
}

/// How many devices `--find-critical` fails whole to give its device-level answer.
pub(crate) const CRITICAL_DEVICES_JUDGED: usize = 64;

/// The device that owns a graph vertex: the vertex path without its `#internal` suffix, or the
/// path without its last segment, whichever names a device of the model.
fn owning_device_path(graph: &FabricGraph, vertex_path: &str) -> Option<String> {
    let base = vertex_path.split('#').next().unwrap_or(vertex_path);
    let is_device = |path: &str| matches!(graph.hierarchy_node_by_path(path), Ok(Some(_)));
    if base != vertex_path && is_device(base) {
        return Some(base.to_owned());
    }
    let (parent, _) = base.rsplit_once('/')?;
    is_device(parent).then(|| parent.to_owned())
}

/// The device-level answer of `--find-critical`: the devices that own the critical vertices,
/// each failed whole, and what that cuts off or leaves with less redundancy.
fn print_critical_devices(
    graph: &FabricGraph,
    simulator: &FailureSimulator,
    critical: &[fabric_analysis::CriticalVertex],
    tier: &str,
    protocols: &BTreeMap<u32, String>,
) {
    let mut devices: Vec<String> = Vec::new();
    for vertex in critical {
        let Some(path) = graph.vertex(vertex.vertex).map(|v| v.path().to_string()) else {
            continue;
        };
        if let Some(device) = owning_device_path(graph, &path) {
            if !devices.contains(&device) {
                devices.push(device);
            }
        }
    }
    let judged = devices.len().min(CRITICAL_DEVICES_JUDGED);
    let (mut cutting, mut thinning, mut harmless) = (Vec::new(), 0usize, 0usize);
    for device in devices.iter().take(judged) {
        let Ok(vertices) = vertices_failed_by_path(graph, device) else {
            continue;
        };
        let failure = graph.fail_vertices(vertices);
        let lost = lost_devices(graph, simulator, &failure, protocols);
        if !lost.cut_off.is_empty() {
            cutting.push((device.clone(), lost.cut_off.len(), lost.degraded.len()));
        } else if !lost.degraded.is_empty() {
            thinning += 1;
        } else {
            harmless += 1;
        }
    }
    print_ranked_devices(tier, devices.len(), judged, &cutting, thinning, harmless);
}

pub(crate) fn print_ranked_devices(
    tier: &str,
    owners: usize,
    judged: usize,
    cutting: &[(String, usize, usize)],
    thinning: usize,
    harmless: usize,
) {
    println!(
        "Device-level answer, {tier} tier (each device owning a listed vertex failed whole{}): {} of them cut off another device, {} only reduce redundancy, {} lose nothing.",
        if owners > judged {
            format!(", first {judged} of {}", owners)
        } else {
            String::new()
        },
        cutting.len(),
        thinning,
        harmless
    );
    for (device, cut, degraded) in cutting.iter().take(LOST_LISTED) {
        println!("  {device}: {cut} device(s) cut off, {degraded} lose redundancy");
    }
}

/// A critical vertex as a reader names it: the internal `#crossbar` vertex of a switch is the
/// switch's forwarding, so it is named for the device.
pub(crate) fn critical_vertex_label(path: &str) -> String {
    match path.strip_suffix("#crossbar") {
        Some(device) => format!("{device} (switch crossbar: the whole switch)"),
        None => path.to_owned(),
    }
}

/// The plane contracts' verdict facts and the cable segments at each port, read from the sealed
/// system model beside a built graph (RT-ARCH-742 slice B). Empty without a readable model or
/// without contracts, in which case the simulation output is unchanged.
#[derive(Default)]
pub(crate) struct ContractView {
    records: Vec<fabric_model::isolation::ContractRecord>,
    port_segments: BTreeMap<String, Vec<String>>,
}

impl ContractView {
    pub(crate) fn from_records(records: Vec<fabric_model::isolation::ContractRecord>) -> Self {
        Self {
            records,
            port_segments: BTreeMap::new(),
        }
    }

    pub(crate) fn index_term_port_segments(
        &mut self,
        stored: Arc<StoredModel>,
        graph: &FabricGraph,
    ) -> Result<()> {
        if self.records.is_empty() {
            return Ok(());
        }
        let mut paths = BTreeSet::new();
        for edge in graph.edges() {
            let (Some((a, b)), Some(attrs)) = (edge.endpoints(), edge.attrs_ref()) else {
                continue;
            };
            if attrs.segment_cable_names.is_empty() {
                continue;
            }
            for port in [a, b] {
                if let Some((owner, _)) = port.path().rsplit_once('/') {
                    if self
                        .records
                        .iter()
                        .any(|record| record.plane_switches.contains_key(owner))
                    {
                        paths.insert(port.path().to_owned());
                    }
                }
            }
        }
        let scope = fabric_engine::scoped_records::ScopedRecords::new(stored)?;
        let connections = scope.terminal_connections(paths.iter().map(String::as_str))?;
        self.index_segments(&connections);
        Ok(())
    }

    pub(crate) fn index_ranked_ports<'a>(
        &mut self,
        stored: Arc<StoredModel>,
        paths: impl Iterator<Item = &'a str>,
    ) -> Result<()> {
        if self.records.is_empty() {
            return Ok(());
        }
        let paths: BTreeSet<_> = paths
            .filter(|p| {
                p.rsplit_once('/').is_some_and(|(owner, _)| {
                    self.records
                        .iter()
                        .any(|r| r.plane_switches.contains_key(owner))
                })
            })
            .collect();
        if !paths.is_empty() {
            let scope = fabric_engine::scoped_records::ScopedRecords::new(stored)?;
            self.index_segments(&scope.terminal_connections(paths.into_iter())?);
        }
        Ok(())
    }

    fn index_segments(&mut self, connections: &[fabric_model::ConnectionDef]) {
        for connection in connections {
            for port in [&connection.src_path, &connection.dst_path] {
                self.port_segments
                    .entry(port.clone())
                    .or_default()
                    .extend(connection.segment_cable_ids.iter().cloned());
            }
        }
    }

    /// The contract that judges a vertex, its standing and the pairs that lose a plane (`None`
    /// pairs for an endpoint-local loss) and the plane names the device is in.
    fn judge_vertex(&self, path: &str) -> Option<Judged> {
        use fabric_model::isolation::ContractRecord;
        let (device, crossbar) = match path.strip_suffix("#crossbar") {
            Some(device) => (device, true),
            None => (
                path.rsplit_once('/').map_or(path, |(device, _)| device),
                false,
            ),
        };
        let record = self
            .records
            .iter()
            .find(|record| record.plane_switches.contains_key(device))?;
        let planes: Vec<String> = record.plane_switches[device]
            .iter()
            .map(|&index| record.planes[index as usize].clone())
            .collect();
        let (standing, pairs) = if crossbar {
            match record.cut("switch", device) {
                Some(cut) => (ContractRecord::standing(cut), Some(cut.pairs_affected)),
                None => (record.local_standing(planes.len()), None),
            }
        } else {
            let cut = self
                .port_segments
                .get(path)
                .into_iter()
                .flatten()
                .find_map(|segment| {
                    record
                        .cut("assembly", segment)
                        .or_else(|| record.cut("cable", segment))
                });
            match cut {
                Some(cut) => (ContractRecord::standing(cut), Some(cut.pairs_affected)),
                None => (record.local_standing(1), None),
            }
        };
        Some(Judged {
            contract: record.contract.clone(),
            planes,
            standing,
            pairs,
        })
    }

    pub(crate) fn print_cable_context(&self, names: &[String]) {
        for record in &self.records {
            if let [name] = names {
                let cut = ["assembly", "cable"]
                    .into_iter()
                    .find_map(|kind| record.cut(kind, name));
                self.print_cut_line(record, cut, name);
            } else {
                println!(
                    "  Plane contract {}: a failure set of {} cables is not judged (single-element failures only).",
                    record.contract,
                    names.len()
                );
            }
        }
    }

    fn print_cut_line(
        &self,
        record: &fabric_model::isolation::ContractRecord,
        cut: Option<&fabric_model::isolation::ElementCut>,
        name: &str,
    ) {
        use fabric_model::isolation::{ContractRecord, Standing};
        match cut {
            Some(cut) => println!(
                "  Plane contract {}: {name} is {}: pairs that lose a plane: {}, pairs left below min_planes {}: {}, most planes lost by one pair: {}.",
                record.contract,
                match ContractRecord::standing(cut) {
                    Standing::Degraded => "degraded, not a single point of failure",
                    Standing::Critical => "a single point of failure",
                },
                cut.pairs_affected,
                record.effective_min_planes(),
                cut.pairs_below_min,
                cut.max_lost
            ),
            None => println!(
                "  Plane contract {}: {name} is not recorded as a single-element cut: it separates no pair, or only the pairs of one endpoint (a switch, or an endpoint's own attachment), or is in none of the contract's planes.",
                record.contract
            ),
        }
    }

    pub(crate) fn print_vertex_context(&self, path: &str) {
        let device = path.strip_suffix("#crossbar").unwrap_or(path);
        for record in self
            .records
            .iter()
            .filter(|record| record.plane_switches.contains_key(device))
        {
            self.print_cut_line(record, record.cut("switch", device), device);
        }
    }
}

/// How a plane contract judged one vertex.
struct Judged {
    contract: String,
    planes: Vec<String>,
    standing: fabric_model::isolation::Standing,
    pairs: Option<u64>,
}

fn run_simulation(
    graph: &FabricGraph,
    protocols: &BTreeMap<u32, String>,
    view: &ContractView,
    scope_failure: impl Fn(&str) -> Result<fabric_graph::scope_failure::ScopeFailure>,
    fail_cable: Vec<String>,
    fail_vertex: Option<String>,
    fail_scope: Vec<String>,
    find_critical: Option<String>,
    max_critical: usize,
    routing: fabric_analysis::RoutingPolicy,
    verbose: bool,
) -> Result<()> {
    let simulator = FailureSimulator::with_routing(graph, routing)
        .with_context(|| format!("cannot simulate under {} routing", routing.name()))?;
    // RT-ARCH-763: required in-domain compute pairs lost between surviving
    // endpoints, the same count find-critical and the viewer report.
    let lost_required_pairs = |impact: &fabric_analysis::FailureImpact| {
        print_lost_pair_count(routing, u128::from(impact.lost_required_pairs));
    };

    let fail_cable = unique_fail_cables(&fail_cable);
    if !fail_cable.is_empty() {
        // RT-ARCH-771: repeated --fail-cable fails the union of the cables.
        let cable_names = fail_cable.join(", ");
        info!(
            "Simulating named cable failure-domain removal: {}",
            cable_names
        );
        let start = Instant::now();

        let names: Vec<&str> = fail_cable.iter().map(String::as_str).collect();
        let impact = simulator
            .simulate_cable_cuts_by_name(&names)
            .map_err(|error| {
                anyhow::anyhow!(
                    "cannot simulate named cable failure domain '{cable_names}': {error}"
                )
            })?;

        println!("Failing cable(s) {cable_names}:");
        print_lost_devices(graph, &simulator, &impact.failure, false, protocols);
        lost_required_pairs(&impact);
        view.print_cable_context(&fail_cable);
        if verbose {
            print_cable_graph_counts(
                CableGraphCounts {
                    isolated: u128::from(impact.isolated_vertices),
                    removed: u128::from(impact.failure.vertices.len()),
                    lost_pairs: u128::from(impact.lost_pairs),
                    before: impact.original_components as u128,
                    after: impact.resulting_components as u128,
                    split: impact.causes_partition,
                    total_vertices: u128::from(graph.num_vertices()),
                },
                start.elapsed(),
            );
        }
    }

    let mut fail_scope = fail_scope;
    {
        let mut seen = BTreeSet::new();
        fail_scope.retain(|path| seen.insert(path.clone()));
    }
    if !fail_scope.is_empty() {
        info!("Simulating scope failure: {}", fail_scope.join(", "));
        let start = Instant::now();
        let mut failure = fabric_graph::FailureSet::new();
        let (mut devices, mut passive_parts) = (0usize, 0usize);
        let mut cables = BTreeSet::new();
        for path in &fail_scope {
            let unit = scope_failure(path)
                .map_err(|error| anyhow::anyhow!("cannot fail scope '{path}': {error}"))?;
            println!(
                "Failing scope {path}: {} device(s), {} passive part(s), {} cable(s)",
                unit.devices,
                unit.passive_parts,
                unit.cables.len()
            );
            failure.merge(&unit.failure);
            devices += unit.devices;
            passive_parts += unit.passive_parts;
            cables.extend(unit.cables);
        }
        let impact = simulator.analyze_failure(&failure);
        println!(
            "Failed unit(s) {}: {devices} device(s) ({} graph vertices), {passive_parts} passive part(s), {} cable(s) ({} graph edges).",
            fail_scope.join(", "),
            failure.failed_vertex_count(),
            cables.len(),
            failure.failed_edge_count()
        );
        print_lost_devices(graph, &simulator, &impact.failure, devices > 0, protocols);
        lost_required_pairs(&impact);
        if verbose {
            print_scope_graph_counts(
                u128::from(impact.isolated_vertices),
                u128::from(impact.lost_pairs),
                impact.causes_partition,
                start.elapsed(),
            );
        }
    }

    if let Some(vertex_path) = fail_vertex {
        let failed_vertices = vertices_failed_by_path(graph, &vertex_path)?;

        info!("Simulating vertex failure: {}", vertex_path);
        let start = Instant::now();

        let impact = simulator.simulate_multi_vertex_failure(failed_vertices.iter().copied());

        println!("Failing vertex {vertex_path}:");
        print_lost_devices(graph, &simulator, &impact.failure, true, protocols);
        lost_required_pairs(&impact);
        view.print_vertex_context(&vertex_path);
        print_failed_vertex_pairs(u128::from(impact.failed_endpoint_required_pairs));
        if verbose {
            print_vertex_graph_counts(
                u128::from(impact.isolated_vertices),
                u128::from(impact.lost_pairs),
                failed_vertices.len() as u128,
                impact.causes_partition,
                graph.num_vertices() as u128,
                start.elapsed(),
            );
        }
    }

    if let Some(tier_name) = find_critical {
        let tier = Tier::from_str(&tier_name)
            .ok_or_else(|| anyhow::anyhow!("Invalid tier: {}", tier_name))?;

        info!("Finding critical vertices in {:?} tier...", tier);
        let start = Instant::now();

        let report = simulator.critical_vertex_report(Some(tier))?;
        let critical = &report.critical;

        print_critical_devices(graph, &simulator, critical, &format!("{tier:?}"), protocols);
        let rows = critical.iter().take(max_critical).map(|vertex| {
            let path = graph
                .vertex(vertex.vertex)
                .map(|v| critical_vertex_label(v.path()))
                .unwrap_or_default();
            (
                path,
                vertex.lost_required_pairs,
                vertex.endpoint_required_pairs,
                vertex.isolated_vertices,
            )
        });
        print_ranked_vertices(
            tier,
            routing,
            critical.len(),
            max_critical,
            report.endpoint_only,
            rows,
        );
        print_contract_judgement(graph, view, critical, max_critical);
        println!("  Time: {:.2}s", start.elapsed().as_secs_f64());
    }

    Ok(())
}

pub(crate) fn print_ranked_vertices(
    tier: Tier,
    routing: fabric_analysis::RoutingPolicy,
    total: usize,
    max_critical: usize,
    endpoint_only: u64,
    rows: impl Iterator<Item = (String, u64, u64, u64)>,
) {
    println!(
        "Vertices whose failure disconnects required in-domain compute pairs in {:?} tier (routing: {}): {} found",
        tier,
        routing.name(),
        total
    );
    println!(
        "  Secondary: these count graph vertices (ports and internal crossbars included) and NIC pairs per NIC, not devices; a vertex can lose pairs while every device stays connected through another NIC. The device-level answer is the section above and `simulate --fail-vertex DEVICE`."
    );
    println!(
        "Top {} by required compute pairs lost (a `crossbar` row is a switch's internal forwarding, so it stands for the whole switch; a `pN` row is one port of the device before it):",
        max_critical.min(total)
    );
    for (path, lost, failed, isolated) in rows {
        println!(
            "  {} - required in-domain compute pairs lost: {}, endpoint pairs lost with the failed vertex: {}, newly isolated surviving GraphIR vertices: {}",
            path,
            lost,
            failed,
            isolated
        );
    }
    println!(
        "Vertices whose failure loses only pairs with the failed vertex itself: {}",
        endpoint_only
    );
}

/// The listed vertices judged against the plane contracts (RT-ARCH-742, design section 5): a
/// vertex that loses a plane for some pairs while every pair keeps its minimum is degraded; one
/// that leaves a pair below the minimum is critical. Vertices in none of the contracts' planes keep
/// the per-domain judgement above.
fn print_contract_judgement(
    graph: &FabricGraph,
    view: &ContractView,
    critical: &[fabric_analysis::CriticalVertex],
    max_listed: usize,
) {
    let named = critical.iter().filter_map(|row| {
        graph
            .vertex(row.vertex)
            .map(|v| (v.path().to_owned(), row.lost_required_pairs))
    });
    print_named_contract_judgement(view, named, max_listed);
}

pub(crate) fn print_named_contract_judgement(
    view: &ContractView,
    critical: impl Iterator<Item = (String, u64)>,
    max_listed: usize,
) {
    use fabric_model::isolation::Standing;
    if view.records.is_empty() {
        return;
    }
    let mut judged: Vec<(String, Judged, u64)> = Vec::new();
    let mut unjudged = 0usize;
    for (path, lost) in critical {
        match view.judge_vertex(&path) {
            Some(j) => judged.push((path, j, lost)),
            None => unjudged += 1,
        }
    }
    let count = |standing: Standing| {
        judged
            .iter()
            .filter(|(_, j, _)| j.standing == standing)
            .count()
    };
    println!(
        "Judged by plane contract(s) {}: {} vertices, {} critical (some pair falls below its minimum planes), {} degraded (a plane is lost for some pairs, every pair keeps its minimum), {} in no contract plane (per-domain judgement above)",
        view.records.iter().map(|r| r.contract.as_str()).collect::<Vec<_>>().join(", "),
        judged.len(),
        count(Standing::Critical),
        count(Standing::Degraded),
        unjudged
    );
    let mut by_plane: BTreeMap<(String, String), (usize, usize)> = BTreeMap::new();
    for (_, j, _) in &judged {
        for plane in &j.planes {
            let entry = by_plane
                .entry((j.contract.clone(), plane.clone()))
                .or_default();
            match j.standing {
                Standing::Critical => entry.1 += 1,
                Standing::Degraded => entry.0 += 1,
            }
        }
    }
    for ((contract, plane), (degraded, critical)) in &by_plane {
        println!("  contract {contract} plane {plane}: {degraded} degraded, {critical} critical");
    }
    // Critical first, then by the pairs that lose a plane.
    judged.sort_by(|a, b| {
        (
            a.1.standing == Standing::Degraded,
            std::cmp::Reverse(a.1.pairs.unwrap_or(a.2)),
        )
            .cmp(&(
                b.1.standing == Standing::Degraded,
                std::cmp::Reverse(b.1.pairs.unwrap_or(b.2)),
            ))
            .then_with(|| a.0.cmp(&b.0))
    });
    println!(
        "Top {} judged vertices (critical first, then by pairs that lose a plane):",
        std::cmp::min(max_listed, judged.len())
    );
    for (path, j, lost) in judged.iter().take(max_listed) {
        let standing = match j.standing {
            Standing::Critical => "critical",
            Standing::Degraded => "degraded",
        };
        let pairs = match j.pairs {
            Some(pairs) => format!("{pairs} pair(s) lose a plane"),
            None => format!("endpoint-local, {lost} NIC pair(s) lose their path"),
        };
        println!(
            "  {} - {standing} under {} (planes {}): {pairs}",
            critical_vertex_label(path),
            j.contract,
            j.planes.join(", ")
        );
    }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn cmd_simulate_graph_oracle(
    archive: &Path,
    fail_cable: Vec<String>,
    fail_vertex: Option<String>,
    fail_scope: Vec<String>,
    find_critical: Option<String>,
    max_critical: usize,
    routing: fabric_analysis::RoutingPolicy,
    verbose: bool,
) -> Result<()> {
    let dir = term_model_input_dir(archive)?.unwrap_or(archive);
    let (_, db) =
        crate::term_graph::verify_model_pair_with(dir, "simulate", physical::open_sealed)?;
    let stored = Arc::new(physical::load_for_graph(&db)?);
    let (_graph_dir, graph) = crate::term_query_graph::open(stored.clone())?;
    let expanded = fabric_engine::build::expand::expand_stored(&stored)?;
    let mut view = ContractView::from_records(stored.disclosures()?.plane_contracts);
    if find_critical.is_some() {
        view.index_term_port_segments(stored.clone(), &graph)?;
    }
    let protocols = domain_source_protocols(&graph, Some(&stored))?;
    run_simulation(
        &graph,
        &protocols,
        &view,
        |path| Ok(graph.fail_scope(Some(&expanded), path)?),
        fail_cable,
        fail_vertex,
        fail_scope,
        find_critical,
        max_critical,
        routing,
        verbose,
    )
}
