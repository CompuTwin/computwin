//! Required pair losses under the saved up/down routing policy.

use super::{terminal_member, Distances, LocalGraphs, Result, RouteFailures, StoredModel, Summary};
use anyhow::{ensure, Context};
use fabric_engine::build::domains::{
    domain_instance_reference, domain_members_page, domain_summaries, DomainSummary,
};
use fabric_engine::term_graph::{
    connectivity::{LocalGraph, KIND_ENDPOINT},
    physical_hops::Terminal,
};
use fabric_model::normalized::{Model, RowKey, Table};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn prepare_roles(graphs: &mut LocalGraphs, model: &Model) -> Result<()> {
    fabric_engine::term_graph::local_graph::classify_unranked_compute_interiors(graphs, model);
    Distances::new(graphs)
        .check_valley_tiers(model)
        .context("cannot simulate under valley-free routing")
}

/// Explicit suppliers require pairwise routing and device accounting. Pure data fabrics
/// can use the compositional cut proof when their domains have repeated membership.
pub(super) fn pairwise_domains(
    stored: &StoredModel,
    has_suppliers: bool,
) -> Result<Option<Vec<DomainSummary>>> {
    let model = &stored.model;
    let classes = domain_summaries(model, model)?;
    ensure!(
        !classes.is_empty(),
        "valley-free failure counts need declared domains"
    );
    if has_suppliers {
        return Ok(Some(classes));
    }
    for class in &classes {
        if class.count != 1 {
            return Ok(None);
        }
        let reference = domain_instance_reference(model, model, class.class, 0)?;
        let listed = reference.row_key.starts_with("listed:");
        let declaration = model
            .rows
            .get(&RowKey {
                term: class.term,
                table: Table::DomainDecls,
                key: reference.row_key,
            })
            .context("the sealed domain declaration is missing")?;
        let members = declaration[if listed { "members" } else { "own" }]
            .as_array()
            .context("the sealed domain has no directly stored members")?;
        if class.members != members.len() as u128 {
            return Ok(None);
        }
    }
    Ok(Some(classes))
}

pub(super) fn prove_intact_coverage(stored: &StoredModel) -> Result<()> {
    let coverage = crate::term_analyze::reachability_from_model(
        stored,
        false,
        fabric_analysis::RoutingPolicy::ValleyFree,
    )?
    .context("the sealed graph cannot prove intact valley-free reachability in its domains")?;
    ensure!(
        coverage.required_pairs != 0 && coverage.reachable_pairs == coverage.required_pairs,
        "the intact graph reaches {} of {} required pairs under valley-free routing",
        coverage.reachable_pairs,
        coverage.required_pairs
    );
    Ok(())
}

#[derive(Default)]
pub(super) struct PairImpact {
    pub lost: u128,
    pub failed: u128,
}

