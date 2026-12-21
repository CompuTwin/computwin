//! Physical cable failure queries on a sealed model.

use super::{
    connectivity::{
        Addr, Counts, Domain, Engine, LocalGraph, Summary, Target, KIND_ENDPOINT, KIND_SOURCE,
        KIND_VERTEX,
    },
    local_graph::{LocalGraphs, Path as PlacementPath},
    physical_hops::{Distances, RouteFailures, Terminal},
};
use anyhow::{Context, Result};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
pub mod sources;

pub const PHYSICAL: (u8, Domain) = (KIND_VERTEX, 0);

pub fn probe(
    graphs: &LocalGraphs,
    terms: &[LocalGraph],
    engine: &mut Engine,
    cuts: &[Addr],
    terminals: &[Terminal],
) -> Vec<Counts> {
    let vertices = terminals
        .iter()
        .map(|at| (at.path.as_slice(), at.vertex))
        .collect::<Vec<_>>();
    engine.probe_components(terms, graphs.root, cuts, &vertices)
}

/// Identify the domain and source role through aliases of one physical terminal.
pub fn terminal_member(
    graphs: &LocalGraphs,
    topology: &Distances<'_>,
    at: &Terminal,
) -> Result<Option<(Domain, bool)>> {
    let mut domains = BTreeMap::<Domain, bool>::new();
    let mut add = |kind: u8, domain: Domain| {
        if matches!(kind, KIND_ENDPOINT | KIND_SOURCE) {
            *domains.entry(domain).or_default() |= kind == KIND_SOURCE;
        }
    };
    for address in topology.equivalents(at) {
        let local = &graphs.terms[topology.term_at(&address.path)];
        for &(vertex, kind, domain, weight) in &local.weights {
            if vertex == address.vertex && weight != 0 {
                add(kind, domain);
            }
        }
        for run in &local.weight_runs {
            if matches!(run.kind, KIND_ENDPOINT | KIND_SOURCE)
                && run.each != 0
                && run.contains(address.vertex)?
            {
                add(run.kind, run.domain);
            }
        }
    }
    anyhow::ensure!(
        domains.len() <= 1,
        "a stored terminal belongs to several reachability domains"
    );
    Ok(domains.pop_first())
}

pub struct NamedCableImpact<'a> {
    pub graphs: &'a LocalGraphs,
    pub terms: &'a [LocalGraph],
    pub topology: Distances<'a>,
    pub cuts: Vec<Addr>,
    failed: BTreeMap<PlacementPath, BTreeSet<u32>>,
    pub failed_vertices: BTreeSet<Terminal>,
    pub adjacent: Vec<Terminal>,
}

/// Change in directed reachability within the domains touched by one cut.
#[derive(Default)]
pub struct ForwardingLoss {
    pub lost_pairs: u128,
    pub failed_pairs: u128,
    pub failed_members: Vec<String>,
    pub affected_devices: BTreeMap<String, PlacementPath>,
    pub supplies: BTreeMap<Terminal, (bool, bool)>,
}

#[derive(Default)]
pub struct Removed {
    pub endpoints: BTreeMap<Domain, u128>,
    pub required_pairs: u128,
    pub already_unsupplied: u128,
    pub whole_components: u128,
    pub supplied_members: Vec<String>,
}

impl<'a> NamedCableImpact<'a> {
    pub fn new(graphs: &'a LocalGraphs, terms: &'a [LocalGraph], cuts: &[Addr]) -> Option<Self> {
        let topology = Distances::new(graphs);
        let mut failed: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        let mut failed_vertices = BTreeSet::new();
        let mut adjacent = BTreeSet::new();
        let mut resolved = Vec::new();
        for cut in cuts {
            match cut.target {
                Target::Edge(edge) => {
                    let (a, b) = topology.edge_ends(&cut.path, edge)?;
                    adjacent.extend([a, b]);
                    if failed.entry(cut.path.clone()).or_default().insert(edge) {
                        resolved.push(cut.clone());
                    }
                }
                Target::Vertex(vertex) => {
                    let at = topology.owned(Terminal {
                        path: cut.path.clone(),
                        vertex,
                    })?;
                    if failed_vertices.insert(at.clone()) {
                        adjacent
                            .extend(topology.incidents(&at).into_iter().map(|hop| hop.terminal));
                        resolved.extend(topology.equivalents(&at).into_iter().map(|at| Addr {
                            path: at.path,
                            target: Target::Vertex(at.vertex),
                        }));
                    }
                }
                Target::Probe(..) | Target::MarkSubtree(..) => return None,
            }
        }
        adjacent.retain(|at| !failed_vertices.contains(at));
        Some(Self {
            graphs,
            terms,
            topology,
            cuts: resolved,
            failed,
            failed_vertices,
            adjacent: adjacent.into_iter().collect(),
        })
    }

