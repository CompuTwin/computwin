//! `HopCheck` (RT-ARCH-814 step 4b.6-1d): the hop bound of a reachability domain over the
//! skeleton of 4b.6-1c, the grouped sibling of
//! `fabric_analysis::reachability::exact_terminal_path_bound`.
//!
//! The flat check runs a breadth-first search from a pivot terminal over every vertex of the hop
//! graph. Here the graph is the contraction the skeleton states: hubs, hub-to-hub chains grouped
//! into classes by hop length, and terminals grouped behind an anchor hub with one chain. The
//! domain is a [`HopModel`], which holds only what the check reads:
//!
//! - the hubs, with a key each (the order of their vertices in the flat graph);
//! - the edge classes `(lo, hi, hops)` with the key of the vertex next to each end (the least over
//!   the lanes of the class);
//! - the terminal groups `(anchor, hops)` with their members as position intervals, the position
//!   being the index in the domain's sorted member list (the order `terminals` has in the flat
//!   function).
//!
//! # What the flat function reads (L2)
//!
//! `exact_terminal_path_bound` reads the graph only through
//! 1. the hop distance from each pivot and each midpoint to every terminal,
//! 2. the position of each terminal in the list (the first terminal that attains a distance, the
//!    first unreachable one, the next pivot by `(upper bound, Reverse(position))`), and
//! 3. the order of vertex ids, in the one place it breaks a tie: the midpoint walk steps to the
//!    smallest-id neighbour one hop closer to the pivot, and `measured_midpoints` holds ids.
//!
//! So it is a function of distances, positions and the order of ids. This file reproduces each
//! step with the same control flow, over groups.
//!
//! **L2, the midpoint tie-break.** At a hub the neighbours one hop closer to the pivot are the near
//! vertices of the classes whose far hub `y` has `H(y) + hops = H(x)` (`H` the hop distance from
//! the pivot's anchor; a chain of one hop has the far hub itself as its neighbour). The flat
//! choice is the smallest id among them. A class's lanes are parallel chains of the same length,
//! so the smallest near vertex of the class is the smallest over its lanes, which the class stores
//! per side; a candidate's key is the one stored for the side at the hub. The keys of two classes
//! need not follow the order of the far hubs: the choice reads the near keys, never the hub ids.
//!
//! # Distances from a source (a pivot or a midpoint)
//!
//! - to a terminal of group `g`: `d(source, anchor(g)) + hops(g)`, the same for every member of
//!   the group, except for the member whose own chain holds the source;
//! - a source on the chain of member `u` at `j` edges from `u` (`0` the terminal itself) is
//!   `hops - j` from the anchor and `j` from `u`; the other members of its own group are
//!   `hops - j + hops` away;
//! - a source inside a hub-to-hub chain at `k` edges from end `x` (`hops - k` from `y`) reaches a
//!   hub `w` in `min(k + H_x(w), hops - k + H_y(w))`.
//!
//! `H` comes from one Dijkstra over the hubs per source hub (the edge weight is the chain's hop
//! length). The upper bound of each terminal is a constant per group plus an exception for each
//! member that was a pivot or the source of a midpoint, never an entry per member.
//!
//! # The certificate
//!
//! The flat loop ends early only on a bound proof; on a domain whose diameter equals the bound, as
//! the 2GW planes are, every terminal becomes a pivot (a terminal's upper bound reaches the bound
//! only when it was a pivot), so the loop runs once per terminal. [`certify`] proves the pass
//! without it: when every pair of anchors has a common neighbour through a least-hop edge, the
//! distance between any two terminals is at most `h1 + hmin(a1) + hmin(a2) + h2`, and if that is
//! within the bound no pivot can exceed it and none is unreachable, so the flat function returns a
//! pass whatever its path. A domain the certificate does not prove runs [`exact`].
use super::constraints::Whole;
use super::domains::{ClaimSet, HopBound};
use super::skeleton::{Component, Skeleton, SkeletonOf};
use super::{BuildCx, Fact};
use anyhow::{bail, ensure, Context, Result};
use rayon::prelude::*;
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

mod facts;
pub use facts::{
    HopClause, HopContext, HopFact, HopFacts, HopProof, HopRootSlots, SkeletonEvidence,
};

/// A hop distance that does not exist.
pub const INF: u32 = u32::MAX;

/// The chains between two hubs with one hop length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelClass {
    pub lo: u32,
    pub hi: u32,
    pub hops: u32,
    /// The ids of the vertex next to `lo` and next to `hi` (least over the lanes), comparable
    /// with every other id of the model. A chain of one hop has no such vertex: its neighbour is
    /// the other hub, whose id is `hub_key`.
    pub near: (u64, u64),
}

/// The terminals behind one anchor with one chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelGroup {
    pub anchor: u32,
    pub hops: u32,
    /// Sorted, disjoint, inclusive position intervals.
    pub intervals: Vec<(u64, u64)>,
    pub count: u64,
}

/// One domain over its skeleton.
#[derive(Debug, Clone, Default)]
pub struct HopModel {
    pub hubs: usize,
    /// The id of each hub's vertex; read only when a hub is the neighbour (a chain of one hop).
    pub hub_key: Vec<u64>,
    pub classes: Vec<ModelClass>,
    pub groups: Vec<ModelGroup>,
}

/// The outcome of the bound with positions for vertices: the variants of
/// `ExactTerminalPathBound` that are not about an invalid terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HopOutcome {
    Empty,
    Within {
        diameter: u32,
        endpoints: (u64, u64),
    },
    WithinBound {
        observed_lower_bound: u32,
        certified_upper_bound: u32,
        endpoints: (u64, u64),
    },
    Exceeded {
        distance: u32,
        endpoints: (u64, u64),
    },
    Unreachable {
        endpoints: (u64, u64),
    },
}

impl HopOutcome {
    pub fn passes(&self) -> bool {
        matches!(
            self,
            HopOutcome::Within { .. } | HopOutcome::WithinBound { .. }
        )
    }
}

/// What the exact run did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExactStats {
    pub pivots: u64,
    pub dijkstras: u64,
    pub midpoints: u64,
}

impl HopModel {
    /// The number of terminals.
    pub fn terminals(&self) -> u64 {
        self.groups.iter().map(|g| g.count).sum()
    }

    /// Checks the shapes the check relies on: hop lengths of at least one, hubs in range, group
    /// intervals sorted and disjoint, and the positions exactly `0..terminals`.
    pub fn validate(&self) -> Result<()> {
        ensure!(self.hub_key.len() == self.hubs, "one key per hub");
        for c in &self.classes {
            ensure!(c.hops >= 1, "a chain of no hop");
            ensure!(
                (c.lo as usize) < self.hubs && (c.hi as usize) < self.hubs,
                "a class between hubs out of range"
            );
        }
        let mut all: Vec<(u64, u64)> = Vec::new();
        for g in &self.groups {
            // A chain of no hop is a terminal that is its own anchor (a cable between two
            // devices with no crossbar: one of them anchors the pair).
            ensure!((g.anchor as usize) < self.hubs, "an anchor out of range");
            let mut n = 0u64;
            for (lo, hi) in &g.intervals {
                ensure!(lo <= hi, "an empty interval");
                n += hi - lo + 1;
            }
            ensure!(n == g.count && n > 0, "a group's count is its intervals");
            all.extend_from_slice(&g.intervals);
        }
        all.sort_unstable();
        let mut next = 0u64;
        for (lo, hi) in all {
            ensure!(lo == next, "positions are not 0..terminals at {lo}");
            next = hi + 1;
        }
        Ok(())
    }
}

