//! A sufficient, typed subgraph for fabric-only reachability.
mod port_families;
use super::connectivity::{Engine, Summary, WeightRun};
use super::local_graph::{
    extent, run_end, DomainRow, InternalEnd, LocalGraphs, PortNode, RunEnd, TermRows, VClass,
};
use crate::build::wiring::WireSource;
use anyhow::Result;
use fabric_model::affine::Aff;
use fabric_model::normalized::{Model, TermKey};
use fabric_verilog::specification::ComponentKind;
use std::collections::{BTreeMap, BTreeSet};

const NIC: u8 = 4;
const NETWORK_DEGREE: u8 = 5;

pub(super) fn is_compute_nic(class: VClass, node: PortNode, pin: Option<u32>) -> bool {
    class == VClass::Endpoint && node == PortNode::Plain && pin.is_some()
}

/// Certify an inferred scope with no required NIC pairs. Unattached NICs each
/// form a singleton. A logical fabric with no packet NICs has an empty global scope.
pub fn inferred_nics_without_peers(
    stored: &crate::model_store::StoredModel,
) -> Result<Option<(LocalGraphs, u64)>> {
    use super::local_graph::rows_from_model;
    use anyhow::Context;
    use fabric_model::normalized::Table;

    let model = &stored.model;
    if !model.placement_overrides.is_empty()
        || !model.context_overrides.is_empty()
        || model
            .root_facts
            .get("groups")
            .is_some_and(|g| g.as_array().is_none_or(|g| !g.is_empty()))
        || model.rows.keys().any(|key| {
            matches!(
                key.table,
                Table::DomainDecls | Table::RequiredReachabilityDomains
            )
        })
        || stored.graph.row_count("tg_domain") != 0
    {
        return Ok(None);
    }

    let mut members = 0u128;
    for (key, value) in model
        .rows
        .iter()
        .filter(|(key, _)| key.table == Table::Computes)
    {
        let Some(ports) = value["ports"].as_array() else {
            return Ok(None);
        };
        let count = model
            .variant_count(key.term)
            .checked_mul(ports.len() as u128)
            .context("compute NIC population overflow")?;
        members = members
            .checked_add(count)
            .context("compute NIC population overflow")?;
    }
    if members > 0
        && (model.rows.keys().any(|key| {
            matches!(
                key.table,
                Table::Cables | Table::Connections | Table::Connectors | Table::TopoLogicalLinks
            )
        }) || ["tg_chain", "tg_closed", "tg_edge"]
            .iter()
            .any(|t| stored.graph.row_count(t) != 0))
    {
        return Ok(None);
    }
    let rows = rows_from_model(model, &stored.graph)?;
    let graph = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
    let incidence = graph.inferred_nic_incidence();
    if incidence.attached != 0 || incidence.unattached != members {
        return Ok(None);
    }
    Ok(Some((graph, u64::try_from(members)?)))
}

fn network_class(row: &super::local_graph::VertexRow) -> Option<VClass> {
    match (row.class, row.node) {
        (class, node) if is_compute_nic(class, node, row.pin) => Some(VClass::Endpoint),
        (VClass::Switching, PortNode::Plain) => Some(VClass::Switching),
        _ => None,
    }
}

/// Mark each compute NIC once on its own term to check a global inferred contract.
pub(crate) fn mark_inferred_nics(rows: &mut [TermRows]) {
    for row in rows {
        row.domains
            .retain(|domain| domain.kind != super::connectivity::KIND_ENDPOINT);
        for vertex in &row.vertices {
            if network_class(vertex) == Some(VClass::Endpoint) {
                let pin = vertex.pin.expect("network endpoints have a pin");
                row.domains.push(DomainRow {
                    pin,
                    pin_last: pin,
                    kind: super::connectivity::KIND_ENDPOINT,
                    weight: 1,
                    ..DomainRow::default()
                });
            }
        }
    }
}

pub(super) fn excluded_transit_terms(
    source: &dyn WireSource,
    model: &Model,
    rows: &BTreeMap<i64, &TermRows>,
) -> Result<Option<BTreeSet<i64>>> {
    let mut work = vec![(i64::from(model.root.0), false)];
    let mut seen = BTreeSet::new();
    let mut excluded = BTreeSet::new();
    while let Some((term, enclosed)) = work.pop() {
        if !seen.insert((term, enclosed)) {
            continue;
        }
        let row = rows[&term];
        let key = TermKey(u32::try_from(term)?);
        let base = model.terms[&key].variant_of.unwrap_or(key);
        let kind = source.kind(base)?;
        if enclosed && kind == Some(ComponentKind::Switch) {
            return Ok(None);
        }
        let blocked = enclosed
            || matches!(
                kind,
                Some(ComponentKind::Computer | ComponentKind::GpuPackage)
            )
            || row
                .vertices
                .iter()
                .any(|vertex| vertex.class == VClass::Blocked);
        if blocked {
            excluded.insert(term);
        }
        let blocks_children = blocked || kind == Some(ComponentKind::Switch);
        work.extend(row.cells.iter().map(|&child| (child, blocks_children)));
    }
    Ok(Some(excluded))
}