    pub fn edge_failed(&self, hop: &crate::term_graph::physical_hops::Neighbor) -> bool {
        self.failed_vertices.contains(&hop.terminal)
            || self
                .failed
                .get(&hop.owner)
                .is_some_and(|edges| edges.contains(&hop.edge))
    }

    /// Follow the same incoming or outgoing arcs as a physical trace, optionally
    /// removing this cut. Every address returned is a particular installed vertex.
    fn forwarding_closure(
        &self,
        starts: impl IntoIterator<Item = Terminal>,
        incoming: bool,
        apply_cut: bool,
    ) -> Result<BTreeSet<Terminal>> {
        let mut seen: BTreeSet<_> = starts
            .into_iter()
            .filter(|at| !apply_cut || !self.failed_vertices.contains(at))
            .collect();
        let mut pending: VecDeque<_> = seen.iter().cloned().collect();
        while let Some(at) = pending.pop_front() {
            for hop in self
                .topology
                .complete_forwarding(&at, incoming)
                .context("a forwarding step has an unresolved physical endpoint")?
            {
                if (!apply_cut || !self.edge_failed(&hop)) && seen.insert(hop.terminal.clone()) {
                    pending.push_back(hop.terminal);
                }
            }
        }
        Ok(seen)
    }

    fn incoming_members(
        &self,
        at: &Terminal,
        domain: Domain,
        cut: bool,
    ) -> Result<BTreeMap<Terminal, bool>> {
        let mut incoming = BTreeMap::new();
        for peer in self.forwarding_closure([at.clone()], true, cut)? {
            if peer != *at {
                if let Some((other, source)) = terminal_member(self.graphs, &self.topology, &peer)?
                {
                    if domain == other {
                        incoming.insert(peer, source);
                    }
                }
            }
        }
        Ok(incoming)
    }

    pub fn receives_supply(
        &self,
        at: &Terminal,
        domain: Domain,
        suppliers: &sources::Suppliers,
    ) -> Result<bool> {
        Ok(suppliers.supplies(domain, &self.incoming_members(at, domain, true)?))
    }

    /// Every lost path passed through the cut. Its receiver must be downstream
    /// of a cut endpoint in the intact graph, including the endpoint itself.
    pub fn forwarding_loss(
        &self,
        suppliers: &sources::Suppliers,
    ) -> Result<Option<ForwardingLoss>> {
        if !self.graphs.has_directed_edges() {
            return Ok(None);
        }
        let mut loss = ForwardingLoss::default();
        let starts = self.failed_vertices.iter().chain(&self.adjacent).cloned();
        for at in self.forwarding_closure(starts, false, false)? {
            let Some((domain, source)) = terminal_member(self.graphs, &self.topology, &at)? else {
                continue;
            };
            let before = self.incoming_members(&at, domain, false)?;
            let after = self.incoming_members(&at, domain, true)?;
            if !source {
                let was = suppliers.supplies(domain, &before);
                let now = suppliers.supplies(domain, &after);
                loss.supplies.insert(at.clone(), (was, now));
                if was && !now {
                    let name = self
                        .topology
                        .name(&at)
                        .context("domain member has no physical name")?;
                    if self.failed_vertices.contains(&at) {
                        loss.failed_members.push(name);
                    } else {
                        let (owner, _) = name.rsplit_once('/').unwrap_or((&name, ""));
                        loss.affected_devices
                            .insert(owner.to_owned(), at.path.clone());
                    }
                }
            }
            if before.len() == after.len() {
                continue;
            }
            let reverse_before = self.forwarding_closure([at.clone()], false, false)?;
            let reverse_after = self.forwarding_closure([at.clone()], false, true)?;
            for peer in before.keys().filter(|peer| !after.contains_key(*peer)) {
                // A pair stays connected if either direction survives. When both
                // directions were lost, count it at the lesser of its two ends.
                if reverse_after.contains(peer) || (reverse_before.contains(peer) && peer < &at) {
                    continue;
                }
                if self.failed_vertices.contains(&at) || self.failed_vertices.contains(peer) {
                    loss.failed_pairs += 1;
                } else {
                    loss.lost_pairs += 1;
                }
            }
        }
        loss.failed_members.sort();
        Ok(Some(loss))
    }