/// The hubs' adjacency through the classes: per hub, the class indices.
#[derive(Debug)]
pub(super) struct Adjacency {
    start: Vec<u32>,
    list: Vec<u32>,
}

impl Adjacency {
    fn new(model: &HopModel) -> Self {
        Self::from_edges(
            model.hubs,
            model.classes.iter().map(|edge| (edge.lo, edge.hi)),
        )
    }

    pub(super) fn from_edges(hubs: usize, edges: impl Iterator<Item = (u32, u32)> + Clone) -> Self {
        let mut start = vec![0u32; hubs + 1];
        for (lo, hi) in edges.clone() {
            start[lo as usize + 1] += 1;
            if lo != hi {
                start[hi as usize + 1] += 1;
            }
        }
        for i in 0..hubs {
            start[i + 1] += start[i];
        }
        let mut cursor = start.clone();
        let mut list = vec![0u32; start[hubs] as usize];
        for (i, (lo, hi)) in edges.enumerate() {
            list[cursor[lo as usize] as usize] = i as u32;
            cursor[lo as usize] += 1;
            if lo != hi {
                list[cursor[hi as usize] as usize] = i as u32;
                cursor[hi as usize] += 1;
            }
        }
        Self { start, list }
    }

    pub(super) fn at(&self, hub: u32) -> &[u32] {
        &self.list[self.start[hub as usize] as usize..self.start[hub as usize + 1] as usize]
    }
}

// ---------------------------------------------------------------------------------------------
// The certificate

/// Whether every terminal pair is provably within `max` hops by an upper bound the skeleton gives
/// (see the module comment). `false` proves nothing; the exact run decides.
pub fn certify(model: &HopModel, max: u32) -> bool {
    if model.groups.is_empty() {
        return false;
    }
    let adj = Adjacency::new(model);
    // Per anchor: its least chain, its longest terminal chain, and the neighbours through a chain
    // of the least length as a bitset over the hubs.
    let mut anchors: Vec<u32> = model.groups.iter().map(|g| g.anchor).collect();
    anchors.sort_unstable();
    anchors.dedup();
    let words = model.hubs.div_ceil(64);
    let mut per = Vec::with_capacity(anchors.len());
    for &a in &anchors {
        let hmax = model
            .groups
            .iter()
            .filter(|g| g.anchor == a)
            .map(|g| g.hops)
            .max()
            .unwrap_or(0);
        // Two terminals behind this anchor, or one terminal and its mates, are 2 hmax apart at
        // most.
        if hmax.saturating_mul(2) > max {
            return false;
        }
        let incident = adj.at(a);
        let hmin = incident
            .iter()
            .map(|c| model.classes[*c as usize].hops)
            .min();
        let mut tight = vec![0u64; words];
        if let Some(hmin) = hmin {
            for c in incident {
                let c = &model.classes[*c as usize];
                if c.hops == hmin {
                    let other = if c.lo == a { c.hi } else { c.lo };
                    tight[other as usize / 64] |= 1 << (other % 64);
                }
            }
        }
        per.push(AnchorCover {
            reach: hmax.saturating_add(hmin.unwrap_or(INF / 4)),
            tight,
        });
    }
    certify_anchor_cover(&per, max)
}

/// Distances to a member and across one incident hub edge, together with
/// the neighbors realizing that bound. Hub bits are local to one component.
pub(crate) struct AnchorCover {
    pub(crate) reach: u32,
    pub(crate) tight: Vec<u64>,
}

pub(crate) fn certify_anchor_cover(per: &[AnchorCover], max: u32) -> bool {
    for i in 0..per.len() {
        for j in i + 1..per.len() {
            if per[i].reach.saturating_add(per[j].reach) > max {
                return false;
            }
            if !per[i]
                .tight
                .iter()
                .zip(&per[j].tight)
                .any(|(x, y)| x & y != 0)
            {
                return false;
            }
        }
    }
    true
}

// ---------------------------------------------------------------------------------------------
// The exact run

/// A vertex the walk and the midpoints can stand on, other than a hub-to-hub chain's ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    Hub(u32),
    /// Inside the chains of `class`, `k` edges (`1..hops`) from the end `side` (0 `lo`, 1 `hi`).
    /// Which lane it is on is not stated: every lane of a class is the same to the check.
    Edge {
        class: u32,
        side: u8,
        k: u32,
    },
    /// On the chain of member `pos` of group `group`, `j` edges (`0..hops`) from the terminal.
    Term {
        group: u32,
        pos: u64,
        j: u32,
    },
}

/// The distance from one source to the terminals: one per group, and the member that owns the
/// source's chain when there is one.
struct Profile {
    d: Vec<u32>,
    owner: Option<(u32, u64, u32)>,
}

struct PivotInfo {
    profile: Profile,
    ecc: u32,
    /// The first position among the other groups at distance `ecc`.
    far_other: Option<u64>,
    /// The first unreachable position among the other groups.
    unreachable_other: Option<u64>,
    own_attains: bool,
}

#[derive(Clone, Copy)]
struct Cursor {
    interval: usize,
    offset: u64,
}

struct Bounds<'m> {
    model: &'m HopModel,
    /// Per group: the upper bound of every member that is not an exception.
    c: Vec<u32>,
    /// Per group: the exceptions' own bounds (members that were a pivot or owned a midpoint).
    exc: Vec<HashMap<u64, u32>>,
    exc_best: Vec<Option<(u32, u64)>>,
    exc_pos: HashSet<u64>,
    cursor: Vec<Cursor>,
    cand: Vec<Option<(u32, u64)>>,
    set: BTreeSet<(u32, Reverse<u64>, u32)>,
}

impl<'m> Bounds<'m> {
    fn new(model: &'m HopModel) -> Self {
        let n = model.groups.len();
        let mut b = Self {
            model,
            c: vec![INF; n],
            exc: vec![HashMap::new(); n],
            exc_best: vec![None; n],
            exc_pos: HashSet::new(),
            cursor: vec![
                Cursor {
                    interval: 0,
                    offset: 0
                };
                n
            ],
            cand: vec![None; n],
            set: BTreeSet::new(),
        };
        for g in 0..n {
            b.refresh(g);
        }
        b
    }

    fn position(&self, g: usize, at: Cursor) -> Option<u64> {
        let iv = self.model.groups[g].intervals.get(at.interval)?;
        Some(iv.0 + at.offset)
    }

    fn refresh(&mut self, g: usize) {
        // Skip the members that became exceptions.
        loop {
            let at = self.cursor[g];
            match self.position(g, at) {
                Some(p) if self.exc_pos.contains(&p) => {
                    let iv = self.model.groups[g].intervals[at.interval];
                    self.cursor[g] = if p < iv.1 {
                        Cursor {
                            interval: at.interval,
                            offset: at.offset + 1,
                        }
                    } else {
                        Cursor {
                            interval: at.interval + 1,
                            offset: 0,
                        }
                    };
                }
                _ => break,
            }
        }
        let mut best: Option<(u32, u64)> = None;
        let mut offer = |ub: u32, pos: u64| {
            if best.is_none_or(|(u, p)| ub > u || (ub == u && pos < p)) {
                best = Some((ub, pos));
            }
        };
        if let Some(p) = self.position(g, self.cursor[g]) {
            offer(self.c[g], p);
        }
        if let Some((x, p)) = self.exc_best[g] {
            if x <= self.c[g] {
                offer(x, p);
            } else {
                // Every exception whose own bound is above the group's is at the group's.
                for (p, x) in &self.exc[g] {
                    offer((*x).min(self.c[g]), *p);
                }
            }
        }
        if let Some((u, p)) = self.cand[g] {
            self.set.remove(&(u, Reverse(p), g as u32));
        }
        self.cand[g] = best;
        if let Some((u, p)) = best {
            self.set.insert((u, Reverse(p), g as u32));
        }
    }

