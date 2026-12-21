//! Projection from the exact, placed graph used by native physical traces.
use anyhow::{ensure, Context, Result};
use fabric_engine::build::domains;
use fabric_engine::model_store::StoredModel;
use fabric_engine::term_graph::{
    local_graph::{rows_from_model, LocalGraphs, PhysicalKind},
    physical_hops::{Distances, Terminal},
    trace_evidence::TraceEvidence,
};
use fabric_model::normalized::Table;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Requirement {
    pub domain: String,
    pub clause: Value,
    pub members: Vec<String>,
    pub budget: usize,
}

pub(crate) fn requested(stored: &StoredModel) -> bool {
    stored
        .model
        .rows
        .iter()
        .any(|(k, v)| k.table == Table::DomainDecls && clauses(v).next().is_some())
}

fn clauses(v: &Value) -> impl Iterator<Item = &Value> {
    v["clauses"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["property"] == "ProveCableFailures")
}

pub(super) fn requirements(stored: &StoredModel) -> Result<Vec<Requirement>> {
    let m = &stored.model;
    let mut pending = BTreeMap::new();
    for (row, value) in &m.rows {
        if row.table == Table::DomainDecls {
            let cs: Vec<_> = clauses(value).collect();
            if !cs.is_empty() {
                pending.insert((row.term, row.key.clone()), cs);
            }
        }
    }
    let mut used = BTreeSet::new();
    let mut result = Vec::new();
    for family in domains::domain_summaries(m, m)? {
        let first = domains::domain_instance_reference(m, m, family.class, 0)?;
        let key = (family.term, first.row_key);
        let Some(cs) = pending.get(&key) else {
            continue;
        };
        used.insert(key);
        for i in 0..family.count {
            let name = domains::domain_instance_key(m, m, family.class, i)?;
            let (_, members) = domains::inspect_domain(m, m, &name, usize::MAX)?
                .context("proof domain is missing from saved declarations")?;
            ensure!(!members.is_empty(), "proof domain {name} has no terminals");
            for &clause in cs {
                let budget = clause["value"]
                    .as_u64()
                    .context("proof requires an unsigned cable failure count")?;
                ensure!(budget > 0, "cable failure budget must be positive");
                result.push(Requirement {
                    domain: name.clone(),
                    clause: clause.clone(),
                    members: members.clone(),
                    budget: usize::try_from(budget)?,
                });
            }
        }
    }
    ensure!(
        used.len() == pending.len(),
        "unsupported proof on an unclaimed domain declaration"
    );
    Ok(result)
}

// Indexes refer exclusively to these sorted name tables, including full cable placements.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub(super) struct Facts {
    pub vertices: Vec<String>,
    pub cables: Vec<String>,
    pub members: Vec<usize>,
    // Each (endpoint, endpoint, cables) row is either a cable lane across one or more
    // physical cable segments or a saved switch crossbar spoke (empty segment list).
    pub edges: Vec<(usize, usize, Vec<usize>)>,
}

type PlacedLane = (String, String, Vec<String>);

fn lane(a: String, b: String, cables: Vec<String>) -> PlacedLane {
    if a <= b {
        (a, b, cables)
    } else {
        (b, a, cables)
    }
}

