//! `LatencyFold` (RT-ARCH-814 step 4b.6-1e): the latency bound of every latency-assessed domain
//! from the skeleton, with no hop graph.
//!
//! The flat check (`verilog_latency::assess` -> `tally` -> `conclude` -> `finish`) searches the
//! whole lowered graph. Here a domain is a [`Component`] of the skeleton: hubs, edge classes
//! (hub pairs, with the weights and chain figures of their chains), terminal parts (terminals as
//! position intervals behind an anchor hub) and per anchor two bitsets. A domain is **certified**
//! when the flat tally can be reproduced pair of groups by pair of groups from those facts alone:
//! then every pair of terminals of two groups has the same distance, the same step key, the same
//! device crossings and the same spread, and the pair count and the first pair come from the
//! interval lists. A domain without this certificate can be checked against its complete
//! effective physical component. Only the bounded flat oracle uses [`expanded_domains`].
//!
//! The lemmas of the parent design (`4b6-design.md` section 2) this rests on:
//!
//! * **L1 (path order).** The weighted solver minimizes total weight, hop count, then
//!   the source-to-target sequence of concrete edge keys. Equal-step classes need no replay.
//!   If otherwise certified common-neighbour alternatives disagree in their steps, plain
//!   forwarding anchors can replay the concrete middle once per ordered anchor pair. Adding
//!   the fixed terminal chains preserves all three comparisons.
////! * **L3 (adjacency order).** The minimum-hop extremes (`hops`, `least`, `most`, `marked`) do not
//!   depend on adjacency order; `least_from`, `most_from` and `edge_between` (the smallest edge
//!   id among the lowest weights) do. They choose only the reported path of the spreads, so the
//!   fold takes the extremes as a min and a max over the tight classes and again leaves the path
//!   to 4b.6-1f.
//! * **L5 (the two-chain certificate).** Let `a != b` be anchors that are not adjacent. Every path
//!   between them has a first edge at `a` and a different last edge at `b`, so
//!   `d(a, b) >= wmin(a) + wmin(b)`. If some hub `s` is a neighbour of both through
//!   minimum-weight edges then `d(a, b) = wmin(a) + wmin(b)`. If in addition every skeleton edge
//!   weighs at least 1, every tight path has exactly these two edges (a path of three edges or
//!   more costs at least 1 more). Hop counts are the same argument with the hop length of a chain
//!   (at least 1), so the minimum-hop paths are exactly the two-edge paths through common
//!   neighbours with minimum-hop edges at both ends; `least` and `most` are a min and a max over
//!   those, and `marked` an OR.
//! * Without a common weight-tight neighbour, the best two-chain walk can still certify the
//!   weighted middle. It must weigh strictly less than the cheapest departure and arrival plus
//!   the cheapest hub chain, and all its ties must have the same oriented step keys. The
//!   minimum-hop certificate is still required separately.
//!
//! After the fold chooses class and spread witnesses, the reporter reconstructs their exact
//! ordered steps, contributions and differences on the corresponding ancestor subgraphs.
use super::constraints::Whole;
use super::domain_reps::RepClaims;
use super::domains::ClaimSet;
use super::reported_paths::weighted_fabric::WeightedFabric;
use super::skeleton::{Component, Meta, Part, Skeleton};
use super::{BuildCx, Fact};
use crate::verilog_hops::{latency_assessed, latency_cap, spread_cap, Bound};
use crate::verilog_latency::{finish_fold, FoldClass, FoldSpread, FoldTally, StepIds};
use anyhow::{bail, Result};
use fabric_analysis::reachability::TerminalGraph;
use fabric_analysis::weighted_paths::{
    exact_weighted_terminal_diameter, WeightedTerminalPathBound,
};
use fabric_model::latency::{LatencyDomain, LatencyStep, LatencyStepKind, PairGroup};
use fabric_verilog::constraints::ConstraintProperty as P;
use rayon::prelude::*;
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

mod part_pairs;
mod two_chains;

const TIED_STEPS: &str = "an anchor's tight chains differ in their steps";

/// What the composed path spread may spend: ordered pairs of terminal parts times the tight edge
/// classes of an anchor, against the flat check's `anchors x edges` of the whole graph. The full
/// 2GW is 75,497,472 ordered pairs of groups against about 90 tight classes per anchor
/// (6.8 x 10^9), far inside it; a domain over it is not assessed, with its own words.
pub const COMPOSED_SPREAD_BUDGET: u64 = 200_000_000_000;

/// Which way a domain was assessed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Way {
    /// The fold from the skeleton alone.
    Certified,
    /// The skeleton could not certify the figures. The physical assessment needs the reason for diagnostics.
    Fallback(String),
}

#[derive(Debug, Clone, Default)]
pub struct FoldStats {
    /// Ordered pairs of parts represented in the spread budget.
    pub part_pairs: u64,
    /// Pair contributions evaluated after grouping identical walks.
    pub pair_evaluations: u64,
    pub parts: usize,
    pub anchors: usize,
    pub hubs: usize,
    pub edge_classes: usize,
    pub loop_ms: f64,
    pub diameter_ms: f64,
    /// The time of the reported paths (ancestor subgraphs).
    pub paths_ms: f64,
}

/// One latency-assessed domain.
#[derive(Debug, Clone)]
pub struct FoldDomain {
    /// Index in `Domains.bounds`.
    pub bound: usize,
    pub scope: String,
    pub way: Way,
    /// The result with its paths empty, when certified.
    pub domain: Option<LatencyDomain>,
    pub stats: FoldStats,
}

#[derive(Debug, Clone, Default)]
pub struct LatencyFoldOf {
    /// In the order of `Domains.bounds`, the latency-assessed ones only.
    pub domains: Vec<FoldDomain>,
}

impl LatencyFoldOf {
    pub fn certified(&self) -> usize {
        self.domains
            .iter()
            .filter(|d| d.way == Way::Certified)
            .count()
    }

    pub fn fallback(&self) -> usize {
        self.domains.len() - self.certified()
    }
}