    /// Original pairs with a removed member are not lost pairs between survivors. Identify
    /// the original physical components through addressed probes and count both kinds separately.
    pub fn removed(
        &self,
        engine: &mut Engine,
        suppliers: &sources::Suppliers,
        list_members: bool,
    ) -> Result<Removed> {
        self.removed_from(self.terms, engine, suppliers, list_members)
    }

    /// Identify removed members in the supplied policy projection of this physical graph.
    pub fn removed_from(
        &self,
        terms: &[LocalGraph],
        engine: &mut Engine,
        suppliers: &sources::Suppliers,
        list_members: bool,
    ) -> Result<Removed> {
        let removed: Vec<_> = self.failed_vertices.iter().cloned().collect();
        if removed.is_empty() {
            return Ok(Removed::default());
        }
        let original = probe(self.graphs, terms, engine, &[], &removed);
        let mut report = Removed::default();
        let mut groups = BTreeMap::<Counts, (u128, BTreeMap<Domain, u128>)>::new();
        for (at, total) in removed.iter().zip(original) {
            let member = terminal_member(self.graphs, &self.topology, at)?;
            if let Some((domain, false)) = member {
                if suppliers.count(&total, domain) == 0 {
                    report.already_unsupplied += 1;
                } else if list_members {
                    report.supplied_members.push(
                        self.topology
                            .name(at)
                            .context("a failed member has no stored name")?,
                    );
                }
            }
            let (vertices, members) = groups.entry(total).or_default();
            *vertices += 1;
            if let Some((domain, _)) = member {
                *members.entry(domain).or_default() += 1;
                *report.endpoints.entry(domain).or_default() += 1;
            }
        }
        let pairs = |n: u128| n * n.saturating_sub(1) / 2;
        for (counts, (vertices, members)) in groups {
            if counts.get(&PHYSICAL) == Some(&vertices) {
                report.whole_components += 1;
            }
            for (domain, removed) in members {
                let count = counts.get(&(KIND_ENDPOINT, domain)).copied().unwrap_or(0);
                let survivors = count.checked_sub(removed).context(
                    "physical cut removed more endpoints than its original component contained",
                )?;
                report.required_pairs += pairs(count) - pairs(survivors);
            }
        }
        Ok(report)
    }

    /// Only terminals incident to a failed edge can lose their last *baseline-live* neighbor.
    /// A neighbor is live when its side of the baseline graph without the queried vertex holds a
    /// domain member, or when the original component held none at all (the flat LiveNeighbors rule).
    pub fn newly_isolated(&self, engine: &mut Engine, original: &[Counts]) -> u128 {
        let has_member = |counts: &Counts| {
            counts
                .keys()
                .any(|(kind, _)| matches!(*kind, KIND_ENDPOINT | KIND_SOURCE))
        };
        let mut isolated = 0;
        for (at, counts) in self.adjacent.iter().zip(original) {
            let incident: Vec<_> = self
                .topology
                .incidents(at)
                .into_iter()
                .filter(|hop| hop.terminal != *at)
                .collect();
            let live = if has_member(counts) {
                let removed: Vec<_> = self
                    .topology
                    .equivalents(at)
                    .into_iter()
                    .map(|at| Addr {
                        path: at.path,
                        target: Target::Vertex(at.vertex),
                    })
                    .collect();
                let neighbors: Vec<_> = incident.iter().map(|hop| hop.terminal.clone()).collect();
                probe(self.graphs, self.terms, engine, &removed, &neighbors)
                    .iter()
                    .map(has_member)
                    .collect::<Vec<_>>()
            } else {
                vec![true; incident.len()]
            };
            if live.iter().any(|&value| value)
                && incident
                    .iter()
                    .zip(live)
                    .all(|(hop, live)| !live || self.edge_failed(hop))
            {
                isolated += 1;
            }
        }
        isolated
    }
}

