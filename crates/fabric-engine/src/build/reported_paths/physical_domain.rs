//! Latency figures and ordering for a domain whose members are not pendant
//! groups of the hub skeleton.
use super::{owner_of, with_reporter_objectives, Reporter};
#[path = "regions.rs"]
mod regions;
use crate::{
    build::{
        constraints::Whole,
        domains::{BoundContext, ClaimSet, DomainSet, Domains, Members},
        flat_order::{EdgeKey, FlatEdgeKey, InternalOrder, Seq, VertexKey},
        hop_bound,
        internal::{DomainGroup, LocalPin},
        latency_fold::{FoldDomain, Way},
        placement_runs::CellRun,
        BuildCx, LocalCell,
    },
    term_graph::{
        connectivity::{Engine, KIND_ENDPOINT, KIND_VERTEX},
        folds::{folded_model, physical_graph, physical_rows_with_route_units},
        local_graph::{rows_with_logical_cut_names, LocalGraphs, Path, Relation},
        physical_cuts::restore_route_units,
        physical_hops::{Distances, Terminal},
    },
    verilog_hops::Bound,
    verilog_latency::{
        paths::{Ancestors, Mini, Wire, WireKind},
        Figure, Gap,
    },
};
use anyhow::{ensure, Context, Result};
use fabric_model::{
    latency::LatencyDomain,
    normalized::{Model, Table, TermKey},
};
use regions::RegionIndex;
use std::{
    cell::OnceCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};

#[derive(Debug)]
struct SharedCableUnit;

impl std::fmt::Display for SharedCableUnit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the physical cable unit groups several ordered routes")
    }
}

impl std::error::Error for SharedCableUnit {}

#[derive(Default)]
pub(crate) struct PhysicalAssessment {
    pub reports: BTreeMap<usize, LatencyDomain>,
    /// A type-only certificate cannot stand for these effective layouts.
    pub required: BTreeSet<usize>,
}

/// Find the domain classes connected to a changed switch owner. A changed
/// route or forwarding edge must touch one of the marked variants or its
/// base. The closed component census proves absence without visiting placed
/// routes. Treat an incomplete census as unable to exclude any bound.
fn affected_classes(
    cx: &BuildCx<'_>,
    graph: &LocalGraphs,
    owners: &BTreeSet<TermKey>,
) -> Result<Option<BTreeSet<usize>>> {
    let domains = cx.get::<Domains>(Whole)?;
    let mut terms = graph.terms.clone();
    for term in &mut terms {
        term.weights
            .retain(|&(_, kind, _, _)| kind == KIND_ENDPOINT);
        term.weight_runs.retain(|run| run.kind == KIND_ENDPOINT);
    }
    for &owner in owners {
        let Some(&local) = graph.ids.get(&i64::from(owner.0)) else {
            return Ok(None);
        };
        terms[local]
            .weights
            .extend((0..graph.own_vertices[local]).map(|vertex| (vertex, KIND_VERTEX, 0, 1)));
    }
    terms[graph.root].ports.clear();
    let census = Engine::default().summarize(&terms, graph.root, &[]);
    let mut members = vec![0; domains.classes.len()];
    let mut affected = BTreeSet::new();
    for (weights, copies) in census.closed_by_counts {
        let changed = weights.contains_key(&(KIND_VERTEX, 0));
        for ((kind, class), count) in weights {
            if kind != KIND_ENDPOINT {
                continue;
            }
            let class = class as usize;
            let Some(seen) = members.get_mut(class) else {
                return Ok(None);
            };
            *seen += count * copies;
            if changed {
                affected.insert(class);
            }
        }
    }
    Ok(members
        .iter()
        .enumerate()
        .all(|(i, &count)| domains.len(i).checked_mul(domains.classes[i].count) == Some(count))
        .then_some(affected))
}