thread_local! {
    static FORCE_FALLBACK: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(super) fn forced_fallback() -> bool {
    FORCE_FALLBACK.with(std::cell::Cell::get)
}

/// Run `f` with every domain treated as not certified (a test hook: the composed fold and the
/// fallback are then compared with each other as well as with the flat result). It affects the
/// `LatencyFold` computed on this thread inside `f`.
pub fn with_forced_fallback<T>(f: impl FnOnce() -> T) -> T {
    let before = FORCE_FALLBACK.with(|cell| cell.replace(true));
    let out = f();
    FORCE_FALLBACK.with(|cell| cell.set(before));
    out
}

thread_local! {
    static CHECK_DIAMETER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `f` with the independent diameter cross-check on in every fold computed on this thread
/// (the oracle and the tests; production does not run it, see `fold_component`).
pub fn with_diameter_check<T>(f: impl FnOnce() -> T) -> T {
    let before = CHECK_DIAMETER.with(|cell| cell.replace(true));
    let out = f();
    CHECK_DIAMETER.with(|cell| cell.set(before));
    out
}

pub struct LatencyFold;

impl Fact for LatencyFold {
    type Key = Whole;
    type Value = LatencyFoldOf;
    const NAME: &'static str = "LatencyFold";

    fn compute(cx: &BuildCx<'_>, _: Whole) -> Result<LatencyFoldOf> {
        let force = FORCE_FALLBACK.with(std::cell::Cell::get);
        let diameter = CHECK_DIAMETER.with(std::cell::Cell::get);
        let set = cx.get::<RepClaims>(Whole)?;
        let skeleton = cx.get::<Skeleton>(Whole)?;
        let targets: Vec<(usize, Bound)> = set
            .bounds
            .iter()
            .enumerate()
            .map(|(index, b)| {
                (
                    index,
                    Bound::from_parts(b.scope.clone(), b.max, b.origins.clone(), b.clauses.clone()),
                )
            })
            .filter(|(_, bound)| latency_assessed(bound))
            .collect();
        let by_key: HashMap<&str, &Component> = skeleton
            .components
            .iter()
            .map(|c| (c.key.as_str(), c))
            .collect();
        // The domains that fold alike are folded once, over member positions, and told in their own
        // names (`retell`). A domain alone in its class, or whose shared fold fails, is folded on
        // its own as before.
        let foldable = |bound: &Bound| -> Option<(&Component, u64)> {
            if skeleton.unsupported.is_some() || force {
                return None;
            }
            let component = by_key.get(bound.scope.as_str())?;
            Some((component, u64::try_from(set.len(component.domain)).ok()?))
        };
        let mut class_of: Vec<Option<usize>> = vec![None; targets.len()];
        let mut leaders: Vec<usize> = Vec::new();
        for (at, (_, bound)) in targets.iter().enumerate() {
            let Some((component, members)) = foldable(bound) else {
                continue;
            };
            let found = leaders.iter().position(|&leader| {
                let (other, other_members) =
                    foldable(&targets[leader].1).expect("a leader is foldable");
                other_members == members && same_fold(other, component)
            });
            match found {
                Some(class) => class_of[at] = Some(class),
                None => {
                    class_of[at] = Some(leaders.len());
                    leaders.push(at);
                }
            }
        }
        let mut sizes = vec![0usize; leaders.len()];
        for class in class_of.iter().flatten() {
            sizes[*class] += 1;
        }
        let shared: Vec<Option<Folded>> = leaders
            .par_iter()
            .enumerate()
            .map(|(class, &leader)| {
                if sizes[class] < 2 {
                    return None;
                }
                let (component, members) = foldable(&targets[leader].1)?;
                fold_component(
                    component,
                    &skeleton.chains,
                    members,
                    &targets[leader].1,
                    &|position| Ok(position.to_string()),
                    COMPOSED_SPREAD_BUDGET,
                    diameter,
                )
                .ok()
            })
            .collect();
        let domains: Vec<Result<FoldDomain>> = super::reported_paths::with_reporter(cx, |rep| {
            Ok(targets
                .par_iter()
                .enumerate()
                .map(|(at, (index, bound))| {
                    let make =
                        |way: Way, domain: Option<LatencyDomain>, stats: FoldStats| FoldDomain {
                            bound: *index,
                            scope: bound.scope.clone(),
                            way,
                            domain,
                            stats,
                        };
                    if let Some(why) = &skeleton.unsupported {
                        return Ok(make(
                            Way::Fallback(format!("the skeleton does not model the design: {why}")),
                            None,
                            FoldStats::default(),
                        ));
                    }
                    if force {
                        return Ok(make(
                            Way::Fallback("forced by the test hook".to_owned()),
                            None,
                            FoldStats::default(),
                        ));
                    }
                    let Some(component) = by_key.get(bound.scope.as_str()) else {
                        return Ok(make(
                            Way::Fallback("the domain has no component in the skeleton".to_owned()),
                            None,
                            FoldStats::default(),
                        ));
                    };
                    let members = set.len(component.domain);
                    let name_of =
                        |position: u64| set.member_at(component.domain, u128::from(position));
                    let shared_fold = class_of[at].and_then(|class| shared[class].as_ref());
                    let mut folded = match shared_fold {
                        Some(Folded::Certified(positional, stats, marking)) => {
                            let mut stats = stats.clone();
                            if leaders[class_of[at].expect("a class")] != at {
                                stats.loop_ms = 0.0;
                                stats.diameter_ms = 0.0;
                            }
                            Folded::Certified(
                                retell(positional, bound, &name_of)?,
                                stats,
                                marking.clone(),
                            )
                        }
                        Some(Folded::NotCertified(why)) => Folded::NotCertified(why.clone()),
                        None => fold_component(
                            component,
                            &skeleton.chains,
                            u64::try_from(members)?,
                            bound,
                            &name_of,
                            COMPOSED_SPREAD_BUDGET,
                            diameter,
                        )?,
                    };
                    let mut fabric = None;
                    let parallel_internal = component.edges.iter().any(|edge| {
                        edge.hops == super::hop_runs::INTERNAL_LINK_HOPS && edge.lanes > 1
                    });
                    if !parallel_internal
                        && matches!(&folded, Folded::NotCertified(reason) if reason == TIED_STEPS)
                    {
                        // The shape-only fold can be shared in member positions.
                        // Actual route tie keys belong to this component's placement.
                        folded = fold_with_ordered_middle(
                            component,
                            &skeleton.chains,
                            u64::try_from(members)?,
                            bound,
                            &name_of,
                            COMPOSED_SPREAD_BUDGET,
                            diameter,
                            Some(rep),
                            None,
                        )?;
                    }
                    if parallel_internal || matches!(&folded, Folded::NotCertified(reason) if matches!(reason.as_str(),
                        TIED_STEPS
                        | "the chains joining two anchors differ in their steps"
                        | "a path around the joined anchors weighs less"
                        | "two anchors share no hop-tight neighbour"
                        | "two anchors share no weight-tight neighbour"
                    )) {
                        match WeightedFabric::new(rep, component) {
                            Ok(graph) => {
                                folded = fold_with_ordered_middle(
                                    component, &skeleton.chains, u64::try_from(members)?,
                                    bound, &name_of, COMPOSED_SPREAD_BUDGET, diameter,
                                    None, Some(&graph),
                                )?;
                                fabric = Some(graph);
                            }
                            Err(error) if parallel_internal => {
                                folded = Folded::NotCertified(format!(
                                    "parallel internal links have no complete physical proof: {error:#}"
                                ));
                            }
                            Err(_) => {}
                        }
                    }
                    match folded {
                        Folded::Certified(mut tally, mut stats, marking) => {
                            super::unstated::fill(
                                cx,
                                rep,
                                set.as_ref(),
                                component,
                                &skeleton.chains,
                                &marking,
                                fabric.as_ref(),
                                &mut tally,
                            )?;
                            let started = std::time::Instant::now();
                            super::reported_paths::fill(rep, &mut tally, fabric.as_ref())?;
                            stats.paths_ms = started.elapsed().as_secs_f64() * 1e3;
                            let mut result = finish_fold(tally);
                            // A local class is folded once, by its first instance (RT-ARCH-1043).
                            result.instances = u64::try_from(set.bound_weight(*index))?;
                            Ok(make(Way::Certified, Some(result), stats))
                        }
                        Folded::NotCertified(why) => {
                            Ok(make(Way::Fallback(why), None, FoldStats::default()))
                        }
                    }
                })
                .collect())
        })?;
        Ok(LatencyFoldOf {
            domains: domains.into_iter().collect::<Result<_>>()?,
        })
    }
}

/// Two components fold alike when everything the fold reads of them is equal: the planes of a
/// design built from one pattern have the same hubs, edge classes, parts and anchors, and the same
/// member positions. Their scope, key and hub site numbers are not read.
fn same_fold(a: &Component, b: &Component) -> bool {
    a.hubs.len() == b.hubs.len()
        && (a.shares_rows(b) || (a.edges == b.edges && a.edge_chains == b.edge_chains))
        && a.groups == b.groups
        && a.parts == b.parts
        && a.anchors == b.anchors
        && a.gaps == b.gaps
}

/// The tally of a fold made over member positions (each name the position in decimal), as the fold
/// of the domain `bound` is over: the names of its members, its scope, origins and caps. Nothing
/// else of a tally depends on the domain, so this equals the fold run on the domain itself.
fn retell(
    positional: &FoldTally,
    bound: &Bound,
    name_of: &dyn Fn(u64) -> Result<String>,
) -> Result<FoldTally> {
    let name = |text: &str| -> Result<String> { name_of(text.parse::<u64>()?) };
    let pair =
        |p: &(String, String)| -> Result<(String, String)> { Ok((name(&p.0)?, name(&p.1)?)) };
    let spread = |s: &FoldSpread| -> Result<FoldSpread> {
        Ok(match s {
            FoldSpread::Exact {
                worst_half_ps,
                slow,
                fast,
                crossings,
                groups,
                slow_path,
                fast_path,
                differs,
            } => FoldSpread::Exact {
                worst_half_ps: *worst_half_ps,
                slow: slow.as_ref().map(&pair).transpose()?,
                fast: fast.as_ref().map(&pair).transpose()?,
                crossings: *crossings,
                groups: groups.clone(),
                slow_path: slow_path.clone(),
                fast_path: fast_path.clone(),
                differs: differs.clone(),
            },
            FoldSpread::Unknown {
                slow,
                slow_path,
                fast_path,
                unstated,
            } => FoldSpread::Unknown {
                slow: slow.as_ref().map(&pair).transpose()?,
                slow_path: slow_path.clone(),
                fast_path: fast_path.clone(),
                unstated: unstated.clone(),
            },
            FoldSpread::NotAssessed(why) => FoldSpread::NotAssessed(why.clone()),
        })
    };
    let mut classes = Vec::with_capacity(positional.classes.len());
    for class in &positional.classes {
        classes.push(FoldClass {
            path: class.path.clone(),
            pairs: class.pairs,
            worst_half_ps: class.worst_half_ps,
            worst_pair: pair(&class.worst_pair)?,
            flip: class.flip,
            contributions: class.contributions.clone(),
        });
    }
    Ok(FoldTally {
        scope: bound.scope.clone(),
        origins: bound.origins.clone(),
        cap: latency_cap(bound),
        path_cap: spread_cap(bound, P::MaxLatencyPathSpreadPs),
        pair_cap: spread_cap(bound, P::MaxLatencyPairSpreadPs),
        terminals: positional.terminals,
        worst_half_ps: positional.worst_half_ps,
        furthest: pair(&positional.furthest)?,
        classes,
        unstated: Vec::new(),
        path_spread: spread(&positional.path_spread)?,
        pair_spread: spread(&positional.pair_spread)?,
    })
}

/// The outcome of the fold of one component.
pub(crate) enum Folded {
    Certified(FoldTally, FoldStats, Marking),
    NotCertified(String),
}

macro_rules! not_certified {
    ($($arg:tt)*) => {
        return Ok(Folded::NotCertified(format!($($arg)*)))
    };
}

const NONE: u32 = u32::MAX;

/// A part of the component as the pair loop reads it.
struct PartView<'a> {
    part: &'a Part,
    anchor: usize,
    weight: u64,
    end: u32,
    inward: Vec<u32>,
    outward: Vec<u32>,
    in_devices: u32,
    out_devices: u32,
    /// Whether the part's chain reads an unstated figure.
    marked: bool,
}

/// What the marked pairs of a component select: the parts and the anchor pairs whose
/// minimum-hop paths the unstated figures of the path spread are read on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marking {
    /// Per part of the component.
    pub parts: Vec<bool>,
    /// Pairs of anchors (indices in `Component.anchors`, the lower first) with a marked pair of
    /// parts, the anchors different.
    pub anchors: std::collections::BTreeSet<(usize, usize)>,
    /// All hub edges on minimum-hop paths to the general fold's marked pairs.
    pub hub_edges: BTreeSet<(u32, u32, u32)>,
}
#[derive(Clone)]
struct Facts {
    /// The weight between the anchors, and the lists of steps leaving the first and arriving at
    /// the second (`NONE` for one anchor).
    middle: u64,
    out: u32,
    arrive: u32,
    devices: u32,
    /// The least and the most weight over the minimum-hop paths between the anchors.
    least: u64,
    most: u64,
    /// Whether a minimum-hop path between the anchors reads an unstated figure.
    marked: bool,
}

