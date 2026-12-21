//! Connected branch summaries for direct scalar routes.
use super::super::{ContractSpec, ThresholdFindings};
use super::Class;
use crate::verilog_plane_resilience::End;
use fabric_model::isolation::ContractRecord;
use std::collections::BTreeSet;

#[derive(Default)]
pub(in crate::verilog_isolation) struct Branch {
    pub(in crate::verilog_isolation) switches: Vec<String>,
    pub(in crate::verilog_isolation) endpoints: Vec<String>,
    pub(in crate::verilog_isolation) routes: Vec<Route>,
    pub(in crate::verilog_isolation) allowed: BTreeSet<String>,
}

pub(in crate::verilog_isolation) struct Route {
    pub(in crate::verilog_isolation) cable: String,
    pub(in crate::verilog_isolation) ends: [End; 2],
    pub(in crate::verilog_isolation) planes: Vec<usize>,
}

pub(in crate::verilog_isolation) struct Transit {
    pub(in crate::verilog_isolation) ports: [String; 2],
    pub(in crate::verilog_isolation) cable: String,
    pub(in crate::verilog_isolation) switches: [String; 2],
    pub(in crate::verilog_isolation) planes: Vec<usize>,
    pub(in crate::verilog_isolation) allowed: bool,
}

use super::super::{BelowMinimum, Failure, FailureOrder, Kind, RoutePhase};
use fabric_model::isolation::ElementCut;
use std::collections::BTreeMap;

#[derive(Default)]
struct RouteGraph {
    adjacency: Vec<Vec<(String, usize)>>,
    candidates: Vec<Option<String>>,
    weights: Vec<Option<(u64, String)>>,
}

impl RouteGraph {
    fn vertex(&mut self, cut: Option<String>, weight: Option<(u64, String)>) -> usize {
        self.candidates.push(cut);
        self.weights.push(weight);
        self.adjacency.push(Vec::new());
        self.adjacency.len() - 1
    }

    fn connect(&mut self, a: usize, b: usize, cable: &str) {
        self.adjacency[a].push((cable.to_owned(), b));
        self.adjacency[b].push((cable.to_owned(), a));
    }

    fn branch(branch: &Branch, plane: usize, select: impl Fn(&str) -> bool) -> Option<Self> {
        let mut tree = Self::default();
        for name in &branch.switches {
            tree.vertex(Some(name.clone()), None);
        }
        for name in &branch.endpoints {
            tree.vertex(None, select(name).then(|| (1, name.clone())));
        }
        let vertex = |end: End| match end {
            End::Switch(i) => (i < branch.switches.len() as u32).then_some(i as usize),
            End::Endpoint(i) => {
                (i < branch.endpoints.len() as u32).then_some(branch.switches.len() + i as usize)
            }
        };
        let mut cables = BTreeSet::new();
        for route in &branch.routes {
            if route.planes.as_slice() != [plane] || !cables.insert(&route.cable) {
                return None;
            }
            let [a, b] = route.ends;
            let mid = tree.vertex(Some(route.cable.clone()), None);
            tree.connect(vertex(a)?, mid, &route.cable);
            tree.connect(vertex(b)?, mid, &route.cable);
        }
        for index in branch.switches.len()..branch.switches.len() + branch.endpoints.len() {
            if tree.adjacency[index].is_empty() {
                return None;
            }
        }
        Some(tree)
    }