/// Keep internal links only at sites whose term is outside a transit-blocking device.
fn internal_sites(
    source: &dyn WireSource,
    model: &Model,
    rows: &BTreeMap<i64, &TermRows>,
) -> Result<Option<BTreeMap<i64, BTreeSet<String>>>> {
    use fabric_model::{
        identifier_escape::escape,
        internal_graph::NET_SUFFIX,
        internal_topology::{ComponentKind as InternalKind, InternalTopologyInstance},
        normalized::{Table, REL},
    };
    let Some(excluded) = excluded_transit_terms(source, model, rows)? else {
        return Ok(None);
    };

    let mut sites: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
    for (key, row) in &model.rows {
        let term = i64::from(key.term.0);
        if key.table != Table::TopoInstances || excluded.contains(&term) {
            continue;
        }
        let instance: InternalTopologyInstance = serde_json::from_value(row.clone())?;
        // This proof uses children of the owning term. A nested topology has separate placement
        // and transit ancestry and does not take part in this projection.
        if instance.owner_path != REL.to_string() {
            continue;
        }
        for part in &instance.topology.components {
            // A generic physical component may have authored forwarding without
            // being a switch device. Its stored forwarding edges are usable
            // outside the transit-blocking owners excluded above.
            let forwards = part.kind.may_forward() && part.forwarding.is_some();
            if part.parent_component.is_some()
                || !(part.kind == InternalKind::NetworkAsic || part.is_conductor() || forwards)
            {
                continue;
            }
            let names = sites.entry(term).or_default();
            names.insert(format!("{}{NET_SUFFIX}", part.id));
            names.extend(
                part.ports
                    .iter()
                    .map(|port| format!("{}/{}", part.id, escape(port))),
            );
        }
    }
    Ok(Some(sites))
}

struct Ports<'a> {
    forwarding_faces: BTreeMap<(i64, u32), BTreeSet<u32>>,
    rows: BTreeMap<i64, &'a TermRows>,
}

struct CellSpan {
    first: i64,
    last: i64,
    stride: u64,
    affine: Option<(Aff, u64, u64)>,
}

impl CellSpan {
    fn congruent(first: i64, last: i64, stride: u64) -> Self {
        Self {
            first,
            last,
            stride,
            affine: None,
        }
    }
}