struct ClassAcc {
    pairs: u64,
    distance: u64,
    pair: (u64, u64),
    flip: bool,
}

struct CrossAcc {
    pairs: u64,
    least: (u64, (u64, u64)),
    most: (u64, (u64, u64)),
}

fn keep_largest(slot: &mut Option<(u64, (u64, u64))>, value: u64, pair: (u64, u64)) {
    match slot {
        Some((best, at)) if value < *best || (value == *best && *at <= pair) => {}
        _ => *slot = Some((value, pair)),
    }
}

fn keep_smallest(slot: &mut (u64, (u64, u64)), value: u64, pair: (u64, u64)) {
    if value < slot.0 || (value == slot.0 && pair < slot.1) {
        *slot = (value, pair);
    }
}

fn keep_largest_of(slot: &mut (u64, (u64, u64)), value: u64, pair: (u64, u64)) {
    if value > slot.0 || (value == slot.0 && pair < slot.1) {
        *slot = (value, pair);
    }
}

/// The pairs of two parts in one direction (a member of `source` first, a member of `target`
/// above it in the member list), from their position intervals: how many, and the smallest by
/// (first, second). `same` is one part against itself. This is `verilog_latency::pair_stats`
/// over intervals.
pub(crate) fn interval_pairs(
    source: &[(u64, u64)],
    target: &[(u64, u64)],
    same: bool,
) -> Option<(u64, (u64, u64))> {
    if same {
        let n: u128 = source.iter().map(|&(a, b)| u128::from(b - a) + 1).sum();
        if n < 2 {
            return None;
        }
        let first = source[0].0;
        let second = if source[0].1 > first {
            first + 1
        } else {
            source[1].0
        };
        return Some(((n * (n - 1) / 2) as u64, (first, second)));
    }
    let (&(smallest, _), &(_, largest)) = (source.first()?, target.last()?);
    if smallest >= largest {
        return None;
    }
    // Sum min(limit, t) over target positions t. Its increase across [a, b]
    // counts every ordered pair with source in [a, b] and target above it.
    let mut targets = target
        .iter()
        .map(|&(c, d)| (u128::from(c), u128::from(d)))
        .peekable();
    let mut remaining: u128 = target.iter().map(|&(c, d)| u128::from(d - c) + 1).sum();
    let mut prefix = 0u128;
    let mut capped = |limit: u128| {
        while let Some((c, d)) = targets.next_if(|&(_, d)| d < limit) {
            let n = d - c + 1;
            prefix += (c + d) * n / 2;
            remaining -= n;
        }
        let partial = targets.peek().map_or(0, |&(c, _)| limit.saturating_sub(c));
        // The partial interval contributes c..limit instead of 'limit' for each position.
        prefix + remaining * limit - partial * (partial + 1) / 2
    };
    let count: u128 = source
        .iter()
        .map(|&(a, b)| {
            let before = capped(u128::from(a));
            capped(u128::from(b) + 1) - before
        })
        .sum();
    let at = target.partition_point(|&(_, d)| d <= smallest);
    let second = target[at].0.max(smallest + 1);
    Some((count as u64, (smallest, second)))
}