pub(crate) fn assess(
    cx: &BuildCx<'_>,
    model: &Model,
    claims: &ClaimSet,
    domains: &[FoldDomain],
    objectives: &[String],
) -> Result<PhysicalAssessment> {
    let owners: BTreeSet<_> = model
        .variant_contexts
        .keys()
        .flat_map(|&variant| {
            crate::build::terminal_ends::changed_switch_base(model, variant)
                .into_iter()
                .flat_map(move |base| [base, variant])
        })
        .collect();
    let mut result = PhysicalAssessment::default();
    if !owners.is_empty() {
        result
            .required
            .extend(domains.iter().map(|domain| domain.bound));
    }
    let proved_connected = |context: &BoundContext| {
        context
            .root_group()
            .is_some_and(|(group, _)| group.connected())
    };
    let reads_connected_cohort = claims.bound_contexts.iter().any(proved_connected);
    if !crate::build::power_budget::latency_wiring_variants_hold(model, reads_connected_cohort) {
        return Ok(result);
    }
    let select = |required: &BTreeSet<usize>| -> Result<Vec<_>> {
        let mut selected = Vec::new();
        for domain in domains {
            let placed = required.contains(&domain.bound);
            // A unit claim already selects one concrete placement and its
            // member paths, even when its authored population spans a whole run.
            if !(placed || matches!(&domain.way, Way::Fallback(_)))
                || !(placed
                    || claims.bound_weight(domain.bound) > 1
                    || claims.bound_contexts[domain.bound]
                        .runs
                        .iter()
                        .all(|hop| hop.run.len() == 1))
            {
                continue;
            }
            let held = &claims.bounds[domain.bound];
            let at = claims
                .domains
                .iter()
                .position(|d| d.key == held.scope)
                .context("the latency declaration has no members")?;
            let members = claims.members(at)?;
            selected.push((domain.bound, held, at, members));
        }
        Ok(selected)
    };
    // Select only uncertified bounds unless a topology variant invalidates the type proof.
    let ordinary = owners
        .is_empty()
        .then(|| select(&result.required))
        .transpose()?;
    if ordinary.as_ref().is_some_and(Vec::is_empty) {
        return Ok(result);
    }
    // Keep both the effective topology and the realized route vocabulary.
    let folded = match model
        .rows
        .keys()
        .any(|key| key.table == Table::TopoLogicalLinks)
        .then(|| folded_model(cx, model))
        .transpose()
    {
        Ok(model) => model,
        Err(_) => return Ok(result),
    };
    let root = i64::from(model.root.0);
    let Ok(graph) = (match &folded {
        Some(stored) => rows_with_logical_cut_names(model, &stored.graph)
            .and_then(|rows| LocalGraphs::from_owned_rows(rows, root)),
        None => physical_graph(cx, model),
    }) else {
        return Ok(result);
    };
    if !owners.is_empty() {
        if let Some(affected) = affected_classes(cx, &graph, &owners)? {
            result
                .required
                .retain(|&bound| affected.contains(&claims.bound_contexts[bound].class));
        }
    }
    let selected = match ordinary {
        Some(selected) => selected,
        None => select(&result.required)?,
    };
    let has_variants = model.terms.values().any(|term| term.variant_of.is_some());
    if selected.is_empty() {
        return Ok(result);
    }
    with_reporter_objectives(cx, Some(model), objectives, |reporter| {
        let route_graph = OnceCell::new();
        for (index, held, at, members) in selected {
            let weight = claims.bound_weight(index);
            if weight > 1 {
                let Members::Composed { prefix, .. } = &claims.domains[at].members else {
                    continue;
                };
                let Some(endpoints) = hop_bound::physical_members(&graph, &members) else {
                    continue;
                };
                // Every copy must have the same wiring and path figures inside the
                // closed physical parent, including the part of the route beyond the
                // declaring scope. Only a connected cohort has already
                // proved its effective layout in the presence of overrides.
                let context = &claims.bound_contexts[index];
                let has_overrides =
                    !model.context_overrides.is_empty() || !model.placement_overrides.is_empty();
                if (has_overrides && !proved_connected(context))
                    || !hop_bound::closed_physical_representative(
                        cx,
                        &graph,
                        prefix,
                        &endpoints,
                        context,
                        weight,
                        has_variants,
                    )?
                {
                    continue;
                }
            }
            let mut component_proof = component(reporter, model, &graph, &members, false);
            if component_proof
                .as_ref()
                .is_err_and(|error| error.is::<SharedCableUnit>())
            {
                let restored = route_graph.get_or_init(|| {
                    let rows = if let Some(stored) = &folded {
                        let mut rows = rows_with_logical_cut_names(model, &stored.graph).ok()?;
                        restore_route_units(stored, &mut rows)
                            .ok()?
                            .then_some(rows)?
                    } else {
                        physical_rows_with_route_units(cx, model).ok()??
                    };
                    let graph = LocalGraphs::from_owned_rows(rows, root).ok()?;
                    fabric_model::stage_timing::mark("latency_physical_route_units");
                    Some(graph)
                });
                if let Some(restored) = restored {
                    component_proof = component(reporter, model, restored, &members, true);
                }
            }
            let mini = match component_proof {
                Ok(mini) => mini,
                Err(error) => {
                    if fabric_model::stage_timing::enabled() {
                        eprintln!("physical latency {}: {error:#}", held.scope);
                    }
                    continue;
                }
            };
            let bound = Bound::from_parts(
                held.scope.clone(),
                held.max,
                held.origins.clone(),
                held.clauses.clone(),
            );
            let mut report = mini.assess(&bound, &members)?;
            report.instances = u64::try_from(weight)?;
            result.reports.insert(index, report);
        }
        Ok(result)
    })
}

