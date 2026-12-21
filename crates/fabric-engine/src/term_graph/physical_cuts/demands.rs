//! Member counts that must stay paired within one declaring placement.
//! A term exports a group only if two of its member-bearing components reach
//! different boundary classes. Equal groups share a multiplicity at each level.
use super::super::connectivity::{
    Counts, Cut, Engine, LocalGraph, Signature, TermId, WireRun, KIND_ENDPOINT, KIND_LOCAL_VERTEX,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Group {
    domain: u32,
    members: BTreeMap<u32, u128>,
}

impl Group {
    fn project(&self, mut location: impl FnMut(u32) -> Option<u32>) -> Option<Self> {
        let mut members = BTreeMap::new();
        for (&vertex, &count) in &self.members {
            if let Some(at) = location(vertex) {
                *members.entry(at).or_default() += count;
            }
        }
        (members.len() > 1).then_some(Self {
            domain: self.domain,
            members,
        })
    }
}

#[derive(Default, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Groups(BTreeMap<Group, u128>);

impl Groups {
    fn add(&mut self, other: &Self, copies: u128) {
        for (group, count) in &other.0 {
            *self.0.entry(group.clone()).or_default() += count * copies;
        }
    }

    fn project(&self, at: impl Fn(u32) -> Option<u32>) -> Self {
        let mut result = Self::default();
        for (group, &count) in &self.0 {
            if let Some(mapped) = group.project(&at) {
                *result.0.entry(mapped).or_default() += count;
            }
        }
        result
    }

    pub(super) fn vertices(&self) -> Vec<u32> {
        self.0
            .keys()
            .flat_map(|g| g.members.keys().copied())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect()
    }

    pub(super) fn losses(&self, cut: &Cut, into: &mut BTreeMap<u32, u128>) {
        if self.0.is_empty() {
            return;
        }
        let mut side = BTreeMap::new();
        for (index, part) in cut.parts.iter().enumerate() {
            for &(_, vertex) in part
                .counts
                .range((KIND_LOCAL_VERTEX, 0)..=(KIND_LOCAL_VERTEX, u32::MAX))
                .map(|(key, _)| key)
            {
                side.insert(vertex, index);
            }
        }
        for (group, copies) in &self.0 {
            let mut counts = BTreeMap::<usize, u128>::new();
            for (vertex, count) in &group.members {
                if let Some(&part) = side.get(vertex) {
                    *counts.entry(part).or_default() += count;
                }
            }
            let mut seen = 0;
            for count in counts.values() {
                *into.entry(group.domain).or_default() += copies * seen * count;
                seen += count;
            }
        }
    }
}

#[derive(Default)]
struct TermGroups {
    local: Groups,
    boundary: Groups,
    /// A boundary group indexes these connected classes of child port indices.
    ports: Vec<Vec<u32>>,
}

impl TermGroups {
    fn wired(&self, run: &WireRun, cell: u64) -> Groups {
        self.boundary.project(|class| {
            self.ports[class as usize].iter().find_map(|&port| {
                let wire = run.wires.get(port as usize).copied().flatten()?;
                Some((wire.base + wire.step * (cell - run.start) as i64) as u32)
            })
        })
    }
}

pub(super) struct Demands {
    terms: Vec<Option<TermGroups>>,
    mixed: BTreeMap<u32, TermId>,
}

impl Demands {
    pub(super) fn new(terms: &[LocalGraph], root: TermId, mixed: BTreeMap<u32, TermId>) -> Self {
        let mut result = Self {
            terms: Vec::new(),
            mixed,
        };
        if !result.mixed.is_empty() {
            result.terms.resize_with(terms.len(), || None);
            result.build(terms, root, &mut Engine::default());
        }
        result
    }

    pub(super) fn is_mixed(&self, domain: u32) -> bool {
        self.mixed.contains_key(&domain)
    }

    fn build(&mut self, terms: &[LocalGraph], term: TermId, engine: &mut Engine) {
        if self.terms[term].is_some() {
            return;
        }
        let graph = &terms[term];
        let mut data = TermGroups::default();
        if self.mixed.values().any(|&owner| owner == term) {
            let mut own = BTreeMap::<u32, BTreeMap<u32, u128>>::new();
            for (at, kind, domain, count) in graph.all_weights() {
                if kind == KIND_ENDPOINT && self.mixed.get(&domain) == Some(&term) && count > 0 {
                    *own.entry(domain).or_default().entry(at).or_default() += u128::from(count);
                }
            }
            for (domain, members) in own {
                if members.len() > 1 {
                    data.local.0.insert(Group { domain, members }, 1);
                }
            }
        }
        for placement in &graph.children {
            self.build(terms, placement.term, engine);
            let child = self.terms[placement.term]
                .as_ref()
                .expect("child groups built");
            if child.boundary.0.is_empty() {
                continue;
            }
            for run in &placement.runs {
                if run.wires.iter().flatten().all(|w| w.step == 0) {
                    data.local
                        .add(&child.wired(run, run.start), u128::from(run.len));
                } else {
                    for cell in run.start..run.start + run.len {
                        data.local.add(&child.wired(run, cell), 1);
                    }
                }
            }
        }
        if !data.local.0.is_empty() && graph.ports.len() > 1 {
            let roots = engine.local_component_roots(terms, term);
            let mut exposed = BTreeMap::new();
            for (port, &vertex) in graph.ports.iter().enumerate() {
                let class = *exposed.entry(roots[vertex as usize]).or_insert_with(|| {
                    data.ports.push(Vec::new());
                    (data.ports.len() - 1) as u32
                });
                data.ports[class as usize].push(port as u32);
            }
            data.boundary = data
                .local
                .project(|vertex| exposed.get(&roots[vertex as usize]).copied());
        }
        self.terms[term] = Some(data);
    }

    pub(super) fn at_term(&self, term: TermId, outside: &Groups) -> Groups {
        let mut groups = outside.clone();
        if let Some(Some(data)) = self.terms.get(term) {
            groups.add(&data.local, 1);
        }
        groups
    }

    /// Remove the one child's contribution before projecting all other
    /// declarations onto the components that can reconnect through that child.
    /// Its own intact groups are supplied again inside the child.
    pub(super) fn outside_child(
        &self,
        local: &Groups,
        child: TermId,
        ports: &[u32],
        run: &WireRun,
        cell: u64,
        signature: &Signature,
        counts: &mut [Counts],
    ) -> Groups {
        if local.0.is_empty() {
            return Groups::default();
        }
        let mut boundary = BTreeMap::new();
        for (class, weights) in signature.classes.iter().zip(counts) {
            weights.retain(|&(kind, vertex), _| {
                if kind != KIND_LOCAL_VERTEX {
                    return true;
                }
                boundary.insert(vertex, ports[class.ports[0] as usize]);
                false
            });
        }
        let child_data = self.terms[child].as_ref().expect("child groups built");
        let own = child_data.wired(run, cell);
        let mut result = Groups::default();
        for (group, &copies) in &local.0 {
            let outside = copies - own.0.get(group).copied().unwrap_or(0);
            if outside > 0 {
                if let Some(mapped) = group.project(|v| boundary.get(&v).copied()) {
                    *result.0.entry(mapped).or_default() += outside;
                }
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_graph::connectivity::{CutTarget, Placement, Wire};

    #[test]
    fn identical_external_groups_keep_their_multiplicity_inside_a_sibling() {
        let placement = |term, cells| Placement {
            term,
            cells,
            runs: vec![WireRun {
                start: 0,
                len: cells,
                wires: vec![
                    Some(Wire { base: 0, step: 0 }),
                    Some(Wire { base: 1, step: 0 }),
                ],
            }],
        };
        let pod = LocalGraph {
            vertices: 2,
            ports: vec![0, 1],
            weights: vec![(0, KIND_ENDPOINT, 7, 2), (1, KIND_ENDPOINT, 7, 3)],
            ..Default::default()
        };
        let passage = LocalGraph {
            vertices: 2,
            ports: vec![0, 1],
            edges: vec![(0, 1, 29)],
            ..Default::default()
        };
        let parent = LocalGraph {
            vertices: 2,
            children: vec![placement(0, 3), placement(1, 1)],
            ..Default::default()
        };
        let mut terms = [pod, passage, parent];
        for connected in [true, false] {
            if !connected {
                terms[1].edges.clear();
            }
            let demand = Demands::new(&terms, 2, BTreeMap::from([(7, 0)]));
            let root = demand.at_term(2, &Groups::default());
            assert_eq!(root.0.values().copied().collect::<Vec<_>>(), [3]);
            let mut engine = Engine::default();
            let mut exterior = |child| {
                let contexts =
                    engine.contexts_observing(&terms, 2, child, 0, &[], &root.vertices());
                let signature = contexts.groups[0].signature.clone();
                let mut counts = contexts.counts[&0].clone();
                let outside = demand.outside_child(
                    &root,
                    child,
                    &terms[child].ports,
                    &terms[2].children[child].runs[0],
                    0,
                    &signature,
                    &mut counts,
                );
                (signature, counts, outside)
            };
            if connected {
                let (signature, counts, groups) = exterior(1);
                let cuts =
                    engine.cuts_under_observing(&terms, 1, &signature, &counts, &groups.vertices());
                let shared = cuts
                    .iter()
                    .find(|cut| cut.target == CutTarget::Edge(29))
                    .unwrap();
                let mut losses = BTreeMap::new();
                groups.losses(shared, &mut losses);
                assert_eq!(losses, BTreeMap::from([(7, 3 * 2 * 3)]));
            } else {
                let (_, _, outside) = exterior(0);
                assert_eq!(
                    outside.0.values().copied().collect::<Vec<_>>(),
                    [2],
                    "one copy is owned by the child and the other two remain outside"
                );
                assert_eq!(
                    demand
                        .at_term(0, &outside)
                        .0
                        .values()
                        .copied()
                        .collect::<Vec<_>>(),
                    [3]
                );
            }
        }
    }
}