    fn lower_group(&mut self, g: usize, v: u32) {
        if v < self.c[g] {
            self.c[g] = v;
            self.refresh(g);
        }
    }

    fn lower_member(&mut self, g: usize, pos: u64, x: u32) {
        let entry = self.exc[g].entry(pos).or_insert(INF);
        let lowered = x < *entry;
        if lowered {
            *entry = x;
        }
        self.exc_pos.insert(pos);
        if lowered {
            match self.exc_best[g] {
                // The best exception got lower: look again.
                Some((_, p)) if p == pos => {
                    let mut best: Option<(u32, u64)> = None;
                    for (p, x) in &self.exc[g] {
                        if best.is_none_or(|(u, q)| *x > u || (*x == u && *p < q)) {
                            best = Some((*x, *p));
                        }
                    }
                    self.exc_best[g] = best;
                }
                Some((bx, bp)) if x > bx || (x == bx && pos < bp) => {
                    self.exc_best[g] = Some((x, pos));
                }
                Some(_) => {}
                None => self.exc_best[g] = Some((x, pos)),
            }
        }
        self.refresh(g);
    }

    /// The largest upper bound over the terminals, and the pivot it picks.
    fn largest(&self) -> (u32, u64) {
        let (u, Reverse(p), _) = self.set.iter().next_back().expect("a terminal");
        (*u, *p)
    }
}

struct Exact<'m> {
    model: &'m HopModel,
    adj: Adjacency,
    max: u32,
    /// Per interval start, sorted: `(lo, hi, group)`.
    locate: Vec<(u64, u64, u32)>,
    dist: HashMap<u32, Rc<Vec<u32>>>,
    pivots: HashMap<u32, Rc<PivotInfo>>,
    walks: HashMap<(u32, u32), Source>,
    stats: ExactStats,
}

fn add(a: u32, b: u32) -> u32 {
    if a == INF || b == INF {
        INF
    } else {
        a.saturating_add(b).min(INF - 1)
    }
}

impl<'m> Exact<'m> {
    fn new(model: &'m HopModel, max: u32) -> Self {
        let mut locate: Vec<(u64, u64, u32)> = Vec::new();
        for (g, group) in model.groups.iter().enumerate() {
            for (lo, hi) in &group.intervals {
                locate.push((*lo, *hi, g as u32));
            }
        }
        locate.sort_unstable();
        Self {
            model,
            adj: Adjacency::new(model),
            max,
            locate,
            dist: HashMap::new(),
            pivots: HashMap::new(),
            walks: HashMap::new(),
            stats: ExactStats::default(),
        }
    }

    fn group_of(&self, pos: u64) -> u32 {
        let i = self.locate.partition_point(|(lo, _, _)| *lo <= pos);
        self.locate[i - 1].2
    }

    /// The hop distance from `src` to every hub, by buckets (the weights are small integers).
    fn hub_dist(&mut self, src: u32) -> Rc<Vec<u32>> {
        if let Some(d) = self.dist.get(&src) {
            return Rc::clone(d);
        }
        self.stats.dijkstras += 1;
        let mut dist = vec![INF; self.model.hubs];
        let mut buckets: Vec<Vec<u32>> = vec![vec![src]];
        dist[src as usize] = 0;
        let mut d = 0usize;
        while d < buckets.len() {
            let list = std::mem::take(&mut buckets[d]);
            for u in list {
                if dist[u as usize] != d as u32 {
                    continue;
                }
                for &ci in self.adj.at(u) {
                    let c = &self.model.classes[ci as usize];
                    let v = if c.lo == u { c.hi } else { c.lo };
                    let nd = d + c.hops as usize;
                    if (nd as u64) < u64::from(dist[v as usize]) {
                        dist[v as usize] = nd as u32;
                        if buckets.len() <= nd {
                            buckets.resize_with(nd + 1, Vec::new);
                        }
                        buckets[nd].push(v);
                    }
                }
            }
            d += 1;
        }
        let dist = Rc::new(dist);
        self.dist.insert(src, Rc::clone(&dist));
        dist
    }

    fn profile(&mut self, source: Source) -> Profile {
        let groups = &self.model.groups;
        match source {
            Source::Hub(x) => {
                let hx = self.hub_dist(x);
                Profile {
                    d: groups
                        .iter()
                        .map(|g| add(hx[g.anchor as usize], g.hops))
                        .collect(),
                    owner: None,
                }
            }
            Source::Edge { class, side, k } => {
                let c = &self.model.classes[class as usize];
                let (x, y) = if side == 0 {
                    (c.lo, c.hi)
                } else {
                    (c.hi, c.lo)
                };
                let hops = c.hops;
                let hx = self.hub_dist(x);
                let hy = self.hub_dist(y);
                Profile {
                    d: self
                        .model
                        .groups
                        .iter()
                        .map(|g| {
                            let w = g.anchor as usize;
                            let to = add(k, hx[w]).min(add(hops - k, hy[w]));
                            add(to, g.hops)
                        })
                        .collect(),
                    owner: None,
                }
            }
            Source::Term { group, pos, j } => {
                let anchor = groups[group as usize].anchor;
                let base = groups[group as usize].hops - j;
                let ha = self.hub_dist(anchor);
                Profile {
                    d: self
                        .model
                        .groups
                        .iter()
                        .map(|g| add(add(base, ha[g.anchor as usize]), g.hops))
                        .collect(),
                    owner: Some((group, pos, j)),
                }
            }
        }
    }

    fn live(&self, g: usize, owner: Option<(u32, u64, u32)>) -> u64 {
        self.model.groups[g].count - u64::from(owner.is_some_and(|o| o.0 as usize == g))
    }

    /// The first position of group `g` that is not `except`.
    fn first_except(&self, g: usize, except: Option<u64>) -> Option<u64> {
        let iv = &self.model.groups[g].intervals;
        let (lo, hi) = iv[0];
        if Some(lo) != except {
            return Some(lo);
        }
        if hi > lo {
            Some(lo + 1)
        } else {
            iv.get(1).map(|x| x.0)
        }
    }

    /// The pivot's profile and eccentricity, shared by the members of its group.
    fn pivot_info(&mut self, group: u32, pos: u64) -> Rc<PivotInfo> {
        if let Some(p) = self.pivots.get(&group) {
            return Rc::clone(p);
        }
        let profile = self.profile(Source::Term { group, pos, j: 0 });
        let g0 = group as usize;
        let mut ecc = 0u32;
        let mut far: Option<u64> = None;
        let mut unreachable: Option<u64> = None;
        for g in 0..self.model.groups.len() {
            if g == g0 {
                continue;
            }
            let first = self.first_except(g, None).expect("a group has a member");
            let d = profile.d[g];
            if d == INF {
                unreachable = Some(unreachable.map_or(first, |u| u.min(first)));
            } else if d > ecc {
                ecc = d;
                far = Some(first);
            } else if d == ecc && d > 0 && far.is_some_and(|f| first < f) {
                far = Some(first);
            }
        }
        // The pivot's mates, when it has any: the same distance for each.
        let own = profile.d[g0];
        let mut own_attains = false;
        if self.model.groups[g0].count > 1 {
            if own > ecc {
                ecc = own;
                far = None;
                own_attains = true;
            } else if own == ecc && own > 0 {
                own_attains = true;
            }
        }
        let info = Rc::new(PivotInfo {
            profile,
            ecc,
            far_other: far,
            unreachable_other: unreachable,
            own_attains,
        });
        self.pivots.insert(group, Rc::clone(&info));
        info
    }