pub fn inferred_cut_members(graphs: &LocalGraphs) -> Result<u128> {
    let scope = graphs.inferred_nic_incidence();
    anyhow::ensure!(
        scope.uncabled_nics_are_isolated(),
        "cannot infer reachability for this saved cut: {} compute NIC(s) lack proved cable attachment",
        scope.unattached
    );
    // An isolated NIC already occupies a singleton physical component. Its
    // shared marker contributes no pairs or suppliers in any other component.
    Ok(scope.attached + scope.unattached)
}

/// Resolve the two representations of a named connection to the physical cut they share.
pub fn connection_cuts(
    graphs: &LocalGraphs,
    model: &fabric_model::normalized::Model,
    cables: &[String],
) -> Result<(Vec<Addr>, RouteFailures)> {
    let mut cuts = Vec::new();
    let mut physical_cables = Vec::new();
    let mut failures = RouteFailures::default();
    let mut distances = None;
    for name in cables {
        if let Some((path, _, conductor)) = graphs.resolve_conductor(name) {
            let distances = distances.get_or_insert_with(|| Distances::new(graphs));
            for &vertex in &conductor.vertices {
                failures.remove_vertex(
                    distances,
                    &Terminal {
                        path: path.clone(),
                        vertex,
                    },
                );
                cuts.push(Addr {
                    path: path.clone(),
                    target: Target::Vertex(vertex),
                });
            }
        } else {
            physical_cables.push(name.clone());
        }
    }
    failures.add_named_cables(graphs, model, &physical_cables)?;
    cuts.extend(failures.edge_cuts().flat_map(|(path, edges)| {
        edges.iter().map(move |&edge| Addr {
            path: path.clone(),
            target: Target::Edge(edge),
        })
    }));
    Ok((cuts, failures))
}

/// Required pairs of surviving members that a cut disconnects.
pub fn lost_required_pairs(before: &Summary, after: &Summary, removed: &Removed) -> Result<u128> {
    let mut lost = 0;
    for (&key, &count) in before
        .closed_counts
        .iter()
        .filter(|(key, _)| key.0 == KIND_ENDPOINT)
    {
        anyhow::ensure!(
            after.closed_counts.get(&key).copied().unwrap_or(0)
                + removed.endpoints.get(&key.1).copied().unwrap_or(0)
                == count,
            "this cut removes required terminals, whose losses the stored simulator cannot yet separate from surviving terminal pairs"
        );
        let was = before.root_pairs().get(&key).copied().unwrap_or_default();
        let now = after.root_pairs().get(&key).copied().unwrap_or_default();
        lost += was
            .checked_sub(now)
            .context("a physical cut added connected pairs")?;
    }
    lost.checked_sub(removed.required_pairs)
        .context("removed terminal pairs exceed the originally connected pairs lost")
}

pub fn count_vertices(summary: &Summary) -> u128 {
    summary.closed_counts.get(&PHYSICAL).copied().unwrap_or(0)
}

pub fn components(summary: &Summary) -> u128 {
    summary
        .closed_by_counts
        .iter()
        .filter(|(counts, _)| counts.contains_key(&PHYSICAL))
        .map(|(_, count)| count)
        .sum::<u128>()
}

pub fn lost_physical_pairs(before: &Summary, after: &Summary) -> Result<u128> {
    before
        .root_pairs()
        .get(&PHYSICAL)
        .copied()
        .unwrap_or(0)
        .checked_sub(after.root_pairs().get(&PHYSICAL).copied().unwrap_or(0))
        .context("a physical cut added connected graph vertex pairs")
}

/// Physical cut facts shared by source-free queries, built once from normalized rows.
pub struct CableCutIndex {
    pub graphs: LocalGraphs,
    pub suppliers: sources::Suppliers,
    pub inferred_nics: Option<u128>,
}