impl Ports<'_> {
    /// Resolve the terminal class across the cell coordinates the run can reach.
    /// Independent coordinate projections still overapproximate correlated paths.
    fn class(
        &self,
        term: i64,
        cells: impl IntoIterator<Item = CellSpan>,
        pins: (i64, i64),
    ) -> Option<VClass> {
        let cells: Vec<_> = cells.into_iter().collect();
        let pins = u32::try_from(pins.0).ok()?..=u32::try_from(pins.1).ok()?;
        self.class_at(term, &cells, &pins, &mut BTreeMap::new())
    }

    fn class_at(
        &self,
        term: i64,
        cells: &[CellSpan],
        pins: &std::ops::RangeInclusive<u32>,
        memo: &mut BTreeMap<(i64, usize), Option<VClass>>,
    ) -> Option<VClass> {
        let key = (term, cells.len());
        if let Some(&done) = memo.get(&key) {
            return done;
        }
        let result = if let Some((span, tail)) = cells.split_first() {
            // Different effective terms may differ only in unrelated faces. A
            // box is uniform when all distinct child terms agree on its suffix.
            let children = self.rows[&term]
                .cells
                .get(usize::try_from(span.first).ok()?..=usize::try_from(span.last).ok()?)?;
            let mut types = BTreeSet::new();
            for (offset, &child) in children
                .iter()
                .enumerate()
                .step_by(usize::try_from(span.stride).ok()?)
            {
                if let Some((affine, n, outer)) = span.affine {
                    let cell = span.first + i64::try_from(offset).ok()?;
                    if !affine.contains_key(n, outer, cell).ok()? {
                        continue;
                    }
                }
                let slot = u32::try_from(span.first + i64::try_from(offset).ok()?).ok()?;
                let face = tail.is_empty()
                    && self
                        .forwarding_faces
                        .get(&(term, slot))
                        .is_some_and(|set| set.range(pins.clone()).count() == pins.clone().count());
                types.insert((child, face));
            }
            let mut classes = types.into_iter().map(|(child, face)| {
                if face {
                    Some(VClass::Passive)
                } else {
                    self.class_at(child, tail, pins, memo)
                }
            });
            let class = classes.next()?;
            classes
                .all(|other| other == class)
                .then_some(class)
                .flatten()
        } else {
            self.pin_class(term, pins)
        };
        memo.insert(key, result);
        result
    }

    fn pin_class(&self, term: i64, pins: &std::ops::RangeInclusive<u32>) -> Option<VClass> {
        let row = self.rows.get(&term)?;
        if pins.clone().count() > row.vertices.len() {
            return None;
        }
        let mut classes = row
            .vertices
            .iter()
            .filter(|v| v.pin.is_some_and(|p| pins.contains(&p)));
        let class = network_class(classes.next()?)?;
        (classes.try_fold(1usize, |n, v| {
            (network_class(v) == Some(class)).then_some(n + 1)
        })? == pins.clone().count())
        .then_some(class)
    }

    fn end(&self, term: i64, end: &RunEnd, n: i64, outer: i64) -> Option<VClass> {
        let dim = [u64::try_from(n).ok()?, u64::try_from(outer).ok()?];
        self.end_slice(term, end, [0, 0], dim).or_else(|| {
            // Independent bounds can include a terminal the run never reaches.
            // Keep one axis intact when refining a box. An index that moves
            // two address columns can eliminate their false combinations.
            let axis = match dim {
                [_, 1] if dim[0] > 1 => 0,
                [1, _] if dim[1] > 1 => 1,
                [inner, outer] if inner > 1 && outer > 1 => [
                    (end.pstep.as_slice(), end.vstep),
                    (end.pouter.as_slice(), end.vouter),
                ]
                .into_iter()
                .enumerate()
                .filter_map(|(axis, (cells, pin))| {
                    let changes = cells
                        .iter()
                        .take(end.path.len())
                        .filter(|&&step| step != 0)
                        .take(2)
                        .count();
                    (changes + usize::from(pin != 0) > 1).then_some(axis)
                })
                .min_by_key(|&axis| dim[axis])?,
                _ => return None,
            };
            self.split_end_axis(term, end, [0, 0], dim, axis)
        })
    }

    fn split_end_axis(
        &self,
        term: i64,
        end: &RunEnd,
        start: [u64; 2],
        dim: [u64; 2],
        axis: usize,
    ) -> Option<VClass> {
        if dim[axis] <= 1 {
            return None;
        }
        let mut left = dim;
        left[axis] /= 2;
        let mut right = dim;
        right[axis] -= left[axis];
        let mut right_start = start;
        right_start[axis] = start[axis].checked_add(left[axis])?;
        let classify = |start, dim| {
            self.end_slice(term, end, start, dim)
                .or_else(|| self.split_end_axis(term, end, start, dim, axis))
        };
        let first = classify(start, left)?;
        (classify(right_start, right)? == first).then_some(first)
    }

    fn end_slice(
        &self,
        term: i64,
        end: &RunEnd,
        start: [u64; 2],
        [inner_count, outer_count]: [u64; 2],
    ) -> Option<VClass> {
        let affine = |base, step, outer| {
            let column = Aff { base, step, outer };
            let base = if start == [0, 0] {
                base
            } else {
                column.at(start[0], start[1]).ok()?
            };
            Some(Aff {
                base,
                step: if inner_count > 1 { step } else { 0 },
                outer: if outer_count > 1 { outer } else { 0 },
            })
        };
        let cells: Option<Vec<_>> = end
            .path
            .iter()
            .enumerate()
            .map(|(k, &base)| {
                let affine = affine(
                    base,
                    end.pstep.get(k).copied().unwrap_or(0),
                    end.pouter.get(k).copied().unwrap_or(0),
                )?;
                let (first, last) = affine.bounds(inner_count, outer_count).ok()??;
                let (inner, outer) = (affine.step.unsigned_abs(), affine.outer.unsigned_abs());
                let mut span = CellSpan::congruent(first, last, gcd(inner, outer).max(1));
                // Distinct nonzero strides can leave gaps in the congruence.
                // Test each local cell against the bounded lattice.
                if inner != 0 && outer != 0 && inner != outer {
                    span.affine = Some((affine, inner_count, outer_count));
                }
                Some(span)
            })
            .collect();
        let pins = affine(end.pin, end.vstep, end.vouter)?
            .bounds(inner_count, outer_count)
            .ok()??;
        self.class(term, cells?, pins)
    }

    fn ranked_end(
        &self,
        term: i64,
        end: &[fabric_model::affine::AffN],
        dim: &[u64],
    ) -> Option<VClass> {
        let (pin, path) = end.split_last()?;
        let cells: Option<Vec<_>> = path
            .iter()
            .map(|column| {
                let (first, last) = column.bounds(dim).ok()??;
                let stride = column
                    .coef
                    .iter()
                    .map(|step| step.unsigned_abs())
                    .fold(0, gcd)
                    .max(1);
                Some(CellSpan::congruent(first, last, stride))
            })
            .collect();
        self.class(term, cells?.into_iter(), pin.bounds(dim).ok()??)
    }

    fn domain_is_nic(&self, term: i64, d: &DomainRow) -> bool {
        self.class(
            term,
            d.first
                .iter()
                .zip(&d.last)
                .map(|(&a, &b)| CellSpan::congruent(i64::from(a), i64::from(b), 1)),
            (i64::from(d.pin), i64::from(d.pin_last)),
        ) == Some(VClass::Endpoint)
    }
}

fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// The endpoint boxes in one declaring term form an exact partition of the
/// ordinary NICs. Physical optical face checking excludes alias endpoints.
pub(super) fn complete_declared_nic_partition(
    placement_counts: &BTreeMap<TermKey, u128>,
    rows: &[TermRows],
) -> bool {
    use super::connectivity::KIND_ENDPOINT;

    let ports = Ports {
        forwarding_faces: BTreeMap::new(),
        rows: rows.iter().map(|row| (row.id, row)).collect(),
    };
    let mut owner = None;
    let mut total = 0u128;
    let mut boxes = Vec::new();
    for row in rows {
        let Ok(term) = u32::try_from(row.id) else {
            return false;
        };
        let copies = placement_counts
            .get(&TermKey(term))
            .copied()
            .unwrap_or_default();
        for domain in row.domains.iter().filter(|d| d.kind == KIND_ENDPOINT) {
            if owner.replace(row.id).is_some_and(|owner| owner != row.id)
                || domain.weight != 1
                || domain.first.len() != domain.last.len()
                || domain.pin > domain.pin_last
                || domain
                    .first
                    .iter()
                    .zip(&domain.last)
                    .any(|(first, last)| first > last)
                || !ports.domain_is_nic(row.id, domain)
            {
                return false;
            }
            let area = domain.first.iter().zip(&domain.last).try_fold(
                u128::from(domain.pin_last - domain.pin) + 1,
                |count, (&first, &last)| count.checked_mul(u128::from(last - first) + 1),
            );
            let Some(next) = area
                .and_then(|area| area.checked_mul(copies))
                .and_then(|area| total.checked_add(area))
            else {
                return false;
            };
            total = next;
            boxes.push(domain);
        }
    }
    let Some(typed) = rows.iter().try_fold(0u128, |total, row| {
        let term = TermKey(u32::try_from(row.id).ok()?);
        let copies = placement_counts.get(&term).copied().unwrap_or_default();
        let nics = row
            .vertices
            .iter()
            .filter(|v| is_compute_nic(v.class, v.node, v.pin))
            .count() as u128;
        total.checked_add(nics.checked_mul(copies)?)
    }) else {
        return false;
    };
    if total == 0 || typed != total {
        return false;
    }

    boxes.sort_unstable_by_key(|domain| domain.pin);
    for (index, domain) in boxes.iter().enumerate() {
        for other in boxes[index + 1..]
            .iter()
            .take_while(|other| other.pin <= domain.pin_last)
        {
            if domain.first.len() == other.first.len()
                && domain
                    .first
                    .iter()
                    .zip(&domain.last)
                    .zip(other.first.iter().zip(&other.last))
                    .all(|((&a, &b), (&c, &d))| a <= d && c <= b)
            {
                return false;
            }
        }
    }
    true
}