    /// The midpoint `shortest_path_midpoint` returns: from the farthest terminal, one step at a
    /// time to the neighbour one hop closer to the pivot, the smallest key first (L2).
    fn midpoint(
        &mut self,
        pivot: (u32, u64),
        far: (u32, u64),
        ecc: u32,
        hp: &Rc<Vec<u32>>,
    ) -> Source {
        let (g_p, pos_p) = pivot;
        let (g_f, pos_f) = far;
        let target = ecc / 2;
        if pos_f == pos_p {
            return Source::Term {
                group: g_p,
                pos: pos_p,
                j: 0,
            };
        }
        if let Some(s) = self.walks.get(&(g_p, g_f)) {
            return *s;
        }
        let h_p = self.model.groups[g_p as usize].hops;
        let a_p = self.model.groups[g_p as usize].anchor;
        let mut cur = Source::Term {
            group: g_f,
            pos: pos_f,
            j: 0,
        };
        let mut cd = ecc;
        while cd > target {
            cur = match cur {
                Source::Term { group, pos, j } => {
                    if pos == pos_p {
                        Source::Term {
                            group,
                            pos,
                            j: j - 1,
                        }
                    } else if j + 1 == self.model.groups[group as usize].hops {
                        Source::Hub(self.model.groups[group as usize].anchor)
                    } else {
                        Source::Term {
                            group,
                            pos,
                            j: j + 1,
                        }
                    }
                }
                Source::Hub(x) => {
                    if x == a_p && cd == h_p {
                        Source::Term {
                            group: g_p,
                            pos: pos_p,
                            j: h_p - 1,
                        }
                    } else {
                        let mut best: Option<(u64, Source)> = None;
                        for &ci in self.adj.at(x) {
                            let c = &self.model.classes[ci as usize];
                            let (side, y) = if c.lo == x { (0u8, c.hi) } else { (1u8, c.lo) };
                            if y == x || hp[y as usize] == INF || hp[x as usize] == INF {
                                continue;
                            }
                            if hp[y as usize] as u64 + u64::from(c.hops)
                                != u64::from(hp[x as usize])
                            {
                                continue;
                            }
                            let (key, next) = if c.hops == 1 {
                                (self.model.hub_key[y as usize], Source::Hub(y))
                            } else {
                                let near = if side == 0 { c.near.0 } else { c.near.1 };
                                (
                                    near,
                                    Source::Edge {
                                        class: ci,
                                        side,
                                        k: 1,
                                    },
                                )
                            };
                            if best.is_none_or(|(k, _)| key < k) {
                                best = Some((key, next));
                            }
                        }
                        best.expect("a reachable terminal has a neighbour one hop closer")
                            .1
                    }
                }
                Source::Edge { class, side, k } => {
                    let c = &self.model.classes[class as usize];
                    if k + 1 == c.hops {
                        Source::Hub(if side == 0 { c.hi } else { c.lo })
                    } else {
                        Source::Edge {
                            class,
                            side,
                            k: k + 1,
                        }
                    }
                }
            };
            cd -= 1;
        }
        // A hub or a chain between hubs is the same for every member of the groups.
        if !matches!(cur, Source::Term { .. }) {
            self.walks.insert((g_p, g_f), cur);
        }
        cur
    }

    /// The loop of `exact_terminal_path_bound`, over groups.
    fn run(&mut self) -> HopOutcome {
        if self.model.groups.is_empty() {
            return HopOutcome::Empty;
        }
        let max_hops = self.max;
        let mut bounds = Bounds::new(self.model);
        let mut pivot_pos = 0u64;
        let mut lower = 0u32;
        let mut global_upper = INF;
        let mut endpoints = (0u64, 0u64);
        let mut measured: HashSet<Source> = HashSet::new();
        let mut used_pivots: HashSet<u64> = HashSet::new();
        let mut applied: HashSet<u32> = HashSet::new();
        loop {
            // A pivot is picked once: after it the bound of its terminal is its eccentricity, at
            // or below the lower bound, which ends the loop before it could be picked again.
            if !used_pivots.insert(pivot_pos) {
                unreachable!("the pivot {pivot_pos} was picked twice");
            }
            self.stats.pivots += 1;
            let g_p = self.group_of(pivot_pos);
            let info = self.pivot_info(g_p, pivot_pos);
            if let Some(p) = info.unreachable_other {
                return HopOutcome::Unreachable {
                    endpoints: (pivot_pos, p),
                };
            }
            let ecc = info.ecc;
            let own = if info.own_attains {
                self.first_except(g_p as usize, Some(pivot_pos))
            } else {
                None
            };
            let farthest = match (info.far_other, own) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) | (None, Some(a)) => a,
                (None, None) => pivot_pos,
            };
            if ecc > max_hops {
                return HopOutcome::Exceeded {
                    distance: ecc,
                    endpoints: (pivot_pos, farthest),
                };
            }
            if ecc > lower {
                lower = ecc;
                endpoints = (pivot_pos, farthest);
            }
            // The upper bound of each terminal: its distance to the pivot plus the pivot's
            // eccentricity. The members of the pivot's group are all at `own`, the pivot at 0.
            if applied.insert(g_p) {
                for g in 0..self.model.groups.len() {
                    bounds.lower_group(g, add(info.profile.d[g], ecc));
                }
            }
            bounds.lower_member(g_p as usize, pivot_pos, ecc);
            let upper = bounds.largest().0.min(global_upper);
            if upper <= lower {
                return HopOutcome::Within {
                    diameter: lower,
                    endpoints,
                };
            }
            if upper <= max_hops {
                return HopOutcome::WithinBound {
                    observed_lower_bound: lower,
                    certified_upper_bound: upper,
                    endpoints,
                };
            }

            // The midpoint of the pivot-to-farthest geodesic.
            let g_f = self.group_of(farthest);
            let hp = self.hub_dist(self.model.groups[g_p as usize].anchor);
            let mid = self.midpoint((g_p, pivot_pos), (g_f, farthest), ecc, &hp);
            if measured.insert(mid) {
                self.stats.midpoints += 1;
                let profile = self.profile(mid);
                // The distances from the midpoint to every terminal.
                let (mut radius, mut second) = (0u32, 0u32);
                let mut first_inf: Option<u64> = None;
                let mut take = |d: u32, count: u64| {
                    for _ in 0..count.min(2) {
                        if d >= radius {
                            second = radius;
                            radius = d;
                        } else if d > second {
                            second = d;
                        }
                    }
                };
                for g in 0..self.model.groups.len() {
                    let live = self.live(g, profile.owner);
                    if live == 0 {
                        continue;
                    }
                    if profile.d[g] == INF {
                        let first = self
                            .first_except(g, profile.owner.map(|o| o.1))
                            .expect("a live member");
                        first_inf = Some(first_inf.map_or(first, |u| u.min(first)));
                    } else {
                        take(profile.d[g], live);
                    }
                }
                if let Some((_, _, j)) = profile.owner {
                    take(j, 1);
                }
                if let Some(p) = first_inf {
                    return HopOutcome::Unreachable {
                        endpoints: (pivot_pos, p),
                    };
                }
                global_upper = global_upper.min(add(radius, second));
                for g in 0..self.model.groups.len() {
                    bounds.lower_group(g, add(profile.d[g], radius));
                }
                if let Some((g, pos, j)) = profile.owner {
                    bounds.lower_member(g as usize, pos, add(j, radius));
                }
            }
            let upper = bounds.largest().0.min(global_upper);
            if upper <= lower {
                return HopOutcome::Within {
                    diameter: lower,
                    endpoints,
                };
            }
            if upper <= max_hops {
                return HopOutcome::WithinBound {
                    observed_lower_bound: lower,
                    certified_upper_bound: upper,
                    endpoints,
                };
            }
            pivot_pos = bounds.largest().1;
        }
    }
}