fn canonical_segments(segments: impl IntoIterator<Item = String>) -> Vec<String> {
    segments
        .into_iter()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Physical lane ownership comes from the placed cables and their actual endpoints. The
/// independent graph walk below must account for every such incidence it encounters.
fn placed_lanes(stored: &StoredModel) -> Result<BTreeSet<PlacedLane>> {
    use fabric_engine::build::routes::{self, ModelSource};
    use fabric_verilog::specification::{ComponentKind, PortDirection, Protocol};
    let m = &stored.model;
    let mut protocol = None;
    for binding in stored.bindings.terms.values().collect::<BTreeSet<_>>() {
        let b = fabric_engine::verilog_persistence::bound_from_tables(
            &stored.bindings.specifications,
            &stored.bindings.bindings,
            binding,
        )?;
        let spec = &b.specification;
        if spec.interfaces.is_empty() && spec.terminals.is_empty() {
            continue;
        }
        ensure!(
            matches!(
                spec.kind,
                ComponentKind::Cable
                    | ComponentKind::Panel
                    | ComponentKind::Switch
                    | ComponentKind::Computer
            ) && !spec.interfaces.is_empty()
                && spec
                    .interfaces
                    .values()
                    .all(|i| i.direction == PortDirection::Inout)
                && !b.modes.is_empty(),
            "unsupported proof device or non-bidirectional interface on {}",
            spec.id
        );
        for mode in b.modes.values() {
            ensure!(
                matches!(mode.protocol, Protocol::Ethernet | Protocol::InfiniBand)
                    && *protocol.get_or_insert(mode.protocol) == mode.protocol,
                "unsupported mixed or non-packet protocol on {}",
                spec.id
            );
        }
    }
    let src = ModelSource::new(m, m);
    let mut placed_cables = BTreeSet::new();
    let mut result = BTreeSet::new();
    routes::for_each_cable_placement(m, &mut |cable| {
        placed_cables.insert(cable.path.clone());
        for connection in routes::cable_connections(&src, &cable.chain)? {
            ensure!(
                !connection.segment_cable_ids.is_empty()
                    && connection.segment_cable_ids.contains(&cable.path),
                "unbound proof lane through {}",
                cable.path
            );
            result.insert(lane(
                connection.src_path,
                connection.dst_path,
                canonical_segments(connection.segment_cable_ids),
            ));
        }
        Ok(())
    })?;
    ensure!(
        result
            .iter()
            .flat_map(|(_, _, segs)| segs.iter())
            .all(|seg| placed_cables.contains(seg)),
        "proof lane references an unplaced physical cable segment"
    );
    Ok(result)
}

pub(super) fn project(stored: &StoredModel, requirement: &Requirement) -> Result<Facts> {
    let m = &stored.model;
    ensure!(
        !m.rows
            .keys()
            .any(|r| r.table.name().starts_with("internal_topology.")
                || r.table.name() == "power_parts"),
        "unsupported proof topology: requires bidirectional packet cables and switch crossbars"
    );
    let primary = placed_lanes(stored)?;
    let rows = rows_from_model(m, &stored.graph)?;
    let graph = LocalGraphs::from_owned_rows(rows, i64::from(m.root.0))?;
    let distances = Distances::new(&graph);
    let mut evidence = TraceEvidence::new(&graph, m);
    let mut queue = VecDeque::new();
    let mut seen = BTreeSet::new();
    let mut vertices = BTreeSet::new();
    let mut cables = BTreeSet::new();
    let mut physical = BTreeSet::new();
    for member in &requirement.members {
        let (path, _, vertex) = graph
            .resolve_terminal(member)
            .with_context(|| format!("unresolved proof terminal {member}"))?;
        let at = distances
            .owned(Terminal { path, vertex })
            .context("domain address is not an owned terminal")?;
        ensure!(
            distances.name(&at).as_ref() == Some(member),
            "unsupported aliased terminal {member}"
        );
        if seen.insert(at.clone()) {
            queue.push_back(at);
        }
    }
    while let Some(at) = queue.pop_front() {
        let a = distances
            .name(&at)
            .context("unsupported unnamed forwarding vertex")?;
        vertices.insert(a.clone());
        for hop in distances
            .complete_incidents(&at)
            .context("incomplete stored physical incidence")?
        {
            let b = distances
                .name(&hop.terminal)
                .context("unsupported unnamed forwarding neighbor")?;
            let term = distances.term_at(&hop.owner);
            let cables_on_hop = if graph.is_cable(term, hop.edge) {
                let scope = graph.name_of(&hop.owner);
                let attrs = evidence
                    .cable((term, hop.edge), &scope, &a, &b)?
                    .context("unresolved physical cable owner")?;
                ensure!(
                    !attrs.segments.is_empty(),
                    "missing physical cable segments between {a} and {b}"
                );
                ensure!(
                    attrs.status.as_deref() == Some("Active"),
                    "unknown or inactive cable state for {:?} between {a} and {b}",
                    attrs.segments
                );
                // Historical explicit trace attributes can name an owner-relative cable.
                // Accept exactly one resolution consistent with the placed primary lane.
                let mut candidates =
                    BTreeSet::from([canonical_segments(attrs.segments.iter().cloned())]);
                if !scope.is_empty() {
                    candidates.insert(canonical_segments(
                        attrs.segments.iter().map(|name| format!("{scope}/{name}")),
                    ));
                }
                candidates
                    .retain(|segs| primary.contains(&lane(a.clone(), b.clone(), segs.clone())));
                ensure!(
                    candidates.len() == 1,
                    "ambiguous or unbound cable {:?} between {a} and {b}",
                    attrs.segments
                );
                let ids = candidates.pop_first().unwrap();
                for id in &ids {
                    cables.insert(id.clone());
                }
                ids
            } else {
                // Only an explicit, local physical port–crossbar spoke can forward.
                let kind = |v: &Terminal| {
                    graph.info[distances.term_at(&v.path)][v.vertex as usize].physical_kind
                };
                ensure!(
                    at.path == hop.terminal.path
                        && graph.is_own_forwarding(term, hop.edge)
                        && matches!(
                            (kind(&at), kind(&hop.terminal)),
                            (PhysicalKind::Crossbar, PhysicalKind::Port)
                                | (PhysicalKind::Port, PhysicalKind::Crossbar)
                        ),
                    "unsupported forwarding step {a} to {b}"
                );
                Vec::new()
            };
            physical.insert(lane(a.clone(), b, cables_on_hop));
            if seen.insert(hop.terminal.clone()) {
                queue.push_back(hop.terminal);
            }
        }
    }
    ensure!(
        primary
            .iter()
            .filter(|(a, b, _)| vertices.contains(a) || vertices.contains(b))
            .all(|edge| physical.contains(edge)),
        "incomplete graph: a modeled cable lane at a reached terminal was omitted"
    );
    let vertices: Vec<_> = vertices.into_iter().collect();
    let cables: Vec<_> = cables.into_iter().collect();
    let vertex = |s: &String| {
        vertices
            .binary_search(s)
            .map_err(|_| anyhow::anyhow!("missing terminal {s}"))
    };
    let members = requirement
        .members
        .iter()
        .map(vertex)
        .collect::<Result<_>>()?;
    let edges = physical
        .into_iter()
        .map(|(a, b, cs)| {
            Ok((
                vertex(&a)?,
                vertex(&b)?,
                cs.iter()
                    .map(|s| cables.binary_search(s).expect("inserted cable identity"))
                    .collect(),
            ))
        })
        .collect::<Result<_>>()?;
    Ok(Facts {
        vertices,
        cables,
        members,
        edges,
    })
}