/// Prove that a connected-component walk cannot transit a NIC. Count only the
/// network incidences after dropping all physical edges while retaining placement
/// wires. A repeated pin on different placements is counted independently.
pub(super) fn single_attachments(graph: &LocalGraphs) -> bool {
    let mut terminals = graph.terms.clone();
    for (t, graph_term) in terminals.iter_mut().enumerate() {
        graph_term.weights.clear();
        graph_term.weight_runs.clear();
        for (vertex, info) in graph.info[t].iter().enumerate() {
            if info.pin.is_some() && info.node == PortNode::Plain && info.class == VClass::Endpoint
            {
                graph_term.weights.push((vertex as u32, NIC, 0, 1));
            }
        }
        for (a, b, id) in graph_term.edges.drain(..) {
            if graph.is_cable(t, id) || graph.edge_attrs[t].contains_key(&id) {
                graph_term
                    .weights
                    .extend([(a, NETWORK_DEGREE, 0, 1), (b, NETWORK_DEGREE, 0, 1)]);
            }
        }
        for edge in graph_term.ranked_edges.drain(..) {
            graph_term
                .weight_runs
                .extend(edge.weights(NETWORK_DEGREE, 0, 1));
        }
        for e in graph_term.edge_runs.drain(..) {
            if e.unit.is_some() {
                for (base, step, outer) in [
                    (e.a_base, e.a_step, e.a_outer),
                    (e.b_base, e.b_step, e.b_outer),
                ] {
                    graph_term.weight_runs.push(WeightRun {
                        base,
                        step,
                        count: e.count,
                        outer: vec![(e.outer, outer)],
                        kind: NETWORK_DEGREE,
                        domain: 0,
                        each: 1,
                    });
                }
            }
        }
    }
    let result = Engine::default().summarize(&terminals, graph.root, &[]);
    result
        .closed_by_counts
        .keys()
        .filter(|counts| counts.contains_key(&(NIC, 0)))
        .all(|counts| counts.get(&(NETWORK_DEGREE, 0)).copied().unwrap_or(0) <= 1)
}

/// Use closed network links, switch forwarding and typed internal attachments.
/// A successful proof needs no per-placement cable or terminal expansion.
pub(crate) fn connected_nics(
    wiring: &dyn WireSource,
    model: &Model,
    source: &[TermRows],
) -> Result<Option<Summary>> {
    Ok(connected_nic_graph(wiring, model, source)?
        .map(|graph| Engine::default().summarize(&graph.terms, graph.root, &[])))
}

/// The usable fabric projection, with its term boundaries retained for proofs
/// about each placement of a declared domain.
pub(crate) fn connected_nic_graph(
    wiring: &dyn WireSource,
    model: &Model,
    source: &[TermRows],
) -> Result<Option<LocalGraphs>> {
    let mut ports = Ports {
        forwarding_faces: BTreeMap::new(),
        rows: source.iter().map(|row| (row.id, row)).collect(),
    };
    let Some(sites) = internal_sites(wiring, model, &ports.rows)? else {
        return Ok(None);
    };
    // Cables can land on a child face exported by a containing board. A
    // physical part's forwarding permission belongs to this parent slot.
    for row in source {
        let Some(names) = sites.get(&row.id) else {
            continue;
        };
        for (slot, (child, name)) in row.cells.iter().zip(&row.cell_names).enumerate() {
            for vertex in &ports.rows[child].vertices {
                if let (Some(pin), Some(port)) = (vertex.pin, vertex.pin_name.as_ref()) {
                    if names.contains(&format!("{name}/{port}")) {
                        ports
                            .forwarding_faces
                            .entry((row.id, slot.try_into()?))
                            .or_default()
                            .insert(pin);
                    }
                }
            }
        }
    }
    let mut rows = source.to_vec();
    let mut exact = port_families::PortFamilies::default();
    for row in &mut rows {
        let id = row.id;
        row.vertex_aliases.clear();
        row.scoped_forwarding.clear();
        let network_end = |end: &InternalEnd| match end {
            InternalEnd::Terminal(end) => ports.end(id, &run_end(end), 1, 1).is_some(),
            InternalEnd::Vertex(vertex) => row
                .vertices
                .get(*vertex as usize)
                .and_then(|vertex| vertex.pin_name.as_deref())
                .is_some_and(|path| sites.get(&id).is_some_and(|site| site.contains(path))),
        };
        row.internal_edges
            .retain(|edge| network_end(&edge.a) && network_end(&edge.b));
        row.chains.retain(|edge| {
            edge.attrs
                .status
                .as_deref()
                .is_none_or(|status| matches!(status, "active" | "degraded"))
                && ports.end(id, &run_end(&edge.a), 1, 1).is_some()
                && ports.end(id, &run_end(&edge.b), 1, 1).is_some()
        });
        row.ranked_chains.retain(|run| {
            run.ends.iter().all(|end| {
                ports.ranked_end(id, end, &run.dim).is_some()
                    || exact.admits(&ports, id, end, &run.dim)
            })
        });
        row.chain_runs.retain(|run| {
            [&run.a, &run.b].into_iter().all(|end| {
                ports.end(id, end, run.n, run.outer).is_some()
                    || exact.admits_run(&ports, id, end, run.n, run.outer)
            })
        });
        row.domains.retain(|domain| ports.domain_is_nic(id, domain));
        let switch = |idx: u32| {
            row.vertices.get(idx as usize).and_then(network_class) == Some(VClass::Switching)
        };
        row.forwarding.retain(|&(a, b)| switch(a) && switch(b));
        let switch_range = |base, step, outer, n, m| {
            let (first, last) = extent(base, step, outer, n, m);
            first >= 0
                && last < row.vertices.len() as i64
                && (first..=last).all(|v| switch(v as u32))
        };
        row.forwarding_runs.retain(|run| {
            switch_range(
                run.a_base,
                run.a_step,
                run.a_outer,
                run.count as i64,
                run.outer as i64,
            ) && switch_range(
                run.b_base,
                run.b_step,
                run.b_outer,
                run.count as i64,
                run.outer as i64,
            )
        });
    }
    let graph = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
    Ok(single_attachments(&graph).then_some(graph))
}