/// An individually claimed domain has a known placing path even when no physical
/// component certificate is available. Follow the nets and logical/forwarding
/// incidences of its term rows and use the operating figures of each visited lane.
pub(crate) fn complete_from_terms(
    cx: &BuildCx<'_>,
    model: &Model,
    claims: &ClaimSet,
    domains: &[FoldDomain],
    objectives: &[String],
    result: &mut PhysicalAssessment,
) -> Result<()> {
    let missing: Vec<_> = domains
        .iter()
        .filter(|d| {
            (matches!(d.way, Way::Fallback(_)) || result.required.contains(&d.bound))
                && !result.reports.contains_key(&d.bound)
        })
        .collect();
    if missing.is_empty() || !crate::build::power_budget::latency_wiring_variants_hold(model, true)
    {
        return Ok(());
    }
    with_reporter_objectives(cx, Some(model), objectives, |reporter| {
        let modes = reporter.modes()?;
        let resolved = &modes.resolved;
        super::super::path_classes::with_term_edges(
            &modes.stored,
            resolved,
            objectives,
            &modes.plan,
            |read| {
                for d in missing {
                    let held = &claims.bounds[d.bound];
                    let at = claims
                        .domains
                        .iter()
                        .position(|domain| domain.key == held.scope)
                        .context("the latency declaration has no members")?;
                    let bound = Bound::from_parts(
                        held.scope.clone(),
                        held.max,
                        held.origins.clone(),
                        held.clauses.clone(),
                    );
                    let weight = claims.bound_weight(d.bound);
                    if weight > 1 {
                        // A sealed island cannot exchange a lane with a sibling. A root-
                        // or ancestor-specific mode, logical link or topology variant
                        // could still distinguish its copies, so require local choices.
                        let context = &claims.bound_contexts[d.bound];
                        let outside: BTreeSet<_> =
                            context.runs.iter().map(|hop| hop.parent).collect();
                        if !crate::build::domain_reps::closed_latency_owner(cx, context.owner)?
                            || model.terms.values().any(|term| term.variant_of.is_some())
                            || model.rows.keys().any(|key| {
                                key.table == Table::TopoLogicalLinks && outside.contains(&key.term)
                            })
                            || modes
                                .plan
                                .by_owner
                                .keys()
                                .any(|term| outside.contains(term))
                            || resolved
                                .cable_overrides
                                .keys()
                                .any(|(term, _)| outside.contains(term))
                            || resolved
                                .hop_cable_overrides
                                .keys()
                                .any(|term| outside.contains(term))
                            || resolved
                                .end_overrides
                                .keys()
                                .any(|(term, _, _)| outside.contains(term))
                        {
                            continue;
                        }
                    }
                    let members = claims.members(at)?;
                    if let Ok(mut report) = read(&bound, &members) {
                        report.instances = u64::try_from(weight)?;
                        result.reports.insert(d.bound, report);
                    }
                }
                Ok(())
            },
        )
    })
}

fn component(
    reporter: &Reporter<'_, '_, '_>,
    model: &Model,
    graph: &LocalGraphs,
    members: &[String],
    route_identities: bool,
) -> Result<Mini> {
    Ok(ordered_component(reporter, model, graph, members, route_identities)?.build())
}

