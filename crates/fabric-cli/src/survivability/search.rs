//! Untrusted witness construction. Only the Lean replay can certify a result.
use super::graph::Facts;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};

pub(super) type Route = Vec<(usize, usize)>; // (edge row, next vertex)

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Witness {
    pub routes: Vec<Vec<Route>>,
}

pub(super) enum Candidate {
    Routes(Witness),
    Cut {
        source: usize,
        failed: Vec<usize>,
        side: Vec<bool>,
    },
}

struct Search<'a> {
    g: &'a Facts,
    adjacent: Vec<Vec<(usize, usize)>>,
}

impl Search<'_> {
    fn tree(
        &self,
        source: usize,
        blocked: &BTreeSet<usize>,
        order: usize,
    ) -> Vec<Option<(usize, usize)>> {
        let mut prev = vec![None; self.adjacent.len()];
        prev[source] = Some((source, usize::MAX));
        let mut q = VecDeque::from([source]);
        while let Some(v) = q.pop_front() {
            let adj = &self.adjacent[v];
            for i in 0..adj.len() {
                let (w, e) = adj[(i + order) % adj.len()];
                if prev[w].is_none() && !self.g.edges[e].2.iter().any(|c| blocked.contains(c)) {
                    prev[w] = Some((v, e));
                    q.push_back(w);
                }
            }
        }
        prev
    }

    fn extract_path(
        &self,
        source: usize,
        root: usize,
        tree: &[Option<(usize, usize)>],
    ) -> Option<(Route, BTreeSet<usize>)> {
        let mut path = Vec::new();
        let mut used = BTreeSet::new();
        let mut at = root;
        while at != source {
            let (p, e) = tree[at]?;
            path.push((e, at));
            used.extend(self.g.edges[e].2.iter().copied());
            at = p;
        }
        path.reverse();
        Some((path, used))
    }

    fn pack(&self, source: usize, root: usize, count: usize, order: usize) -> Option<Vec<Route>> {
        let mut blocked = BTreeSet::new();
        let mut result = Vec::new();
        for _ in 0..count {
            let tree = self.tree(source, &blocked, order);
            let (path, used) = self.extract_path(source, root, &tree)?;
            blocked.extend(used);
            result.push(path);
        }
        Some(result)
    }

    fn pack_exact(
        &self,
        source: usize,
        root: usize,
        remaining: usize,
        blocked: &BTreeSet<usize>,
        attempts: &mut usize,
    ) -> Option<Vec<Route>> {
        if remaining == 0 {
            return Some(Vec::new());
        }
        self.pack_first(
            source,
            root,
            remaining,
            blocked,
            &BTreeSet::new(),
            &BTreeSet::new(),
            attempts,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn pack_first(
        &self,
        source: usize,
        root: usize,
        remaining: usize,
        blocked: &BTreeSet<usize>,
        forbid_first: &BTreeSet<usize>,
        locked: &BTreeSet<usize>,
        attempts: &mut usize,
    ) -> Option<Vec<Route>> {
        if *attempts == 0 {
            return None;
        }
        *attempts -= 1;
        let mut avoid = blocked.clone();
        avoid.extend(forbid_first.iter().copied());
        let tree = self.tree(source, &avoid, 0);
        let (path, used) = self.extract_path(source, root, &tree)?;
        if remaining == 1 {
            return Some(vec![path]);
        }
        let mut next_blocked = blocked.clone();
        next_blocked.extend(used.iter().copied());
        if let Some(mut rest) =
            self.pack_exact(source, root, remaining - 1, &next_blocked, attempts)
        {
            rest.insert(0, path);
            return Some(rest);
        }
        // Any valid first route that enables `remaining` cable-disjoint paths cannot use a
        // superset of `used`, so it must avoid at least one physical cable segment in `used`.
        let mut local_locked = locked.clone();
        for c in used {
            if local_locked.contains(&c) {
                continue;
            }
            let mut next_forbid = forbid_first.clone();
            next_forbid.insert(c);
            if let Some(found) = self.pack_first(
                source,
                root,
                remaining,
                blocked,
                &next_forbid,
                &local_locked,
                attempts,
            ) {
                return Some(found);
            }
            if *attempts > 0 {
                local_locked.insert(c);
            }
        }
        None
    }

    fn cut(
        &self,
        source: usize,
        root: usize,
        down: &mut Vec<usize>,
        immune: &BTreeSet<usize>,
        remaining: usize,
        attempts: &mut usize,
    ) -> Option<Candidate> {
        if *attempts == 0 {
            return None;
        }
        *attempts -= 1;
        let tree = self.tree(source, &down.iter().copied().collect(), 0);
        if tree[root].is_none() {
            return Some(Candidate::Cut {
                source,
                failed: down.clone(),
                side: tree.iter().map(Option::is_some).collect(),
            });
        }
        if remaining > 0 {
            // Every disconnecting set hits at least one physical segment of any surviving path.
            let mut at = root;
            let mut choices = BTreeSet::new();
            while at != source {
                let (p, e) = tree[at]?;
                choices.extend(
                    self.g.edges[e]
                        .2
                        .iter()
                        .copied()
                        .filter(|c| !immune.contains(c)),
                );
                at = p;
            }
            let mut local_immune = immune.clone();
            for c in choices {
                down.push(c);
                let found = self.cut(source, root, down, &local_immune, remaining - 1, attempts);
                down.pop();
                if found.is_some() {
                    return found;
                }
                if *attempts > 0 {
                    local_immune.insert(c);
                }
            }
        }
        None
    }
}

pub(super) fn find(g: &Facts, budget: usize) -> Result<Candidate> {
    let root = g.members[0];
    let mut adjacent = vec![Vec::new(); g.vertices.len()];
    for (e, &(a, b, _)) in g.edges.iter().enumerate() {
        adjacent[a].push((b, e));
        adjacent[b].push((a, e));
    }
    let search = Search { g, adjacent };
    let mut routes = Vec::new();
    for &member in &g.members {
        // Every set of failed modeled cables has at most as many distinct entries as there
        // are cables. Above that size test the all-down cut before constructing route colors.
        if budget >= g.cables.len() {
            let failed: Vec<_> = (0..g.cables.len()).collect();
            let tree = search.tree(member, &failed.iter().copied().collect(), 0);
            if tree[root].is_none() {
                return Ok(Candidate::Cut {
                    source: member,
                    failed,
                    side: tree.iter().map(Option::is_some).collect(),
                });
            }
        }
        if budget > 256 {
            bail!(
                "inconclusive: route witness exceeds the supported search budget of 256 failures"
            );
        }
        let degree = search
            .adjacent
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(1)
            .max(1);
        if let Some(paths) = (0..degree)
            .find_map(|order| search.pack(member, root, budget + 1, order))
            .or_else(|| search.pack_exact(member, root, budget + 1, &BTreeSet::new(), &mut 100_000))
        {
            routes.push(paths);
            continue;
        }
        if let Some(cut) = search.cut(
            member,
            root,
            &mut Vec::new(),
            &BTreeSet::new(),
            budget,
            &mut 100_000,
        ) {
            return Ok(cut);
        }
        bail!("inconclusive: no cable-disjoint route certificate found from {} to {}; no disconnecting failure set verified",g.vertices[member],g.vertices[root]);
    }
    Ok(Candidate::Routes(Witness { routes }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resilient_paths_without_disjoint_witnesses_are_inconclusive() {
        // Each two-hop path uses a different pair of three physical cables.
        // Failing any one cable leaves a path, but every pair of paths shares a cable.
        let graph = Facts {
            vertices: ["a", "b", "p", "q", "r"].map(str::to_owned).to_vec(),
            cables: ["x", "y", "z"].map(str::to_owned).to_vec(),
            members: vec![0, 1],
            edges: vec![
                (0, 2, vec![0]),
                (2, 1, vec![1]),
                (0, 3, vec![1]),
                (3, 1, vec![2]),
                (0, 4, vec![0]),
                (4, 1, vec![2]),
            ],
        };
        let error = find(&graph, 1)
            .err()
            .expect("no route family or cut exists");
        assert!(error.to_string().starts_with("inconclusive:"), "{error}");
    }

    #[test]
    fn multi_segment_shared_trunk_is_cut_by_single_cable_failure() {
        // Two logical panel-routed lanes between a and b have distinct patch cords
        // (p0/p1 vs q0/q1) but traverse the same physical trunk cable t.
        let graph = Facts {
            vertices: ["a", "b"].map(str::to_owned).to_vec(),
            cables: ["p0", "p1", "q0", "q1", "t"].map(str::to_owned).to_vec(),
            members: vec![0, 1],
            edges: vec![(0, 1, vec![0, 1, 4]), (0, 1, vec![2, 3, 4])],
        };
        match find(&graph, 1).expect("shared trunk cut must be found") {
            Candidate::Cut { failed, .. } => assert_eq!(failed, vec![4]),
            Candidate::Routes(_) => panic!("expected shared trunk cut"),
        }
    }

    #[test]
    fn backtracking_unpacks_straddling_multi_segment_shortcut() {
        // A 1-hop multi-segment lane uses cables {0, 1}, straddling two 2-hop
        // cable-disjoint routes {0, 3} and {2, 1}. Greedy shortest-path BFS picks
        // the 1-hop lane first regardless of neighbor order, blocking both 0 and 1.
        let graph = Facts {
            vertices: ["s", "t", "u", "v"].map(str::to_owned).to_vec(),
            cables: ["a", "b", "c", "d"].map(str::to_owned).to_vec(),
            members: vec![0, 1],
            edges: vec![
                (0, 1, vec![0, 1]),
                (0, 2, vec![0]),
                (2, 1, vec![3]),
                (0, 3, vec![2]),
                (3, 1, vec![1]),
            ],
        };
        match find(&graph, 1).expect("disjoint witness must be found") {
            Candidate::Routes(w) => assert_eq!(w.routes[1].len(), 2),
            Candidate::Cut { .. } => panic!("expected two cable-disjoint routes"),
        }
    }
}