impl CableCutIndex {
    pub fn new(stored: &crate::model_store::StoredModel) -> Result<Self> {
        Self::with_graph(stored, &stored.graph)
    }

    pub fn with_graph(
        stored: &crate::model_store::StoredModel,
        graph: &super::TermGraphs,
    ) -> Result<Self> {
        use super::local_graph::rows_for_physical_cuts;
        use fabric_model::stage_timing::mark;
        let (mut rows, inferred) = rows_for_physical_cuts(&stored.model, graph)?;
        mark("simulate_read_incidence");
        let suppliers = sources::annotate(stored, &mut rows);
        mark("simulate_annotate_suppliers");
        let graphs = LocalGraphs::from_owned_rows(rows, i64::from(stored.model.root.0))?;
        mark("simulate_compose_incidence");
        let inferred_nics = inferred
            .then(|| inferred_cut_members(&graphs))
            .transpose()?;
        Ok(Self {
            graphs,
            suppliers,
            inferred_nics,
        })
    }

    /// Evaluate a named physical cut against the original topology.
    pub fn cut(
        &self,
        model: &fabric_model::normalized::Model,
        cable: &str,
    ) -> Result<CableCutCounts> {
        let graphs = &self.graphs;
        let (cuts, _) = connection_cuts(graphs, model, &[cable.to_owned()])?;
        let mut terms = graphs.physical_terms();
        terms[graphs.root].ports.clear();
        let impact = NamedCableImpact::new(graphs, &terms, &cuts)
            .context("the selected cable has an unresolved physical endpoint")?;
        let mut engine = Engine::default();
        let before = engine.summarize(&terms, graphs.root, &[]);
        verify_inferred_members(&before, self.inferred_nics)?;
        let after = engine.summarize(&terms, graphs.root, &impact.cuts);
        let removed = impact.removed(&mut engine, &self.suppliers, false)?;
        let lost_pairs = lost_physical_pairs(&before, &after)?;
        let isolated_vertices = if lost_pairs == 0
            && impact.failed_vertices.is_empty()
            && impact
                .adjacent
                .iter()
                .all(|at| impact.topology.complete_incidents(at).is_some())
        {
            // An edge cut with no lost physical pairs keeps each component intact.
            // A surviving simple path to a member starts with a baseline-live
            // neighbor. In a component with no members, every neighbor is live.
            // If the vertex itself is the sole member, it had no live neighbors.
            fabric_model::stage_timing::mark("simulate_zero_pair_loss_isolation");
            0
        } else {
            fabric_model::stage_timing::mark("simulate_isolation_probes");
            let original = probe(graphs, &terms, &mut engine, &[], &impact.adjacent);
            impact.newly_isolated(&mut engine, &original)
        };
        let healthy = components(&before);
        let remaining = components(&after);
        Ok(CableCutCounts {
            total_vertices: count_vertices(&before).try_into()?,
            isolated_vertices: isolated_vertices.try_into()?,
            lost_pairs: lost_pairs.try_into()?,
            lost_required_pairs: match impact.forwarding_loss(&self.suppliers)? {
                Some(loss) => loss.lost_pairs,
                None => lost_required_pairs(&before, &after, &removed)?,
            }
            .try_into()?,
            original_components: healthy.try_into()?,
            resulting_components: remaining.try_into()?,
            causes_partition: remaining
                > healthy
                    .checked_sub(removed.whole_components)
                    .context("removed components exceed the healthy component count")?,
        })
    }
}

pub fn verify_inferred_members(summary: &Summary, inferred: Option<u128>) -> Result<()> {
    if let Some(nics) = inferred {
        anyhow::ensure!(
            summary
                .closed_counts
                .get(&(KIND_ENDPOINT, 0))
                .copied()
                .unwrap_or(0)
                == nics,
            "the inferred NIC count disagrees with the stored graph's endpoint weight"
        );
    }
    Ok(())
}

pub struct CableCutCounts {
    pub total_vertices: u64,
    pub isolated_vertices: u64,
    pub lost_pairs: u64,
    pub lost_required_pairs: u64,
    pub original_components: usize,
    pub resulting_components: usize,
    pub causes_partition: bool,
}
