//! When both ends attach directly at highest rank, a valley-free path
//! cannot leave that rank and climb back. The remaining connectivity is
//! an exact equivalence relation when NICs cannot forward between cables.
use super::{stored_class, Distances, VertexClass};
use crate::term_graph::{
    connectivity::{Addr, Engine, LocalGraph, Summary, TermId, WeightRun, KIND_ENDPOINT},
    local_graph::PortNode,
    network::single_attachments,
};
use anyhow::Result;
use fabric_model::affine::{try_for_each_join_n_with_singletons, AffN, AffineError, FamilyN};

const NIC: u8 = 1;
const PEAK: u8 = 2;
const PASSIVE: u8 = 4;
const REMOVED: u8 = 8;
const UNRESOLVED: u8 = 16;
const LOWER: u8 = 32;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Projection {
    PeakNics,
    UpperTransit,
    AllTransit,
}

impl Projection {
    fn edge(self, a: u8, b: u8, cable: bool) -> Option<bool> {
        if (a | b) & NIC != 0 && !cable {
            return None;
        }
        if self == Self::PeakNics {
            return retain(a, b);
        }
        if (a | b) & UNRESOLVED != 0 {
            return None;
        }
        let allowed = if self == Self::UpperTransit {
            PEAK | PASSIVE
        } else {
            PEAK | PASSIVE | LOWER | NIC
        };
        if a & allowed == 0 || b & allowed == 0 {
            return Some(false);
        }
        ((a | b) & !allowed == 0).then_some(true)
    }
}

const PERMITTED: u8 = NIC | PEAK | PASSIVE;

struct RoleSpans {
    spans: Vec<(u32, u8)>,
    vertices: usize,
}

impl RoleSpans {
    fn of(roles: impl IntoIterator<Item = u8>) -> Self {
        let mut spans: Vec<(u32, u8)> = Vec::new();
        let mut vertices = 0;
        for (vertex, role) in roles.into_iter().enumerate() {
            if spans.last().is_none_or(|&(_, prior)| prior != role) {
                spans.push((vertex as u32, role));
            }
            vertices += 1;
        }
        Self { spans, vertices }
    }

    fn at(&self, vertex: u32) -> u8 {
        self.spans[self.spans.partition_point(|&(start, _)| start <= vertex) - 1].1
    }

    fn of_weight_run(&self, run: &WeightRun) -> Result<u8> {
        let (mut dim, mut coeff): (Vec<_>, Vec<_>) = run.outer.iter().copied().unzip();
        dim.push(run.count);
        coeff.push(run.step);
        let column = AffN {
            base: run.base,
            coef: coeff,
        };
        let Some((lo, hi)) = column.bounds(&dim)? else {
            return Ok(0);
        };
        anyhow::ensure!(
            lo >= 0 && usize::try_from(hi)? < self.vertices,
            "policy image leaves its local quotient"
        );
        let start = self.spans.partition_point(|&(at, _)| i64::from(at) <= lo) - 1;
        let end = self.spans.partition_point(|&(at, _)| i64::from(at) <= hi);
        if end - start == 1 {
            return Ok(self.spans[start].1);
        }
        // Packed proxy boxes can include padding, so a bounding range alone
        // may appear to mix roles that the affine image never reaches.
        let mut mask = self.at(u32::try_from(run.base)?);
        let family = [FamilyN::new(dim, vec![column])];
        for (index, &(at, role)) in self.spans[start..end].iter().enumerate() {
            if mask & role != 0 {
                continue;
            }
            let first = i64::from(at).max(lo);
            let last = self
                .spans
                .get(start + index + 1)
                .map_or(hi, |&(at, _)| (i64::from(at) - 1).min(hi));
            if image_touches_span(&family, first, last)? {
                mask |= role;
            }
        }
        Ok(mask)
    }
}

fn image_touches_span(family: &[FamilyN], first: i64, last: i64) -> Result<bool> {
    enum Intersection {
        Present,
        Affine(AffineError),
    }
    impl From<AffineError> for Intersection {
        fn from(error: AffineError) -> Self {
            Self::Affine(error)
        }
    }
    let span = [FamilyN::new(
        vec![u64::try_from(last - first + 1)?],
        vec![AffN {
            base: first,
            coef: vec![1],
        }],
    )];
    match try_for_each_join_n_with_singletons(family, &span, |_, _, _| Err(Intersection::Present)) {
        Ok(()) => Ok(false),
        Err(Intersection::Present) => Ok(true),
        Err(Intersection::Affine(error)) => Err(error.into()),
    }
}