/// Prove E1 and E2 for the held graph of a direct single-lane cable model.
pub fn saved_direct_port_invariants(stored: &crate::model_store::StoredModel) -> Result<bool> {
    use crate::build::routes::{saved_passive_routes_are_inactive, CableRow, CableTypeRow};
    use fabric_model::{
        normalized::{RowKey, Table},
        PortDef,
    };

    #[derive(serde::Deserialize)]
    struct ComputePorts {
        num_nics: u32,
        ports: Vec<PortDef>,
    }

    let model = &stored.model;
    if model
        .rows
        .keys()
        .any(|key| matches!(key.table, Table::Panels | Table::TopoLogicalLinks))
        || !saved_passive_routes_are_inactive(model)?
    {
        return Ok(false);
    }
    let mut cables = 0u128;
    let mut nics = 0u128;
    let mut cable_cells = BTreeSet::new();
    for (key, row) in &model.rows {
        if key.table != Table::Cables && key.table != Table::Computes {
            continue;
        }
        let Some(&copies) = model.placement_counts.get(&key.term) else {
            return Ok(false);
        };
        if key.table == Table::Computes {
            let compute: ComputePorts = serde_json::from_value(row.clone())?;
            let ports: BTreeSet<_> = compute.ports.iter().map(|port| &port.path).collect();
            if ports.len() != compute.ports.len() || ports.len() != compute.num_nics as usize {
                return Ok(false);
            }
            nics += copies * ports.len() as u128;
            continue;
        }

        let cable: CableRow = serde_json::from_value(row.clone())?;
        let Some(cell) = model.cells_of(key.term).get(cable.cell as usize) else {
            return Ok(false);
        };
        let Some(kind) = model.rows.get(&RowKey {
            term: cell.child,
            table: Table::CableTypes,
            key: String::new(),
        }) else {
            return Ok(false);
        };
        let kind: CableTypeRow = serde_json::from_value(kind.clone())?;
        if kind.harness.is_some()
            || kind.binary_map.is_some()
            || kind.ends.len() != 2
            || kind
                .ends
                .iter()
                .any(|end| end.pins.len() != 1 || end.pins[0] as usize >= kind.terminals.len())
            || kind.ends[0].pins == kind.ends[1].pins
            || kind.lane_map != [0]
            || cable.ends.len() != 2
            || cable
                .ends
                .iter()
                .any(|end| end.len() != 1 || (end[0].terminal.is_none() && end[0].exits.is_empty()))
            || !cable_cells.insert((key.term, cable.cell))
        {
            return Ok(false);
        }
        cables += copies;
    }
    if cables == 0 {
        return Ok(false);
    }
    let rows = super::local_graph::rows_with_logical_incidence(model, &stored.graph)?;
    let graph = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))?;
    let attached = graph.inferred_nic_incidence();
    Ok(attached.attached == nics
        && attached.unattached == 0
        && distinct_cable_ports(&graph) == Some(2 * cables))
}

pub(super) fn distinct_cable_ports(graph: &LocalGraphs) -> Option<u128> {
    let mut terminals = graph.terms.clone();
    for (term, row) in terminals.iter_mut().enumerate() {
        row.weights.clear();
        row.weight_runs.clear();
        row.edges.retain(|&(a, b, id)| {
            if graph.is_alias_edge(term, id) {
                return true;
            }
            if graph.is_cable(term, id) {
                row.weights
                    .extend([(a, NETWORK_DEGREE, 0, 1), (b, NETWORK_DEGREE, 0, 1)]);
            }
            false
        });
        for edge in row.edge_runs.drain(..) {
            if edge.unit.is_some() {
                row.weight_runs
                    .extend(edge.incidence_weights(NETWORK_DEGREE, 0, 1));
            }
        }
        for edge in row.ranked_edges.drain(..) {
            row.weight_runs.extend(edge.weights(NETWORK_DEGREE, 0, 1));
        }
    }
    terminals[graph.root].ports.clear();
    let aliases = Engine::default().summarize(&terminals, graph.root, &[]);
    let mut total = 0;
    for (counts, copies) in aliases.closed_by_counts {
        match counts
            .get(&(NETWORK_DEGREE, 0))
            .copied()
            .unwrap_or_default()
        {
            0 => {}
            1 => total += copies,
            _ => return None,
        }
    }
    Some(total)
}

