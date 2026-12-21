//! A route is live over an ordered range of failures if none of its actual elements is in the
//! range. Share those unions between all failures in the range, and roll them back for its sibling.

use super::{End, PlaneIdx};
use std::{collections::BTreeSet, ops::Range};

struct Route {
    ends: [u32; 2],
    misses: Range<usize>,
}

pub(super) fn unchanged(plane: &PlaneIdx<'_>, baseline: &[u32], failures: &[u32]) -> BTreeSet<u32> {
    let components = baseline
        .iter()
        .enumerate()
        .filter(|&(i, &root)| i == root as usize)
        .count();
    let mut switch_sets = SwitchSets::new(baseline.len());
    let mut incidences = Vec::new();
    let mut routes = Vec::new();
    for link in plane.links {
        let (End::Switch(a), End::Switch(b)) = (link.a, link.b) else {
            continue;
        };
        let start = incidences.len();
        incidences.extend(
            link.elements
                .iter()
                .filter_map(|element| failures.binary_search(element).ok()),
        );
        let end = incidences.len();
        if start == end {
            switch_sets.join([a, b]);
        } else {
            incidences[start..end].sort_unstable();
            routes.push(Route {
                ends: [a, b],
                misses: start..end,
            });
        }
    }
    // These routes survive every failure under consideration.
    switch_sets.history.clear();
    let mut batch = FailureRanges {
        target: components,
        switch_sets,
        incidences,
        unchanged: vec![false; failures.len()],
    };
    batch.visit(0..failures.len(), &mut routes);
    failures
        .iter()
        .copied()
        .zip(batch.unchanged)
        .filter_map(|(element, unchanged)| unchanged.then_some(element))
        .collect()
}

struct FailureRanges {
    target: usize,
    switch_sets: SwitchSets,
    incidences: Vec<usize>,
    unchanged: Vec<bool>,
}

impl FailureRanges {
    fn visit(&mut self, failures: Range<usize>, routes: &mut [Route]) {
        let checkpoint = self.switch_sets.history.len();
        let mut unresolved = 0;
        for i in 0..routes.len() {
            let route = &routes[i];
            let misses = &self.incidences[route.misses.clone()];
            let first = misses.partition_point(|&at| at < failures.start);
            if misses.get(first).is_some_and(|&at| at < failures.end) {
                routes.swap(i, unresolved);
                unresolved += 1;
            } else {
                self.switch_sets.join(route.ends);
            }
        }
        // Deletion cannot merge old components, so equality of component counts is
        // equality of the entire partition. The installed routes already prove this range.
        if self.switch_sets.count == self.target {
            self.unchanged[failures].fill(true);
        } else if failures.len() > 1 {
            let mid = failures.start + failures.len() / 2;
            let unresolved = &mut routes[..unresolved];
            self.visit(failures.start..mid, unresolved);
            self.visit(mid..failures.end, unresolved);
        }
        self.switch_sets.restore(checkpoint);
    }
}

struct SwitchSets {
    parent: Vec<u32>,
    size: Vec<usize>,
    count: usize,
    history: Vec<(u32, u32)>,
}

impl SwitchSets {
    fn new(switches: usize) -> Self {
        Self {
            parent: (0..switches as u32).collect(),
            size: vec![1; switches],
            count: switches,
            history: Vec::new(),
        }
    }

    fn root(&self, mut vertex: u32) -> u32 {
        while self.parent[vertex as usize] != vertex {
            vertex = self.parent[vertex as usize];
        }
        vertex
    }

    fn join(&mut self, [a, b]: [u32; 2]) {
        let (mut a, mut b) = (self.root(a), self.root(b));
        if a == b {
            return;
        }
        if self.size[a as usize] < self.size[b as usize] {
            std::mem::swap(&mut a, &mut b);
        }
        self.parent[b as usize] = a;
        self.size[a as usize] += self.size[b as usize];
        self.count -= 1;
        self.history.push((a, b));
    }

    fn restore(&mut self, checkpoint: usize) {
        while self.history.len() > checkpoint {
            let (a, b) = self.history.pop().expect("union after checkpoint");
            self.size[a as usize] -= self.size[b as usize];
            self.parent[b as usize] = b;
            self.count += 1;
        }
    }
}
