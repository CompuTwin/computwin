//! `simulate`, `route --design` and the opt-in resilience check on a sealed term model
//! (RT-ARCH-833 piece R4b).
//!
//! Named physical cable and internal switch cuts compose directly from a
//! graph-free seal. A seal with an authenticated companion graph supports
//! graph-backed queries and the bounded flat view when that mode needs it.
//!
//! Plane contract context is read from the verified producer disclosures for both graph-backed
//! queries and named cable cuts on term-only artifacts.
mod critical;
mod leaf_cut;
mod report;
mod scope;
pub(crate) use scope::HistoricalPanels;
mod valley;
pub(crate) mod vertex;

#[cfg(test)]
pub(crate) fn saved_vertex_names(dir: &Path, path: &str) -> Result<BTreeSet<String>> {
    use fabric_engine::term_graph::local_graph::rows_for_physical_cuts;
    let (_, stored) = crate::term_graph::load_model_pair(dir, "simulate")?;
    let (rows, _) = rows_for_physical_cuts(&stored.model, &stored.graph)?;
    let graphs = LocalGraphs::from_owned_rows(rows, i64::from(stored.model.root.0))?;
    let selector = vertex::Selector::new(&graphs, &stored.model)?;
    let topology = Distances::new(&graphs);
    selector
        .cuts(path)
        .into_iter()
        .map(|cut| {
            let Target::Vertex(vertex) = cut.target else {
                unreachable!()
            };
            let location = Terminal {
                path: cut.path,
                vertex,
            };
            let at = topology
                .owned(location)
                .context("selected vertex has no owner")?;
            topology.name(&at).context("selected vertex has no name")
        })
        .collect()
}

use anyhow::{Context, Result};
use fabric_analysis::RoutingPolicy;
use fabric_engine::model_store::StoredModel;
#[cfg(test)]
use std::path::Path;
use std::sync::Arc;

/// The three component tables of the term model of `dir`, verified, `None` when it cannot be read
/// (as the flat reader treats a model it cannot decode).
#[cfg(test)]
pub(crate) fn tables_of(dir: &Path) -> Option<fabric_engine::model_store::ComponentTables> {
    let (_, stored) = crate::term_graph::load_model_pair(dir, "simulate").ok()?;
    stored.component_tables().ok()
}

