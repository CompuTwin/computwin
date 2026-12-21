//! Diameter certificates for saved domain member ranges. Along each axis,
//! the source-containing placement keeps its own distance mark.
use anyhow::Result;
use fabric_engine::build::domains::{domain_instance_reference, member_order, DomainSummary};
use fabric_engine::model_store::StoredModel;
use fabric_engine::term_graph::{
    connectivity::{Summary, TermId, KIND_ENDPOINT},
    local_graph::{stored_domain_rows, DomainRow, LocalGraphs, Path, PhysicalKind, TermRows},
    physical_hops::{BoundaryDistanceField, CommonSwitchCover, Distances, Terminal},
};
use std::collections::BTreeMap;
use std::ops::Range;

mod projection;
mod valley;
use projection::Projection;
pub(super) use valley::{isolated_peak_components, valley_diameters, ValleyDomainDiameter};

struct Members {
    placement: usize,
    cells: Range<u64>,
    target: Terminal,
    nested: Vec<MemberAxis>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct MemberAxis {
    placement: usize,
    start: u64,
    end: u64,
}

/// Reject rows that cannot identify a single terminal pin and a box of cell
/// addresses before adapting and composing the whole graph.
pub(super) fn unsupported_member_boxes(
    stored: &StoredModel,
    classes: &[DomainSummary],
) -> Result<bool> {
    let active: std::collections::BTreeSet<_> = classes
        .iter()
        .filter(|class| class.members > 1)
        .map(|class| (i64::from(class.term.0), class.class))
        .collect();
    for row in stored_domain_rows(&stored.graph) {
        let (term, row) = row?;
        if active.contains(&(term, row.domain as usize)) && !Members::supports_row(&row) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Root listed diagnostics can use the affine distance certificates when
/// their ordered declarations name exactly the packet terminals of the boxes.
pub(super) fn proves_root_packet_domains(
    stored: &StoredModel,
    graph: &LocalGraphs,
    rows: &[TermRows],
    classes: &[DomainSummary],
) -> Result<bool> {
    use fabric_engine::term_graph::local_graph::{
        separated_saved_packet_incidence, PortNode, VClass,
    };
    use fabric_model::normalized::Table;

    let root = stored.model.root;
    if classes
        .iter()
        .any(|class| class.term != root || class.count != 1 || class.members < 2)
        || rows
            .iter()
            .any(|row| row.id != i64::from(root.0) && !row.domains.is_empty())
        || !separated_saved_packet_incidence(stored, graph)?
    {
        return Ok(false);
    }
    let distances = Distances::new(graph);
    let Some(plans) = domain_plans(stored, graph, rows, classes, &distances, true)? else {
        return Ok(false);
    };
    let listed: BTreeMap<_, _> = stored
        .model
        .rows
        .iter()
        .filter(|(key, _)| {
            key.term == root && key.table == Table::DomainDecls && key.key.starts_with("listed:")
        })
        .filter_map(|(_, row)| Some((row["key"].as_str()?, row["members"].as_array()?)))
        .collect();
    for (class, (scope, _, boxes, first_name, _)) in classes.iter().zip(plans) {
        let Some(names) = listed.get(class.first_key.as_str()) else {
            return Ok(false);
        };
        if !scope.is_empty() || names.len() as u128 != class.members {
            return Ok(false);
        }
        let mut previous: Option<String> = None;
        for name in *names {
            let Some((path, _, vertex)) =
                name.as_str().and_then(|name| graph.resolve_terminal(name))
            else {
                return Ok(false);
            };
            let Some(terminal) = distances.owned(Terminal { path, vertex }) else {
                return Ok(false);
            };
            let at = distances.term_at(&terminal.path);
            let info = &graph.info[at][terminal.vertex as usize];
            let Some(canonical) = distances.name(&terminal) else {
                return Ok(false);
            };
            if info.physical_kind != PhysicalKind::Port
                || info.node != PortNode::Plain
                || info.class != VClass::Endpoint
                || previous.as_ref().map_or(canonical != first_name, |before| {
                    !member_order(before, &canonical).is_lt()
                })
                || !boxes.iter().any(|family| family.contains(&terminal))
            {
                return Ok(false);
            }
            previous = Some(canonical);
        }
    }
    Ok(true)
}

impl Members {
    fn contains(&self, terminal: &Terminal) -> bool {
        terminal.vertex == self.target.vertex
            && terminal.path.len() == self.nested.len() + 1
            && self.shared_depth(&terminal.path) == terminal.path.len()
    }

    fn first_axis(&self) -> MemberAxis {
        MemberAxis {
            placement: self.placement,
            start: self.cells.start,
            end: self.cells.end,
        }
    }

    fn touches_path(&self, path: &[(usize, u64)]) -> bool {
        self.shared_depth(path) == path.len().min(1 + self.nested.len())
    }

    fn shared_depth(&self, path: &[(usize, u64)]) -> usize {
        std::iter::once(self.first_axis())
            .chain(self.nested.iter().copied())
            .zip(path)
            .take_while(|(axis, &(placement, cell))| {
                axis.placement == placement && (axis.start..axis.end).contains(&cell)
            })
            .count()
    }

    fn supports_row(row: &DomainRow) -> bool {
        row.kind == KIND_ENDPOINT
            && row.weight == 1
            && row.pin == row.pin_last
            && !row.first.is_empty()
            && row.first.len() == row.last.len()
            && row.first.iter().zip(&row.last).all(|(a, b)| a <= b)
    }

    fn terminal(&self, scope: &[(usize, u64)], cell: u64) -> Terminal {
        let mut path = scope.to_vec();
        path.push((self.placement, cell));
        path.extend_from_slice(&self.target.path);
        Terminal {
            path,
            vertex: self.target.vertex,
        }
    }

    fn from_row(
        graph: &LocalGraphs,
        parent: TermId,
        row: &DomainRow,
        orders: &mut BTreeMap<TermId, MemberOrder>,
    ) -> Option<Self> {
        if !Self::supports_row(row) {
            return None;
        }
        let mut owner = parent;
        let mut axes = Vec::with_capacity(row.first.len());
        for (&first, &last) in row.first.iter().zip(&row.last) {
            let (placement, start) = *graph.cell_at[owner].get(first as usize)?;
            let (_, end) = *graph.cell_at[owner].get(last as usize)?;
            let order = orders
                .entry(owner)
                .or_insert_with(|| MemberOrder::new(graph, owner));
            if order.breaks.get(first as usize)? != order.breaks.get(last as usize)? {
                return None;
            }
            axes.push(MemberAxis {
                placement,
                start,
                end: end.checked_add(1)?,
            });
            owner = graph.terms[owner].children.get(placement)?.term;
        }
        let vertex = graph.info[owner][..graph.own_vertices[owner] as usize]
            .iter()
            .position(|info| info.pin == Some(row.pin))?
            .try_into()
            .ok()?;
        let (first, nested) = axes.split_first()?;
        Some(Self {
            placement: first.placement,
            cells: first.start..first.end,
            target: Terminal {
                path: nested
                    .iter()
                    .map(|axis| (axis.placement, axis.start))
                    .collect(),
                vertex,
            },
            nested: nested.to_vec(),
        })
    }

    fn count(&self) -> Option<u128> {
        self.nested.iter().try_fold(
            u128::from(self.cells.end - self.cells.start),
            |count, axis| count.checked_mul(u128::from(axis.end - axis.start)),
        )
    }

    fn overlaps(&self, other: &Self) -> bool {
        self.placement == other.placement
            && self.cells.start < other.cells.end
            && other.cells.start < self.cells.end
            && self.target.vertex == other.target.vertex
            && self.nested.len() == other.nested.len()
            && self
                .nested
                .iter()
                .zip(&other.nested)
                .all(|(a, b)| a.placement == b.placement && a.start < b.end && b.start < a.end)
    }
}

/// Index local cell metadata once, without walking a domain range. Between
/// breaks, positions advance by one in the same placement and member order.
struct MemberOrder {
    breaks: Vec<usize>,
}

impl MemberOrder {
    fn new(graph: &LocalGraphs, term: TermId) -> Self {
        let mut breaks = vec![0; graph.cell_at[term].len()];
        for cell in 1..breaks.len() {
            let (previous, offset) = graph.cell_at[term][cell - 1];
            let ordered = graph.cell_at[term][cell] == (previous, offset + 1)
                && member_order(
                    &graph.cell_names[term][cell - 1],
                    &graph.cell_names[term][cell],
                )
                .is_lt();
            breaks[cell] = breaks[cell - 1] + usize::from(!ordered);
        }
        Self { breaks }
    }
}

#[cfg(test)]
pub(super) fn anchor_distances(
    graph: &LocalGraphs,
    source: &Terminal,
    targets: &[Terminal],
) -> Result<Vec<Option<u32>>> {
    let mut projection = Projection::<BoundaryDistanceField>::new(graph);
    let fields = projection
        .distances
        .boundary_distance_fields(source, &source.path)?;
    targets
        .iter()
        .map(|target| projection.sample(graph.root, target, source, &fields))
        .collect()
}

fn route_center(
    graph: &LocalGraphs,
    distance: u32,
    source: &Terminal,
    target: &Terminal,
    distances: &Distances<'_>,
) -> Option<Terminal> {
    use crate::term_trace::{nearby_endpoint_route, PortAddr};
    let address = |point: &Terminal| PortAddr {
        term: distances.term_at(&point.path),
        path: point.path.clone(),
        vertex: point.vertex,
    };
    let route = nearby_endpoint_route(
        graph,
        &address(source),
        &address(target),
        distance.div_ceil(2) as usize,
    )?;
    if route.len() != distance as usize {
        return None;
    }
    let name = &route.get((distance / 2).checked_sub(1)? as usize)?.to;
    if let Some((path, _, vertex)) = graph.resolve_terminal(name) {
        return distances.owned(Terminal { path, vertex });
    }
    let scope = graph.resolve_scope(name.strip_suffix("#crossbar")?).ok()?;
    let vertex = graph.info[scope.term][..graph.own_vertices[scope.term] as usize]
        .iter()
        .position(|info| info.physical_kind == PhysicalKind::Crossbar)?;
    Some(Terminal {
        path: scope.path,
        vertex: vertex.try_into().ok()?,
    })
}

pub(super) struct DomainDiameter {
    pub hops: u32,
    pub from: String,
    pub to: String,
}

impl DomainDiameter {
    pub fn report(self) -> (String, Option<String>) {
        (
            format!("{} graph-edge hops", self.hops),
            Some(format!("between {} and {}", self.from, self.to)),
        )
    }
}

type DomainPlan = (Path, TermId, Vec<Members>, String, Terminal);

/// A marked placement needs its interior field only while member boxes
/// follow it. Beyond their first differing child they inherit boundary labels.
fn marked_prefix<'a>(
    scope: &'a [(usize, u64)],
    center: &'a Terminal,
    members: &[Members],
) -> &'a [(usize, u64)] {
    let Some(tail) = center.path.strip_prefix(scope) else {
        return scope;
    };
    let depth = members
        .iter()
        .map(|family| family.shared_depth(tail))
        .max()
        .unwrap_or(0);
    &center.path[..scope.len() + depth]
}

fn disjoint_domain_parts(partitions: &Summary) -> bool {
    // Each partition must carry only one active domain, making nearest
    // of several marks exact for each domain's own source.
    !partitions.closed_by_counts.keys().any(|counts| {
        counts
            .keys()
            .filter(|(kind, _)| *kind == KIND_ENDPOINT)
            .take(2)
            .count()
            > 1
    })
}

fn domain_plans(
    stored: &StoredModel,
    graph: &LocalGraphs,
    rows: &[TermRows],
    classes: &[DomainSummary],
    distances: &Distances<'_>,
    nested_axes: bool,
) -> Result<Option<Vec<DomainPlan>>> {
    let mut plans = Vec::new();
    let mut orders = BTreeMap::new();
    for class in classes.iter().filter(|class| class.members > 1) {
        let reference = domain_instance_reference(&stored.model, &stored.model, class.class, 0)?;
        let Ok(place) = graph.resolve_scope(&reference.address) else {
            return Ok(None);
        };
        if graph.ids.get(&i64::from(class.term.0)) != Some(&place.term) {
            return Ok(None);
        }
        let mut members = Vec::new();
        for row in rows
            .iter()
            .filter(|row| row.id == i64::from(class.term.0))
            .flat_map(|row| &row.domains)
            .filter(|row| row.domain as usize == class.class)
        {
            let Some(family) = Members::from_row(graph, place.term, row, &mut orders) else {
                return Ok(None);
            };
            if !nested_axes && family.nested.iter().any(|axis| axis.end - axis.start != 1) {
                return Ok(None);
            }
            members.push(family);
        }
        members.sort_by_key(|family| (family.placement, family.cells.start));
        if members.iter().enumerate().any(|(index, family)| {
            members[index + 1..]
                .iter()
                .take_while(|other| {
                    other.placement == family.placement && other.cells.start < family.cells.end
                })
                .any(|other| family.overlaps(other))
        }) {
            return Ok(None);
        }
        if members
            .iter()
            .try_fold(0u128, |count, family| count.checked_add(family.count()?))
            != Some(class.members)
        {
            return Ok(None);
        }
        let Some((first_name, first)) = members
            .iter()
            .filter_map(|family| {
                let terminal = family.terminal(&place.path, family.cells.start);
                distances.name(&terminal).map(|name| (name, terminal))
            })
            .min_by(|(a, _), (b, _)| member_order(a, b))
        else {
            return Ok(None);
        };
        plans.push((place.path, place.term, members, first_name, first));
    }
    Ok(Some(plans))
}

/// Compose a separate boundary field for each distinct pivot placement.
/// Preserve declaration order because it breaks ties between domain witnesses.
fn separate_pivots<T>(
    classes: &[DomainSummary],
    plans: &[DomainPlan],
    mut evaluate: impl FnMut(&[DomainSummary]) -> Result<Option<Vec<T>>>,
) -> Result<Option<Vec<T>>> {
    let active: Vec<_> = classes.iter().filter(|class| class.members > 1).collect();
    anyhow::ensure!(active.len() == plans.len(), "one plan per active domain");
    let mut results = Vec::with_capacity(active.len());
    let mut first = 0;
    while first < plans.len() {
        let (scope, term, _, _, anchor) = &plans[first];
        let count = plans[first..]
            .iter()
            .take_while(|(at, id, _, _, pivot)| {
                at == scope && id == term && pivot.path == anchor.path
            })
            .count();
        let batch: Vec<_> = active[first..first + count]
            .iter()
            .map(|class| (**class).clone())
            .collect();
        let Some(outcomes) = evaluate(&batch)? else {
            return Ok(None);
        };
        results.extend(outcomes);
        first += count;
    }
    Ok(Some(results))
}

/// Certify every active declaring class. The measured first pivot is the
/// first farthest pair in flat member order; a radius certificate proves
/// its distance is the diameter independently of shortest-path tie choices.
pub(super) fn diameters(
    stored: &StoredModel,
    graph: &LocalGraphs,
    rows: &[TermRows],
    classes: &[DomainSummary],
    partitions: &Summary,
) -> Result<Option<Vec<DomainDiameter>>> {
    physical_pivot_diameters(stored, graph, rows, classes, partitions, None)
}

fn physical_pivot_diameters(
    stored: &StoredModel,
    graph: &LocalGraphs,
    rows: &[TermRows],
    classes: &[DomainSummary],
    partitions: &Summary,
    valley_cover: Option<&CommonSwitchCover>,
) -> Result<Option<Vec<DomainDiameter>>> {
    let mut projection = Projection::<BoundaryDistanceField>::new(graph);
    if !disjoint_domain_parts(partitions) {
        return Ok(None);
    }
    let Some(plans) = domain_plans(stored, graph, rows, classes, &projection.distances, true)?
    else {
        return Ok(None);
    };
    let Some((scope, parent, _, _, first)) = plans.first() else {
        return Ok(None);
    };
    if plans.iter().any(|(path, term, _, _, pivot)| {
        path != scope || term != parent || pivot.path != first.path
    }) {
        return separate_pivots(classes, &plans, |batch| {
            physical_pivot_diameters(stored, graph, rows, batch, partitions, valley_cover)
        });
    }
    let pivots: Vec<_> = plans
        .iter()
        .map(|(_, _, _, _, pivot)| pivot.clone())
        .collect();
    fabric_model::stage_timing::mark("analyze_pivot_fields");
    let fields = projection
        .distances
        .boundary_distance_fields_from(&pivots, &first.path)?;
    let labeled = projection.child_spans(
        *parent,
        &fields[scope.len()],
        plans.iter().flat_map(|(_, _, members, _, _)| members),
    )?;
    fabric_model::stage_timing::mark("analyze_pivot_extrema");
    let mut measured = Vec::new();
    for (_, _, members, first_name, source) in &plans {
        let Some((diameter, far_name, far)) = projection
            .extrema(source, scope, *parent, members, &fields, &labeled)?
            .and_then(projection::Extrema::connected_farthest)
        else {
            return Ok(None);
        };
        if measured.is_empty() {
            fabric_model::stage_timing::mark("analyze_first_pivot_extrema_complete");
        }
        measured.push((
            DomainDiameter {
                hops: diameter,
                from: first_name.clone(),
                to: far_name,
            },
            far,
        ));
    }
    if let Some(cover) = valley_cover {
        if !valley_witnesses_match(stored, graph, classes, &measured, cover)? {
            return Ok(None);
        }
        fabric_model::stage_timing::mark("analyze_valley_common_switch_witnesses");
        return Ok(Some(
            measured.into_iter().map(|(diameter, _)| diameter).collect(),
        ));
    }
    if let Some(cap) = measured.iter().map(|(value, _)| value.hops).min() {
        if fabric_engine::term_graph::physical_hops::switch_backbone_hop_bound(
            &stored.model,
            rows,
            partitions,
            cap,
        )? || fabric_engine::term_graph::physical_hops::repeated_group_hop_bound(
            &stored.model,
            rows,
            cap,
        )? {
            fabric_model::stage_timing::mark("analyze_switch_backbone_bound");
            return Ok(Some(
                measured.into_iter().map(|(diameter, _)| diameter).collect(),
            ));
        }
    }
    fabric_model::stage_timing::mark("analyze_pivot_midpoints");
    let mut centers = Vec::with_capacity(plans.len());
    for ((diameter, far), (_, _, _, _, source)) in measured.iter().zip(&plans) {
        let Some(center) = field_midpoint(
            &mut projection,
            graph.root,
            &fields,
            source,
            far,
            diameter.hops,
        )?
        else {
            break;
        };
        if centers.is_empty() {
            fabric_model::stage_timing::mark("analyze_first_pivot_midpoint_complete");
        }
        centers.push(center);
    }
    if !certify_centers(&mut projection, scope, *parent, &plans, &measured, &centers)? {
        // The first pivot keeps its ordered witness when its eccentricity is
        // the exact diameter. Certify it on the checked switch graph before
        // searching for another midpoint in the placement hierarchy.
        if let Some(domains) = fabric_engine::term_graph::physical_hops::switch_domain_routes(
            &stored.model,
            rows,
            classes,
            fabric_analysis::RoutingPolicy::Any,
        )? {
            if domains.len() == measured.len()
                && domains.iter().zip(&measured).all(|(domain, (d, _))| {
                    domain
                        .witness
                        .as_ref()
                        .is_some_and(|(a, b, h)| *h == Some(d.hops) && a == &d.from && b == &d.to)
                })
            {
                fabric_model::stage_timing::mark("analyze_switch_domain_routes");
                return Ok(Some(measured.into_iter().map(|(d, _)| d).collect()));
            }
        }
        // Different shortest paths can have different midpoints. Preserve
        // the trace reader's original candidate if the first radius is too large.
        fabric_model::stage_timing::mark("analyze_trace_centers");
        let Some(trace_centers) = measured
            .iter()
            .zip(&plans)
            .map(|((diameter, far), (_, _, _, _, source))| {
                route_center(graph, diameter.hops, source, far, &projection.distances)
            })
            .collect::<Option<Vec<_>>>()
        else {
            return Ok(None);
        };
        if trace_centers == centers
            || !certify_centers(
                &mut projection,
                scope,
                *parent,
                &plans,
                &measured,
                &trace_centers,
            )?
        {
            return Ok(None);
        }
    }
    Ok(Some(
        measured.into_iter().map(|(diameter, _)| diameter).collect(),
    ))
}

/// An unrestricted distance that attains the legal route upper bound
/// proves the same policy distance. GraphIR selects the first such pair.
/// Every earlier terminal must therefore have a strictly shorter legal
/// route. Its two-hop attachment to the pivot's switch suffices.
fn valley_witnesses_match(
    stored: &StoredModel,
    graph: &LocalGraphs,
    classes: &[DomainSummary],
    measured: &[(DomainDiameter, Terminal)],
    cover: &CommonSwitchCover,
) -> Result<bool> {
    let limit = cover.local_fanout().saturating_add(1);
    for (class, (diameter, _)) in classes
        .iter()
        .filter(|class| class.members > 1)
        .zip(measured)
    {
        if diameter.hops != CommonSwitchCover::MAX_HOPS {
            return Ok(false);
        }
        let prefix = fabric_engine::build::domains::domain_member_prefix(
            &stored.model,
            class.class,
            0,
            limit,
        )?;
        if prefix.first() != Some(&diameter.from) {
            return Ok(false);
        }
        let Some(index) = prefix.iter().position(|name| name == &diameter.to) else {
            return Ok(false);
        };
        let Some(anchor) = cover.attachment(graph, &diameter.from) else {
            return Ok(false);
        };
        if prefix[..index]
            .iter()
            .skip(1)
            .any(|name| cover.attachment(graph, name).as_ref() != Some(&anchor))
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn certify_centers(
    projection: &mut Projection<'_, BoundaryDistanceField>,
    scope: &[(usize, u64)],
    parent: TermId,
    plans: &[DomainPlan],
    measured: &[(DomainDiameter, Terminal)],
    centers: &[Terminal],
) -> Result<bool> {
    if centers.len() != plans.len() {
        return Ok(false);
    }
    fabric_model::stage_timing::mark("analyze_center_fields");
    let fields = projection
        .distances
        .boundary_distance_fields_from(centers, scope)?;
    let labeled = projection.child_spans(
        parent,
        &fields[scope.len()],
        plans.iter().flat_map(|(_, _, members, _, _)| members),
    )?;
    fabric_model::stage_timing::mark("analyze_center_extrema");
    let mut by_prefix = BTreeMap::new();
    for (index, (center, (_, _, members, _, _))) in centers.iter().zip(plans).enumerate() {
        by_prefix
            .entry(marked_prefix(scope, center, members))
            .or_insert_with(Vec::new)
            .push(index);
    }
    for (path, domains) in by_prefix {
        if fabric_model::stage_timing::enabled() {
            fabric_model::stage_timing::mark(&format!(
                "analyze_center_prefix_depth_{}_domains_{}",
                path.len() - scope.len(),
                domains.len()
            ));
        }
        let marked_fields;
        let fields = if path.len() > scope.len() {
            marked_fields = projection
                .distances
                .boundary_distance_fields_from(centers, path)?;
            &marked_fields
        } else {
            &fields
        };
        for index in domains {
            let Some((radius, _, _)) = projection
                .extrema(
                    &centers[index],
                    scope,
                    parent,
                    &plans[index].2,
                    fields,
                    &labeled,
                )?
                .and_then(projection::Extrema::connected_farthest)
            else {
                return Ok(false);
            };
            if fabric_model::stage_timing::enabled() {
                fabric_model::stage_timing::mark(&format!(
                    "analyze_domain_{index}_radius_{radius}_diameter_{}",
                    measured[index].0.hops
                ));
            }
            if radius.saturating_mul(2) > measured[index].0.hops {
                return Ok(false);
            }
        }
    }
    fabric_model::stage_timing::mark("analyze_certified_centers");
    Ok(true)
}

/// Each marked source lives in a separate component. Following decreasing
/// labels from its far endpoint therefore stays on a shortest path to that
/// source. Only its midpoint is needed for the independent radius proof.
fn field_midpoint(
    projection: &mut Projection<'_, BoundaryDistanceField>,
    root: TermId,
    fields: &[BoundaryDistanceField],
    source: &Terminal,
    far: &Terminal,
    distance: u32,
) -> Result<Option<Terminal>> {
    let mut at = far.clone();
    for level in (distance / 2..distance).rev() {
        let mut next = None;
        for hop in projection.distances.neighbors(&at) {
            if projection.sample(root, &hop.terminal, source, fields)? == Some(level) {
                next = Some(hop.terminal);
                break;
            }
        }
        let Some(previous) = next else {
            return Ok(None);
        };
        at = previous;
    }
    Ok(Some(at))
}