/// Every ordered pair of terminals of a certified component, tallied as `tally` does. `members` is
/// the number of terminals of the domain and `name_of` the path of the one at a position.
pub(crate) fn fold_component(
    component: &Component,
    chains: &[Meta],
    members: u64,
    bound: &Bound,
    name_of: &dyn Fn(u64) -> Result<String>,
    budget: u64,
    diameter: bool,
) -> Result<Folded> {
    fold_with_ordered_middle(
        component, chains, members, bound, name_of, budget, diameter, None, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn fold_with_ordered_middle(
    component: &Component,
    chains: &[Meta],
    members: u64,
    bound: &Bound,
    name_of: &dyn Fn(u64) -> Result<String>,
    budget: u64,
    diameter: bool,
    reporter: Option<&super::reported_paths::Reporter<'_, '_, '_>>,
    fabric: Option<&WeightedFabric>,
) -> Result<Folded> {
    let started = std::time::Instant::now();
    if component.parts.is_empty() {
        not_certified!("no terminal of the domain is behind an anchor");
    }
    if chains.iter().enumerate().any(|(bit, chain)| {
        chain.mode_unproved
            && (component
                .parts
                .iter()
                .any(|part| part.chain as usize == bit)
                || component
                    .edge_chains
                    .iter()
                    .any(|mask| (mask >> bit) & 1 != 0))
    }) {
        not_certified!("a path latency figure depends on the placed cable mode");
    }
    // Every terminal is in exactly one part.
    let mut all: Vec<(u64, u64)> = component
        .parts
        .iter()
        .flat_map(|p| p.intervals.iter().copied())
        .collect();
    all.sort_unstable();
    let mut next = 0u64;
    for (a, b) in &all {
        if *a != next {
            not_certified!("the terminals of the domain are not each behind one chain");
        }
        next = b + 1;
    }
    if next != members {
        not_certified!("the terminals of the domain are not each behind one chain");
    }
    if component.edges.iter().any(|e| e.lo == e.hi) {
        not_certified!("a skeleton edge joins a hub to itself");
    }
    let hubs = component.hubs.len();
    let words = hubs.div_ceil(64);
    let mut anchor_of = vec![NONE; hubs];
    for (at, anchor) in component.anchors.iter().enumerate() {
        anchor_of[anchor.hub as usize] = at as u32;
    }
    // The neighbours of every anchor, and what its tight chains add to a path.
    let mut steps = StepIds::default();
    let mut lists: HashMap<Vec<u32>, u32> = HashMap::new();
    let mut list_of: Vec<Vec<u32>> = Vec::new();
    let intern_list = |steps: &mut StepIds,
                       lists: &mut HashMap<Vec<u32>, u32>,
                       list_of: &mut Vec<Vec<u32>>,
                       list: &[LatencyStep]|
     -> u32 {
        let ids = steps.ids(list);
        *lists.entry(ids.clone()).or_insert_with(|| {
            list_of.push(ids);
            (list_of.len() - 1) as u32
        })
    };
    let chain_lists: Vec<_> = chains
        .iter()
        .map(|chain| {
            (
                intern_list(&mut steps, &mut lists, &mut list_of, &chain.fwd),
                intern_list(&mut steps, &mut lists, &mut list_of, &chain.rev),
            )
        })
        .collect();
    let anchors = component.anchors.len();
    let mut adjacent = vec![vec![0u64; words]; anchors];
    let mut out_list = vec![NONE; anchors];
    let mut in_list = vec![NONE; anchors];
    let mut ambiguous = vec![false; anchors];
    // Hop-tight classes per anchor: the least and the most weight over those toward each hub.
    let mut hop_tight: Vec<Vec<(u32, u64, u64)>> = vec![Vec::new(); anchors];
    // Per anchor, the hubs toward which a hop-tight class reads an unstated figure.
    let mut hop_marked = vec![vec![0u64; words]; anchors];
    for (edge, mask) in component.edges.iter().zip(&component.edge_chains) {
        for (here, there, is_lo) in [(edge.lo, edge.hi, true), (edge.hi, edge.lo, false)] {
            let at = anchor_of[here as usize];
            if at == NONE {
                continue;
            }
            let at = at as usize;
            adjacent[at][there as usize / 64] |= 1 << (there % 64);
            let anchor = &component.anchors[at];
            if anchor.hmin == Some(edge.hops) {
                hop_tight[at].push((there, edge.wmin, edge.wmax));
                if edge.mark {
                    hop_marked[at][there as usize / 64] |= 1 << (there % 64);
                }
            }
            if anchor.wmin != Some(edge.wmin) {
                continue;
            }
            for bit in 0..64 {
                if mask >> bit & 1 == 0 || bit >= chains.len() {
                    continue;
                }
                let chain = &chains[bit];
                if chain.weight != edge.wmin {
                    continue;
                }
                let (forward, reverse) = chain_lists[bit];
                let (out, arrive) = if is_lo {
                    (forward, reverse)
                } else {
                    (reverse, forward)
                };
                if out_list[at] == NONE {
                    out_list[at] = out;
                    in_list[at] = arrive;
                } else if out_list[at] != out || in_list[at] != arrive {
                    ambiguous[at] = true;
                }
            }
        }
    }
    // An anchor whose hop-tight classes all weigh the same needs no search over them.
    let uniform: Vec<Option<(u64, u64)>> = hop_tight
        .iter()
        .map(|list| {
            let first = list.first()?;
            list.iter()
                .all(|e| (e.1, e.2) == (first.1, first.2))
                .then_some((first.1, first.2))
        })
        .collect();
    let tight_classes: u64 = if anchors == 0 {
        0
    } else {
        hop_tight.iter().map(|l| l.len() as u64).sum::<u64>() / anchors as u64
    };
    for list in &mut hop_tight {
        list.sort_unstable();
    }

    // The parts as the loop reads them.
    let end_none = LatencyStep {
        kind: LatencyStepKind::End,
        specification: String::new(),
    };
    let mut views: Vec<PartView<'_>> = Vec::with_capacity(component.parts.len());
    for part in &component.parts {
        let chain: &Meta = &chains[part.chain as usize];
        let group = &component.groups[part.group as usize];
        let at = anchor_of[group.anchor as usize];
        if at == NONE {
            not_certified!("a group's anchor has no anchor record");
        }
        let devices = |list: &[LatencyStep]| {
            list.iter()
                .filter(|s| s.kind == LatencyStepKind::Device)
                .count() as u32
        };
        views.push(PartView {
            part,
            anchor: at as usize,
            weight: group.weight,
            end: steps.id(chain.end.as_ref().unwrap_or(&end_none)),
            inward: steps.ids(&chain.rev),
            outward: steps.ids(&chain.fwd),
            in_devices: devices(&chain.rev),
            out_devices: devices(&chain.fwd),
            marked: chain.mark,
        });
    }

    // Two anchors joined by classes (the chips of a composite switch, devices cabled to each
    // other): the shortest path between them is one of those classes when no path around them
    // weighs as little (a tie goes to the fewest hops, which is the direct class), and every
    // class of least weight then walks the same steps.
    let mut directs: HashMap<(usize, usize), Result<Facts, &'static str>> = HashMap::new();
    let empty = intern_list(&mut steps, &mut lists, &mut list_of, &[]);
    if fabric.is_none() {
        let mut by_pair: BTreeMap<(u32, u32), Vec<usize>> = BTreeMap::new();
        for (i, e) in component.edges.iter().enumerate() {
            if anchor_of[e.lo as usize] != NONE && anchor_of[e.hi as usize] != NONE {
                by_pair.entry((e.lo, e.hi)).or_default().push(i);
            }
        }
        let around = |hub: u32, other: u32| -> Option<u64> {
            component
                .incident(hub)
                .filter(|e| (e.lo == hub && e.hi != other) || (e.hi == hub && e.lo != other))
                .map(|e| e.wmin)
                .min()
        };
        for ((lo, hi), idxs) in by_pair {
            let weight = idxs
                .iter()
                .map(|&i| component.edges[i].wmin)
                .min()
                .expect("a class");
            let blocked = match (around(lo, hi), around(hi, lo)) {
                (Some(p), Some(q)) => weight > p.saturating_add(q),
                _ => false,
            };
            for (from, to) in [(lo, hi), (hi, lo)] {
                let key = (
                    anchor_of[from as usize] as usize,
                    anchor_of[to as usize] as usize,
                );
                if blocked {
                    directs.insert(key, Err("a path around the joined anchors weighs less"));
                    continue;
                }
                let mut walked: Option<(u32, u32)> = None;
                let mut ambiguous = false;
                let (mut least, mut most, mut marked) = (u64::MAX, 0u64, false);
                for &i in &idxs {
                    let (e, mask) = (&component.edges[i], component.edge_chains[i]);
                    least = least.min(e.wmin);
                    most = most.max(e.wmax);
                    marked |= e.mark;
                    for bit in 0..64 {
                        if mask >> bit & 1 == 0 || bit >= chains.len() {
                            continue;
                        }
                        let chain = &chains[bit];
                        if chain.weight != weight {
                            continue;
                        }
                        let list = if from == e.lo { &chain.fwd } else { &chain.rev };
                        let (forward, reverse) = chain_lists[bit];
                        let id = if from == e.lo { forward } else { reverse };
                        let count = list
                            .iter()
                            .filter(|s| s.kind == LatencyStepKind::Device)
                            .count() as u32;
                        match walked {
                            None => walked = Some((id, count)),
                            Some((other, _)) if other != id => ambiguous = true,
                            _ => {}
                        }
                    }
                }
                let fact = match (walked, ambiguous) {
                    (_, true) => Err("the chains joining two anchors differ in their steps"),
                    (None, _) => Err("two anchors are joined by no chain of least weight"),
                    (Some((out, devices)), false) => Ok(Facts {
                        middle: weight,
                        out,
                        arrive: empty,
                        devices,
                        least,
                        most,
                        marked,
                    }),
                };
                directs.insert(key, fact);
            }
        }
    }

    let two_chains = OnceCell::new();
    let can_replay_ties = OnceCell::new();
    let pair_facts = |a: usize,
                      b: usize,
                      steps: &mut StepIds,
                      lists: &mut HashMap<Vec<u32>, u32>,
                      list_of: &mut Vec<Vec<u32>>|
     -> Result<Facts, &'static str> {
        if a == b {
            return Ok(Facts {
                middle: 0,
                out: NONE,
                arrive: NONE,
                devices: 0,
                least: 0,
                most: 0,
                marked: false,
            });
        }
        let (x, y) = (&component.anchors[a], &component.anchors[b]);
        if adjacent[a][component.anchors[b].hub as usize / 64] >> (component.anchors[b].hub % 64)
            & 1
            == 1
        {
            return directs
                .get(&(a, b))
                .cloned()
                .unwrap_or(Err("two anchors are adjacent"));
        }
        let (Some(wx), Some(wy)) = (x.wmin, y.wmin) else {
            return Err("an anchor has no edge");
        };
        let common = |p: &[u64], q: &[u64]| p.iter().zip(q).any(|(m, n)| m & n != 0);
        let weight_tight = common(&x.weight_tight, &y.weight_tight);
        let no_weight_proof = "two anchors share no weight-tight neighbour";
        if !common(&x.hop_tight, &y.hop_tight) {
            return Err(if weight_tight {
                "two anchors share no hop-tight neighbour"
            } else {
                no_weight_proof
            });
        }
        let (middle, out, arrive) = if weight_tight {
            if ambiguous[a] || ambiguous[b] {
                let Some(reporter) = reporter else {
                    return Err(TIED_STEPS);
                };
                // An alternative using three or more chains must pay for
                // both cheapest end chains and at least one positive extra
                // chain. Only pendant groups make each oriented middle
                // independent of the particular members at its ends.
                if !*can_replay_ties.get_or_init(|| {
                    component.port_groups.is_empty()
                        && component
                            .groups
                            .iter()
                            .all(|group| group.kind == super::hop_runs::GroupKind::Anchored)
                        && component.edges.iter().all(|edge| edge.wmin > 0)
                }) {
                    return Err(TIED_STEPS);
                }
                let walked = reporter
                    .weighted_middle(
                        component.hubs[x.hub as usize],
                        component.hubs[y.hub as usize],
                        wx + wy,
                    )
                    .ok()
                    .flatten()
                    .ok_or(TIED_STEPS)?;
                (wx + wy, intern_list(steps, lists, list_of, &walked), empty)
            } else {
                if out_list[a] == NONE || in_list[b] == NONE {
                    return Err("an anchor has no tight chain");
                }
                (wx + wy, out_list[a], in_list[b])
            }
        } else {
            two_chains
                .get_or_init(|| two_chains::TwoChains::new(component, chains, &chain_lists))
                .between(x.hub, y.hub, wx, wy)
                .ok_or(no_weight_proof)?
        };
        let (least, most) = match (uniform[a], uniform[b]) {
            (Some(p), Some(q)) => (p.0 + q.0, p.1 + q.1),
            _ => {
                // Through each common hop-tight neighbour: the extremes of the pair of classes.
                let (mut least, mut most) = (u64::MAX, 0u64);
                for (hub, lo, hi) in &hop_tight[a] {
                    let word = *hub as usize / 64;
                    if y.hop_tight[word] >> (hub % 64) & 1 == 0 {
                        continue;
                    }
                    let (mut lo2, mut hi2) = (u64::MAX, 0u64);
                    let start = hop_tight[b].partition_point(|e| e.0 < *hub);
                    for e in hop_tight[b][start..].iter().take_while(|e| e.0 == *hub) {
                        lo2 = lo2.min(e.1);
                        hi2 = hi2.max(e.2);
                    }
                    // The classes toward the same hub: least over them, most over them.
                    let (mut lo1, mut hi1) = (*lo, *hi);
                    let first = hop_tight[a].partition_point(|e| e.0 < *hub);
                    for e in hop_tight[a][first..].iter().take_while(|e| e.0 == *hub) {
                        lo1 = lo1.min(e.1);
                        hi1 = hi1.max(e.2);
                    }
                    least = least.min(lo1 + lo2);
                    most = most.max(hi1 + hi2);
                }
                (least, most)
            }
        };
        let devices = |list: u32| {
            list_of[list as usize]
                .iter()
                .filter(|id| steps.list[**id as usize].kind == LatencyStepKind::Device)
                .count() as u32
        };
        // A minimum-hop path is a pair of hop-tight classes through a common hop-tight hub.
        let marked = (0..words)
            .any(|w| x.hop_tight[w] & y.hop_tight[w] & (hop_marked[a][w] | hop_marked[b][w]) != 0);
        Ok(Facts {
            middle,
            out,
            arrive,
            devices: devices(out) + devices(arrive),
            least,
            most,
            marked,
        })
    };

    // The pair loop.
    let mut class_slots: HashMap<Vec<u32>, usize> = HashMap::new();
    let mut classes: Vec<ClassAcc> = Vec::new();
    let mut class_keys: Vec<Vec<u32>> = Vec::new();
    let mut tuples: HashMap<[u32; 4], (usize, bool)> = HashMap::new();
    let mut crossings: BTreeMap<u32, CrossAcc> = BTreeMap::new();
    let mut worst: Option<(u64, (u64, u64))> = None;
    let mut widest: Option<(u64, (u64, u64))> = None;
    let mut first_marked: Option<(u64, u64)> = None;
    let mut marking = Marking {
        parts: vec![false; views.len()],
        anchors: Default::default(),
        hub_edges: Default::default(),
    };
    let classes_of_parts = fabric
        .is_none()
        .then(|| {
            part_pairs::Classes::from_neighborhoods(
                component,
                &views,
                &adjacent,
                &hop_tight,
                &hop_marked,
                &out_list,
                &in_list,
                &ambiguous,
            )
        })
        .flatten();
    let mut part_pairs = classes_of_parts
        .as_ref()
        .map_or(0, |classes| classes.part_pairs);
    let mut key: Vec<u32> = Vec::new();
    let mut reverse: Vec<u32> = Vec::new();
    let mut pair_evaluations = 0;
    let mut prior_anchor = None;
    let mut row = None;
    let mut targets = BTreeSet::new();
    let mut memo: HashMap<usize, Result<Facts, &'static str>> = HashMap::new();
    for (i, first) in views.iter().enumerate() {
        if prior_anchor != Some(first.anchor) {
            if let Some(graph) = fabric {
                if let Some(prior) = &row {
                    graph.mark_paths(prior, &mut targets, &mut marking.hub_edges);
                }
                row = Some(graph.paths_from(component.anchors[first.anchor].hub));
            }
            memo.clear();
            prior_anchor = Some(first.anchor);
        }
        let pairs = match &classes_of_parts {
            Some(classes) => rayon::iter::Either::Left(classes.from(i).into_iter()),
            None => {
                rayon::iter::Either::Right(views.iter().enumerate().filter_map(|(j, second)| {
                    let (count, pair) =
                        interval_pairs(&first.part.intervals, &second.part.intervals, i == j)?;
                    part_pairs += 1;
                    Some((j, count, pair))
                }))
            }
        };
        for (j, count, pair) in pairs {
            pair_evaluations += 1;
            let second = &views[j];
            let fact = memo.entry(second.anchor).or_insert_with(|| {
                if first.anchor != second.anchor {
                    if let (Some(graph), Some(row)) = (fabric, &row) {
                        let to = component.anchors[second.anchor].hub;
                        let middle = graph
                            .middle(row, to)
                            .ok_or("two anchors are physically disconnected")?;
                        let devices = middle
                            .steps
                            .iter()
                            .filter(|step| step.kind == LatencyStepKind::Device)
                            .count() as u32;
                        return Ok(Facts {
                            middle: middle.weight,
                            out: intern_list(&mut steps, &mut lists, &mut list_of, &middle.steps),
                            arrive: empty,
                            devices,
                            least: middle.least,
                            most: middle.most,
                            marked: middle.marked,
                        });
                    }
                }
                pair_facts(
                    first.anchor,
                    second.anchor,
                    &mut steps,
                    &mut lists,
                    &mut list_of,
                )
            });
            let fact = match fact {
                Ok(fact) => fact,
                Err(why) => not_certified!("{why}"),
            };
            let distance = first.weight + fact.middle + second.weight;
            let device_crossings = first.in_devices + fact.devices + second.out_devices;
            let tuple = [first.part.chain, fact.out, fact.arrive, second.part.chain];
            let (slot, flip) = match tuples.get(&tuple) {
                Some(found) => *found,
                None => {
                    key.clear();
                    key.push(first.end);
                    key.extend_from_slice(&first.inward);
                    if fact.out != NONE {
                        key.extend_from_slice(&list_of[fact.out as usize]);
                        key.extend_from_slice(&list_of[fact.arrive as usize]);
                    }
                    key.extend_from_slice(&second.outward);
                    key.push(second.end);
                    reverse.clear();
                    reverse.extend(key.iter().rev());
                    let flip = steps.compare(&reverse, &key) == std::cmp::Ordering::Less;
                    let class_key: &[u32] = if flip { &reverse } else { &key };
                    let slot = match class_slots.get(class_key) {
                        Some(slot) => *slot,
                        None => {
                            classes.push(ClassAcc {
                                pairs: 0,
                                distance: 0,
                                pair: (u64::MAX, u64::MAX),
                                flip,
                            });
                            class_keys.push(class_key.to_vec());
                            class_slots.insert(class_key.to_vec(), classes.len() - 1);
                            classes.len() - 1
                        }
                    };
                    tuples.insert(tuple, (slot, flip));
                    (slot, flip)
                }
            };
            let class = &mut classes[slot];
            class.pairs += count;
            if class.pair == (u64::MAX, u64::MAX)
                || distance > class.distance
                || (distance == class.distance && pair < class.pair)
            {
                class.distance = distance;
                class.pair = pair;
                class.flip = flip;
            }
            match crossings.get_mut(&device_crossings) {
                Some(group) => {
                    group.pairs += count;
                    keep_smallest(&mut group.least, distance, pair);
                    keep_largest_of(&mut group.most, distance, pair);
                }
                None => {
                    crossings.insert(
                        device_crossings,
                        CrossAcc {
                            pairs: count,
                            least: (distance, pair),
                            most: (distance, pair),
                        },
                    );
                }
            }
            keep_largest(&mut worst, distance, pair);
            if first.marked || second.marked || fact.marked {
                if first_marked.is_none_or(|best| pair < best) {
                    first_marked = Some(pair);
                }
                marking.parts[i] = true;
                marking.parts[j] = true;
                if first.anchor != second.anchor {
                    if fabric.is_some() {
                        targets.insert(component.anchors[second.anchor].hub);
                    } else {
                        marking.anchors.insert((
                            first.anchor.min(second.anchor),
                            first.anchor.max(second.anchor),
                        ));
                    }
                }
            } else {
                // Both chains weigh the same on every walk, so the spread is the middle's.
                keep_largest(&mut widest, fact.most - fact.least, pair);
            }
        }
    }
    if let (Some(graph), Some(row)) = (fabric, &row) {
        graph.mark_paths(row, &mut targets, &mut marking.hub_edges);
    }
    let loop_ms = started.elapsed().as_secs_f64() * 1e3;

    // The pair search and the pivot search over the same weights must agree. This independent
    // check costs 1.4 s a domain at full 2GW, so production leaves it to the oracle and the tests
    // (`with_diameter_check`): the certificate's soundness is carried by the lemmas, their unit
    // tests and the random tests against `tally`.
    let diameter_started = std::time::Instant::now();
    if diameter {
        let worst_distance = worst.map_or(0, |(distance, _)| distance);
        check_diameter(component, &views, worst_distance, bound)?;
    }
    let diameter_ms = diameter_started.elapsed().as_secs_f64() * 1e3;

    let pair_names =
        |pair: (u64, u64)| -> Result<(String, String)> { Ok((name_of(pair.0)?, name_of(pair.1)?)) };
    let first_member = name_of(0)?;
    let (worst_half_ps, furthest) = match worst {
        Some((distance, pair)) if distance > 0 => (distance, pair_names(pair)?),
        _ => (0, (first_member.clone(), first_member)),
    };
    let mut fold_classes: Vec<FoldClass> = Vec::with_capacity(classes.len());
    for (acc, key) in classes.iter().zip(&class_keys) {
        let names = pair_names(acc.pair)?;
        fold_classes.push(FoldClass {
            path: key
                .iter()
                .map(|&id| steps.list[id as usize].clone())
                .collect(),
            pairs: acc.pairs,
            worst_half_ps: acc.distance,
            worst_pair: if acc.flip { (names.1, names.0) } else { names },
            flip: acc.flip,
            contributions: Vec::new(),
        });
    }
    fold_classes.sort_by(|a, b| a.path.cmp(&b.path));

    let cost = part_pairs.saturating_mul(tight_classes.max(1));
    let path_spread = if cost > budget {
        FoldSpread::NotAssessed(format!(
            "the composed fold reads the minimum-hop paths of every ordered pair of terminal \
             groups through the tight edge classes of their anchors: {part_pairs} pairs of \
             groups x {} tight classes = {cost} exceeds its budget of {budget}; this domain is \
             too large even for the per-term fold (RT-ARCH-814 stage 4b.6)",
            tight_classes.max(1)
        ))
    } else if let Some(pair) = first_marked {
        FoldSpread::Unknown {
            slow: Some(pair_names(pair)?),
            slow_path: Vec::new(),
            fast_path: Vec::new(),
            unstated: Vec::new(),
        }
    } else {
        match widest {
            Some((spread, pair)) => FoldSpread::Exact {
                worst_half_ps: spread,
                slow: Some(pair_names(pair)?),
                fast: None,
                crossings: None,
                groups: Vec::new(),
                slow_path: Vec::new(),
                fast_path: Vec::new(),
                differs: Vec::new(),
            },
            None => FoldSpread::Exact {
                worst_half_ps: 0,
                slow: None,
                fast: None,
                crossings: None,
                groups: Vec::new(),
                slow_path: Vec::new(),
                fast_path: Vec::new(),
                differs: Vec::new(),
            },
        }
    };
    let mut pick: Option<(u64, u32)> = None;
    for (&crossing, group) in &crossings {
        let spread = group.most.0 - group.least.0;
        if pick.is_none_or(|(best, _)| spread > best) {
            pick = Some((spread, crossing));
        }
    }
    let pair_spread = match pick {
        Some((half_ps, crossing)) => {
            let group = &crossings[&crossing];
            FoldSpread::Exact {
                worst_half_ps: half_ps,
                slow: Some(pair_names(group.most.1)?),
                fast: Some(pair_names(group.least.1)?),
                crossings: Some(crossing),
                groups: crossings
                    .iter()
                    .map(|(&switch_crossings, group)| PairGroup {
                        switch_crossings,
                        pairs: group.pairs,
                        least_half_ps: group.least.0,
                        most_half_ps: group.most.0,
                    })
                    .collect(),
                slow_path: Vec::new(),
                fast_path: Vec::new(),
                differs: Vec::new(),
            }
        }
        None => FoldSpread::Exact {
            worst_half_ps: 0,
            slow: None,
            fast: None,
            crossings: None,
            groups: Vec::new(),
            slow_path: Vec::new(),
            fast_path: Vec::new(),
            differs: Vec::new(),
        },
    };
    Ok(Folded::Certified(
        FoldTally {
            scope: bound.scope.clone(),
            origins: bound.origins.clone(),
            cap: latency_cap(bound),
            path_cap: spread_cap(bound, P::MaxLatencyPathSpreadPs),
            pair_cap: spread_cap(bound, P::MaxLatencyPairSpreadPs),
            terminals: members,
            worst_half_ps,
            furthest,
            classes: fold_classes,
            unstated: Vec::new(),
            path_spread,
            pair_spread,
        },
        FoldStats {
            part_pairs,
            pair_evaluations,
            parts: views.len(),
            anchors,
            hubs,
            edge_classes: component.edges.len(),
            loop_ms,
            diameter_ms,
            paths_ms: 0.0,
        },
        marking,
    ))
}

/// The quotient graph of a component: its hubs and the least weight of each edge class, and
/// representative terminals behind each part, each attached by its chain's weight. Stored as
/// compressed rows, since the diameter search runs one Dijkstra per terminal.
struct Quotient {
    start: Vec<u32>,
    to: Vec<u32>,
    weight: Vec<u64>,
}

impl Quotient {
    fn new(vertices: usize, edges: &[(u32, u32, u64)]) -> Self {
        let mut start = vec![0u32; vertices + 1];
        for (a, b, _) in edges {
            start[*a as usize + 1] += 1;
            start[*b as usize + 1] += 1;
        }
        for i in 0..vertices {
            start[i + 1] += start[i];
        }
        let mut cursor = start.clone();
        let mut to = vec![0u32; edges.len() * 2];
        let mut weight = vec![0u64; edges.len() * 2];
        for (a, b, w) in edges {
            for (x, y) in [(*a, *b), (*b, *a)] {
                let at = cursor[x as usize] as usize;
                cursor[x as usize] += 1;
                to[at] = y;
                weight[at] = *w;
            }
        }
        Self { start, to, weight }
    }

    fn row(&self, vertex: u32) -> std::ops::Range<usize> {
        self.start[vertex as usize] as usize..self.start[vertex as usize + 1] as usize
    }
}

impl TerminalGraph for Quotient {
    fn vertex_count(&self) -> u64 {
        self.start.len() as u64 - 1
    }

    fn for_each_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32)) {
        for at in self.row(vertex) {
            visit(self.to[at]);
        }
    }

    fn for_each_weighted_neighbor(&self, vertex: u32, visit: &mut dyn FnMut(u32, u64)) {
        for at in self.row(vertex) {
            visit(self.to[at], self.weight[at]);
        }
    }
}