use fabric_engine::term_graph::{
    connectivity::{Addr, Counts, Domain, Engine, Summary, Target, KIND_ENDPOINT},
    local_graph::{LocalGraphs, Path as PlacementPath},
    physical_hops::{Distances, RouteFailures, Terminal, UnknownPublicCable},
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

use fabric_engine::term_graph::cable_impact::{
    components, connection_cuts, count_vertices, lost_physical_pairs, lost_required_pairs, probe,
    sources, terminal_member, verify_inferred_members, CableCutIndex, ForwardingLoss,
    NamedCableImpact, Removed,
};

fn lost_member_placements(
    impact: &NamedCableImpact<'_>,
    original: &[Counts],
    surviving: &[Counts],
    suppliers: &sources::Suppliers,
) -> Result<BTreeMap<String, PlacementPath>> {
    let mut components = BTreeSet::new();
    let mut owners = BTreeMap::new();
    for ((anchor, old), new) in impact.adjacent.iter().zip(original).zip(surviving) {
        let mut needed = BTreeMap::<Domain, u128>::new();
        for (&(kind, domain), &count) in new {
            if kind == KIND_ENDPOINT
                && suppliers.count(old, domain) > 0
                && suppliers.count(new, domain) == 0
            {
                needed.insert(domain, count);
            }
        }
        // Each affected after-component carries the probe IDs of its adjacent terminals.
        // That gives it a distinct identity even when other components have equal counts.
        if needed.is_empty() || !components.insert(new) {
            continue;
        }
        let mut queue = VecDeque::from([anchor.clone()]);
        let mut seen = BTreeSet::from([anchor.clone()]);
        while let Some(at) = queue.pop_front() {
            if let Some((domain, false)) = terminal_member(impact.graphs, &impact.topology, &at)? {
                if let Some(remaining) = needed.get_mut(&domain) {
                    if let Some(path) = impact.topology.name(&at) {
                        let (device, _) = path.rsplit_once('/').unwrap_or((&path, ""));
                        owners.insert(device.to_owned(), at.path.clone());
                    }
                    *remaining -= 1;
                    if *remaining == 0 {
                        needed.remove(&domain);
                    }
                    if needed.is_empty() {
                        break;
                    }
                }
            }
            for hop in impact.topology.incidents(&at) {
                if !impact.edge_failed(&hop) && seen.insert(hop.terminal.clone()) {
                    queue.push_back(hop.terminal);
                }
            }
        }
    }
    Ok(owners)
}

enum DeviceImpact {
    Complete(crate::cmd::LostDevices),
    Partial {
        devices: crate::cmd::LostDevices,
        witnessed: u128,
        expected: u128,
    },
}

fn affected_devices(
    impact: &NamedCableImpact<'_>,
    engine: &mut Engine,
    before: &Summary,
    after: &Summary,
    original: &[Counts],
    suppliers: &sources::Suppliers,
    removed: &Removed,
    directed: Option<&ForwardingLoss>,
) -> Result<DeviceImpact> {
    let without_suppliers = |summary: &Summary| {
        let mut total = 0;
        for (counts, n) in &summary.closed_by_counts {
            for (&(kind, domain), &count) in counts {
                if kind == KIND_ENDPOINT && suppliers.count(counts, domain) == 0 {
                    total += n * count;
                }
            }
        }
        total
    };
    let (devices, expected) = if let Some(loss) = directed {
        (loss.affected_devices.clone(), None)
    } else {
        let baseline = without_suppliers(before)
            .checked_sub(removed.already_unsupplied)
            .context("removed unsupplied members exceed the original graph count")?;
        let expected = without_suppliers(after)
            .checked_sub(baseline)
            .context("cable failure reduced the number of members without suppliers")?;
        if expected == 0 {
            return Ok(DeviceImpact::Complete(crate::cmd::LostDevices::default()));
        }
        let changed = probe(
            impact.graphs,
            impact.terms,
            engine,
            &impact.cuts,
            &impact.adjacent,
        );
        let devices = lost_member_placements(impact, original, &changed, suppliers)?;
        (devices, Some(expected))
    };
    let mut report = crate::cmd::LostDevices::default();
    let mut witnessed = 0;
    for (owner, placement) in devices {
        let term = impact.topology.term_at(&placement);
        let mut members = Vec::new();
        for vertex in 0..impact.graphs.own_vertices[term] {
            let at = Terminal {
                path: placement.clone(),
                vertex,
            };
            if impact.failed_vertices.contains(&at) {
                continue;
            }
            let Some(name) = impact.topology.name(&at) else {
                continue;
            };
            let (device, pin) = name.rsplit_once('/').unwrap_or((&name, ""));
            if device == owner {
                if let Some((domain, false)) =
                    terminal_member(impact.graphs, &impact.topology, &at)?
                {
                    members.push((at, pin.to_owned(), domain));
                }
            }
        }
        let supplied: Vec<(bool, bool)> = if let Some(loss) = directed {
            members
                .iter()
                .map(|(at, _, domain)| {
                    if let Some(&pair) = loss.supplies.get(at) {
                        return Ok(pair);
                    }
                    // Another pin on this device lies outside the cut's downstream
                    // region. Its supply is identical before and after failure.
                    let kept = impact.receives_supply(at, *domain, suppliers)?;
                    Ok((kept, kept))
                })
                .collect::<Result<_>>()?
        } else {
            let addresses: Vec<_> = members.iter().map(|(at, _, _)| at.clone()).collect();
            let old = probe(impact.graphs, impact.terms, engine, &[], &addresses);
            let new = probe(
                impact.graphs,
                impact.terms,
                engine,
                &impact.cuts,
                &addresses,
            );
            members
                .iter()
                .zip(old)
                .zip(new)
                .map(|(((_, _, d), old), new)| {
                    (suppliers.count(&old, *d) > 0, suppliers.count(&new, *d) > 0)
                })
                .collect()
        };
        let mut groups = BTreeMap::<u64, (Vec<String>, Vec<(Domain, String)>)>::new();
        for ((_, pin, domain), (was, now)) in members.into_iter().zip(supplied) {
            let group = groups.entry(suppliers.group(domain)).or_default();
            if was && !now {
                group.0.push(pin);
                witnessed += 1;
            } else if now {
                group.1.push((domain, pin));
            }
        }
        for (lost, mut kept) in groups.into_values().filter(|(lost, _)| !lost.is_empty()) {
            if kept.is_empty() {
                report
                    .cut_off
                    .entry(owner.clone())
                    .or_default()
                    .extend(lost);
            } else {
                let group = report.degraded.entry(owner.clone()).or_default();
                group.0.extend(lost);
                kept.sort_by_key(|(domain, _)| *domain);
                group.1.extend(kept.into_iter().map(|(_, pin)| pin));
            }
        }
    }
    report
        .degraded
        .retain(|device, _| !report.cut_off.contains_key(device));
    let Some(expected) = expected else {
        return Ok(DeviceImpact::Complete(report));
    };
    anyhow::ensure!(
        witnessed <= expected,
        "named loss members exceed the stored component count"
    );
    if witnessed == expected {
        Ok(DeviceImpact::Complete(report))
    } else {
        Ok(DeviceImpact::Partial {
            devices: report,
            witnessed,
            expected,
        })
    }
}

/// Read named cuts directly from the physical topology of a sealed term model.
pub(crate) fn simulate_physical_cuts(
    stored: &StoredModel,
    cables: &[String],
    scopes: &[String],
    vertex: Option<&str>,
    routing: RoutingPolicy,
    verbose: bool,
    json_model_id: Option<&str>,
) -> Result<()> {
    use fabric_model::stage_timing::mark;

    // Never emit a partial document if a later action fails.
    let mut reports = json_model_id.map(|_| Vec::new());
    mark("simulate_verify_model");
    let CableCutIndex {
        mut graphs,
        suppliers,
        inferred_nics,
    } = CableCutIndex::new(stored)?;
    if routing == RoutingPolicy::ValleyFree {
        valley::prepare_roles(&mut graphs, &stored.model)?;
    }
    // Resolve all requested scope and cable names against the same intact topology.
    let mut seen = BTreeSet::new();
    let scopes: Vec<_> = scopes
        .iter()
        .filter(|name| seen.insert(*name))
        .cloned()
        .collect();
    let selected_scopes = if scopes.is_empty() {
        None
    } else {
        Some(scope::select(&graphs, stored, &scopes, routing)?)
    };
    let selected_cables = if cables.is_empty() {
        None
    } else {
        Some(
            connection_cuts(&graphs, &stored.model, cables)
                .map_err(|error| {
                    if let Some(UnknownPublicCable(name)) = error.downcast_ref() {
                        fabric_graph::GraphError::CableNotFound(name.clone()).into()
                    } else {
                        error
                    }
                })
                .with_context(|| {
                    format!(
                        "cannot simulate named cable failure domain '{}'",
                        cables.join(", ")
                    )
                })?,
        )
    };
    let inferred_ranked = routing == RoutingPolicy::ValleyFree && inferred_nics.is_some();
    let edge_actions: Vec<_> = selected_cables
        .iter()
        .map(|(cuts, _)| cuts.as_slice())
        .chain(selected_scopes.iter().map(|(cuts, _, _)| cuts.as_slice()))
        .filter(|cuts| has_only_edges(cuts))
        .collect();
    let inferred = if inferred_ranked && !edge_actions.is_empty() {
        valley::InferredRouting::for_cuts(stored, &graphs, &edge_actions)?
    } else {
        None
    };
    let domains = if routing == RoutingPolicy::ValleyFree && !inferred_ranked {
        valley::pairwise_domains(stored, suppliers.has_explicit_sources())?
    } else {
        None
    };
    // Like a graph-backed request, evaluate each action against the original graph.
    if let Some((cuts, failures)) = selected_cables {
        let valley = routed_connection_cut(
            routing,
            &graphs,
            &cuts,
            &failures,
            domains.as_deref(),
            inferred.as_ref(),
            inferred_ranked,
            !suppliers.has_explicit_sources(),
        )?;
        if let Some(ValleyCut::Leaf(lost, devices)) = &valley {
            if reports.is_none() && !verbose && selected_scopes.is_none() && vertex.is_none() {
                drop(graphs);
                valley::prove_intact_coverage(stored)?;
                mark("simulate_valley_leaf_coverage");
                return print_leaf_cut(stored, cables, routing, *lost, devices);
            }
        }
        print_physical_cut(
            stored,
            &graphs,
            &suppliers,
            inferred_nics,
            &cuts,
            CutOutput::Cables { names: cables },
            valley,
            verbose,
            reports.as_mut(),
        )?;
    }
    if let Some((cuts, failures, output)) = selected_scopes {
        let valley = failures
            .as_ref()
            .map(|failures| {
                routed_connection_cut(
                    routing,
                    &graphs,
                    &cuts,
                    failures,
                    domains.as_deref(),
                    inferred.as_ref(),
                    inferred_ranked,
                    !suppliers.has_explicit_sources(),
                )
            })
            .transpose()?
            .flatten();
        print_physical_cut(
            stored,
            &graphs,
            &suppliers,
            inferred_nics,
            &cuts,
            output,
            valley,
            verbose,
            reports.as_mut(),
        )?;
    }
    if let Some(name) = vertex {
        let selector = vertex::Selector::new(&graphs, &stored.model)?;
        let cuts = selector.cuts(name);
        if cuts.is_empty() {
            return Err(crate::cmd::vertex_not_found(name));
        }
        let topology = Distances::new(&graphs);
        let removed = cuts
            .iter()
            .map(|cut| {
                let Target::Vertex(vertex) = cut.target else {
                    anyhow::bail!("selected vertex '{name}' is a stored edge");
                };
                topology
                    .owned(Terminal {
                        path: cut.path.clone(),
                        vertex,
                    })
                    .with_context(|| format!("selected vertex '{name}' has no physical owner"))
            })
            .collect::<Result<BTreeSet<_>>>()?;
        let failed_parts = selector.failed_parts(&removed);
        let mut failures = RouteFailures::default();
        let valley = if routing == RoutingPolicy::Any {
            None
        } else {
            for terminal in &removed {
                failures.remove_vertex(&topology, terminal);
            }
            Some(match domains.as_deref() {
                Some(domains) => ValleyCut::Declared(&failures, domains),
                None if inferred_ranked => ValleyCut::Inferred(&failures),
                None => ValleyCut::Fabric(&failures),
            })
        };
        print_physical_cut(
            stored,
            &graphs,
            &suppliers,
            inferred_nics,
            &cuts,
            CutOutput::Vertex {
                name,
                failed_parts: &failed_parts,
            },
            valley,
            verbose,
            reports.as_mut(),
        )?;
    }
    if let (Some(model_id), Some(scenarios)) = (json_model_id, reports) {
        let report = serde_json::json!({
            "format": "computwin.simulation.v1", "model_id": model_id, "scenarios": scenarios
        });
        println!("{}", serde_json::to_string(&report)?);
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn inferred_cut_members_rejects_a_nonisolated_uncabled_nic() {
    use fabric_engine::term_graph::cable_impact::inferred_cut_members;
    use fabric_engine::term_graph::local_graph::{TermRows, VClass, VertexRow};

    let mut rows = TermRows {
        id: 0,
        vertices: vec![
            VertexRow {
                pin: Some(0),
                class: VClass::Endpoint,
                ..Default::default()
            },
            VertexRow {
                idx: 1,
                pin: Some(1),
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let isolated = LocalGraphs::from_rows(&[rows.clone()], 0).unwrap();
    assert_eq!(inferred_cut_members(&isolated).unwrap(), 1);
    rows.forwarding.push((0, 1));
    let linked = LocalGraphs::from_rows(&[rows], 0).unwrap();
    assert_eq!(
        inferred_cut_members(&linked).unwrap_err().to_string(),
        "cannot infer reachability for this saved cut: 1 compute NIC(s) lack proved cable attachment"
    );
}

fn has_only_edges(cuts: &[Addr]) -> bool {
    cuts.iter().all(|cut| matches!(cut.target, Target::Edge(_)))
}

enum ValleyCut<'a> {
    Inferred(&'a RouteFailures),
    Pendant,
    RankedLoss(u128),
    Declared(
        &'a RouteFailures,
        &'a [fabric_engine::build::domains::DomainSummary],
    ),
    Fabric(&'a RouteFailures),
    Leaf(u128, crate::cmd::LostDevices),
}

fn routed_connection_cut<'a>(
    routing: RoutingPolicy,
    graphs: &LocalGraphs,
    cuts: &[Addr],
    failures: &'a RouteFailures,
    domains: Option<&'a [fabric_engine::build::domains::DomainSummary]>,
    inferred: Option<&valley::InferredRouting>,
    inferred_ranked: bool,
    composed_data: bool,
) -> Result<Option<ValleyCut<'a>>> {
    if routing == RoutingPolicy::Any {
        return Ok(None);
    }
    // The listed-domain proof can replay both removed cable edges and
    // removed internal conductor vertices. The aggregate paths below
    // require their own proof before they can accept vertex failures.
    if let Some(domains) = domains {
        return Ok(Some(ValleyCut::Declared(failures, domains)));
    }
    if inferred_ranked {
        if let Some(proof) = inferred.filter(|_| has_only_edges(cuts)) {
            return Ok(Some(match proof.loss(graphs.root, cuts)? {
                Some(lost) => ValleyCut::RankedLoss(lost),
                None => ValleyCut::Pendant,
            }));
        }
        return Ok(Some(ValleyCut::Inferred(failures)));
    }
    if !composed_data || !has_only_edges(cuts) {
        return Ok(Some(ValleyCut::Fabric(failures)));
    }
    // A degree-one terminal cannot lie on any route between surviving terminals.
    Ok(Some(match leaf_cut::isolate_leaves(graphs, cuts)? {
        Some((lost, devices)) => ValleyCut::Leaf(lost, devices),
        None => ValleyCut::Fabric(failures),
    }))
}

fn print_leaf_cut(
    stored: &StoredModel,
    cables: &[String],
    routing: RoutingPolicy,
    lost: u128,
    devices: &crate::cmd::LostDevices,
) -> Result<()> {
    fabric_model::stage_timing::mark("simulate_connected_leaf_cut");
    println!("Failing cable(s) {}:", cables.join(", "));
    crate::cmd::print_device_impact(devices);
    crate::cmd::print_lost_pair_count(routing, lost);
    crate::cmd::ContractView::from_records(stored.disclosures()?.plane_contracts)
        .print_cable_context(cables);
    Ok(())
}

enum CutOutput<'a> {
    Cables {
        names: &'a [String],
    },
    Scopes {
        units: Vec<scope::Unit<'a>>,
        cable_names: Vec<String>,
        edges: u128,
        failed_parts: Vec<String>,
    },
    Switches(&'a [String]),
    Vertex {
        name: &'a str,
        failed_parts: &'a [String],
    },
}

fn print_physical_cut(
    stored: &StoredModel,
    graphs: &LocalGraphs,
    suppliers: &sources::Suppliers,
    inferred_nics: Option<u128>,
    cuts: &[Addr],
    output: CutOutput<'_>,
    valley: Option<ValleyCut<'_>>,
    verbose: bool,
    reports: Option<&mut Vec<serde_json::Value>>,
) -> Result<()> {
    use fabric_model::stage_timing::mark;
    let start = std::time::Instant::now();
    mark("simulate_resolve_cuts");
    if let (CutOutput::Cables { names: cables }, None) = (&output, &valley) {
        if reports.is_none()
            && !verbose
            && inferred_nics.is_none()
            && !suppliers.has_explicit_sources()
        {
            if let Some((lost, devices)) = leaf_cut::isolate_leaves(graphs, cuts)? {
                return print_leaf_cut(stored, cables, RoutingPolicy::Any, lost, &devices);
            }
        }
    }
    // Ordinary edge-only cuts consume endpoint and supplier weights already
    // in the held graph. Physical vertex weights are needed for the verbose
    // census and for identifying components removed by a vertex cut.
    let vertex_counts = verbose
        || cuts
            .iter()
            .any(|cut| matches!(cut.target, Target::Vertex(_)));
    let owned_terms;
    let terms = if vertex_counts || !graphs.terms[graphs.root].ports.is_empty() {
        let mut closed = if vertex_counts {
            graphs.physical_terms()
        } else {
            graphs.terms.clone()
        };
        closed[graphs.root].ports.clear();
        owned_terms = closed;
        &owned_terms
    } else {
        &graphs.terms
    };
    let named = if graphs.has_directed_edges() {
        Some(
            NamedCableImpact::new(graphs, terms, cuts)
                .context("a directed failure has an unresolved physical endpoint")?,
        )
    } else if matches!(output, CutOutput::Switches(_)) {
        None
    } else {
        NamedCableImpact::new(graphs, terms, cuts)
    };
    let placed_cuts = named.as_ref().map_or(cuts, |impact| impact.cuts.as_slice());
    mark("simulate_prepare_components");
    let mut engine = Engine::default();
    let before = engine.summarize(terms, graphs.root, &[]);
    mark("simulate_healthy_components");
    verify_inferred_members(&before, inferred_nics)?;
    let after = engine.summarize(terms, graphs.root, placed_cuts);
    mark("simulate_cut_components");
    let failed_parts = match &output {
        CutOutput::Vertex { failed_parts, .. } => *failed_parts,
        CutOutput::Scopes { failed_parts, .. } => failed_parts,
        _ => &[],
    };
    let show_failed_members = matches!(output, CutOutput::Vertex { .. })
        || matches!(&output, CutOutput::Scopes { units, .. } if units.iter().any(|unit| !unit.owners.is_empty()));
    let directed = named
        .as_ref()
        .map(|cut| cut.forwarding_loss(suppliers))
        .transpose()?
        .flatten();
    let mut removed = named
        .as_ref()
        .map(|cut| cut.removed(&mut engine, suppliers, show_failed_members))
        .transpose()?
        .unwrap_or_default();
    let lost = if let Some(loss) = &directed {
        removed.required_pairs = loss.failed_pairs;
        removed.supplied_members.clone_from(&loss.failed_members);
        loss.lost_pairs
    } else {
        lost_required_pairs(&before, &after, &removed)?
    };
    let removed_vertices = || {
        count_vertices(&before)
            .checked_sub(count_vertices(&after))
            .context("a physical cut added vertices")
    };
    let mut failed_pairs = removed.required_pairs;
    let (routing, lost) = match valley {
        Some(ValleyCut::Inferred(failures)) => {
            let proved = named
                .as_ref()
                .map(|cut| valley::inferred_vertex_impact(cut, suppliers))
                .transpose()?
                .flatten();
            let affected = match proved {
                Some(impact) => impact,
                None => valley::measured_impact(stored, graphs, failures, &before, inferred_nics)?,
            };
            failed_pairs = affected.failed;
            (RoutingPolicy::ValleyFree, affected.lost)
        }
        Some(ValleyCut::RankedLoss(ranked)) => (RoutingPolicy::ValleyFree, ranked),
        Some(ValleyCut::Pendant) => (RoutingPolicy::ValleyFree, lost),
        Some(ValleyCut::Declared(failures, domains)) => {
            let impact = valley::pair_impact(&stored.model, domains, graphs, failures, &before)?;
            failed_pairs = impact.failed;
            (RoutingPolicy::ValleyFree, impact.lost)
        }
        Some(ValleyCut::Fabric(failures)) => {
            let affected = if inferred_nics.is_some() {
                None
            } else {
                valley::composed_fabric_impact(stored, graphs, failures, &before)?
            };
            let impact = match affected {
                Some(result) => result,
                None => valley::measured_impact(stored, graphs, failures, &before, inferred_nics)?,
            };
            failed_pairs = impact.failed;
            (RoutingPolicy::ValleyFree, impact.lost)
        }
        Some(ValleyCut::Leaf(proved, _)) => {
            valley::prove_intact_coverage(stored)?;
            mark("simulate_valley_leaf_coverage");
            anyhow::ensure!(
                proved == lost,
                "the saved cut census disagrees with the leaf proof"
            );
            (RoutingPolicy::ValleyFree, lost)
        }
        None => (RoutingPolicy::Any, lost),
    };
    let mut isolated = None;
    let mut device_impact = None;
    if let Some(impact) = &named {
        let original = probe(graphs, terms, &mut engine, &[], &impact.adjacent);
        mark("simulate_probe_cut_neighbors");
        let mut impact_result = affected_devices(
            impact,
            &mut engine,
            &before,
            &after,
            &original,
            suppliers,
            &removed,
            directed.as_ref(),
        )?;
        {
            let (DeviceImpact::Complete(devices) | DeviceImpact::Partial { devices, .. }) =
                &mut impact_result;
            devices.failed = failed_parts.to_vec();
            for part in failed_parts {
                devices.cut_off.remove(part);
                devices.degraded.remove(part);
            }
        }
        device_impact = Some(impact_result);
        if verbose {
            isolated = Some(impact.newly_isolated(&mut engine, &original));
        }
    }
    if let Some(reports) = reports {
        reports.push(report::scenario(
            stored,
            graphs,
            &output,
            device_impact,
            &removed,
            routing,
            lost,
            failed_pairs,
        )?);
        return Ok(());
    }
    match &output {
        CutOutput::Cables { names, .. } => println!("Failing cable(s) {}:", names.join(", ")),
        CutOutput::Scopes {
            units,
            cable_names,
            edges,
            ..
        } => {
            for unit in units {
                println!(
                    "Failing scope {}: {} device(s), {} passive part(s), {} cable(s)",
                    unit.name,
                    unit.owners.len(),
                    unit.passive_parts,
                    unit.cables
                );
            }
            let names = units
                .iter()
                .map(|unit| unit.name)
                .collect::<Vec<_>>()
                .join(", ");
            let cable_count = cable_names.len();
            let devices: usize = units.iter().map(|unit| unit.owners.len()).sum();
            let passive_parts: usize = units.iter().map(|unit| unit.passive_parts).sum();
            println!(
                "Failed unit(s) {names}: {devices} device(s) ({} graph vertices), {passive_parts} passive part(s), {cable_count} cable(s) ({edges} graph edges).",
                removed_vertices()?,
            );
        }
        CutOutput::Switches(names) => println!("Failing switch chip(s) {}:", names.join(", ")),
        CutOutput::Vertex { name, .. } => println!("Failing vertex {name}:"),
    }
    if matches!(output, CutOutput::Switches(_)) {
        println!("  Lost required in-domain pairs (routing: any): {lost}");
        if verbose {
            println!("  Failed physical vertices: {}", removed_vertices()?);
            println!("  Global graph components before: {}", components(&before));
            println!("  Global graph components after: {}", components(&after));
        }
    } else {
        if let Some(device_impact) = device_impact {
            match device_impact {
                DeviceImpact::Complete(devices) => {
                    crate::cmd::print_device_impact(&devices);
                }
                DeviceImpact::Partial {
                    devices,
                    witnessed,
                    expected,
                } => {
                    println!("  Device impact is partial: identified {witnessed} of {expected} lost reachability members by name.");
                    for (device, pins) in devices.cut_off {
                        println!("    {device}: {}", pins.join(", "));
                    }
                    for (device, (lost, kept)) in devices.degraded {
                        println!(
                            "    {device}: lost {}; still has {}",
                            lost.join(", "),
                            kept.join(", ")
                        );
                    }
                }
            }
        } else {
            println!("  Device impact is partial: the cut includes a stored conductor or an unresolved physical endpoint.");
        }
        if show_failed_members {
            crate::cmd::print_failed_member_devices(removed.supplied_members);
        }
        crate::cmd::print_lost_pair_count(routing, lost);
        match output {
            CutOutput::Cables { names, .. } => {
                crate::cmd::ContractView::from_records(stored.disclosures()?.plane_contracts)
                    .print_cable_context(names);
            }
            CutOutput::Vertex { name, .. } => {
                crate::cmd::ContractView::from_records(stored.disclosures()?.plane_contracts)
                    .print_vertex_context(name);
                crate::cmd::print_failed_vertex_pairs(failed_pairs);
            }
            _ => {}
        }
        if verbose {
            let removed_vertices = removed_vertices()?;
            let lost_pairs = lost_physical_pairs(&before, &after)?;
            let before_components = components(&before);
            let after_components = components(&after);
            let split = after_components > before_components - removed.whole_components;
            if matches!(output, CutOutput::Vertex { .. }) {
                crate::cmd::print_vertex_graph_counts(
                    isolated.context("cannot count newly isolated vertices for this failure")?,
                    lost_pairs,
                    removed_vertices,
                    split,
                    count_vertices(&before),
                    start.elapsed(),
                );
            } else if matches!(output, CutOutput::Scopes { .. }) {
                crate::cmd::print_scope_graph_counts(
                    isolated.context("cannot count newly isolated vertices in this scope")?,
                    lost_pairs,
                    split,
                    start.elapsed(),
                );
            } else if let Some(isolated) = isolated {
                crate::cmd::print_cable_graph_counts(
                    crate::cmd::CableGraphCounts {
                        isolated,
                        removed: removed_vertices,
                        lost_pairs,
                        before: before_components,
                        after: after_components,
                        split,
                        total_vertices: count_vertices(&before),
                    },
                    start.elapsed(),
                );
            } else {
                println!("  Graph counts (GraphIR vertices and pairs, not devices):");
                if removed_vertices > 0 {
                    println!("  Failed physical vertices: {removed_vertices}");
                }
                println!("  Newly isolated surviving GraphIR vertices: unavailable for this physical cut");
                println!("  Lost graph-vertex pairs: {lost_pairs}");
                println!("  Global graph components before: {before_components}");
                println!("  Global graph components after: {after_components}");
            }
        }
    }
    Ok(())
}

pub(crate) fn prepare_ranked(
    stored: Arc<StoredModel>,
    tier: &str,
    limit: usize,
    policy: RoutingPolicy,
) -> Result<impl FnOnce()> {
    let tier =
        fabric_graph::Tier::from_str(tier).with_context(|| format!("Invalid tier: {tier}"))?;
    let report = critical::rank(stored, tier, limit, policy)?;
    Ok(move || report.print())
}
