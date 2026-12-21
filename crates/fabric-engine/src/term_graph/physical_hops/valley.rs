//! Directed route alternatives over the shared up/down automaton.

use super::{
    collect_paths, connected_with_cuts, measure_all, Distances, Metric, Neighbor, ShortestPaths,
    Terminal, ValleyDistanceField, ValleyLabels, INF,
};
use crate::term_graph::{
    connectivity::TermId,
    local_graph::{BoundarySlot, End, Path, PhysicalKind, TierRole, VClass, VertexInfo},
};
use anyhow::{ensure, Context, Result};
use fabric_analysis::valley_free_summary::{enter, VertexClass, STATES};
use fabric_analysis::RoutingError;
use fabric_model::normalized::{absolutize_str, Model, RowKey, Table};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ValleyState {
    at: Terminal,
    slot: usize,
}

/// Intern only routing states reached from the requested domain sources.
#[derive(Default)]
struct ValleyStates {
    state_ids: BTreeMap<(ValleyState, bool), usize>,
    states: Vec<(ValleyState, bool)>,
    edges: Vec<Option<Vec<usize>>>,
    physical_ids: BTreeMap<Terminal, usize>,
    vertices: Vec<Terminal>,
    vertex_ids: Vec<usize>,
}

impl ValleyStates {
    fn intern(&mut self, state: ValleyState, first: bool) -> usize {
        let key = (state, first);
        if let Some(&id) = self.state_ids.get(&key) {
            return id;
        }
        let terminal = &key.0.at;
        let vertex = *self
            .physical_ids
            .entry(terminal.clone())
            .or_insert_with(|| {
                let id = self.vertices.len();
                self.vertices.push(terminal.clone());
                id
            });
        let id = self.states.len();
        self.state_ids.insert(key.clone(), id);
        self.states.push(key);
        self.vertex_ids.push(vertex);
        self.edges.push(None);
        id
    }

    fn expand(
        &mut self,
        id: usize,
        topology: &Distances<'_>,
        class: &mut impl FnMut(&Terminal) -> Option<VertexClass>,
    ) -> Option<()> {
        if self.edges[id].is_none() {
            let (state, first) = &self.states[id];
            let successors = topology.valley_successors_with_classes(state, *first, class)?;
            self.edges[id] = Some(
                successors
                    .into_iter()
                    .map(|state| self.intern(state, false))
                    .collect(),
            );
        }
        Some(())
    }
}

/// Reached policy states and the physical NICs in declaration order. A source
/// has its own initial state so an endpoint can start a walk without forwarding one.
pub struct ValleyDomainRoutes {
    edges: Vec<Vec<usize>>,
    physical: Vec<usize>,
    vertices: usize,
    sources: Vec<usize>,
}

impl ValleyDomainRoutes {
    /// Distances to the later members, in the original order. Multiple policy
    /// states can reach a physical terminal. BFS encounters its shortest one first.
    pub fn distances_after(&self, source: usize) -> Option<Vec<Option<u32>>> {
        let root = *self.sources.get(source)?;
        let mut seen = vec![false; self.edges.len()];
        let mut distances = vec![None; self.vertices];
        let mut pending = VecDeque::from([(root, 0u32)]);
        seen[root] = true;
        while let Some((state, hops)) = pending.pop_front() {
            distances[self.physical[state]].get_or_insert(hops);
            for &next in &self.edges[state] {
                if !std::mem::replace(&mut seen[next], true) {
                    pending.push_back((next, hops.checked_add(1)?));
                }
            }
        }
        Some(
            self.sources[source + 1..]
                .iter()
                .map(|&state| distances[self.physical[state]])
                .collect(),
        )
    }
}

const LOCAL_VALLEY_STATE_LIMIT: usize = 4096;

mod rank_components;
mod tier_order;

type ScopedSeed<'a> = (&'a [(usize, u64)], u32, ValleyLabels);