fn ordered_component(
    reporter: &Reporter<'_, '_, '_>,
    model: &Model,
    graph: &LocalGraphs,
    members: &[String],
    route_identities: bool,
) -> Result<Ancestors<VertexKey, EdgeKey>> {
    let cx = reporter.cx;
    let query = Distances::new(graph);
    let edge_order = cx.get::<FlatEdgeKey>(Whole)?;
    let term_of: BTreeMap<_, _> = graph
        .ids
        .iter()
        .map(|(&key, &term)| Ok((term, TermKey(u32::try_from(key)?))))
        .collect::<Result<_>>()?;
    let mut queue = VecDeque::new();
    for name in members {
        let (path, _, vertex) = graph
            .resolve_terminal(name)
            .with_context(|| format!("{name} is not a physical terminal"))?;
        let terminal = query
            .owned(Terminal { path, vertex })
            .context("unresolved physical alias")?;
        ensure!(
            query.name(&terminal).as_deref() == Some(name),
            "ambiguous member {name}"
        );
        queue.push_back(terminal);
    }
    let mut points = BTreeMap::new();
    let mut edges = BTreeMap::<(Path, u32), (Terminal, Terminal)>::new();
    let mut placements = BTreeSet::new();
    while let Some(at) = queue.pop_front() {
        if points.contains_key(&at) {
            continue;
        }
        let name = query.name(&at).context("unnamed physical latency vertex")?;
        for depth in 0..=at.path.len() {
            let path = &at.path[..depth];
            placements.insert((term_of[&query.term_at(path)], graph.name_of(path)));
        }
        let hops = query
            .complete_incidents(&at)
            .context("incomplete physical incidence")?;
        points.insert(at.clone(), (points.len(), name));
        for hop in hops {
            queue.push_back(hop.terminal);
            let key = (hop.owner, hop.edge);
            if !edges.contains_key(&key) {
                let ends = query
                    .edge_ends(&key.0, key.1)
                    .context("invalid physical edge")?;
                let term = query.term_at(&key.0);
                placements.insert((term_of[&term], graph.name_of(&key.0)));
                edges.insert(key, ends);
            }
        }
    }
    let internal = InternalOrder::for_placements(model, placements)?;
    let mut ordered: Vec<_> = points.values().collect();
    ordered.sort_by_key(|(position, _)| *position);
    let mut vertices = Vec::with_capacity(points.len());
    let mut vertex_keys = BTreeSet::new();
    for (_, name) in ordered {
        let key = match reporter.order.key(cx, name, reporter.view)? {
            Some(key) => key,
            None => internal.vertex(cx, &reporter.order, name)?,
        };
        ensure!(
            vertex_keys.insert(key.clone()),
            "repeated latency order key for {name}"
        );
        let spec = reporter
            .locator
            .locate(owner_of(name))
            .ok()
            .and_then(|chain| reporter.classifier.spec(reporter.term_of(&chain)))
            .map_or(crate::verilog_optical::UNBOUND, |s| s.id.as_str());
        vertices.push((key, name.clone(), spec.to_owned()));
    }
    let internal_figure = Arc::new(Figure {
        gaps: vec![Gap {
            component: super::super::composite_steps::INTERNAL_GAP.0.to_owned(),
            term: super::super::composite_steps::INTERNAL_GAP.1,
        }],
        steps: vec![super::super::composite_steps::internal_step()],
        ..Default::default()
    });
    let mut wires = Vec::with_capacity(edges.len());
    let mut edge_keys = BTreeSet::new();
    for ((scope, edge), (left, right)) in edges {
        let (a, from) = points
            .get(&left)
            .context("unresolved left physical endpoint")?;
        let (b, to) = points
            .get(&right)
            .context("unresolved right physical endpoint")?;
        let term = query.term_at(&scope);
        let attrs = graph.edge_attrs[term].get(&edge);
        let relation = attrs.and_then(|attrs| attrs.relation);
        let (a, b, order, kind, figure) = if graph.is_cable(term, edge) {
            let read = |name: &str| -> Result<_> {
                use crate::build::wiring::lane_path;
                lane_path(cx, &reporter.pinned(name)?)?.context("missing cable route")
            };
            let path = read(from)?;
            let lane = reporter.lane_from_path(&path, from)?;
            ensure!(lane.to == *to, "a cable route has different terminal names");
            let compound = path.cables().count() > 1;
            let starts_here = if compound {
                // The authored panel composer visits exposed ends in natural path order.
                fabric_model::path_order::compare_paths(from, to).is_lt()
            } else {
                lane.from_first_end
            };
            let (a, b, path, lane) = if starts_here {
                (*a, *b, path, lane)
            } else {
                let reversed = read(to)?;
                let lane = reporter.lane_from_path(&reversed, to)?;
                ensure!(
                    (compound || lane.from_first_end) && lane.to == *from,
                    "ambiguous cable orientation"
                );
                (*b, *a, reversed, lane)
            };
            let unit = graph
                .unit_of(term, edge)
                .context("missing physical cable unit")?;
            let owner = graph.name_of(&scope);
            let segments: BTreeSet<_> = graph
                .unit_named_segments(term, unit)
                .into_iter()
                .map(|(segment, _)| fabric_model::normalized::join(&owner, &segment))
                .collect();
            let route: BTreeSet<_> = path
                .cables()
                .map(|cable| crate::build::wiring::render_chain(cx, reporter.root, cable))
                .collect();
            if !route.is_empty() && route != segments && route.is_subset(&segments) {
                return Err(SharedCableUnit.into());
            }
            ensure!(
                !route.is_empty() && route == segments,
                "the routed cable segments and physical unit have different names"
            );
            let strand = if route_identities {
                // The restored edge represents the complete ordered terminal lane.
                // All GraphIR strands for that lane have the same endpoints and
                // figures, so only strand zero can win an otherwise tied path.
                // The edge-key check below requires one restored edge per lane.
                0
            } else {
                let strand = graph
                    .strand_of(term, edge)
                    .context("missing physical strand")?;
                ensure!(
                    strand < lane.strands,
                    "strand is absent from the realized lane"
                );
                strand
            };
            let order = edge_order.strand_at(cx, &lane.from, &lane.instances, strand)?;
            let kind = WireKind::Cable {
                instances: lane.instances,
            };
            (a, b, order, kind, lane.figure)
        } else if relation == Some(Relation::Forwarding) || graph.is_own_forwarding(term, edge) {
            let order = |from: &str, to: &str| {
                edge_order
                    .crossbar(&reporter.order, &internal, cx, reporter.view, from, to)
                    .or_else(|_| internal.link(cx, &reporter.order, from, to, true))
            };
            let (a, b, port, order) = match order(from, to) {
                Ok(order) => (*a, *b, from, order),
                Err(_) => (*b, *a, to, order(to, from)?),
            };
            let pinned = reporter.pinned(port)?;
            let end = (reporter.term_of(&pinned.chain), pinned.pin.0);
            let lane = if reporter.classifier.spec(end.0).is_some_and(|spec| {
                spec.kind.forwards_network()
                    && spec
                        .terminals
                        .get(end.1 as usize)
                        .is_some_and(|pin| pin.modes.len() > 1)
            }) {
                reporter.lane_from(&pinned, port)?
            } else {
                None
            };
            let figure = reporter
                .forwarding
                .figure_with_mode(end, lane.as_ref().map(|lane| lane.end_modes.0.as_str()));
            (a, b, order, WireKind::Forwarding, figure)
        } else {
            ensure!(
                relation == Some(Relation::InternalLink),
                "unproved physical relation {relation:?}"
            );
            let (a, b, order) =
                if let Some(local) = attrs.and_then(|attrs| attrs.logical_link_identity()) {
                    let id = fabric_model::normalized::join(&graph.name_of(&scope), local);
                    (*a, *b, EdgeKey::Logical { id })
                } else {
                    match internal.link(cx, &reporter.order, from, to, false) {
                        Ok(order) => (*a, *b, order),
                        Err(_) => (*b, *a, internal.link(cx, &reporter.order, to, from, false)?),
                    }
                };
            (
                a,
                b,
                order,
                WireKind::InternalLink,
                Arc::clone(&internal_figure),
            )
        };
        ensure!(
            edge_keys.insert(order.clone()),
            "repeated physical latency edge {order:?}"
        );
        wires.push(Wire {
            a,
            b,
            order,
            kind,
            figure,
        });
    }
    Ok(Ancestors { vertices, wires })
}