pub(super) fn pair_impact(
    model: &Model,
    classes: &[DomainSummary],
    graphs: &LocalGraphs,
    failed: &RouteFailures,
    physical: &Summary,
) -> Result<PairImpact> {
    let mut intact = Distances::new(graphs);
    let owners = if intact.supports_valley_profiles() {
        None
    } else {
        Some(super::vertex::Selector::new(graphs, model)?)
    };

    let mut after = Distances::with_failures(graphs, failed);
    let directed = graphs.has_directed_edges();
    let mut impact = PairImpact::default();
    let mut census = BTreeMap::new();
    for class in classes {
        let domain = u32::try_from(class.class)?;
        for instance in 0..class.count {
            let paths = domain_members_page(
                model,
                model,
                class.class,
                instance,
                0,
                usize::try_from(class.members)?,
            )?;
            ensure!(
                paths.len() as u128 == class.members,
                "sealed membership count differs for class {} instance {instance}",
                class.first_key
            );
            let mut terminals = BTreeSet::new();
            for name in paths {
                let (path, _, vertex) = graphs.resolve_terminal(&name).with_context(|| {
                    format!("sealed domain member '{name}' has no stored terminal")
                })?;
                let terminal = intact
                    .owned(Terminal { path, vertex })
                    .context("a sealed domain member has no owning vertex")?;
                ensure!(
                    terminal_member(graphs, &intact, &terminal)?.is_some_and(|(id, _)| id == domain)
                        && terminals.insert(terminal),
                    "a terminal is duplicated or disagrees with the stored membership of '{}' instance {instance}",
                    class.first_key
                );
            }
            if !terminals.is_empty() {
                *census.entry((KIND_ENDPOINT, domain)).or_insert(0u128) += terminals.len() as u128;
            }
            // A pair belongs to one placed domain. Two placements of the same
            // class do not require pairs between each other's terminals.
            let members: Vec<_> = terminals.into_iter().collect();
            for (index, from) in members.iter().enumerate() {
                for to in &members[index + 1..] {
                    let connected = |view: &mut Distances<'_>| -> Result<bool> {
                        Ok(reaches(view, owners.as_ref(), from, to)?
                            || (directed && reaches(view, owners.as_ref(), to, from)?))
                    };
                    if failed.terminal_failed(from) || failed.terminal_failed(to) {
                        impact.failed += u128::from(connected(&mut intact)?);
                    } else if !connected(&mut after)? && connected(&mut intact)? {
                        impact.lost += 1;
                    }
                }
            }
        }
    }
    ensure!(
        physical
            .closed_counts
            .iter()
            .filter(|((kind, _), count)| *kind == KIND_ENDPOINT && **count != 0)
            .eq(census.iter()),
        "the physical graph disagrees with the sealed domain membership counts"
    );
    Ok(impact)
}

/// Route each affected domain through its placed terminals when no component summary
/// decides the cut. Intact and failed paths use the same ownership and routing rules.
pub(super) fn measured_impact(
    stored: &StoredModel,
    graphs: &LocalGraphs,
    failed: &RouteFailures,
    physical: &Summary,
    inferred_nics: Option<u128>,
) -> Result<PairImpact> {
    let domains = super::critical::domain_terminals(graphs, inferred_nics, stored, physical)?;
    let owners = super::vertex::Selector::new(graphs, &stored.model)?;
    let mut intact = Distances::new(graphs);
    let mut after = Distances::with_failures(graphs, failed);
    let directed = graphs.has_directed_edges();
    let mut impact = PairImpact::default();
    for members in domains {
        for (i, from) in members
            .iter()
            .enumerate()
            .take(members.len().saturating_sub(1))
        {
            let targets = &members[i + 1..];
            let distances = |view: &Distances<'_>| {
                view.valley_distances_by_owner(from, targets, |at| owners.routing_class(view, at))
                    .context("missing physical incidence or routing role in the selected domain")
            };
            let before = distances(&intact)?;
            let remaining = distances(&after)?;
            for ((to, was), now) in targets.iter().zip(before).zip(remaining) {
                if now.is_some() {
                    continue;
                }
                if was.is_none() && !(directed && reaches(&mut intact, Some(&owners), to, from)?) {
                    continue;
                }
                if failed.terminal_failed(from) || failed.terminal_failed(to) {
                    impact.failed += 1;
                } else if !directed || !reaches(&mut after, Some(&owners), to, from)? {
                    impact.lost += 1;
                }
            }
        }
    }
    Ok(impact)
}

fn reaches(
    distances: &mut Distances<'_>,
    owners: Option<&super::vertex::Selector<'_>>,
    from: &Terminal,
    to: &Terminal,
) -> Result<bool> {
    if let Some(owners) = owners {
        return distances
            .valley_distances_by_owner(from, std::slice::from_ref(to), |at| {
                owners.routing_class(distances, at)
            })
            .map(|lengths| lengths[0].is_some())
            .with_context(|| {
                format!(
                    "missing valley-free incidence or routing role between {:?} and {:?}",
                    distances.name(from),
                    distances.name(to)
                )
            });
    }
    if let Some(reached) = distances.bounded_valley_reaches(from, to) {
        return Ok(reached);
    }
    let answer = distances.valley_free_paths(from, to, 1)?;
    ensure!(
        !answer.paths.is_empty() || answer.complete,
        "the sealed graph cannot establish whether a required pair has a valley-free route"
    );
    Ok(!answer.paths.is_empty())
}