impl Distances<'_> {
    /// Label a childless quotient from reached local routing states. A
    /// ranked center can seed its own DOWN state. A non-transiting endpoint
    /// must seed the states reached by its first real hops.
    pub fn seeded_valley_leaf_field(
        &mut self,
        term: TermId,
        seeds: &[(u32, ValleyLabels)],
    ) -> Result<ValleyDistanceField> {
        let local = self
            .graphs
            .terms
            .get(term)
            .context("valley profile addresses an unknown term")?;
        ensure!(
            self.cuts.is_none() && local.children.is_empty(),
            "a leaf valley profile requires an intact childless term"
        );
        ensure!(
            self.graphs.info[term]
                .iter()
                .all(|info| stored_class(info).is_some()),
            "the leaf has a vertex without a valley-free role"
        );
        ensure!(
            seeds.iter().all(|&(vertex, _)| vertex < local.vertices),
            "valley profile seed addresses a missing local vertex"
        );
        self.compose_valley_field(term, seeds, &[])
    }

    /// Compute exact local labels from reached states, allowing excursions
    /// into and back out of children. Seeds address this term's vertices.
    pub fn seeded_valley_field(
        &mut self,
        term: TermId,
        seeds: &[(u32, ValleyLabels)],
    ) -> Result<ValleyDistanceField> {
        let local = self
            .graphs
            .terms
            .get(term)
            .context("valley profile addresses an unknown term")?;
        ensure!(
            self.cuts.is_none(),
            "a valley profile requires an intact graph"
        );
        ensure!(
            seeds.iter().all(|&(vertex, _)| vertex < local.vertices),
            "valley profile seed addresses a missing local vertex"
        );
        self.check_valley_roles_from(term, None, true)?;
        self.compose_valley_field(term, seeds, &[])
    }

    /// Whether the held graph has a role for every local routing vertex.
    pub fn supports_valley_profiles(&self) -> bool {
        self.cuts.is_none() && self.check_valley_roles(None, true).is_ok()
    }

    /// Reached states for a route starting at an owned terminal. Allow the
    /// first physical hop out of a non-transiting endpoint.
    pub fn valley_profile_seeds(
        &self,
        terminal: &Terminal,
    ) -> Option<Vec<(Terminal, ValleyLabels)>> {
        let start = self.owned(terminal.clone())?;
        let class = self.own_valley_class(&start)?;
        let slot = class.start_last();
        let mut labels = [None; STATES];
        labels[slot] = Some(0);
        let mut sources = vec![(start.clone(), labels)];
        if !class.transits() {
            for (next, _) in self.valley_successors(&ValleyState { at: start, slot }, true)? {
                let mut labels = [None; STATES];
                labels[next.slot] = Some(1);
                sources.push((next.at, labels));
            }
        }
        Some(sources)
    }

    /// Seed a ranked center in the descending phase. Every resulting route
    /// can be reversed into an ascending arm to the same center.
    pub fn descending_profile_seed(&self, terminal: &Terminal) -> Option<(Terminal, ValleyLabels)> {
        let terminal = self.owned(terminal.clone())?;
        let class @ VertexClass::Rank(_) = self.own_valley_class(&terminal)? else {
            return None;
        };
        let mut labels = [None; STATES];
        labels[4 + class.start_last()] = Some(0);
        Some((terminal, labels))
    }

    /// Exact labels along one placement chain from reached states at
    /// concrete terminals. Marked placements retain their local seeds.
    pub fn seeded_valley_fields_from(
        &mut self,
        marks: &[(Terminal, ValleyLabels)],
        scope: &[(usize, u64)],
    ) -> Result<Vec<ValleyDistanceField>> {
        self.seeded_valley_term_fields_from(self.graphs.root, marks, scope)
    }

    /// The same profile within a closed local term. All addresses are
    /// relative; labels do not use the outer placements of this term.
    pub fn seeded_valley_term_fields_from(
        &mut self,
        root: TermId,
        marks: &[(Terminal, ValleyLabels)],
        scope: &[(usize, u64)],
    ) -> Result<Vec<ValleyDistanceField>> {
        ensure!(
            self.cuts.is_none(),
            "a valley profile requires an intact graph"
        );
        self.check_valley_roles_from(root, None, true)?;
        let mut term = root;
        for (terminal, _) in marks {
            self.validate_profile_address(term, terminal)?;
        }
        let mut boundary = Vec::new();
        let mut fields = Vec::new();
        for depth in 0..=scope.len() {
            let local_marks = marks
                .iter()
                .filter_map(|(terminal, labels)| {
                    terminal
                        .path
                        .strip_prefix(&scope[..depth])
                        .map(|path| (path, terminal.vertex, *labels))
                })
                .collect::<Vec<_>>();
            let field = self.compose_valley_field(term, &boundary, &local_marks)?;
            let Some(&(placement, cell)) = scope.get(depth) else {
                fields.push(field);
                return Ok(fields);
            };
            let child = self.graphs.terms[term]
                .children
                .get(placement)
                .filter(|child| cell < child.cells)
                .context("valley profile addresses a missing placement")?;
            let wire = child
                .runs
                .iter()
                .find(|run| cell >= run.start && cell - run.start < run.len)
                .context("valley profile addresses an unstored wire run")?;
            let ports = &self.graphs.terms[child.term].ports;
            ensure!(
                ports.len() == wire.wires.len(),
                "child boundary and wire ports differ"
            );
            let labels = field.wire_seeds(wire, cell)?;
            boundary = ports.iter().copied().zip(labels).collect();
            term = child.term;
            fields.push(field);
        }
        unreachable!("the loop returns the selected scope's field")
    }

    fn compose_valley_field(
        &mut self,
        term: TermId,
        seeds: &[(u32, ValleyLabels)],
        marks: &[ScopedSeed<'_>],
    ) -> Result<ValleyDistanceField> {
        let adjacency = self.own_adjacency(term, None, Metric::ValleyFree);
        let graphs = self.graphs;
        let local_marks = marks
            .iter()
            .filter(|(path, _, _)| path.is_empty())
            .map(|&(_, vertex, labels)| (vertex, labels));
        let mut labels = measure_all(
            &adjacency,
            seeds
                .iter()
                .copied()
                .chain(local_marks)
                .flat_map(|(vertex, labels)| {
                    labels
                        .into_iter()
                        .enumerate()
                        .filter_map(move |(state, distance)| {
                            distance.map(|distance| ((vertex as usize) * STATES + state, distance))
                        })
                }),
        );
        let mut child_marks = BTreeMap::<(usize, u64), Vec<ScopedSeed<'_>>>::new();
        for &(path, vertex, labels) in marks {
            if let Some((&holder, tail)) = path.split_first() {
                child_marks
                    .entry(holder)
                    .or_default()
                    .push((tail, vertex, labels));
            }
        }
        loop {
            let field = ValleyDistanceField::from_distances(&labels);
            let mut changed = false;
            for (placement, child) in graphs.terms[term].children.iter().enumerate() {
                let boundary = &graphs.terms[child.term].ports;
                for wire_run in &child.runs {
                    ensure!(
                        wire_run.wires.len() == boundary.len(),
                        "child boundary and wire ports differ"
                    );
                    for span in field.wire_seed_runs(wire_run)? {
                        let mut cuts = BTreeSet::from([span.cells.start, span.cells.end]);
                        let mark_span = (placement, span.cells.start)..(placement, span.cells.end);
                        for (&(_, cell), _) in child_marks.range(mark_span) {
                            cuts.extend([cell, cell + 1]);
                        }
                        let seeds = boundary
                            .iter()
                            .copied()
                            .zip(span.seeds)
                            .filter(|(_, labels)| labels.iter().any(Option::is_some))
                            .collect::<Vec<_>>();
                        let mut from = span.cells.start;
                        for to in cuts.into_iter().skip(1) {
                            let marks = child_marks
                                .get(&(placement, from))
                                .map_or(&[][..], Vec::as_slice);
                            if seeds.is_empty() && marks.is_empty() {
                                from = to;
                                continue;
                            }
                            let child_field =
                                self.compose_valley_field(child.term, &seeds, marks)?;
                            changed |= feed_child_labels(
                                boundary,
                                wire_run,
                                from..to,
                                &child_field,
                                &mut labels,
                            )?;
                            from = to;
                        }
                    }
                }
            }
            if !changed {
                return Ok(field);
            }
            // All fed-back labels stand for actual paths. Reclosed parent
            // labels can in turn improve other children or another entry to
            // the same child. With no improvements, all route steps are closed.
            labels = measure_all(
                &adjacency,
                labels.into_iter().enumerate().filter(|&(_, d)| d != INF),
            );
        }
    }

    /// Reject unranked switches before routing, as the flat policy does.
    pub fn check_valley_tiers(&self, model: &Model) -> Result<()> {
        self.check_valley_roles(Some(model), false)
    }

    /// An exhausted valley-free search needs no untiered-forwarder explanation
    /// when the stored roles are complete and all possible hubs are ranked.
    pub fn has_ranked_forwarding(&self) -> bool {
        self.check_valley_roles(None, true).is_ok()
            && self.graphs.info.iter().enumerate().all(|(term, vertices)| {
                vertices[..self.graphs.own_vertices[term] as usize]
                    .iter()
                    .all(|info| {
                        !matches!(
                            info.physical_kind,
                            PhysicalKind::Crossbar | PhysicalKind::Net
                        ) || matches!(stored_class(info), Some(VertexClass::Rank(_)))
                    })
            })
    }

    /// Derive a sparse graph of the complete, uniquely owned policy states
    /// reachable from these sources. Resolve placement-specific roles before
    /// reusing transitions for other source NICs in the same domain.
    pub fn valley_domain_routes(
        &self,
        members: &[Terminal],
        mut owner: impl FnMut(&Terminal) -> Option<VertexClass>,
    ) -> Option<ValleyDomainRoutes> {
        if members.len() < 2 || self.cuts.is_some() {
            return None;
        }
        let mut class = |at: &Terminal| self.own_valley_class(at).or_else(|| owner(at));
        let mut network = ValleyStates::default();
        let mut sources = Vec::with_capacity(members.len());
        for member in members {
            let at = self.owned(member.clone())?;
            if !self.has_unique_owned_address(&at) {
                return None;
            }
            let slot = class(&at)?.start_last();
            sources.push(network.intern(ValleyState { at, slot }, true));
        }
        let mut state = 0;
        while state < network.states.len() {
            network.expand(state, self, &mut class)?;
            state += 1;
        }
        Some(ValleyDomainRoutes {
            edges: network.edges.into_iter().collect::<Option<_>>()?,
            physical: network.vertex_ids,
            vertices: network.vertices.len(),
            sources,
        })
    }

    /// Count the in-domain pairs that lose every policy-admissible route under each
    /// single physical vertex failure. Distinct routing states at the same terminal
    /// fail together. At a merge only vertices common to every reaching walk survive.
    pub fn single_failure_pairs(
        &self,
        domains: &[Vec<Terminal>],
    ) -> Option<BTreeMap<Terminal, (u128, u128)>> {
        if self.cuts.is_some() {
            return None;
        }
        let mut network = ValleyStates::default();
        let mut count = BTreeMap::new();
        let directed = self.graphs.has_directed_edges();
        for domain in domains {
            let mut first_direction = BTreeMap::new();
            for (i, from) in domain.iter().enumerate() {
                let first_target = if directed { 0 } else { i + 1 };
                if first_target == domain.len() {
                    break;
                }
                if !self.has_unique_owned_address(from) {
                    return None;
                }
                let start = ValleyState {
                    slot: self.own_valley_class(from)?.start_last(),
                    at: from.clone(),
                };
                let root = network.intern(start, true);
                let mut unavoidable =
                    BTreeMap::from([(root, BTreeSet::from([network.vertex_ids[root]]))]);
                let mut queue = VecDeque::from([root]);
                while let Some(id) = queue.pop_front() {
                    network.expand(id, self, &mut |at| self.own_valley_class(at))?;
                    let held = unavoidable.get(&id)?.clone();
                    for &child in network.edges[id].as_ref()? {
                        use std::collections::btree_map::Entry;
                        let own = network.vertex_ids[child];
                        match unavoidable.entry(child) {
                            Entry::Vacant(slot) => {
                                let mut path = held.clone();
                                path.insert(own);
                                slot.insert(path);
                                queue.push_back(child);
                            }
                            Entry::Occupied(mut slot) => {
                                let prev = slot.get().len();
                                slot.get_mut().retain(|v| *v == own || held.contains(v));
                                if slot.get().len() != prev {
                                    queue.push_back(child);
                                }
                            }
                        }
                    }
                }
                for (j, to) in domain.iter().enumerate().skip(first_target) {
                    if i == j {
                        continue;
                    }
                    let mut sets = (0..STATES).filter_map(|slot| {
                        let state = ValleyState {
                            slot,
                            at: to.clone(),
                        };
                        network
                            .state_ids
                            .get(&(state, false))
                            .and_then(|id| unavoidable.get(id))
                    });
                    let mut shared = sets.next().cloned();
                    if let Some(shared) = &mut shared {
                        for set in sets {
                            shared.retain(|v| set.contains(v));
                        }
                    }
                    // A failed vertex must interrupt all routes in both directions of the pair.
                    if directed && i < j {
                        if let Some(shared) = shared {
                            first_direction.insert((i, j), shared);
                        }
                        continue;
                    }
                    if let Some(mut reverse) = first_direction.remove(&(j, i)) {
                        if let Some(forward) = shared {
                            reverse.retain(|v| forward.contains(v));
                        }
                        shared = Some(reverse);
                    }
                    let Some(shared) = shared else { continue };
                    count.entry(from.clone()).or_insert((0u128, 0u128)).1 += 1;
                    count.entry(to.clone()).or_insert((0u128, 0u128)).1 += 1;
                    for id in shared {
                        let at = &network.vertices[id];
                        if at != from && at != to {
                            count.entry(at.clone()).or_default().0 += 1;
                        }
                    }
                }
            }
        }
        Some(count)
    }

    /// Decide valley-free reachability within a complete local state component.
    /// An unresolved role or incidence, an ambiguous owned address, or the
    /// state budget leaves the query for the general reader.
    pub fn bounded_valley_reaches(&self, from: &Terminal, to: &Terminal) -> Option<bool> {
        let from = self.owned(from.clone())?;
        let to = self.owned(to.clone())?;
        if !self.has_unique_owned_address(&from) || !self.has_unique_owned_address(&to) {
            return None;
        }
        if self
            .cuts
            .is_some_and(|cuts| cuts.terminal_failed(&from) || cuts.terminal_failed(&to))
        {
            return Some(false);
        }
        let start = ValleyState {
            slot: self.own_valley_class(&from)?.start_last(),
            at: from,
        };
        let mut seen = BTreeSet::from([start.clone()]);
        let mut pending = vec![(start, true)];
        while let Some((state, first)) = pending.pop() {
            if state.at == to {
                return Some(true);
            }
            for next in self.complete_valley_successors(&state, first)? {
                if seen.insert(next.clone()) {
                    if seen.len() > LOCAL_VALLEY_STATE_LIMIT {
                        return None;
                    }
                    pending.push((next, false));
                }
            }
        }
        Some(false)
    }

    /// Shortest accepted hop counts from one terminal to ordered point targets.
    /// A search that exhausts its reached states proves every remaining target
    /// unreachable. Ambiguous ownership, incomplete incidence and the state
    /// limit leave the result to the composed route reader.
    pub fn bounded_valley_distances(
        &self,
        from: &Terminal,
        targets: &[Terminal],
    ) -> Option<Vec<Option<u32>>> {
        if self.cuts.is_some() {
            return None;
        }
        self.valley_distances_with(from, targets, Some(LOCAL_VALLEY_STATE_LIMIT), |at| {
            self.own_valley_class(at)
        })
    }

    /// Exact distances from this source when a placement's physical owner
    /// supplies a routing role absent from its reusable vertex definition.
    pub fn valley_distances_by_owner(
        &self,
        from: &Terminal,
        targets: &[Terminal],
        mut owner: impl FnMut(&Terminal) -> Option<VertexClass>,
    ) -> Option<Vec<Option<u32>>> {
        self.valley_distances_with(from, targets, None, |at| {
            self.own_valley_class(at).or_else(|| owner(at))
        })
    }

    fn valley_distances_with(
        &self,
        from: &Terminal,
        targets: &[Terminal],
        limit: Option<usize>,
        mut role: impl FnMut(&Terminal) -> Option<VertexClass>,
    ) -> Option<Vec<Option<u32>>> {
        let from = self.owned(from.clone())?;
        if !self.has_unique_owned_address(&from) {
            return None;
        }
        let mut remaining = BTreeMap::<_, Vec<usize>>::new();
        for (index, target) in targets.iter().enumerate() {
            let target = self.owned(target.clone())?;
            if !self.has_unique_owned_address(&target) {
                return None;
            }
            remaining.entry(target).or_default().push(index);
        }
        let start = ValleyState {
            slot: role(&from)?.start_last(),
            at: from,
        };
        let mut result = vec![None; targets.len()];
        let mut seen = BTreeSet::from([start.clone()]);
        let mut pending = VecDeque::from([(start, 0)]);
        while let Some((state, hops)) = pending.pop_front() {
            if let Some(indices) = remaining.remove(&state.at) {
                for index in indices {
                    result[index] = Some(hops);
                }
            }
            if remaining.is_empty() {
                break;
            }
            for next in self.valley_successors_with_classes(&state, hops == 0, &mut role)? {
                if seen.insert(next.clone()) {
                    if limit.is_some_and(|limit| seen.len() > limit) {
                        return None;
                    }
                    pending.push_back((next, hops + 1));
                }
            }
        }
        Some(result)
    }

    fn has_unique_owned_address(&self, at: &Terminal) -> bool {
        self.equivalents(at)
            .iter()
            .all(|alias| alias == at || !self.is_owned(alias))
    }

    fn complete_valley_successors(
        &self,
        state: &ValleyState,
        first: bool,
    ) -> Option<Vec<ValleyState>> {
        self.valley_successors_with_classes(state, first, |at| self.own_valley_class(at))
    }

    fn valley_successors_with_classes(
        &self,
        state: &ValleyState,
        first: bool,
        mut role: impl FnMut(&Terminal) -> Option<VertexClass>,
    ) -> Option<Vec<ValleyState>> {
        if !first && !role(&state.at)?.transits() {
            return Some(Vec::new());
        }
        let mut next = Vec::new();
        for hop in self.complete_forwarding(&state.at, false)? {
            if !self.has_unique_owned_address(&hop.terminal) {
                return None;
            }
            let class = role(&hop.terminal)?;
            if let Some((phase, rank)) = enter(class, state.slot / 4, state.slot % 4) {
                next.push(ValleyState {
                    at: hop.terminal,
                    slot: phase * 4 + rank,
                });
            }
        }
        Some(next)
    }

    fn check_valley_roles(&self, model: Option<&Model>, require_complete: bool) -> Result<()> {
        self.check_valley_roles_from(self.graphs.root, model, require_complete)
    }

    fn check_valley_roles_from(
        &self,
        root: TermId,
        model: Option<&Model>,
        require_complete: bool,
    ) -> Result<()> {
        let mut missing = false;
        let mut unranked_switch = false;
        let mut seen = BTreeSet::new();
        let mut pending = vec![root];
        while let Some(term) = pending.pop() {
            if !seen.insert(term) {
                continue;
            }
            for info in &self.graphs.info[term][..self.graphs.own_vertices[term] as usize] {
                if stored_class(info).is_some() {
                    continue;
                }
                missing |= require_complete
                    || info.class == VClass::Switching
                    || info.tier == Some(TierRole::Other);
                unranked_switch |=
                    info.class == VClass::Switching && info.tier == Some(TierRole::Other);
            }
            pending.extend(
                self.graphs.terms[term]
                    .children
                    .iter()
                    .map(|child| child.term),
            );
        }
        if unranked_switch {
            if let Some(tier) =
                model.and_then(|model| tier_order::first_generic_tier(model, self.graphs, &seen))
            {
                return Err(RoutingError::UnrankedTier { tier }.into());
            }
        }
        ensure!(
            !missing,
            "the sealed graph lacks a ranked or terminal role for valley-free routing"
        );
        Ok(())
    }

    /// An unranked hub on the uncut shortest physical route explains a valley-free no-path.
    /// Without a unique route, no first forwarder is certified in the flat search's order.
    pub fn unranked_forwarder_on_unique_path(
        &mut self,
        from: (&Terminal, &str),
        to: (&Terminal, &str),
        switch_owns_part: impl FnMut(&str) -> Option<bool>,
    ) -> Option<String> {
        if !self.has_unranked_forwarder() {
            return None;
        }
        let (from, to) = self.named_intact_terminals(from, to)?;
        let shortest = self.shortest_paths(&from, &to, 1);
        if !shortest.complete {
            return None;
        }
        self.first_unranked_forwarder(
            shortest.paths.first()?.iter().map(|step| &step.terminal),
            switch_owns_part,
        )
    }

    fn has_unranked_forwarder(&self) -> bool {
        self.graphs
            .info
            .iter()
            .zip(&self.graphs.own_vertices)
            .any(|(vertices, count)| {
                vertices[..*count as usize]
                    .iter()
                    .any(unranked_forwarding_hub)
            })
    }

    /// Name the first unranked forwarder when the two local searches meet.
    pub fn nearby_unranked_forwarder(
        &self,
        model: &Model,
        from: (&Terminal, &str),
        to: (&Terminal, &str),
        switch_owns_part: impl FnMut(&str) -> Option<bool>,
    ) -> Option<String> {
        let (from, to) = self.named_intact_terminals(from, to)?;
        let labels = self.nearby_distances_to(&from, &to, 5)?;
        self.forwarder_from_labels(
            model,
            from,
            &to,
            |peer| Some(labels.get(peer).copied()),
            false,
            switch_owns_part,
        )
    }

    /// Follow the shortest physical route in GraphIR vertex order. For distant
    /// terminals, compose the destination's boundary labels and reuse them
    /// across every neighbor inspected on the selected route.
    pub fn unranked_forwarder_on_shortest_path(
        &self,
        model: &Model,
        from: (&Terminal, &str),
        to: (&Terminal, &str),
        switch_owns_part: impl FnMut(&str) -> Option<bool>,
    ) -> Option<String> {
        let (from, to) = self.named_intact_terminals(from, to)?;
        if let Some(labels) = self.nearby_distances_to(&from, &to, 5) {
            return self.forwarder_from_labels(
                model,
                from,
                &to,
                |peer| Some(labels.get(peer).copied()),
                false,
                switch_owns_part,
            );
        }
        if !self.has_unranked_forwarder() {
            return None;
        }
        let root = self
            .undirected_field(self.graphs.root, &[], &[(&to.path, to.vertex)])
            .ok()?;
        let mut fields = BTreeMap::from([(Path::new(), root)]);
        self.forwarder_from_labels(
            model,
            from,
            &to,
            |peer| self.route_target_label(&to, peer, &mut fields).ok(),
            true,
            switch_owns_part,
        )
    }

    fn forwarder_from_labels(
        &self,
        model: &Model,
        mut at: Terminal,
        to: &Terminal,
        mut distance: impl FnMut(&Terminal) -> Option<Option<u32>>,
        certify_suffix: bool,
        mut switch_owns_part: impl FnMut(&str) -> Option<bool>,
    ) -> Option<String> {
        let unique = |at: &Terminal| {
            self.equivalents(at)
                .into_iter()
                .all(|other| other == *at || !self.is_owned(&other))
        };
        if certify_suffix && (!unique(&at) || !unique(to)) {
            return None;
        }
        let mut first = None;
        for remaining in (0..distance(&at)??).rev() {
            let mut peers = BTreeSet::new();
            for hop in self.complete_forwarding(&at, false)? {
                if distance(&hop.terminal)? == Some(remaining) {
                    if certify_suffix && !unique(&hop.terminal) {
                        return None;
                    }
                    peers.insert(hop.terminal);
                }
            }
            at = if peers.len() == 1 || first.is_some() {
                peers.into_iter().next()?
            } else {
                let mut ranked = BTreeMap::new();
                for peer in peers {
                    let index = crate::term_graph::vertex_order::vertex_index(
                        model,
                        self.graphs,
                        &peer,
                        &self.name(&peer)?,
                    )?;
                    if ranked.insert(index, peer).is_some() {
                        return None;
                    }
                }
                ranked.pop_first()?.1
            };
            if first.is_none() {
                first = self.unranked_forwarder_at(&at, &mut switch_owns_part)?;
                if first.is_some() && !certify_suffix {
                    return first;
                }
            }
        }
        // A local search certified the addresses in its two balls. With
        // composed labels, confirm the entire selected witness reaches the
        // named terminal through unambiguous owned addresses.
        (at == *to).then_some(first).flatten()
    }

    fn named_intact_terminals(
        &self,
        from: (&Terminal, &str),
        to: (&Terminal, &str),
    ) -> Option<(Terminal, Terminal)> {
        if self.cuts.is_some() {
            return None;
        }
        let (from_ref, from_name) = from;
        let (to_ref, to_name) = to;
        let from = self.owned(from_ref.clone())?;
        let to = self.owned(to_ref.clone())?;
        (self.name(&from)? == from_name && self.name(&to)? == to_name).then_some((from, to))
    }

    fn first_unranked_forwarder<'a>(
        &self,
        path: impl Iterator<Item = &'a Terminal>,
        mut switch_owns_part: impl FnMut(&str) -> Option<bool>,
    ) -> Option<String> {
        for at in path {
            if let Some(owner) = self.unranked_forwarder_at(at, &mut switch_owns_part)? {
                return Some(owner);
            }
        }
        None
    }

    fn unranked_forwarder_at(
        &self,
        at: &Terminal,
        switch_owns_part: &mut impl FnMut(&str) -> Option<bool>,
    ) -> Option<Option<String>> {
        let graphs = self.graphs;
        let info = &graphs.info[self.term_at(&at.path)][at.vertex as usize];
        if !unranked_forwarding_hub(info) {
            return Some(None);
        }
        let name = self.name(at)?;
        let part = name
            .strip_suffix("#net")
            .or_else(|| name.strip_suffix("#crossbar"))?;
        if graphs.resolve_conductor(part).is_some() || switch_owns_part(part)? {
            return Some(None);
        }
        Some(Some(part.to_owned()))
    }

    pub(super) fn valley_class(&mut self, term: TermId, vertex: u32) -> VertexClass {
        if let Some(&class) = self.valley_classes.get(&(term, vertex)) {
            return class;
        }
        let class = self
            .valley_vertex_info(term, vertex)
            .and_then(stored_class)
            .expect("the boundary fold requires complete stored roles");
        self.valley_classes.insert((term, vertex), class);
        class
    }

    fn valley_vertex_info(&self, term: TermId, vertex: u32) -> Option<&VertexInfo> {
        let graphs = self.graphs;
        let (mut at, mut own) = (term, vertex);
        if let Some(proxy) = graphs.proxy_address(term, vertex) {
            for (level, &cell) in proxy.path.iter().enumerate() {
                if let BoundarySlot::Pin(pin) = proxy.slot {
                    if let Some(&alias) = graphs.vertex_aliases[at].get(&End {
                        path: proxy.path[level..].to_vec(),
                        pin,
                    }) {
                        own = alias;
                        break;
                    }
                }
                at = *graphs.cell_child.get(at)?.get(cell as usize)?;
                if level + 1 == proxy.path.len() {
                    own = match proxy.slot {
                        BoundarySlot::Vertex(id) => id,
                        BoundarySlot::Pin(pin) => graphs.info[at]
                            [..graphs.own_vertices[at] as usize]
                            .iter()
                            .position(|info| info.pin == Some(pin))?
                            as u32,
                    };
                }
            }
        }
        graphs.info[at].get(own as usize)
    }

    fn own_valley_class(&self, terminal: &Terminal) -> Option<VertexClass> {
        stored_class(&self.graphs.info[self.term_at(&terminal.path)][terminal.vertex as usize])
    }

    /// Prove that one held physical walk obeys the routing policy. An
    /// unresolved role or an ambiguous owned address leaves it unproved.
    pub fn admits_valley_free_walk(&self, terminals: &[Terminal]) -> bool {
        let Some((source, rest)) = terminals.split_first() else {
            return false;
        };
        let unique_owned = |terminal: &Terminal| {
            let owned = self.owned(terminal.clone())?;
            self.equivalents(&owned)
                .iter()
                .all(|alias| alias == &owned || !self.is_owned(alias))
                .then_some(owned)
        };
        let Some(at) = unique_owned(source) else {
            return false;
        };
        let Some(class) = self.own_valley_class(&at) else {
            return false;
        };
        let mut state = ValleyState {
            at,
            slot: class.start_last(),
        };
        for (step, terminal) in rest.iter().enumerate() {
            let Some(target) = unique_owned(terminal) else {
                return false;
            };
            let Some(next) = self
                .valley_successors(&state, step == 0)
                .and_then(|successors| successors.into_iter().find(|(next, _)| next.at == target))
            else {
                return false;
            };
            state = next.0;
        }
        true
    }

    fn valley_successors(
        &self,
        from: &ValleyState,
        exempt: bool,
    ) -> Option<Vec<(ValleyState, Neighbor)>> {
        if !self.own_valley_class(&from.at)?.transits() && !exempt {
            return Some(Vec::new());
        }
        let mut successors = Vec::new();
        for hop in self.incidents_with_completeness(&from.at, Some(false)).0 {
            let class = self.own_valley_class(&hop.terminal)?;
            if let Some((phase, rank)) = enter(class, from.slot / 4, from.slot % 4) {
                successors.push((
                    ValleyState {
                        at: hop.terminal.clone(),
                        slot: phase * 4 + rank,
                    },
                    hop,
                ));
            }
        }
        Some(successors)
    }

    fn valley_remaining(&mut self, start: &ValleyState, to: &Terminal) -> u32 {
        let root = self.graphs.root;
        let marks = [
            (&start.at.path[..], start.at.vertex),
            (&to.path[..], to.vertex),
        ];
        let matrix = self.compose(
            root,
            &marks,
            self.cuts.map(|_| Path::new()).as_ref(),
            Metric::ValleyFree,
        );
        let base = self.graphs.terms[root].ports.len() * STATES;
        matrix[base + start.slot][base + STATES..base + 2 * STATES]
            .iter()
            .copied()
            .min()
            .unwrap_or(INF)
    }

    /// Return a proof when the whole first target layer fits in the local search.
    /// Stopping early without a proof leaves the composed state metric in charge.
    fn short_valley_paths(
        &mut self,
        start: &ValleyState,
        to: &Terminal,
        cap: usize,
    ) -> Option<ShortestPaths> {
        const MAX_HOPS: u32 = 4;
        let mut order = vec![start.clone()];
        let mut levels = BTreeMap::from([(start.clone(), 0)]);
        let mut target_layer = None;
        let mut head = 0;
        while let Some(at) = order.get(head) {
            let depth = levels[at];
            if target_layer.is_some_and(|limit| depth >= limit) {
                break;
            }
            if depth >= MAX_HOPS {
                return None;
            }
            if self
                .equivalents(&at.at)
                .iter()
                .any(|alias| alias != &at.at && self.is_owned(alias))
            {
                return None;
            }
            for (next, _) in self.valley_successors(at, head == 0)? {
                if self
                    .equivalents(&next.at)
                    .iter()
                    .any(|alias| alias != &next.at && self.is_owned(alias))
                {
                    return None;
                }
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    levels.entry(next.clone())
                {
                    entry.insert(depth + 1);
                    if &next.at == to {
                        target_layer = Some(depth + 1);
                    }
                    order.push(next);
                    if order.len() > LOCAL_VALLEY_STATE_LIMIT {
                        return None;
                    }
                }
            }
            head += 1;
        }
        let Some(limit) = target_layer else {
            return Some(ShortestPaths {
                paths: Vec::new(),
                complete: true,
            });
        };
        let mut reaches = BTreeSet::new();
        for at in order.into_iter().rev() {
            let depth = levels[&at];
            if depth == limit && &at.at == to
                || depth < limit
                    && self
                        .valley_successors(&at, depth == 0)
                        .expect("the shortest layer has typed roles")
                        .into_iter()
                        .any(|(next, _)| {
                            levels.get(&next) == Some(&(depth + 1)) && reaches.contains(&next)
                        })
            {
                reaches.insert(at);
            }
        }

        let mut cable_names = BTreeMap::new();
        let branches = |at: &ValleyState, left: u32| {
            let depth = limit - left;
            let successors = self
                .valley_successors(at, depth == 1)
                .expect("the shortest layer has typed roles")
                .into_iter()
                .filter(|(next, _)| levels.get(next) == Some(&depth) && reaches.contains(next));
            self.ordered_valley_hops(successors, &mut cable_names)
        };
        Some(collect_paths(start, limit, cap, branches))
    }

    fn ordered_valley_hops(
        &self,
        successors: impl Iterator<Item = (ValleyState, Neighbor)>,
        cable_names: &mut BTreeMap<(Path, u64), Option<String>>,
    ) -> Vec<(ValleyState, Neighbor)> {
        let mut states = BTreeMap::new();
        let mut hops = Vec::new();
        for (state, hop) in successors {
            states.insert((hop.owner.clone(), hop.edge), state);
            hops.push(hop);
        }
        self.ordered_hops(hops, cable_names)
            .into_iter()
            .map(|hop| {
                let state = states
                    .remove(&(hop.owner.clone(), hop.edge))
                    .expect("ordered hop has a state");
                (state, hop)
            })
            .collect()
    }

    /// Exact valley-free alternatives over the same physical failures as the any-routing query.
    /// The shared up/down automaton is composed across stored boundary summaries.
    pub fn valley_free_paths(
        &mut self,
        from: &Terminal,
        to: &Terminal,
        cap: usize,
    ) -> Result<ShortestPaths> {
        self.check_valley_roles(None, false)?;
        let empty = ShortestPaths {
            paths: Vec::new(),
            complete: true,
        };
        let (Some(from), Some(to)) = (self.owned(from.clone()), self.owned(to.clone())) else {
            return Ok(empty);
        };
        if self
            .cuts
            .is_some_and(|cuts| cuts.terminal_failed(&from) || cuts.terminal_failed(&to))
        {
            return Ok(empty);
        }
        if from == to || self.equivalents(&from).contains(&to) {
            return Ok(ShortestPaths {
                paths: vec![Vec::new()],
                complete: true,
            });
        }
        let start = self.own_valley_class(&from).map(|class| ValleyState {
            slot: class.start_last(),
            at: from.clone(),
        });
        if let Some(proved) = start
            .as_ref()
            .and_then(|start| self.short_valley_paths(start, &to, cap))
        {
            return Ok(proved);
        }
        if !connected_with_cuts(self.graphs, &from, &to, self.cuts) {
            return Ok(empty);
        }
        self.check_valley_roles(None, true)?;
        let start = start.expect("the boundary fold requires complete stored roles");
        let mut remaining = BTreeMap::new();
        let distance =
            |this: &mut Self, state: &ValleyState, known: &mut BTreeMap<ValleyState, u32>| {
                *known
                    .entry(state.clone())
                    .or_insert_with(|| this.valley_remaining(state, &to))
            };
        let Some(d) = self
            .valley_successors(&start, true)
            .expect("the boundary fold requires complete stored roles")
            .into_iter()
            .map(|(state, _)| distance(self, &state, &mut remaining).saturating_add(1))
            .filter(|&d| d < INF)
            .min()
        else {
            return Ok(empty);
        };
        let mut cable_names = BTreeMap::new();
        let branches = |at: &ValleyState, next_distance: u32| {
            let successors = self
                .valley_successors(at, next_distance + 1 == d)
                .expect("the boundary fold requires complete stored roles");
            let successors = successors
                .into_iter()
                .filter(|(state, _)| distance(self, state, &mut remaining) == next_distance)
                .collect::<Vec<_>>();
            self.ordered_valley_hops(successors.into_iter(), &mut cable_names)
        };
        Ok(collect_paths(&start, d, cap, branches))
    }
}