type RoleName = (usize, RoleSuffix);
type Layout = Ancestors<VertexKey, EdgeKey>;
type PinNames = BTreeMap<TermKey, Arc<[String]>>;
type Contact = (usize, LocalPin, Arc<[String]>);

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum RoleSuffix {
    Path(String),
    Contact(usize),
}
type RolePath = Vec<LocalCell>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RoleDepth {
    Root,
    Placed,
    Connected,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum OrderedRelation {
    Cable(Vec<RoleName>),
    Forwarding,
    InternalLink,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct OrderedWire {
    endpoints: [usize; 2],
    relation: OrderedRelation,
    figure: Arc<Figure>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct OrderedShape {
    places: Vec<(Option<usize>, TermKey)>,
    vertices: Vec<(RoleName, String)>,
    wires: Vec<OrderedWire>,
    members: Vec<usize>,
    // The flat path and unknown-example comparisons consult the original
    // natural path order, independently of native vertex and edge order.
    path_order: Vec<RoleName>,
    // The spread proof uses the degree of vertices in the complete
    // component to find anchors, and the original edge count for its budget.
    ranks: Vec<RegionRank>,
    edge_count: Option<usize>,
    lexical_order: Vec<RoleName>,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct RegionRank {
    degree: (u8, bool),
    hub: bool,
}

struct RegionEvidence {
    ranks: Vec<RegionRank>,
    edge_count: usize,
    movable_gaps: bool,
}

fn ordered_shape(
    reporter: &Reporter<'_, '_, '_>,
    members: &[String],
    mut graph: Layout,
    depth: RoleDepth,
    connected: Option<(RegionEvidence, LocalCell)>,
    pin_names: &mut PinNames,
) -> Result<(OrderedShape, Vec<RolePath>, Vec<Contact>)> {
    let locator = &reporter.locator;
    let cx = reporter.cx;
    let ids = cx.ids();
    let root = ids.root();
    let mut names = BTreeMap::new();
    let mut paths = BTreeSet::new();
    let mut hold = |name: &str| -> Result<()> {
        let at = name.strip_suffix("#crossbar").unwrap_or(name);
        let mut prefix = at;
        let mut chain = loop {
            if let Ok(chain) = locator.locate(prefix) {
                break chain;
            }
            prefix = prefix
                .rsplit_once('/')
                .map(|(prefix, _)| prefix)
                .context("the routed witness has no typed owning placement")?;
        };
        ensure!(!chain.is_empty(), "an outside witness has no root child");
        let root_name;
        if depth == RoleDepth::Root {
            chain.truncate(1);
            root_name = ids.paths(root).render(chain[0]);
            prefix = &root_name;
        }
        let relative = name
            .strip_prefix(prefix)
            .filter(|part| part.is_empty() || part.starts_with('/') || *part == "#crossbar")
            .context("the routed witness is outside its typed role")?;
        for end in 1..=chain.len() {
            paths.insert(chain[..end].to_vec());
        }
        names.insert(name.to_owned(), (chain, relative.to_owned()));
        Ok(())
    };
    for (_, name, _) in &graph.vertices {
        hold(name)?;
    }
    for wire in &graph.wires {
        if let WireKind::Cable { instances, .. } = &wire.kind {
            for name in instances {
                hold(name)?;
            }
        }
    }
    let paths = paths.into_iter().collect::<Vec<_>>();
    let role = |path: &[LocalCell]| {
        paths
            .binary_search_by(|held| held.as_slice().cmp(path))
            .ok()
            .context("an absent typed object in the routed layout")
    };
    let mut contact_roles = BTreeMap::new();
    let mut contacts = Vec::new();

    let mut order = (0..graph.vertices.len()).collect::<Vec<_>>();
    order.sort_unstable_by(|&a, &b| graph.vertices[a].0.cmp(&graph.vertices[b].0));
    let mut rank = vec![0; order.len()];
    let mut placed_ports = BTreeMap::new();
    let mut vertices = Vec::new();
    for (id, raw) in order.iter().copied().enumerate() {
        rank[raw] = id;
        let (key, name, specification) = &graph.vertices[raw];
        if let Some((_, declaring)) = &connected {
            if matches!(key, VertexKey::Device { seq: Seq::Switch, slot, .. } if *slot != u32::MAX)
            {
                let (path, _) = &names[name];
                if path.first() != Some(declaring) {
                    let pinned = reporter.pinned(name)?;
                    ensure!(
                        pinned.chain == *path,
                        "a physical switch port has no exact owner"
                    );
                    let term = reporter.term_of(path);
                    let table = match pin_names.entry(term) {
                        std::collections::btree_map::Entry::Occupied(entry) => {
                            Arc::clone(entry.get())
                        }
                        std::collections::btree_map::Entry::Vacant(entry) => {
                            let spec = reporter
                                .classifier
                                .spec(term)
                                .context("a physical switch port has no specification")?;
                            let names: Arc<[String]> = spec
                                .terminals
                                .iter()
                                .map(|terminal| fabric_verilog::identity::escape(&terminal.id))
                                .collect();
                            entry.insert(Arc::clone(&names));
                            names
                        }
                    };
                    ensure!(
                        table.get(pinned.pin.0 as usize).is_some_and(|tail| {
                            name.rsplit_once('/').is_some_and(|(_, pin)| tail == pin)
                        }),
                        "a physical switch port disagrees with its typed identity"
                    );
                    let path_role = role(path)?;
                    contact_roles.insert(
                        name.as_str(),
                        (path_role, RoleSuffix::Contact(contacts.len())),
                    );
                    contacts.push((path_role, pinned.pin, table));
                }
            }
        }
        placed_ports.insert(name.as_str(), id);
        vertices.push((name.as_str(), specification.clone()));
    }
    let relative = |raw: &str| -> Result<RoleName> {
        if let Some((role, RoleSuffix::Contact(pin))) = contact_roles.get(raw) {
            return Ok((*role, RoleSuffix::Contact(*pin)));
        }
        let (path, name) = names.get(raw).context("a missing placed role")?;
        Ok((role(path)?, RoleSuffix::Path(name.clone())))
    };
    let vertices = vertices
        .into_iter()
        .map(|(name, specification)| Ok((relative(name)?, specification)))
        .collect::<Result<_>>()?;
    graph.wires.sort_unstable_by(|a, b| a.order.cmp(&b.order));
    let wires = graph
        .wires
        .into_iter()
        .map(|wire| {
            let relation = match wire.kind {
                WireKind::Cable { instances, .. } => OrderedRelation::Cable(
                    instances
                        .iter()
                        .map(|name| relative(name))
                        .collect::<Result<_>>()?,
                ),
                WireKind::Forwarding => OrderedRelation::Forwarding,
                WireKind::InternalLink => OrderedRelation::InternalLink,
            };
            Ok(OrderedWire {
                endpoints: [rank[wire.a], rank[wire.b]],
                relation,
                figure: wire.figure,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    let mut path_order = names.keys().map(String::as_str).collect::<Vec<_>>();
    path_order.sort_unstable_by(|a, b| fabric_model::path_order::compare_paths(a, b));
    let has_region = connected.is_some();
    let (ranks, edge_count) = connected.map_or((Vec::new(), None), |(region, _)| {
        let mut ranked: Vec<_> = region.ranks.into_iter().enumerate().collect();
        ranked.sort_unstable_by_key(|(position, _)| rank[*position]);
        (
            ranked.into_iter().map(|(_, entry)| entry).collect(),
            Some(region.edge_count),
        )
    });
    Ok((
        OrderedShape {
            places: paths
                .iter()
                .map(|path| {
                    let parent = &path[..path.len() - 1];
                    let parent_role = (!parent.is_empty()).then(|| role(parent)).transpose()?;
                    Ok((parent_role, reporter.term_of(path)))
                })
                .collect::<Result<_>>()?,
            vertices,
            wires,
            members: members
                .iter()
                .map(|name| {
                    placed_ports
                        .get(name.as_str())
                        .copied()
                        .context("an absent declared member")
                })
                .collect::<Result<Vec<_>>>()?,
            path_order: path_order
                .into_iter()
                .map(relative)
                .collect::<Result<Vec<_>>>()?,
            ranks,
            edge_count,
            lexical_order: if has_region {
                names
                    .keys()
                    .map(|name| relative(name))
                    .collect::<Result<_>>()?
            } else {
                Vec::new()
            },
        },
        paths,
        contacts,
    ))
}

struct ConnectedLayout {
    graph: Layout,
    regions: RegionIndex,
    hubs: BTreeSet<String>,
    gap_edges: usize,
}

impl ConnectedLayout {
    fn new(graph: Layout) -> Result<Self> {
        let edges = graph
            .wires
            .iter()
            .map(|wire| (wire.a, wire.b))
            .collect::<Vec<_>>();
        let regions = RegionIndex::new(graph.vertices.len(), &edges)
            .context("the proved physical component is disconnected")?;
        let hubs = graph
            .vertices
            .iter()
            .enumerate()
            .filter_map(|(i, (key, name, _))| {
                (key.is_crossbar() && regions.degree(i).0 >= 3)
                    .then(|| name.strip_suffix("#crossbar").map(str::to_owned))
                    .flatten()
            })
            .collect();
        let gap_edges = graph
            .wires
            .iter()
            .filter(|wire| !wire.figure.gaps.is_empty())
            .count();
        Ok(Self {
            graph,
            regions,
            hubs,
            gap_edges,
        })
    }

    fn region(&self, members: &[usize]) -> Result<(Layout, RegionEvidence)> {
        let edges = self
            .regions
            .edges(members)
            .context("the domain has no exact member region")?;
        let vertices = members
            .iter()
            .copied()
            .chain(edges.iter().flat_map(|&i| {
                let wire = &self.graph.wires[i];
                [wire.a, wire.b]
            }))
            .collect::<BTreeSet<_>>();
        let movable_gaps = edges
            .iter()
            .filter(|&&edge| !self.graph.wires[edge].figure.gaps.is_empty())
            .count()
            == self.gap_edges;
        let mut rank = BTreeMap::new();
        let mut ranks = Vec::with_capacity(vertices.len());
        let vertices = vertices
            .into_iter()
            .enumerate()
            .map(|(at, raw)| {
                rank.insert(raw, at);
                let vertex = &self.graph.vertices[raw];
                ranks.push(RegionRank {
                    degree: self.regions.degree(raw),
                    hub: self.hubs.contains(owner_of(&vertex.1)),
                });
                vertex.clone()
            })
            .collect();
        let wires = edges
            .into_iter()
            .map(|edge| {
                let wire = &self.graph.wires[edge];
                Wire {
                    a: rank[&wire.a],
                    b: rank[&wire.b],
                    order: wire.order.clone(),
                    kind: wire.kind.clone(),
                    figure: Arc::clone(&wire.figure),
                }
            })
            .collect();
        Ok((
            Ancestors { vertices, wires },
            RegionEvidence {
                ranks,
                edge_count: self.graph.wires.len(),
                movable_gaps,
            },
        ))
    }
}

/// The proved ordering and complete active graph for all the declarations
/// under one root role. Distinct declarations can use different subgraphs
/// of that common physical layout.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct RoutedShape {
    components: Vec<(Vec<usize>, OrderedShape)>,
    // All reachable gaps outside a member region belong to the actual
    // component. If any declaration needs those facts, every declaration
    // in the cohort must keep its own complete component fixed.
    fixed_gap_components: Option<Vec<usize>>,
}

pub(crate) struct RoutedBanks {
    pub banks: BTreeMap<CellRun, Vec<Arc<DomainGroup>>>,
    pub complete: bool,
}

pub(crate) fn routed_banks(
    cx: &BuildCx<'_>,
    model: &Model,
    domains: &DomainSet,
    selected: &[usize],
    depth: RoleDepth,
    extra_root_controls: bool,
    objectives: &[String],
) -> Result<Option<RoutedBanks>> {
    let connected = depth == RoleDepth::Connected;
    if !crate::build::power_budget::latency_wiring_variants_hold(model, extra_root_controls)
        || (depth != RoleDepth::Root
            && !extra_root_controls
            && (!model.context_overrides.is_empty() || !model.placement_overrides.is_empty()))
    {
        return Ok(None);
    }
    let mut owners = BTreeMap::<_, Vec<_>>::new();
    for &i in selected {
        let class = &domains.classes[i];
        let Some(root) = class.context.first().filter(|hop| hop.parent == model.root) else {
            return Ok(None);
        };
        owners.entry(root.run).or_default().push(i);
    }
    let runs = owners.keys().copied().collect::<Vec<_>>();
    if runs.windows(2).any(|pair| pair[0].end > pair[1].start) {
        return Ok(None);
    }
    // Unselected closed claims still own their physical root placements.
    // A proved region may not borrow a different declaring root even when
    // that root is covered independently. Merge the root extents for lookup.
    let declared = domains
        .classes
        .iter()
        .filter_map(|class| {
            class
                .context
                .first()
                .filter(|hop| hop.parent == model.root)
                .map(|hop| hop.run)
        })
        .collect::<BTreeSet<_>>();
    let mut declared_runs: Vec<CellRun> = Vec::new();
    for run in declared {
        if let Some(last) = declared_runs
            .last_mut()
            .filter(|last| run.start <= last.end)
        {
            last.end = last.end.max(run.end);
        } else {
            declared_runs.push(run);
        }
    }
    let ordinary = physical_graph(cx, model)?;
    let alternative = OnceCell::new();
    with_reporter_objectives(cx, Some(model), objectives, |reporter| {
        let mut connected_layouts = Vec::<ConnectedLayout>::new();
        let mut layout_by_name = BTreeMap::<String, (usize, usize)>::new();
        let mut pin_names = PinNames::new();
        let physical_component = |members: &[String]| match ordered_component(
            reporter, model, &ordinary, members, false,
        ) {
            Ok(evidence) => Ok(evidence),
            Err(error) if error.is::<SharedCableUnit>() => {
                let restored = alternative
                    .get_or_init(|| {
                        LocalGraphs::from_owned_rows(
                            physical_rows_with_route_units(cx, model).ok()??,
                            i64::from(model.root.0),
                        )
                        .ok()
                    })
                    .as_ref()
                    .context("an ordered route has no exact physical identity")?;
                ordered_component(reporter, model, restored, members, true)
            }
            Err(error) => Err(error),
        };
        let mut prove_bank = |run: CellRun,
                              classes: &[usize]|
         -> Result<Option<Vec<Arc<DomainGroup>>>> {
            let mut groups = Vec::<DomainGroup>::new();
            let mut previous = None;
            let mut cohorts = cx.fold_sparse_routed_groups.then(BTreeMap::new);
            let mut contexts = classes
                .iter()
                .map(|&index| domains.classes[index].context.clone())
                .collect::<Vec<_>>();
            for cell in run.start..run.end {
                for context in &mut contexts {
                    context[0].run = CellRun {
                        start: cell,
                        end: cell + 1,
                    };
                }
                let claims = domains.claims_from_runs(
                    cx,
                    classes
                        .iter()
                        .copied()
                        .zip(&contexts)
                        .map(|(index, context)| {
                            let count = domains.classes[index].count / u128::from(run.len());
                            (index, context.as_slice(), count, count)
                        }),
                )?;
                let mut roles = BTreeSet::from([vec![LocalCell(cell)]]);
                let mut shapes = Vec::new();
                let mut contacts = Vec::new();
                let mut gap_components = Vec::new();
                let mut fixed_gaps = false;
                for index in 0..claims.domains.len() {
                    let members = claims.members(index)?;
                    let (evidence, shared) = if connected {
                        let first = members.first().context("a domain without members")?;
                        let id = if let Some(&(known, _)) = layout_by_name.get(first) {
                            known
                        } else {
                            let layout = ConnectedLayout::new(physical_component(
                                std::slice::from_ref(first),
                            )?)?;
                            let id = connected_layouts.len();
                            ensure!(
                                layout
                                    .graph
                                    .vertices
                                    .iter()
                                    .all(|(_, name, _)| !layout_by_name.contains_key(name)),
                                "one physical terminal belongs to multiple components"
                            );
                            layout_by_name.extend(
                                layout
                                    .graph
                                    .vertices
                                    .iter()
                                    .enumerate()
                                    .map(|(at, (_, name, _))| (name.clone(), (id, at))),
                            );
                            connected_layouts.push(layout);
                            id
                        };
                        let terms = members
                            .iter()
                            .map(|name| {
                                layout_by_name
                                    .get(name)
                                    .filter(|(layout, _)| *layout == id)
                                    .map(|(_, at)| *at)
                                    .context("a domain leaves the selected physical component")
                            })
                            .collect::<Result<Vec<_>>>()?;
                        let (inside, region) = connected_layouts[id].region(&terms)?;
                        gap_components.push(id);
                        fixed_gaps |= !region.movable_gaps;
                        (inside, Some((region, LocalCell(cell))))
                    } else {
                        (physical_component(&members)?, None)
                    };
                    let (shape, component_roles, terminals) =
                        ordered_shape(reporter, &members, evidence, depth, shared, &mut pin_names)?;
                    roles.extend(component_roles.iter().cloned());
                    contacts.extend(
                        terminals
                            .into_iter()
                            .map(|(at, pin, names)| (component_roles[at].clone(), pin, names)),
                    );
                    shapes.push((component_roles, shape));
                }
                let roles = roles.into_iter().collect::<Vec<_>>();
                // The complete component must not absorb a different
                // declaring root placement or a different owning bank.
                let foreign = roles.iter().any(|role| {
                    let root_cell = role[0].0;
                    root_cell != cell
                        && declared_runs
                            .get(declared_runs.partition_point(|run| run.end <= root_cell))
                            .is_some_and(|run| run.start <= root_cell)
                });
                if foreign {
                    return Ok(None);
                }
                let mut seen_contacts = BTreeSet::new();
                let contacts = contacts
                    .into_iter()
                    .filter_map(|(path, pin, names)| {
                        let at = roles
                            .binary_search(&path)
                            .expect("held in the whole layout");
                        seen_contacts.insert((at, pin)).then_some((at, pin, names))
                    })
                    .collect();
                let shape = RoutedShape {
                    fixed_gap_components: fixed_gaps.then_some(gap_components),
                    components: shapes
                        .into_iter()
                        .map(|(component_roles, shape)| {
                            let map = component_roles
                                .iter()
                                .map(|role| {
                                    roles.binary_search(role).expect("held in the whole layout")
                                })
                                .collect();
                            (map, shape)
                        })
                        .collect(),
                };
                let at = if let Some(cohorts) = &mut cohorts {
                    *cohorts.entry(shape).or_insert_with(|| groups.len())
                } else if previous.as_ref() == Some(&shape) {
                    groups
                        .len()
                        .checked_sub(1)
                        .context("the prior routed cohort")?
                } else {
                    previous = Some(shape);
                    groups.len()
                };
                if let Some(group) = groups.get_mut(at) {
                    if connected {
                        group.extend_connected(cell, roles, contacts)
                    } else {
                        group.extend_paths(cell, roles)
                    }
                    .context("the next routed placement")?;
                } else {
                    let mut group = DomainGroup::from_paths(cell, roles);
                    if connected {
                        group.set_connected_contacts(fixed_gaps, contacts);
                    }
                    groups.push(group);
                }
            }
            if !groups.iter().any(|group| group.len() > 1) {
                return Ok(None);
            }
            Ok(Some(groups.into_iter().map(Arc::new).collect()))
        };
        let mut proof = RoutedBanks {
            banks: BTreeMap::new(),
            complete: true,
        };
        for (run, classes) in owners {
            match prove_bank(run, &classes) {
                Ok(Some(groups)) => {
                    proof.banks.insert(run, groups);
                }
                // The independently covered banks can still participate in
                // the member-region comparison. Older whole-bank proofs
                // retain their existing admission and source replay.
                Ok(None) | Err(_) if connected => proof.complete = false,
                Ok(None) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        Ok((!proof.banks.is_empty()).then_some(proof))
    })
}