pub(super) fn composed_fabric_impact(
    stored: &StoredModel,
    graph: &LocalGraphs,
    failures: &RouteFailures,
    intact: &Summary,
) -> Result<Option<PairImpact>> {
    use fabric_engine::term_graph::{
        local_graph::rows_with_logical_incidence, physical_hops::valley_fabric_cut_impact,
    };
    if graph.has_directed_edges() {
        return Ok(None);
    }
    let rows = rows_with_logical_incidence(&stored.model, &stored.graph)?;
    let result = valley_fabric_cut_impact(&stored.model, &rows, graph, intact, failures)?;
    Ok(result.map(|impact| {
        fabric_model::stage_timing::mark("simulate_valley_fabric_coverage");
        PairImpact {
            lost: impact.lost,
            failed: impact.failed,
        }
    }))
}

/// Reachability under the ranked policy for an inferred NIC domain.
pub(super) enum InferredRouting {
    Pendant,
    Components {
        terms: Vec<LocalGraph>,
        before: Summary,
    },
}

fn ranked_cut_terms(
    topology: &Distances<'_>,
    actions: &[&[super::Addr]],
) -> Result<Option<Vec<LocalGraph>>> {
    if let Some(terms) = topology.peak_rank_terms()? {
        return Ok(Some(terms));
    }
    topology.two_tier_cut_terms(actions)
}

impl InferredRouting {
    pub(super) fn for_cuts(
        stored: &StoredModel,
        graphs: &LocalGraphs,
        actions: &[&[super::Addr]],
    ) -> Result<Option<Self>> {
        if graphs.has_directed_edges() {
            return Ok(None);
        }
        let topology = Distances::new(graphs);
        if let Some(terms) = ranked_cut_terms(&topology, actions)? {
            let before = super::Engine::default().summarize(&terms, graphs.root, &[]);
            return Ok(Some(Self::Components { terms, before }));
        }
        let all_pendant = actions.iter().flat_map(|cuts| cuts.iter()).all(|cut| {
            let super::Target::Edge(edge) = cut.target else {
                return false;
            };
            topology.edge_ends(&cut.path, edge).is_some_and(|(a, b)| {
                a != b
                    && (topology.has_only_edge(&a, &cut.path, edge)
                        || topology.has_only_edge(&b, &cut.path, edge))
            })
        });
        // A pendant edge cannot carry a route between any two other vertices.
        if all_pendant
            && crate::term_analyze::reachability_from_model(
                stored,
                false,
                fabric_analysis::RoutingPolicy::ValleyFree,
            )?
            .is_some_and(|answer| answer.reachable_pairs == answer.required_pairs)
        {
            Ok(Some(Self::Pendant))
        } else {
            Ok(None)
        }
    }

    /// A pendant cut uses the ordinary physical census after proving complete coverage.
    pub(super) fn loss(&self, root: usize, cuts: &[super::Addr]) -> Result<Option<u128>> {
        match self {
            Self::Pendant => Ok(None),
            Self::Components { terms, before } => {
                let after = super::Engine::default().summarize(terms, root, cuts);
                Ok(Some(super::lost_required_pairs(
                    before,
                    &after,
                    &super::Removed::default(),
                )?))
            }
        }
    }
}

/// Count pairs between surviving NICs separately from those incident on a deleted NIC.
/// The probes and the after-cut census must use the same routing-policy components.
pub(super) fn inferred_vertex_impact(
    cut: &super::NamedCableImpact<'_>,
    suppliers: &super::sources::Suppliers,
) -> Result<Option<PairImpact>> {
    if cut.graphs.has_directed_edges() {
        return Ok(None);
    }
    let Some(terms) = ranked_cut_terms(&cut.topology, &[&cut.cuts])? else {
        return Ok(None);
    };
    let mut engine = super::Engine::default();
    let before = engine.summarize(&terms, cut.graphs.root, &[]);
    let after = engine.summarize(&terms, cut.graphs.root, &cut.cuts);
    let removed = cut.removed_from(&terms, &mut engine, suppliers, false)?;
    Ok(Some(PairImpact {
        lost: super::lost_required_pairs(&before, &after, &removed)?,
        failed: removed.required_pairs,
    }))
}