/// The connected-NIC proof over saved wiring and graph rows. This subgraph can establish
/// reachability but cannot certify disconnection if it excludes a path.
pub fn connected_saved_nics(model: &Model, rows: &[TermRows]) -> Result<Option<Summary>> {
    let wiring = crate::build::routes::ModelSource::new(model, model);
    connected_nics(&wiring, model, rows)
}

/// The same packet graph, for a query that must use each actual owner context.
pub fn connected_saved_nic_graph(model: &Model, rows: &[TermRows]) -> Result<Option<LocalGraphs>> {
    let wiring = crate::build::routes::ModelSource::new(model, model);
    connected_nic_graph(&wiring, model, rows)
}

/// The positive fabric-only proof when every compute NIC belongs to the inferred scope.
pub fn connected_inferred_saved_nics(
    model: &Model,
    mut rows: Vec<TermRows>,
) -> Result<Option<Summary>> {
    mark_inferred_nics(&mut rows);
    connected_saved_nics(model, &rows)
}

#[cfg(test)]
mod tests {
    use super::super::local_graph::{ChainRow, EdgeAttrs, End, InternalEdge, Relation, VertexRow};
    use super::*;

    #[test]
    fn a_correlated_affine_line_checks_its_actual_cells_and_pins() {
        let endpoint = |id, pin| TermRows {
            id,
            vertices: vec![VertexRow {
                class: VClass::Endpoint,
                node: PortNode::Plain,
                pin: Some(pin),
                ..VertexRow::default()
            }],
            ..TermRows::default()
        };
        let rows = [
            TermRows {
                id: 0,
                cells: vec![1, 2],
                ..TermRows::default()
            },
            endpoint(1, 3),
            endpoint(2, 0),
        ];
        let ports = Ports {
            forwarding_faces: BTreeMap::new(),
            rows: rows.iter().map(|row| (row.id, row)).collect(),
        };
        let inner = RunEnd {
            path: vec![0],
            pstep: vec![1],
            pin: 3,
            vstep: -3,
            ..RunEnd::default()
        };
        assert_eq!(ports.end_slice(0, &inner, [0, 0], [2, 1]), None);
        assert_eq!(ports.end(0, &inner, 2, 1), Some(VClass::Endpoint));
        let outer = RunEnd {
            pstep: Vec::new(),
            pouter: vec![1],
            vstep: 0,
            vouter: -3,
            ..inner.clone()
        };
        assert_eq!(ports.end(0, &outer, 1, 2), Some(VClass::Endpoint));

        let wrong = RunEnd { vstep: -2, ..inner };
        assert_eq!(ports.end(0, &wrong, 2, 1), None);
    }

    #[test]
    fn a_correlated_incidence_keeps_the_short_final_rack_on_its_affine_axis() {
        let mut racks = vec![1; 10];
        racks.push(2);
        let rows = [
            TermRows {
                id: 0,
                cells: racks,
                ..Default::default()
            },
            TermRows {
                id: 1,
                cells: vec![3; 8],
                ..Default::default()
            },
            TermRows {
                id: 2,
                cells: vec![3; 3],
                ..Default::default()
            },
            TermRows {
                id: 3,
                vertices: vec![VertexRow {
                    pin: Some(1),
                    class: VClass::Endpoint,
                    ..Default::default()
                }],
                ..Default::default()
            },
        ];
        let ports = Ports {
            forwarding_faces: BTreeMap::new(),
            rows: rows.iter().map(|row| (row.id, row)).collect(),
        };
        let end = RunEnd {
            path: vec![0, 4],
            pstep: vec![1, -4],
            pouter: vec![1, 0],
            pin: 1,
            ..Default::default()
        };
        assert_eq!(ports.end_slice(0, &end, [0, 0], [2, 10]), None);
        assert_eq!(ports.end(0, &end, 2, 10), Some(VClass::Endpoint));

        // The second strip now names node 3 of the three-node rack.
        let absent = RunEnd {
            pstep: vec![1, -1],
            ..end
        };
        assert_eq!(ports.end(0, &absent, 2, 10), None);
    }