/// The exact outcome of the bound, the variant and the endpoints of the flat function.
pub fn exact(model: &HopModel, max: u32) -> (HopOutcome, ExactStats) {
    let mut run = Exact::new(model, max);
    let outcome = run.run();
    (outcome, run.stats)
}

/// How a domain was decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// The certificate proved the pass.
    Certified,
    /// The exact run decided it.
    Exact(ExactStats),
}

/// The check as the build runs it: the certificate, then the exact run when it does not prove the
/// pass. A certified domain has no outcome of its own (the flat function would say `Within` or
/// `WithinBound`, with figures that nothing reads).
pub fn check(model: &HopModel, max: u32) -> (Option<HopOutcome>, How) {
    if certify(model, max) {
        return (None, How::Certified);
    }
    let (outcome, stats) = exact(model, max);
    (Some(outcome), How::Exact(stats))
}

// ---------------------------------------------------------------------------------------------
// The fact

/// A domain's decision.
#[derive(Debug, Clone)]
pub struct DomainVerdict {
    /// The index in `ClaimSet::bounds`.
    pub bound: usize,
    /// The domain's index in `ClaimSet::domains`.
    pub domain: usize,
    pub scope: String,
    pub max: u32,
    /// `None` when the certificate proved the pass.
    pub outcome: Option<HopOutcome>,
    pub how: How,
    pub hubs: usize,
    pub classes: usize,
    pub groups: usize,
    pub terminals: u64,
}

/// `HopCheck`'s value: one verdict per hop bound in the order of `project`, or the reason the
/// design is outside what the skeleton models.
#[derive(Debug, Default)]
pub struct HopVerdicts {
    /// A contracted skeleton cannot certify the graph distance of these interior terminals.
    pub physical_members: bool,
    pub unsupported: Option<String>,
    pub verdicts: Vec<DomainVerdict>,
    pub millis: f64,
}

pub struct HopCheck;

/// The model of one component, or why it is not modelled.
pub fn model_of(component: &Component, members: u128) -> Result<HopModel> {
    let mut classes = Vec::with_capacity(component.edges.len());
    for e in &component.edges {
        if e.hops < 2 {
            bail!("a hub-to-hub chain of {} hop is not modelled", e.hops);
        }
        classes.push(ModelClass {
            lo: e.lo,
            hi: e.hi,
            hops: e.hops,
            near: (u64::from(e.near.0), u64::from(e.near.1)),
        });
    }
    let mut hubs = component.hubs.len();
    let mut hub_key: Vec<u64> = (0..hubs as u64).collect();
    let mut direct_hubs: std::collections::BTreeMap<(u32, u32), (u32, [bool; 2])> =
        std::collections::BTreeMap::new();
    if component.groups.iter().any(|g| g.direct_end().is_some()) {
        for g in &component.groups {
            let Some(end) = g.direct_end() else {
                continue;
            };
            ensure!(
                g.count == 1
                    && !component
                        .edges
                        .iter()
                        .any(|e| e.lo == g.anchor || e.hi == g.anchor)
                    && !component
                        .groups
                        .iter()
                        .any(|o| o.direct_end().is_none() && o.anchor == g.anchor),
                "direct link shares a forwarding or multi-member terminal anchor"
            );
            let entry = direct_hubs.entry((g.anchor, g.near)).or_insert_with(|| {
                let id = u32::try_from(hubs).expect("hub index");
                hubs += 1;
                hub_key.push(u64::from(id));
                (id, [false, false])
            });
            ensure!(
                !std::mem::replace(&mut entry.1[end], true),
                "duplicate direct link end at terminal anchor"
            );
        }
    }
    let groups: Vec<ModelGroup> = component
        .groups
        .iter()
        .map(|g| ModelGroup {
            anchor: g
                .direct_end()
                .map_or(g.anchor, |_| direct_hubs[&(g.anchor, g.near)].0),
            hops: g.hops,
            intervals: g.intervals.clone(),
            count: g.count,
        })
        .collect();
    let model = HopModel {
        hubs,
        hub_key,
        classes,
        groups,
    };
    ensure!(
        u128::from(model.terminals()) == members,
        "the groups hold {} terminals of the {members} members of the domain",
        model.terminals()
    );
    model.validate()?;
    Ok(model)
}

/// The decisions of the hop bounds of a built skeleton, the certificate first.
pub fn verdicts(set: &ClaimSet, skeleton: &SkeletonOf) -> Result<HopVerdicts> {
    let clock = std::time::Instant::now();
    let mut out = HopVerdicts::default();
    if let Some(why) = &skeleton.unsupported {
        out.unsupported = Some(why.clone());
        return Ok(out);
    }
    let mut jobs: Vec<(usize, &HopBound, &Component)> = Vec::new();
    for (i, bound) in set.bounds.iter().enumerate() {
        let Some(component) = skeleton.components.iter().find(|c| c.key == bound.scope) else {
            out.unsupported = Some(format!("no skeleton component for domain {}", bound.scope));
            return Ok(out);
        };
        jobs.push((i, bound, component));
    }
    // The check reads the hubs, the edge classes and the groups of a component, its member count
    // and the bound: the domains of a design built from one pattern (the planes of the 2GW) have
    // the same of all of them, so the check runs once for each such class of domains and its
    // decision is told for each (the scope, the bound's index and the domain's index are the
    // only things that differ).
    let mut leader_of: Vec<usize> = Vec::with_capacity(jobs.len());
    let mut leaders: Vec<usize> = Vec::new();
    for (at, (_, bound, component)) in jobs.iter().enumerate() {
        let members = set.len(component.domain);
        let found = leaders.iter().position(|&leader| {
            let (_, other_bound, other) = &jobs[leader];
            other_bound.max == bound.max
                && set.len(other.domain) == members
                && other.hubs.len() == component.hubs.len()
                && (other.shares_rows(component) || other.edges == component.edges)
                && other.groups == component.groups
        });
        match found {
            Some(class) => leader_of.push(class),
            None => {
                leader_of.push(leaders.len());
                leaders.push(at);
            }
        }
    }
    // Eight at a time: each holds its model (a copy of the class list) while it runs.
    let mut decided: Vec<std::result::Result<DomainVerdict, String>> =
        Vec::with_capacity(leaders.len());
    for chunk in leaders.chunks(8) {
        decided.extend(
            chunk
                .par_iter()
                .map(|&at| {
                    let (i, bound, component) = &jobs[at];
                    let one = || -> Result<DomainVerdict> {
                        let model = model_of(component, set.len(component.domain))?;
                        let (outcome, how) = check(&model, bound.max);
                        Ok(DomainVerdict {
                            bound: *i,
                            domain: component.domain,
                            scope: bound.scope.clone(),
                            max: bound.max,
                            outcome,
                            how,
                            hubs: model.hubs,
                            classes: model.classes.len(),
                            groups: model.groups.len(),
                            terminals: model.terminals(),
                        })
                    };
                    one().map_err(|e| format!("{e:#}"))
                })
                .collect::<Vec<_>>(),
        );
    }
    let results: Vec<Result<DomainVerdict>> = jobs
        .iter()
        .zip(&leader_of)
        .map(|((i, bound, component), &class)| match &decided[class] {
            Ok(v) => Ok(DomainVerdict {
                bound: *i,
                domain: component.domain,
                scope: bound.scope.clone(),
                ..v.clone()
            }),
            Err(message) => Err(anyhow::anyhow!("{message}")),
        })
        .collect();
    for r in results {
        match r {
            Ok(v) => out.verdicts.push(v),
            Err(e) => {
                out.verdicts.clear();
                out.unsupported = Some(format!("{e:#}"));
                break;
            }
        }
    }
    out.millis = clock.elapsed().as_secs_f64() * 1e3;
    Ok(out)
}