/// The unchanged `exact_weighted_terminal_diameter` over the quotient graph must equal the worst
/// distance of the pair loop: an independent algorithm on the same weights, as in `conclude`.
///
/// One representative terminal stands for each part (two parts at one anchor are two terminals
/// `c1 + c2` apart). Two terminals of one part are `2c` apart, and the largest of those is the part
/// of the largest chain among those with two members or more, so that part alone gets a second
/// representative: the largest distance over the representatives is the largest over all pairs.
fn check_diameter(
    component: &Component,
    views: &[PartView<'_>],
    worst: u64,
    bound: &Bound,
) -> Result<()> {
    let hubs = component.hubs.len();
    let mut edges: Vec<(u32, u32, u64)> = component
        .edges
        .iter()
        .map(|e| (e.lo, e.hi, e.wmin))
        .collect();
    let twice = views
        .iter()
        .enumerate()
        .filter(|(_, v)| v.part.count >= 2)
        .max_by_key(|(at, v)| (v.weight, std::cmp::Reverse(*at)))
        .map(|(at, _)| at);
    let mut terminals: Vec<u32> = Vec::new();
    let mut vertices = hubs;
    for (at, view) in views.iter().enumerate() {
        let anchor = component.anchors[view.anchor].hub;
        for _ in 0..1 + usize::from(Some(at) == twice) {
            edges.push((anchor, vertices as u32, view.weight));
            terminals.push(vertices as u32);
            vertices += 1;
        }
    }
    let graph = Quotient::new(vertices, &edges);
    match exact_weighted_terminal_diameter(&graph, &terminals) {
        WeightedTerminalPathBound::Diameter { diameter, .. } if diameter == worst => Ok(()),
        WeightedTerminalPathBound::Diameter { diameter, .. } => bail!(
            "latency domain {}: the pair search ({worst}) and the diameter search ({diameter}) \
             disagree",
            bound.scope
        ),
        WeightedTerminalPathBound::Empty => Ok(()),
        other => bail!("latency domain {}: {other:?}", bound.scope),
    }
}

/// The flat test oracle can independently assess a fallback on a small fixture.
pub fn require_expansion(cx: &BuildCx<'_>, fold: &LatencyFoldOf) -> Result<()> {
    if super::expand::within_budget(cx) {
        return Ok(());
    }
    require_composed_domains(fold, |_| false, |_| false)
}

/// Each domain needs a structural latency result or an independently assessed physical path.
pub(super) fn require_composed_domains(
    fold: &LatencyFoldOf,
    covered: impl Fn(usize) -> bool,
    needs_layout: impl Fn(usize) -> bool,
) -> Result<()> {
    let Some(first) = fold.domains.iter().find(|domain| {
        !covered(domain.bound)
            && (needs_layout(domain.bound) || matches!(domain.way, Way::Fallback(_)))
    }) else {
        return Ok(());
    };
    if needs_layout(first.bound) {
        return Err(super::uncomposed::Uncomposed::new(format!(
            "the latency bound of domain {} requires a complete effective placed topology",
            first.scope
        ))
        .into());
    }
    let Way::Fallback(why) = &first.way else {
        unreachable!("an uncovered ordinary fold must have a fallback reason");
    };
    Err(super::uncomposed::Uncomposed::new(format!(
        "the latency bound of domain {} requires a placed path that the normalized model cannot assess ({})",
        first.scope, why
    ))
    .into())
}

/// The latency domains the fold did not certify, by the flat check over the expanded model
/// `fabric` (the result of `expand::expand_full`), by index in `Domains.bounds`.
pub fn expanded_domains(
    fold: &LatencyFoldOf,
    set: &ClaimSet,
    fabric: &fabric_model::FabricDef,
    constraints: &fabric_verilog::constraints::ConstraintSet,
    components: &crate::verilog::BoundComponents,
    configurations: &BTreeMap<String, crate::verilog_constraints::ConfiguredCable>,
    mode: fabric_model::optical::ConstraintMode,
) -> Result<Vec<(usize, LatencyDomain)>> {
    if fold.fallback() == 0 {
        return Ok(Vec::new());
    }
    let flat = crate::verilog_hops::flat_latency_bounds(
        fabric,
        &set.bounds,
        constraints,
        components,
        configurations,
        mode,
    )?;
    let mut out = Vec::new();
    for domain in &fold.domains {
        if domain.way == Way::Certified {
            continue;
        }
        let Some(found) = flat.domains.iter().find(|d| d.domain == domain.scope) else {
            bail!("the flat check has no latency domain {}", domain.scope);
        };
        out.push((domain.bound, found.clone()));
    }
    Ok(out)
}