    /// A simple scalar route has a single cable midpoint. The flat judge
    /// starts at the first switch by path, visits incident cables by name,
    /// and chooses the first endpoint in each separating DFS child.
    fn walk(&self, root: usize) -> Option<Walk> {
        let n = self.adjacency.len();
        let mut adjacency = Vec::with_capacity(n);
        for edges in &self.adjacency {
            let mut sorted = edges.iter().collect::<Vec<_>>();
            sorted.sort_unstable();
            adjacency.push(
                sorted
                    .into_iter()
                    .map(|(_, v)| u32::try_from(*v).ok())
                    .collect::<Option<Vec<_>>>()?,
            );
        }
        let cuts = crate::verilog_plane_resilience::ordered_cuts(&adjacency, root);
        if cuts.root.iter().any(|&r| r as usize != root) {
            return None;
        }
        let mut order = vec![0; n];
        for (v, &disc) in cuts.disc.iter().enumerate() {
            order[disc as usize] = v;
        }
        let mut children = vec![Vec::new(); n];
        let mut leaves = Vec::new();
        let mut prefix = vec![0u64];
        let mut offsets = Vec::with_capacity(n + 1);
        for v in order {
            offsets.push(leaves.len());
            if v != root {
                children[cuts.parent[v] as usize].push(v);
            }
            if let Some((weight, name)) = &self.weights[v] {
                leaves.push(name.clone());
                prefix.push(prefix.last()?.checked_add(*weight)?);
            }
        }
        offsets.push(leaves.len());
        let bounds = cuts
            .disc
            .iter()
            .zip(cuts.last)
            .map(|(&a, b)| (offsets[a as usize], offsets[b as usize + 1]))
            .collect();
        Some(Walk {
            children,
            separating: cuts.sep,
            bounds,
            leaves,
            prefix,
        })
    }
}

struct Walk {
    separating: Vec<Vec<u32>>,
    children: Vec<Vec<usize>>,
    bounds: Vec<(usize, usize)>,
    leaves: Vec<String>,
    prefix: Vec<u64>,
}

impl Walk {
    fn weight(&self, v: usize) -> u64 {
        let (start, end) = self.bounds[v];
        self.prefix[end] - self.prefix[start]
    }

    fn first(&self, v: usize) -> Option<&str> {
        let (start, end) = self.bounds[v];
        (start < end).then(|| self.leaves[start].as_str())
    }
}

/// A sector is an entire DFS child of the branch landing switch. Its
/// endpoint count and ordered endpoint interval are shared across placements.
struct Sector {
    branch: usize,
    placement: usize,
    context: usize,
    local: usize,
    absolute: usize,
}

/// Retain the boundary switches and the physical core between them. Removing
/// non-boundary leaves leaves only singly attached private sectors. With one
/// boundary the complete interior (including cycles) is one rooted template.
struct Core {
    nodes: Vec<usize>,
    links: Vec<(usize, usize, String)>,
    sectors: Vec<(usize, usize, String)>,
    walk: Walk,
}

impl Core {
    fn new(graph: &RouteGraph, boundaries: &[usize]) -> Option<Self> {
        let n = graph.adjacency.len();
        let mut kept = vec![true; n];
        if let [only] = boundaries {
            kept.fill(false);
            kept[*only] = true;
        } else {
            let fixed: BTreeSet<_> = boundaries.iter().copied().collect();
            let mut degree: Vec<_> = graph.adjacency.iter().map(Vec::len).collect();
            let mut prune: Vec<_> = (0..n)
                .filter(|v| degree[*v] <= 1 && !fixed.contains(v))
                .collect();
            while let Some(v) = prune.pop() {
                if !std::mem::replace(&mut kept[v], false) {
                    continue;
                }
                for (_, peer) in &graph.adjacency[v] {
                    if kept[*peer] {
                        degree[*peer] -= 1;
                        if degree[*peer] <= 1 && !fixed.contains(peer) {
                            prune.push(*peer);
                        }
                    }
                }
            }
        }
        let nodes: Vec<_> = (0..n).filter(|&v| kept[v]).collect();
        let mut forest = RouteGraph {
            adjacency: graph.adjacency.clone(),
            candidates: vec![None; n],
            weights: graph.weights.clone(),
        };
        let root = forest.vertex(None, None);
        let mut links = Vec::new();
        for &v in &nodes {
            forest.adjacency[v].retain(|(c, w)| {
                if kept[*w] && v < *w {
                    links.push((v, *w, c.clone()));
                }
                !kept[*w]
            });
            forest.connect(root, v, "");
        }
        let walk = forest.walk(root)?;
        let mut sectors = Vec::new();
        for &v in &nodes {
            for &child in &walk.children[v] {
                let cable = &graph.adjacency[v].iter().find(|(_, w)| *w == child)?.0;
                sectors.push((v, child, cable.clone()));
            }
        }
        Some(Self {
            nodes,
            links,
            sectors,
            walk,
        })
    }
}