impl Fact for HopCheck {
    type Key = Whole;
    type Value = HopVerdicts;
    const NAME: &'static str = "HopCheck";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<HopVerdicts> {
        use super::flat_order::{FlatVertexKey, Seq};
        let set = cx.get::<super::domain_reps::RepClaims>(Whole)?;
        if !set.bounds.is_empty() && super::internal::has_topology_view(cx)? {
            let domains = cx.get::<super::domains::Domains>(Whole)?;
            let order = cx.get::<FlatVertexKey>(Whole)?;
            for class in 0..domains.classes.len() {
                for member in domains.member_runs(cx, class)? {
                    let part = member.levels.last().map_or(member.term, |hop| {
                        cx.ids().child(hop.parent, super::LocalCell(hop.run.start))
                    });
                    if !order.device(part).is_some_and(|site| {
                        site.seq == Seq::Compute
                            && site
                                .slots
                                .get(&member.tail)
                                .is_some_and(|slot| *slot < site.ports)
                    }) {
                        return Ok(HopVerdicts {
                            physical_members: true,
                            unsupported: Some("reachability includes interior terminals whose physical hops are absent from the contracted fabric skeleton".to_owned()),
                            ..Default::default()
                        });
                    }
                }
            }
        }
        let skeleton = cx.get::<Skeleton>(Whole)?;
        verdicts(&set, &skeleton)
    }
}

/// A hop bound a design breaks: the rejection's words and the clauses it blames.
#[derive(Debug, Clone)]
pub struct HopRejection {
    /// The index in `ClaimSet::bounds`.
    pub bound: usize,
    pub words: String,
    /// The bound's clauses that concern the hop count, as `verilog_hops` blames them.
    pub clauses: Vec<fabric_verilog::constraints::ConstraintObligation>,
}

/// An unlimited hop bound still requires every member of its domain to be connected.
/// Interior power and recovery terminals are counted on their physical components.
fn physically_connected_domains(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
) -> Result<bool> {
    use crate::term_graph::{connectivity::KIND_ENDPOINT, folds::physical_graph};
    let domains = cx.get::<super::domains::Domains>(Whole)?;
    if domains.classes.is_empty()
        || domains
            .classes
            .iter()
            .any(|class| class.count != 1 || class.bound.max != u32::MAX)
    {
        return Ok(false);
    }
    let summary = physical_graph(cx, model)?.physical_components();
    let mut covered = vec![(0u128, 0u128); domains.classes.len()];
    for (weights, copies) in summary.closed_by_counts {
        for ((kind, domain), members) in weights {
            if kind == KIND_ENDPOINT {
                let Some((components, terminals)) = covered.get_mut(domain as usize) else {
                    return Ok(false);
                };
                *components += copies;
                *terminals += members * copies;
            }
        }
    }
    Ok(covered
        .into_iter()
        .enumerate()
        .all(|(domain, (components, terminals))| {
            components == 1 && terminals == domains.len(domain)
        }))
}

enum PhysicalCheck {
    Proven(Vec<(usize, HopProof)>),
    Broken(HopRejection),
    Unsupported,
}

/// The physical rows also include members on a cable or a switch, where the hub
/// skeleton has no terminal group. Structural distances preserve the flat first
/// pivot's witness order without opening the rest of the design.
fn physical_hop_bounds(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    set: &ClaimSet,
) -> Result<PhysicalCheck> {
    use crate::term_graph::{
        folds::{folded_model, physical_rows},
        local_graph::{rows_with_logical_incidence, LocalGraphs},
        physical_hops::Distances,
    };
    use crate::verilog_hops::{hop_failure_words, hop_rejection_words, HopFailure};
    use fabric_model::normalized::Table;

    // GraphIR gives an authored logical link one adjacency even when its
    // physical route is unknown.
    let mut rows = if model
        .rows
        .keys()
        .any(|key| key.table == Table::TopoLogicalLinks)
    {
        if super::power_budget::wiring_variant_terms(model).is_none() {
            return Ok(PhysicalCheck::Unsupported);
        }
        let stored = folded_model(cx, model)?;
        rows_with_logical_incidence(model, &stored.graph)?
    } else {
        physical_rows(cx, model)?
    };
    // Domain weights can export a terminal for accounting even when no
    // connection crosses that boundary. The distance proof needs only paths.
    for term in &mut rows {
        term.domains.clear();
    }
    let graph = LocalGraphs::from_rows(&rows, i64::from(model.root.0))?;
    let has_variants = model.terms.values().any(|term| term.variant_of.is_some());
    let mut distances = Distances::new(&graph);
    let mut proved = Vec::with_capacity(set.bounds.len());
    for (index, bound) in set.bounds.iter().enumerate() {
        let Some(domain) = set
            .domains
            .iter()
            .position(|domain| domain.key == bound.scope)
        else {
            return Ok(PhysicalCheck::Unsupported);
        };
        let members = set.members(domain)?;
        let Some(endpoints) = physical_members(&graph, &members) else {
            return Ok(PhysicalCheck::Unsupported);
        };
        let weight = set.bound_weight(index);
        if weight != 1 {
            let super::domains::Members::Composed { prefix, .. } = &set.domains[domain].members
            else {
                return Ok(PhysicalCheck::Unsupported);
            };
            if !closed_physical_representative(
                cx,
                &graph,
                prefix,
                &endpoints,
                &set.bound_contexts[index],
                weight,
                has_variants,
            )? {
                return Ok(PhysicalCheck::Unsupported);
            }
        }

        let reject = |failure| {
            PhysicalCheck::Broken(HopRejection {
                bound: index,
                words: hop_rejection_words(
                    &bound.origins,
                    &bound.scope,
                    &hop_failure_words(failure),
                ),
                clauses: hop_clauses(bound).cloned().collect(),
            })
        };
        use crate::term_graph::physical_hops::Bound;
        let rank = |terminal: &crate::term_graph::physical_hops::Terminal| {
            physical_vertex_order(cx, model, &graph, terminal)
        };
        let (verdict, proof) = distances.bound_with_proof(&endpoints, bound.max, rank)?;
        match verdict {
            Bound::Within => {
                let proof = proof.context("a proved physical hop bound lost its witness")?;
                let endpoints = proof.endpoints.map(|at| members[at].clone());
                let evidence = proof_from_bounds(
                    proof.observed_lower_bound,
                    proof.certified_upper_bound,
                    endpoints,
                );
                proved.push((domain, evidence));
            }
            Bound::Unreachable { from, to } => {
                return Ok(reject(HopFailure::Unreachable {
                    from: &members[from],
                    to: &members[to],
                }));
            }
            Bound::Exceeded { from, to, distance } => {
                return Ok(reject(HopFailure::Exceeded {
                    distance,
                    max: bound.max,
                    from: &members[from],
                    to: &members[to],
                }));
            }
            Bound::Unsupported => return Ok(PhysicalCheck::Unsupported),
        }
    }
    Ok(PhysicalCheck::Proven(proved))
}