    #[test]
    fn duplicate_nic_boxes_do_not_count_as_complete_coverage() {
        use super::super::connectivity::KIND_ENDPOINT;

        let root = TermKey(0);
        let copies = BTreeMap::from([(root, 1)]);
        let mut row = TermRows {
            vertices: (0..2)
                .map(|pin| VertexRow {
                    idx: pin,
                    pin: Some(pin),
                    class: VClass::Endpoint,
                    ..Default::default()
                })
                .collect(),
            domains: (0..2)
                .map(|pin| DomainRow {
                    kind: KIND_ENDPOINT,
                    domain: pin,
                    pin,
                    pin_last: pin,
                    weight: 1,
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        assert!(complete_declared_nic_partition(
            &copies,
            std::slice::from_ref(&row)
        ));
        row.domains[1].pin = 0;
        row.domains[1].pin_last = 0;
        assert!(!complete_declared_nic_partition(&copies, &[row]));
    }

    #[test]
    fn different_terminal_end_variants_can_share_one_nic_member_box() {
        let root = TermRows {
            id: 0,
            cells: vec![1, 2],
            ..Default::default()
        };
        let left = TermRows {
            id: 1,
            vertices: vec![VertexRow {
                pin: Some(0),
                class: VClass::Endpoint,
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut right = TermRows {
            id: 2,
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
        let class = |right: &TermRows| {
            let states = Ports {
                forwarding_faces: BTreeMap::new(),
                rows: BTreeMap::from([(0, &root), (1, &left), (2, right)]),
            };
            states.class(0, [CellSpan::congruent(0, 1, 1)], (0, 0))
        };
        assert_eq!(class(&right), Some(VClass::Endpoint));
        right.vertices[0].class = VClass::Switching;
        assert_eq!(class(&right), None);
    }

    #[test]
    fn two_axis_cable_ends_classify_only_cells_they_reach() {
        let mut root = TermRows {
            id: 0,
            cells: vec![2; 13],
            ..Default::default()
        };
        for cell in [0, 2, 5, 7, 10, 12] {
            root.cells[cell] = 1;
        }
        let nic = TermRows {
            id: 1,
            vertices: vec![VertexRow {
                pin: Some(0),
                class: VClass::Endpoint,
                ..Default::default()
            }],
            ..Default::default()
        };
        let other = TermRows {
            id: 2,
            ..Default::default()
        };
        let end = RunEnd {
            path: vec![0],
            pstep: vec![2],
            pouter: vec![5],
            ..Default::default()
        };
        let classify = |root: &TermRows| {
            Ports {
                forwarding_faces: BTreeMap::new(),
                rows: BTreeMap::from([(0, root), (1, &nic), (2, &other)]),
            }
            .end(0, &end, 2, 3)
        };
        assert_eq!(classify(&root), Some(VClass::Endpoint));
        root.cells[7] = 2;
        assert_eq!(classify(&root), None);
    }

    #[test]
    fn nic_attachments_in_distinct_terms_still_prevent_nic_transit() {
        let endpoint = |path, pin| End { path, pin };
        let mut root = TermRows {
            id: 0,
            cells: vec![1],
            vertices: vec![VertexRow {
                pin: Some(0),
                class: VClass::Switching,
                ..Default::default()
            }],
            chains: vec![ChainRow {
                a: endpoint(vec![], 0),
                b: endpoint(vec![0], 0),
                ..Default::default()
            }],
            ..Default::default()
        };
        let child = TermRows {
            id: 1,
            vertices: vec![
                VertexRow {
                    pin: Some(0),
                    class: VClass::Endpoint,
                    ..Default::default()
                },
                VertexRow {
                    idx: 1,
                    pin: Some(1),
                    class: VClass::Switching,
                    ..Default::default()
                },
            ],
            chains: vec![ChainRow {
                a: endpoint(vec![], 0),
                b: endpoint(vec![], 1),
                ..Default::default()
            }],
            ..Default::default()
        };
        let both = LocalGraphs::from_rows(&[root.clone(), child.clone()], 0).unwrap();
        assert!(!single_attachments(&both));
        let mut internal = child;
        internal.chains.clear();
        internal.internal_edges.push(InternalEdge {
            a: InternalEnd::Vertex(0),
            b: InternalEnd::Vertex(1),
            attrs: EdgeAttrs {
                relation: Some(Relation::InternalLink),
                ..EdgeAttrs::default()
            },
        });
        let mixed = LocalGraphs::from_rows(&[root.clone(), internal.clone()], 0).unwrap();
        assert!(!single_attachments(&mixed));
        root.chains.clear();
        let one = LocalGraphs::from_rows(&[root, internal], 0).unwrap();
        assert!(single_attachments(&one));
    }
}