/// Keep or discard a whole edge family by a conservative proof over its
/// endpoint images. Mixed admit/refuse families need a finer projection.
fn retain(a: u8, b: u8) -> Option<bool> {
    if a == 0 || b == 0 {
        return Some(false);
    }
    if (a | b) & UNRESOLVED != 0 {
        return None;
    }
    if (a & NIC != 0 && b != PEAK) || (b & NIC != 0 && a != PEAK) {
        return None;
    }
    if a & PERMITTED == 0 || b & PERMITTED == 0 {
        Some(false)
    } else {
        ((a | b) & REMOVED == 0).then_some(true)
    }
}

impl Distances<'_> {
    fn peak_rank(&self) -> Option<u8> {
        self.graphs
            .info
            .iter()
            .flatten()
            .filter_map(|info| match stored_class(info) {
                Some(VertexClass::Rank(rank)) => Some(rank),
                _ => None,
            })
            .max()
    }

    fn peak_roles(
        &self,
        term: TermId,
        local: &LocalGraph,
        rank: u8,
        projection: Projection,
    ) -> Result<Option<RoleSpans>> {
        let roles = RoleSpans::of((0..local.vertices).map(|vertex| {
            let Some(info) = self.valley_vertex_info(term, vertex) else {
                return UNRESOLVED;
            };
            match stored_class(info) {
                Some(VertexClass::Endpoint)
                    if info.node == PortNode::Plain && info.pin.is_some() =>
                {
                    NIC
                }
                Some(VertexClass::Rank(n)) if n == rank => PEAK,
                Some(VertexClass::Passive) => PASSIVE,
                Some(VertexClass::Rank(_)) if projection != Projection::PeakNics => LOWER,
                _ => REMOVED,
            }
        }));
        if local
            .weights
            .iter()
            .any(|&(v, k, _, _)| k == KIND_ENDPOINT && roles.at(v) != NIC)
        {
            return Ok(None);
        }
        for run in local
            .weight_runs
            .iter()
            .filter(|run| run.kind == KIND_ENDPOINT)
        {
            if roles.of_weight_run(run)? != NIC {
                return Ok(None);
            }
        }
        Ok(Some(roles))
    }

    /// Exact valley-free components when each NIC has a single attachment
    /// directly at the highest rank. A route cannot descend and regain that
    /// rank, and a terminal cannot relay traffic to a second cable.
    pub fn peak_rank_components(&self) -> Result<Option<Summary>> {
        Ok(self
            .peak_rank_terms()?
            .map(|terms| Engine::default().summarize(&terms, self.graphs.root, &[])))
    }

    /// The exact peak-ranked component graph, retaining original placement and edge IDs
    /// so deleting an edge applies to that same physical connection.
    pub fn peak_rank_terms(&self) -> Result<Option<Vec<LocalGraph>>> {
        self.rank_projection(Projection::PeakNics)
    }

    /// If the upper tier stays connected through upper-tier and passive vertices alone,
    /// any physical path between NICs can take that upper path between its first and last
    /// upper vertices. In a two-tier fabric the prefix and suffix then contain one rank.
    /// Each independent action must preserve this certificate.
    pub fn two_tier_cut_terms(&self, actions: &[&[Addr]]) -> Result<Option<Vec<LocalGraph>>> {
        use crate::term_graph::connectivity::Target;
        let mut removes_vertices = false;
        for address in actions.iter().flat_map(|cuts| cuts.iter()) {
            match address.target {
                Target::Edge(_) => {}
                Target::Vertex(_) => removes_vertices = true,
                _ => return Ok(None),
            }
        }
        let ranks: std::collections::BTreeSet<_> = self
            .graphs
            .info
            .iter()
            .flatten()
            .filter_map(|info| match stored_class(info) {
                Some(VertexClass::Rank(rank)) => Some(rank),
                _ => None,
            })
            .collect();
        if ranks.len() != 2 {
            return Ok(None);
        }
        let Some(upper) = self.rank_projection(Projection::UpperTransit)? else {
            return Ok(None);
        };
        let mut engine = Engine::default();
        let mut upper_connected = |cuts: &[Addr]| {
            let summary = engine.summarize(&upper, self.graphs.root, cuts);
            let total = summary
                .closed_counts
                .get(&(KIND_ENDPOINT, 0))
                .copied()
                .unwrap_or(0);
            total == 0 || summary.closed_components.get(&(KIND_ENDPOINT, 0, total)) == Some(&1)
        };
        // Removing a whole upper component can leave one connected survivor. Check the
        // intact upper tier independently whenever the failure can also erase vertices.
        if actions.is_empty()
            || (removes_vertices && !upper_connected(&[]))
            || !actions.iter().all(|cuts| upper_connected(cuts))
        {
            return Ok(None);
        }
        drop(upper);
        self.rank_projection(Projection::AllTransit)
    }

    fn rank_projection(&self, projection: Projection) -> Result<Option<Vec<LocalGraph>>> {
        let graph = self.graphs;
        if !self.supports_valley_profiles() || !graph.terms[graph.root].ports.is_empty() {
            return Ok(None);
        }
        let Some(rank) = self.peak_rank() else {
            return Ok(None);
        };
        let mut terms = Vec::with_capacity(graph.terms.len());
        for (term, local) in graph.terms.iter().enumerate() {
            let Some(roles) = self.peak_roles(term, local, rank, projection)? else {
                return Ok(None);
            };
            let allowed = |a, b, cable| projection.edge(a, b, cable);
            let mut selected = LocalGraph {
                vertices: local.vertices,
                ports: local.ports.clone(),
                children: local.children.clone(),
                ..LocalGraph::default()
            };
            if projection == Projection::UpperTransit {
                for (index, &(first, role)) in roles.spans.iter().enumerate() {
                    if role == PEAK {
                        let end = roles
                            .spans
                            .get(index + 1)
                            .map_or(local.vertices, |&(at, _)| at);
                        selected.weight_runs.push(WeightRun {
                            base: i64::from(first),
                            step: 1,
                            count: u64::from(end - first),
                            kind: KIND_ENDPOINT,
                            domain: 0,
                            each: 1,
                            outer: Vec::new(),
                        });
                    }
                }
            } else {
                selected.weights.clone_from(&local.weights);
                selected.weight_runs.clone_from(&local.weight_runs);
            }
            for &(a, b, id) in &local.edges {
                let (role_a, role_b) = (roles.at(a), roles.at(b));
                let keep = if graph.is_alias_edge(term, id) {
                    if role_a != role_b || role_a == UNRESOLVED {
                        return Ok(None);
                    }
                    true
                } else {
                    let Some(keep) = allowed(role_a, role_b, graph.is_cable(term, id)) else {
                        return Ok(None);
                    };
                    keep
                };
                if keep {
                    selected.edges.push((a, b, id));
                }
            }
            for run in &local.edge_runs {
                let [a, b] = run.incidence_weights(0, 0, 1);
                let Some(keep) = allowed(
                    roles.of_weight_run(&a)?,
                    roles.of_weight_run(&b)?,
                    run.unit.is_some(),
                ) else {
                    return Ok(None);
                };
                if keep {
                    selected.edge_runs.push(*run);
                }
            }
            for run in &local.ranked_edges {
                let [a, b] = run.weights(0, 0, 1);
                let Some(keep) = allowed(roles.of_weight_run(&a)?, roles.of_weight_run(&b)?, true)
                else {
                    return Ok(None);
                };
                if keep {
                    selected.ranked_edges.push(run.clone());
                }
            }
            terms.push(selected);
        }
        if projection != Projection::UpperTransit && !single_attachments(graph) {
            return Ok(None);
        }
        Ok(Some(terms))
    }

    /// Candidate peak-ranked terminal attachments cannot route between
    /// distinct child placements of this scope. All ancestor real edges
    /// either have a lower-rank or blocked endpoint, and no alias can identify
    /// terminals from different children.
    pub fn peak_rank_scope_children_are_isolated(&self, scope: &[(usize, u64)]) -> Result<bool> {
        if !self.supports_valley_profiles() {
            return Ok(false);
        }
        let graph = self.graphs;
        let Some(rank) = self.peak_rank() else {
            return Ok(false);
        };

        let mut owner = graph.root;
        let mut ancestors = std::collections::BTreeSet::from([owner]);
        for &(placement, cell) in scope {
            let Some(child) = graph.terms[owner]
                .children
                .get(placement)
                .filter(|child| cell < child.cells)
            else {
                return Ok(false);
            };
            owner = child.term;
            ancestors.insert(owner);
        }
        for (term, local) in graph.terms.iter().enumerate() {
            if ancestors.contains(&term) && !graph.vertex_aliases[term].is_empty() {
                return Ok(false);
            }
            let Some(roles) = self.peak_roles(term, local, rank, Projection::PeakNics)? else {
                return Ok(false);
            };
            let admissible = |roles_a, roles_b| {
                retain(roles_a, roles_b).is_some_and(|kept| !kept || !ancestors.contains(&term))
            };
            for &(a, b, id) in &local.edges {
                if graph.is_alias_edge(term, id) {
                    if ancestors.contains(&term) {
                        return Ok(false);
                    }
                    continue;
                }
                if !admissible(roles.at(a), roles.at(b)) {
                    return Ok(false);
                }
            }
            for edge in &local.edge_runs {
                let [a, b] = edge.incidence_weights(0, 0, 1);
                if !admissible(roles.of_weight_run(&a)?, roles.of_weight_run(&b)?) {
                    return Ok(false);
                }
            }
            for edge in &local.ranked_edges {
                let [a, b] = edge.weights(0, 0, 1);
                if !admissible(roles.of_weight_run(&a)?, roles.of_weight_run(&b)?) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_graph::local_graph::{LocalGraphs, TermRows, TierRole, VClass, VertexRow};

    #[test]
    fn peak_components_exclude_lower_rank_and_reject_nic_relays() {
        use crate::term_graph::local_graph::{ChainRow, DomainRow, End};
        let path = |a, b, link| ChainRow {
            a: End {
                path: vec![a],
                pin: 0,
            },
            b: End {
                path: vec![b],
                pin: 0,
            },
            link,
            ..Default::default()
        };
        let graph = |relay, upper_links| {
            let mut root = TermRows {
                id: 0,
                cells: vec![1, 2, 3, 2, 1],
                chains: vec![path(0, 1, 1), path(1, 2, 2), path(2, 3, 3), path(3, 4, 4)],
                domains: [0, 4]
                    .into_iter()
                    .map(|cell| DomainRow {
                        first: vec![cell],
                        last: vec![cell],
                        weight: 1,
                        kind: KIND_ENDPOINT,
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            if relay {
                root.chains.push(path(0, 3, 5));
            }
            for link in 0..upper_links {
                root.chains.push(path(1, 3, 6 + link));
            }
            let node = |id, tier, class| TermRows {
                id,
                vertices: vec![VertexRow {
                    pin: Some(0),
                    tier,
                    class,
                    ..Default::default()
                }],
                ..Default::default()
            };
            LocalGraphs::from_rows(
                &[
                    root,
                    node(1, None, VClass::Endpoint),
                    node(2, Some(TierRole::Core), VClass::Switching),
                    node(3, Some(TierRole::Spine), VClass::Switching),
                ],
                0,
            )
            .unwrap()
        };
        let split = graph(false, 0);
        let summary = Distances::new(&split)
            .peak_rank_components()
            .unwrap()
            .unwrap();
        assert_eq!(summary.closed_components[&(KIND_ENDPOINT, 0, 1)], 2);
        assert!(Distances::new(&split)
            .two_tier_cut_terms(&[&[]])
            .unwrap()
            .is_none());
        // Deleting a disconnected core leaves one surviving upper component. It
        // cannot retroactively make the intact lower-tier detour valley-free.
        let topology = Distances::new(&split);
        let link = split.edges_of_unit(split.root, 1)[0];
        let (_, core) = topology.edge_ends(&vec![], link).unwrap();
        let removed: Vec<_> = topology
            .equivalents(&core)
            .into_iter()
            .map(|terminal| Addr {
                path: terminal.path,
                target: crate::term_graph::connectivity::Target::Vertex(terminal.vertex),
            })
            .collect();
        let upper = topology
            .rank_projection(Projection::UpperTransit)
            .unwrap()
            .unwrap();
        let mut engine = Engine::default();
        let intact_upper = engine.summarize(&upper, split.root, &[]);
        let surviving_upper = engine.summarize(&upper, split.root, &removed);
        // A core can have several weighted aliases. Count distinct components
        // containing upper vertices, regardless of the alias population.
        let upper_components = |summary: &Summary| -> u128 {
            summary
                .closed_components
                .iter()
                .filter(|((kind, domain, _), _)| *kind == KIND_ENDPOINT && *domain == 0)
                .map(|(_, count)| *count)
                .sum()
        };
        assert_eq!(upper_components(&intact_upper), 2);
        assert_eq!(upper_components(&surviving_upper), 1);
        assert!(topology.two_tier_cut_terms(&[&removed]).unwrap().is_none());
        let joined = graph(false, 1);
        let topology = Distances::new(&joined);
        assert!(topology.two_tier_cut_terms(&[&[]]).unwrap().is_some());
        let marker = Addr {
            path: vec![],
            target: crate::term_graph::connectivity::Target::Probe(0, 0),
        };
        assert!(topology.two_tier_cut_terms(&[&[marker]]).unwrap().is_none());
        let links = joined.edges_of_unit(joined.root, 6);
        assert!(!links.is_empty());
        let cuts: Vec<_> = links
            .into_iter()
            .map(|edge| Addr {
                path: vec![],
                target: crate::term_graph::connectivity::Target::Edge(edge),
            })
            .collect();
        assert!(topology.two_tier_cut_terms(&[&cuts]).unwrap().is_none());
        let parallel = graph(false, 2);
        let action = |unit| {
            parallel
                .edges_of_unit(parallel.root, unit)
                .into_iter()
                .map(|edge| Addr {
                    path: vec![],
                    target: crate::term_graph::connectivity::Target::Edge(edge),
                })
                .collect::<Vec<_>>()
        };
        let (one, other) = (action(6), action(7));
        assert!(!one.is_empty() && !other.is_empty());
        let topology = Distances::new(&parallel);
        assert!(topology
            .two_tier_cut_terms(&[&one, &other])
            .unwrap()
            .is_some());
        let both = [one, other].concat();
        assert!(topology.two_tier_cut_terms(&[&both]).unwrap().is_none());
        let relayed = graph(true, 1);
        assert!(Distances::new(&relayed)
            .two_tier_cut_terms(&[&[]])
            .unwrap()
            .is_none());
        assert!(Distances::new(&relayed)
            .peak_rank_components()
            .unwrap()
            .is_none());
    }

    #[test]
    fn packed_role_images_exclude_unselected_padding() {
        let roles = RoleSpans::of([PEAK, UNRESOLVED, PEAK, REMOVED, PEAK]);
        let mut run = WeightRun {
            base: 0,
            step: 2,
            count: 3,
            kind: 0,
            domain: 0,
            each: 1,
            outer: Vec::new(),
        };
        assert_eq!(roles.of_weight_run(&run).unwrap(), PEAK);
        run.step = 1;
        assert_eq!(roles.of_weight_run(&run).unwrap(), PEAK | UNRESOLVED);
    }

    #[test]
    fn ancestor_cut_rejects_a_second_peak_path() {
        use crate::term_graph::local_graph::{ChainRow, End};
        let make = |between_rank| {
            let end = |cell| End {
                path: vec![cell],
                pin: 0,
            };
            let root = TermRows {
                id: 0,
                cells: vec![1, 2],
                chains: vec![ChainRow {
                    a: end(0),
                    b: end(1),
                    ..Default::default()
                }],
                ..Default::default()
            };
            let switch = |id, rank| TermRows {
                id,
                vertices: vec![VertexRow {
                    idx: 0,
                    pin: Some(0),
                    class: VClass::Switching,
                    tier: Some(rank),
                    ..Default::default()
                }],
                ..Default::default()
            };
            LocalGraphs::from_rows(
                &[root, switch(1, TierRole::Core), switch(2, between_rank)],
                0,
            )
            .unwrap()
        };
        let cut = make(TierRole::Spine);
        assert!(Distances::new(&cut)
            .peak_rank_scope_children_are_isolated(&[])
            .unwrap());
        let retained = make(TierRole::Core);
        assert!(!Distances::new(&retained)
            .peak_rank_scope_children_are_isolated(&[])
            .unwrap());
    }
}