mod layers;

pub(super) fn evaluate(
    contract: &ContractSpec<'_>,
    classes: &[Class],
    branches: &[Branch],
    transits: &[Transit],
) -> Option<(ContractRecord, ThresholdFindings)> {
    let active: BTreeSet<_> = branches
        .iter()
        .flat_map(|b| &b.routes)
        .flat_map(|r| &r.planes)
        .chain(transits.iter().flat_map(|t| &t.planes))
        .copied()
        .collect();
    layers::evaluate(
        contract,
        classes,
        branches,
        transits,
        &active.into_iter().collect::<Vec<_>>(),
    )
}

fn visit_parts(
    classes: &[Class],
    branches: &[Branch],
    transits: &[Transit],
    select: impl Fn(usize, &str) -> bool,
    mut observe: impl FnMut(&str, &[(usize, u64, String)]),
) -> Option<()> {
    let [plane] = transits.first()?.planes.as_slice() else {
        return None;
    };
    let plane = *plane;
    let landings: BTreeSet<_> = transits
        .iter()
        .flat_map(|t| t.switches.iter().cloned())
        .collect();
    // Look up landed switch paths by their placed root prefix. Only the
    // landing names occur here; interior switches stay in their template.
    let mut by_root = BTreeMap::<&str, Vec<&str>>::new();
    for name in &landings {
        for end in name
            .match_indices('/')
            .map(|(i, _)| i)
            .chain(std::iter::once(name.len()))
        {
            by_root.entry(&name[..end]).or_default().push(&name[end..]);
        }
    }
    let mut locations = Vec::new();
    let mut minimum = None;
    for (ci, (class, branch)) in classes.iter().zip(branches).enumerate() {
        let indices: BTreeMap<_, _> = branch
            .switches
            .iter()
            .enumerate()
            .map(|(v, s)| (s.as_str(), v))
            .collect();
        let local_min = branch
            .switches
            .iter()
            .enumerate()
            .min_by_key(|(_, s)| *s)?
            .0;
        for (pi, placement) in class.placed.iter().enumerate() {
            let placed = |name: &str| super::report::placed(class, placement, name);
            let local_name = placed(&branch.switches[local_min])?;
            if minimum.as_ref().is_none_or(|(s, _, _, _)| local_name < *s) {
                minimum = Some((local_name, ci, pi, local_min));
            }
            let mut landing = BTreeMap::new();
            for ((origin, _), (target, _)) in
                class.placed.first()?.roots.iter().zip(&placement.roots)
            {
                for tail in by_root.get(target.as_str()).into_iter().flatten() {
                    let v = *indices.get(format!("{origin}{tail}").as_str())?;
                    if landing.insert(v, format!("{target}{tail}")).is_some() {
                        return None;
                    }
                }
            }
            if landing.is_empty() {
                return None;
            }
            locations.push((ci, pi, landing));
        }
    }
    let (_, root_ci, root_pi, root_switch) = minimum?;
    let trees: Vec<_> = branches
        .iter()
        .enumerate()
        .map(|(ci, b)| RouteGraph::branch(b, plane, |s| select(ci, s)))
        .collect::<Option<_>>()?;
    let mut keys = BTreeMap::new();
    let mut templates = Vec::<Core>::new();
    let mut skeleton = RouteGraph::default();
    let mut anchors = BTreeMap::new();
    let mut sectors = Vec::new();
    let mut start = None;
    for (ci, pi, landings) in locations {
        let class = &classes[ci];
        let placed = |s: &str| super::report::placed(class, &class.placed[pi], s);
        let local = &trees[ci];
        let mut pins: Vec<_> = landings.keys().copied().collect();
        let primary = (ci, pi) == (root_ci, root_pi);
        if primary && !landings.contains_key(&root_switch) {
            pins.push(root_switch);
            pins.sort_unstable();
        }
        let key = (ci, pins);
        let context = match keys.entry(key) {
            std::collections::btree_map::Entry::Occupied(e) => *e.get(),
            std::collections::btree_map::Entry::Vacant(e) => {
                let core = Core::new(local, &e.key().1)?;
                let id = templates.len();
                templates.push(core);
                *e.insert(id)
            }
        };
        let core = &templates[context];
        let mut ids = BTreeMap::new();
        for &v in &core.nodes {
            let mut cut = local.candidates[v].clone();
            if let Some(c) = &mut cut {
                *c = placed(c)?;
            }
            let weight = match &local.weights[v] {
                Some((n, s)) => Some((*n, placed(s)?)),
                None => None,
            };
            let vertex = skeleton.vertex(cut, weight);
            ids.insert(v, vertex);
            if primary && v == root_switch {
                start = Some(vertex);
            }
            if let Some(name) = landings.get(&v) {
                if anchors.insert(name.clone(), vertex).is_some() {
                    return None;
                }
            }
        }
        for (a, b, cable) in &core.links {
            skeleton.connect(ids[a], ids[b], &placed(cable)?);
        }
        for (v, child, cable) in &core.sectors {
            let weight = match core.walk.first(*child) {
                Some(s) => Some((core.walk.weight(*child), placed(s)?)),
                None => None,
            };
            let leaf = skeleton.vertex(None, weight);
            skeleton.connect(ids[v], leaf, &placed(cable)?);
            sectors.push(Sector {
                branch: ci,
                placement: pi,
                context,
                local: *child,
                absolute: leaf,
            });
        }
    }
    for t in transits {
        if t.planes.as_slice() != [plane] {
            return None;
        }
        let [a, b] = &t.switches;
        let mid = skeleton.vertex(Some(t.cable.clone()), None);
        skeleton.connect(*anchors.get(a)?, mid, &t.cable);
        skeleton.connect(*anchors.get(b)?, mid, &t.cable);
    }
    let root = start?;
    let global = skeleton.walk(root)?;
    let n = global.weight(root);
    for (v, candidate) in skeleton.candidates.iter().enumerate() {
        if let Some(c) = candidate {
            let parts = cut_parts(&global, v, (0, global.leaves.len()), n, None, None, |s| {
                Some(s.to_owned())
            })?;
            observe(c, &parts);
        }
    }
    for sector in sectors {
        let class = &classes[sector.branch];
        let placed =
            |name: &str| super::report::placed(class, &class.placed[sector.placement], name);
        let walk = &templates[sector.context].walk;
        let local = &trees[sector.branch];
        let bounds = walk.bounds[sector.local];
        let (left, right) = global.bounds[sector.absolute];
        let before = (left > 0).then(|| global.leaves[0].as_str());
        let after = global.leaves.get(right).map(String::as_str);
        let mut stack = vec![sector.local];
        while let Some(v) = stack.pop() {
            stack.extend(&walk.children[v]);
            if let Some(c) = &local.candidates[v] {
                let parts = cut_parts(walk, v, bounds, n, before, after, &placed)?;
                let name = placed(c)?;
                observe(&name, &parts);
            }
        }
    }
    Some(())
}

/// The complement follows all separating children in the flat split order.
/// Its witness is the first global DFS endpoint outside all separating children.
fn cut_parts(
    walk: &Walk,
    v: usize,
    sector: (usize, usize),
    total: u64,
    before: Option<&str>,
    after: Option<&str>,
    place: impl Fn(&str) -> Option<String>,
) -> Option<Vec<(usize, u64, String)>> {
    let mut parts = Vec::new();
    let mut separated = 0u64;
    let mut first_remaining = sector.0;
    for (index, &child) in walk.separating[v].iter().enumerate() {
        let child = child as usize;
        let (start, end) = walk.bounds[child];
        if first_remaining == start {
            first_remaining = end;
        }
        if let Some(first) = walk.first(child) {
            separated = separated.checked_add(walk.weight(child))?;
            parts.push((index, walk.weight(child), place(first)?));
        }
    }
    let rest = total.checked_sub(separated)?;
    if rest > 0 {
        let first = if let Some(s) = before {
            s.to_owned()
        } else if first_remaining < sector.1 {
            place(&walk.leaves[first_remaining])?
        } else {
            after?.to_owned()
        };
        parts.push((usize::MAX, rest, first));
    }
    Some(parts)
}

#[cfg(test)]
mod tests;