/// Push a quotient's output labels across the wires of its affine span.
fn feed_child_labels(
    boundary: &[u32],
    wires: &crate::term_graph::connectivity::WireRun,
    cells: std::ops::Range<u64>,
    field: &ValleyDistanceField,
    labels: &mut [u32],
) -> Result<bool> {
    let mut changed = false;
    for (&port, &wire) in boundary.iter().zip(&wires.wires) {
        let Some(wire) = wire else { continue };
        let values = field.labels(port);
        // A constant wire updates one parent vertex for the entire span.
        // A strided wire updates distinct local vertices of this quotient.
        let end = if wire.step == 0 {
            cells.start + 1
        } else {
            cells.end
        };
        for cell in cells.start..end {
            let vertex =
                i128::from(wire.base) + i128::from(wire.step) * i128::from(cell - wires.start);
            let vertex = usize::try_from(vertex).context("wire names a missing parent vertex")?;
            for (state, value) in values.iter().enumerate() {
                let label = &mut labels[vertex * STATES + state];
                if let Some(distance) = value.filter(|&distance| distance < *label) {
                    *label = distance;
                    changed = true;
                }
            }
        }
    }
    Ok(changed)
}

fn unranked_forwarding_hub(info: &VertexInfo) -> bool {
    matches!(
        info.physical_kind,
        PhysicalKind::Crossbar | PhysicalKind::Net
    ) && info.tier.is_none()
        && info.class != VClass::Passive
}

fn stored_class(info: &VertexInfo) -> Option<VertexClass> {
    Some(match (info.class, info.tier) {
        (VClass::Endpoint, _) => VertexClass::Endpoint,
        (VClass::Blocked, _) => VertexClass::Blocked,
        (VClass::Passive, _) => VertexClass::Passive,
        (_, Some(TierRole::Leaf)) => VertexClass::Rank(0),
        (_, Some(TierRole::Spine)) => VertexClass::Rank(1),
        (_, Some(TierRole::Core)) => VertexClass::Rank(2),
        _ => return None,
    })
}

/// Does a switch recorded at this placement own the requested part?
pub fn switch_at_owns_part(
    model: &Model,
    term: fabric_model::normalized::TermKey,
    placement: &str,
    part: &str,
) -> bool {
    let table = Table::Switches;
    let start = RowKey {
        term,
        table,
        key: String::new(),
    };
    model
        .rows
        .range(start..)
        .take_while(|(key, _)| key.term == term && key.table == table)
        .filter_map(|(_, row)| row["path"].as_str())
        .map(|path| absolutize_str(path, placement))
        .any(|path| {
            part == path
                || part
                    .strip_prefix(&path)
                    .is_some_and(|tail| tail.starts_with('/'))
        })
}