/// A weighted claim fixes the coordinates below an island. Its stride is the
/// size of that suffix, so successive ordinals vary only the island's placement.
pub(super) fn closed_physical_representative(
    cx: &BuildCx<'_>,
    graph: &crate::term_graph::local_graph::LocalGraphs,
    prefix: &str,
    endpoints: &[crate::term_graph::physical_hops::Terminal],
    context: &super::domains::BoundContext,
    weight: u128,
    has_variants: bool,
) -> Result<bool> {
    use super::constraints::render_chain;
    use super::placement_runs::{chain_at, min_text_chain};

    let root_group = context.root_group();
    let count = if let Some((group, _)) = root_group {
        u128::from(group.len()).checked_mul(context.stride)
    } else {
        context.runs.iter().try_fold(1u128, |count, hop| {
            count.checked_mul(u128::from(hop.run.len()))
        })
    };
    if (root_group.is_none() && context.representative >= context.stride)
        || count.is_none()
        || count != context.stride.checked_mul(weight)
    {
        return Ok(false);
    }
    let chain = chain_at(&context.runs, context.representative);
    if render_chain(cx.ids(), &chain) != prefix {
        return Ok(false);
    }
    if root_group.is_some_and(|(group, _)| group.is_sparse() || group.connected()) {
        // The cohort proved its complete actual routed layouts. The
        // enclosing range can contain other effective terms, so do not
        // treat those placements as members of this proof.
        let scope = graph.resolve_scope(&render_chain(cx.ids(), &chain[..1]))?;
        return Ok(endpoints
            .iter()
            .all(|end| end.path.starts_with(&scope.path)));
    }
    let mut suffix = 1u128;
    for (depth, hop) in context.runs.iter().enumerate().rev() {
        if suffix > context.stride {
            break;
        }
        if suffix == context.stride {
            let island = &chain[..=depth];
            let scope = graph.resolve_scope(&render_chain(cx.ids(), island))?;
            // Check physical boundaries, including the lanes that HopRuns omits.
            if graph.terms[scope.term].ports.is_empty()
                && endpoints
                    .iter()
                    .all(|end| end.path.starts_with(&scope.path))
            {
                // The representative must also be first among the copies it proves
                // in the authored order used for the flat first-failure witness.
                let delimiter = if depth + 1 == chain.len() { ':' } else { '/' };
                let first = min_text_chain(cx, &context.runs[..=depth], delimiter);
                return Ok(first == island
                    && (!has_variants
                        || same_effective_island(graph, &context.runs[..=depth], scope.term)));
            }
        }
        // This product is a suffix of the checked total above.
        suffix *= u128::from(hop.run.len());
    }

    if !has_variants
        && context.runs.first().is_some_and(|hop| {
            context
                .closed_group
                .as_ref()
                .is_some_and(|group| group.run == hop.run)
                && context.stride.checked_mul(u128::from(hop.run.len())) == count
        })
    {
        // The stored group already proves which root is first in authored
        // order. Each suffix ordinal keeps its exact endpoints inside it.
        let scope = graph.resolve_scope(&render_chain(cx.ids(), &chain[..1]))?;
        return Ok(endpoints
            .iter()
            .all(|end| end.path.starts_with(&scope.path)));
    }
    Ok(false)
}

/// All varying placements must reach the same effective island term. Resolve
/// each level over local cell tables, once per distinct term. The graph of
/// that term already holds the effective children and their exact wiring.
fn same_effective_island(
    graph: &crate::term_graph::local_graph::LocalGraphs,
    prefix: &[super::placement_runs::Hop],
    expected: crate::term_graph::connectivity::TermId,
) -> bool {
    use std::collections::BTreeSet;

    let mut current = BTreeSet::from([graph.root]);
    let mut next = BTreeSet::new();
    for hop in prefix {
        for term in current {
            let Some(children) =
                graph.cell_child[term].get(hop.run.start as usize..hop.run.end as usize)
            else {
                return false;
            };
            next.extend(children.iter().copied());
        }
        current = std::mem::take(&mut next);
    }
    current.len() == 1 && current.contains(&expected)
}

/// Check the same declared physical members at several bounds without expansion.
pub fn physical_domain_certificates(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    members: &[String],
    caps: &[u32],
) -> Result<Vec<crate::term_graph::physical_hops::Bound>> {
    use crate::term_graph::{folds::physical_graph, physical_hops::Distances};
    let graph = physical_graph(cx, model)?;
    let mut distances = Distances::new(&graph);
    let Some(endpoints) = physical_members(&graph, members) else {
        return Ok(caps
            .iter()
            .map(|_| crate::term_graph::physical_hops::Bound::Unsupported)
            .collect());
    };
    let rank = |terminal: &_| physical_vertex_order(cx, model, &graph, terminal);
    caps.iter()
        .map(|&max| distances.bound(&endpoints, max, rank))
        .collect()
}

pub(super) fn physical_members(
    graph: &crate::term_graph::local_graph::LocalGraphs,
    members: &[String],
) -> Option<Vec<crate::term_graph::physical_hops::Terminal>> {
    use crate::term_graph::physical_hops::Terminal;
    members
        .iter()
        .map(|member| {
            let (path, _, vertex) = graph.resolve_terminal(member)?;
            Some(Terminal { path, vertex })
        })
        .collect()
}

/// Flat emission key obtained from the selected part alone, without unfolding
/// the instances of other placements of its term.
fn physical_vertex_order(
    cx: &BuildCx<'_>,
    model: &fabric_model::normalized::Model,
    graph: &crate::term_graph::local_graph::LocalGraphs,
    terminal: &crate::term_graph::physical_hops::Terminal,
) -> Result<Option<super::flat_order::VertexKey>> {
    use super::flat_order::{FlatVertexKey, VertexKey};
    use crate::term_graph::internal::{instance_vertices, ModelDevicePorts};
    use fabric_model::{
        internal_topology::InternalTopologyInstance,
        normalized::{absolutize, Table, TermKey},
    };

    let at = terminal
        .path
        .iter()
        .fold(graph.root, |term, &(placement, _)| {
            graph.terms[term].children[placement].term
        });
    let scope = graph.name_of(&terminal.path);
    let vertex = &graph.info[at][terminal.vertex as usize];
    let name = match &vertex.pin_name {
        Some(name) if scope.is_empty() => name.clone(),
        Some(name) => format!("{scope}/{name}"),
        None => format!("{scope}#crossbar"),
    };
    let order = cx.get::<FlatVertexKey>(Whole)?;
    if let Some(key) = order.key(cx, &name, true)? {
        return Ok(Some(key));
    }
    let Some((&id, _)) = graph.ids.iter().find(|(_, index)| **index == at) else {
        return Ok(None);
    };
    let term = TermKey(u32::try_from(id)?);
    let mut device_ports = None;
    for (key, row) in &model.rows {
        if key.term != term || key.table != Table::TopoInstances {
            continue;
        }
        let ports = match &device_ports {
            Some(ports) => ports,
            None => device_ports.insert(ModelDevicePorts::new(model)?),
        };
        let row = if scope.is_empty() {
            row.clone()
        } else {
            absolutize(row.clone(), &scope)
        };
        let instance: InternalTopologyInstance = serde_json::from_value(row)?;
        let vertices = instance_vertices(&instance, &|component, port, _| {
            ports.is_device_port(term, &scope, &instance.owner_path, component, port)
        })?;
        if let Some(local) = vertices.iter().position(|vertex| vertex.path == name) {
            return Ok(Some(VertexKey::Internal {
                owner: instance.owner_path,
                local: u32::try_from(local)?,
            }));
        }
    }
    Ok(None)
}

/// The first hop bound the design breaks, in the order of `project`, with the flat words (`None`:
/// every bound holds).
///
/// RT-ARCH-1032 checks interior terminals against their stored physical distances
/// when the contracted hop skeleton has no group for them.
pub fn first_failure(
    cx: &BuildCx<'_>,
    model: Option<&fabric_model::normalized::Model>,
) -> Result<Option<HopRejection>> {
    let set = cx.get::<super::domain_reps::RepClaims>(Whole)?;
    Ok(decide(cx, model, &set)?.err())
}

enum Admitted {
    NoBounds,
    Skeleton(Arc<HopVerdicts>),
    Physical(Vec<(usize, HopProof)>),
    Connected,
}

fn hop_clauses(
    bound: &HopBound,
) -> impl Iterator<Item = &fabric_verilog::constraints::ConstraintObligation> {
    bound
        .clauses
        .iter()
        .filter(|clause| !crate::verilog_hops::is_latency_property(clause.property))
}

fn decide(
    cx: &BuildCx<'_>,
    model: Option<&fabric_model::normalized::Model>,
    set: &ClaimSet,
) -> Result<Result<Admitted, HopRejection>> {
    use crate::verilog_hops::{hop_failure_words, hop_rejection_words, HopFailure};
    if set.bounds.is_empty() {
        return Ok(Ok(Admitted::NoBounds));
    }
    let checked = if model.is_some_and(super::terminal_ends::switch_topology_varies) {
        None
    } else {
        Some(cx.get::<HopCheck>(Whole)?)
    };
    let why = checked.as_ref().map_or(
        Some("switch forwarding varies by inherited wiring context"),
        |checked| checked.unsupported.as_deref(),
    );
    if let Some(why) = why {
        if let Some(model) = model {
            if physically_connected_domains(cx, model)? {
                return Ok(Ok(Admitted::Connected));
            }
            match physical_hop_bounds(cx, model, set)? {
                PhysicalCheck::Proven(proofs) => return Ok(Ok(Admitted::Physical(proofs))),
                PhysicalCheck::Broken(rejection) => return Ok(Err(rejection)),
                PhysicalCheck::Unsupported => {}
            }
        }
        return Err(super::uncomposed::Uncomposed::new(format!(
            "the stored physical topology cannot compose this hop bound ({why})"
        ))
        .into());
    }
    let checked = checked.context("a supported hop check requires a skeleton proof")?;
    let mut first = None;
    for v in checked
        .verdicts
        .iter()
        .filter(|v| v.outcome.as_ref().is_some_and(|outcome| !outcome.passes()))
    {
        let domains = cx.get::<super::domains::Domains>(Whole)?;
        let order = domains.first_rejected_instance(cx, &set.bound_contexts[v.bound])?;
        if first.as_ref().is_none_or(|(prior, _)| &order < prior) {
            first = Some((order, v));
        }
    }
    if let Some(((_, _, instance), v)) = first {
        let domains = cx.get::<super::domains::Domains>(Whole)?;
        let (_, domain, bound) = domains.claim_at(cx, set.bound_contexts[v.bound].class, instance);
        let members = set.domain_members(&domain)?;
        let failure = match v.outcome {
            Some(HopOutcome::Empty) => bail!("invalid exact graph terminal set in {}", bound.scope),
            Some(HopOutcome::Exceeded {
                distance,
                endpoints,
            }) => HopFailure::Exceeded {
                distance,
                max: v.max,
                from: &members[endpoints.0 as usize],
                to: &members[endpoints.1 as usize],
            },
            Some(HopOutcome::Unreachable { endpoints }) => HopFailure::Unreachable {
                from: &members[endpoints.0 as usize],
                to: &members[endpoints.1 as usize],
            },
            _ => unreachable!("a passing hop verdict cannot be the first rejection"),
        };
        return Ok(Err(HopRejection {
            bound: v.bound,
            words: hop_rejection_words(&bound.origins, &bound.scope, &hop_failure_words(failure)),
            clauses: hop_clauses(&bound).cloned().collect(),
        }));
    }
    Ok(Ok(Admitted::Skeleton(checked)))
}

/// Check the effective bounds in the original failure order and retain the
/// evidence from that same check for the accepting build's sealed model.
pub fn assess(
    cx: &BuildCx<'_>,
    model: Option<&fabric_model::normalized::Model>,
) -> Result<Result<HopFacts, HopRejection>> {
    let set = cx.get::<super::domain_reps::RepClaims>(Whole)?;
    let admitted = match decide(cx, model, &set)? {
        Ok(admitted) => admitted,
        Err(rejection) => return Ok(Err(rejection)),
    };
    let mut facts = HopFacts::default();
    match admitted {
        Admitted::NoBounds => {}
        Admitted::Skeleton(checked) => {
            for verdict in &checked.verdicts {
                let proof = match verdict.outcome {
                    None => HopProof::SkeletonCertificate {},
                    Some(HopOutcome::Within {
                        diameter,
                        endpoints,
                    }) => HopProof::Measured {
                        diameter,
                        endpoints: witness(&set, verdict.domain, endpoints)?,
                    },
                    Some(HopOutcome::WithinBound {
                        observed_lower_bound,
                        certified_upper_bound,
                        endpoints,
                    }) => HopProof::CertifiedBound {
                        observed_lower_bound,
                        certified_upper_bound,
                        endpoints: witness(&set, verdict.domain, endpoints)?,
                    },
                    _ => unreachable!("the admitted skeleton has no rejected bound"),
                };
                let search = match verdict.how {
                    How::Certified => None,
                    How::Exact(stats) => Some(stats),
                };
                let skeleton = SkeletonEvidence {
                    hubs: verdict.hubs,
                    classes: verdict.classes,
                    groups: verdict.groups,
                    search,
                };
                facts.push(&set, verdict.bound, verdict.domain, proof, Some(skeleton))?;
            }
        }
        Admitted::Physical(proofs) => {
            for (index, (domain, proof)) in proofs.into_iter().enumerate() {
                facts.push(&set, index, domain, proof, None)?;
            }
        }
        Admitted::Connected => {
            for (index, bound) in set.bounds.iter().enumerate() {
                let domain = set
                    .domains
                    .binary_search_by(|domain| domain.key.cmp(&bound.scope))
                    .ok()
                    .context("a connected hop bound names no domain")?;
                facts.push(
                    &set,
                    index,
                    domain,
                    HopProof::ConnectivityCertificate {},
                    None,
                )?;
            }
        }
    }
    Ok(Ok(facts))
}

fn proof_from_bounds(lower: u32, upper: u32, endpoints: [String; 2]) -> HopProof {
    if lower == upper {
        HopProof::Measured {
            diameter: lower,
            endpoints,
        }
    } else {
        HopProof::CertifiedBound {
            observed_lower_bound: lower,
            certified_upper_bound: upper,
            endpoints,
        }
    }
}

fn witness(set: &ClaimSet, domain: usize, (a, b): (u64, u64)) -> Result<[String; 2]> {
    // Only the skeleton calls this. Each of its positions came from the
    // declaration rank index, and the checked model covers 0..terminals.
    // Physical checks, including interleaved members, use their own names.
    Ok([
        set.member_at(domain, u128::from(a))?,
        set.member_at(domain, u128::from(b))?,
    ])
}

#[cfg(test)]
mod tests;
