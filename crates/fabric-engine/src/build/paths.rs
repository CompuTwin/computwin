//! `Paths` (RT-ARCH-814 step 4b.5c): the lane paths of a term as a fold.
//!
//! The flat lowering classifies a link by its two ends and the parts along it
//! (`verilog_optical::Collector`, `verilog_latency::Figures`, `verilog_bandwidth::route_rate`),
//! one visit per link. The term track cannot visit 17,694,720 links, so each block type folds the
//! paths behind its own nets. [`Paths`] is a fact per block type: for each net class of the term,
//! over the net bits that leave the term through a port, what lies behind the bit inside the term:
//!
//! - [`PKind::Half`]: exactly one device end, reached through a sequence of cable and passive steps
//!   (steps from the end outward);
//! - [`PKind::Bridge`]: the bit leads through steps, with no device end on the way, to another
//!   exposed bit of the same term (`target`: class and offset);
//! - nothing (no run): a bare net, or a path that dangles; the parent decides.
//!
//! A path closes in the term where two such ends meet (a net bit with two halves, or a chain of
//! cable and passive edges between two halves): the closed link is counted under its interned
//! [`LinkSig`], never listed. At the root every path closes. A block type is folded once however
//! often it is placed; the closed counts of a term are per placement of the term, and
//! `PathClasses` multiplies them by the placements.
//!
//! The nodes of the walk are net bits (a class and an offset). Each holds at most two ends: a
//! half (a device end, with the steps behind it), or the end of an edge (a cable lane, a passive
//! lane, or a bridge a child exposes), or a port. Edges are explicit (one per cable lane of the
//! term's own cells and per bridge bit of a child), which is bounded by the lanes of the type, not
//! by its placements. Everything else (halves meeting halves or ports) is handled by ranges.
use super::internal::{End, LocalNet, LocalPin};
use super::routes::CableTypeRow;
use super::wiring::{
    ends_a_cable, harness_branch_is_dark, is_end, CableMap, Held, PanelMap, Structure, WireSource,
};
use super::{BuildCx, Fact, LocalCell};
use anyhow::{bail, ensure, Context, Result};
use fabric_model::normalized::TermKey;
use fabric_verilog::specification::ComponentKind;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

mod faces;
pub(crate) use faces::source_plain_cable_path_usage;
mod pairs;
mod saved;
pub(super) mod sweep;
pub use faces::{
    prove_plain_cable_path_usage, prove_plain_cable_path_usage_from, prove_plain_cable_self_mating,
    PlainCablePathUsage,
};
pub use pairs::prove_shared_cable_segments;
pub(crate) use pairs::{shared_cable_segments, DeviceSites};
#[cfg(test)]
pub(crate) use saved::closed_flat_oriented_from_stored;
pub(crate) use saved::{device_pair_bounds, hold_switch_path_classes, LocatedPairs};
pub use saved::{hold_cable_map_bindings, hold_closed_path_classes, ClosedPathClasses};
use sweep::{net_segments, walk_chain, Edge};

/// One part along a path, in the direction of the walk: a cable (a lane from terminal `pin_in` to
/// terminal `pin_out`) or a passive part (a lane across it by its map).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StepSig {
    pub cable: bool,
    /// The part type.
    pub ty: TermKey,
    pub pin_in: u32,
    pub pin_out: u32,
}

impl StepSig {
    /// The same step walked the other way.
    pub fn reversed(self) -> Self {
        Self {
            pin_in: self.pin_out,
            pin_out: self.pin_in,
            ..self
        }
    }
}

/// One device end and the steps outward from it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HalfSig {
    /// The part type and terminal the link names as its end (the exporting device's terminal).
    pub end: (TermKey, u32),
    pub steps: Arc<[StepSig]>,
}

/// A closed path: its two ends, each with the steps outward from it, and the steps between them
/// (from `a` to `b`).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LinkSig {
    pub a: u32,
    pub mid: Arc<[StepSig]>,
    pub b: u32,
}

/// An endpoint's relative cell path inside a term DAG, interned per `(term, cell, child_origin, pin)`
/// for `O(depth)` lowest-common-ancestor orientation comparisons without listing placements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct OriginNode {
    pub term: TermKey,
    pub cell: Option<LocalCell>,
    pub child: Option<u32>,
    pub pin: u32,
}

#[derive(Default)]
struct Tables {
    halves: Vec<Arc<HalfSig>>,
    half_ids: HashMap<Arc<HalfSig>, u32>,
    links: Vec<Arc<LinkSig>>,
    link_ids: HashMap<Arc<LinkSig>, u32>,
    steps: Vec<Arc<[StepSig]>>,
    step_ids: HashMap<Arc<[StepSig]>, u32>,
    pats: Vec<Arc<[u32]>>,
    pat_ids: HashMap<Arc<[u32]>, u32>,
    rotations: HashMap<(u32, usize, usize), u32>,
    origins: Vec<OriginNode>,
    origin_ids: HashMap<OriginNode, u32>,
    origin_cmp: HashMap<(u32, u32), std::cmp::Ordering>,
    pairs: HashMap<(u32, u32, u64), Arc<Vec<(u32, u64)>>>,
    oriented_pairs: HashMap<(u32, u32, u32, u32, u64), Arc<Vec<(u32, bool, u64)>>>,
    checked: std::collections::HashSet<u32>,
}

impl Tables {
    fn intern_pattern(&mut self, ids: &[u32]) -> u32 {
        if let Some(&id) = self.pat_ids.get(ids) {
            return id;
        }
        let key: Arc<[u32]> = ids.into();
        let id = self.pats.len() as u32;
        self.pats.push(Arc::clone(&key));
        self.pat_ids.insert(key, id);
        id
    }
}

/// The interned signatures of a build.
pub struct PathTable(Mutex<Tables>, bool);

impl Default for PathTable {
    fn default() -> Self {
        Self::new()
    }
}

impl PathTable {
    /// An empty unoriented interner (the fact `PathSigs` holds one per build).
    pub fn new() -> Self {
        Self(Mutex::new(Tables::default()), false)
    }
    /// An oriented interner recording LCA `OriginNode` trees for `closed_flat_oriented`.
    pub fn new_oriented() -> Self {
        Self(Mutex::new(Tables::default()), true)
    }
    pub fn track_origins(&self) -> bool {
        self.1
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, Tables> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn origin(
        &self,
        term: TermKey,
        cell: Option<LocalCell>,
        child: Option<u32>,
        pin: u32,
    ) -> u32 {
        let node = OriginNode {
            term,
            cell,
            child,
            pin,
        };
        let mut t = self.lock();
        if let Some(id) = t.origin_ids.get(&node) {
            return *id;
        }
        let id = t.origins.len() as u32;
        t.origins.push(node);
        t.origin_ids.insert(node, id);
        id
    }
    pub fn origin_node(&self, id: u32) -> OriginNode {
        self.lock().origins[id as usize]
    }
    /// `O(depth)` LCA comparison of two endpoint origin chains rooted at the same term, in
    /// natural path order (`fabric_model::path_order`), without listing placements.
    pub fn compare_origins_lca(
        &self,
        source: &dyn WireSource,
        a: u32,
        b: u32,
    ) -> Result<std::cmp::Ordering> {
        use fabric_model::path_order::compare_paths;
        use fabric_verilog::identity::escape;
        use std::cmp::Ordering;
        if a == b {
            return Ok(Ordering::Equal);
        }
        if let Some(&cached) = self.lock().origin_cmp.get(&(a, b)) {
            return Ok(cached);
        }
        let (orig_a, orig_b) = (a, b);
        let (mut na, mut nb) = {
            let t = self.lock();
            (t.origins[a as usize], t.origins[b as usize])
        };
        let ord = loop {
            match (na.cell, nb.cell) {
                (Some(ca), Some(cb)) if ca != cb => {
                    let seg_a = source.render_cell(na.term, ca);
                    let seg_b = source.render_cell(nb.term, cb);
                    break compare_paths(&seg_a, &seg_b);
                }
                (Some(ca), Some(cb)) => match (na.child, nb.child) {
                    (Some(next_a), Some(next_b)) => {
                        if next_a == next_b {
                            break Ordering::Equal;
                        }
                        let t = self.lock();
                        na = t.origins[next_a as usize];
                        nb = t.origins[next_b as usize];
                    }
                    (Some(next_a), None) => {
                        let t = self.lock();
                        na = t.origins[next_a as usize];
                        nb = OriginNode {
                            term: source.child(nb.term, cb),
                            cell: None,
                            child: None,
                            pin: nb.pin,
                        };
                    }
                    (None, Some(next_b)) => {
                        let t = self.lock();
                        na = OriginNode {
                            term: source.child(na.term, ca),
                            cell: None,
                            child: None,
                            pin: na.pin,
                        };
                        nb = t.origins[next_b as usize];
                    }
                    (None, None) => {
                        let dev_a = source.child(na.term, ca);
                        let dev_b = source.child(nb.term, cb);
                        let tid_a = escape(&source.terminal_id(dev_a, LocalPin(na.pin))?);
                        let tid_b = escape(&source.terminal_id(dev_b, LocalPin(nb.pin))?);
                        break compare_paths(&tid_a, &tid_b);
                    }
                },
                (None, Some(cb)) => {
                    let tid_a = escape(&source.terminal_id(na.term, LocalPin(na.pin))?);
                    let seg_b = source.render_cell(nb.term, cb);
                    break compare_paths(&tid_a, &seg_b).then(Ordering::Less);
                }
                (Some(ca), None) => {
                    let seg_a = source.render_cell(na.term, ca);
                    let tid_b = escape(&source.terminal_id(nb.term, LocalPin(nb.pin))?);
                    break compare_paths(&seg_a, &tid_b).then(Ordering::Greater);
                }
                (None, None) => {
                    let tid_a = escape(&source.terminal_id(na.term, LocalPin(na.pin))?);
                    let tid_b = escape(&source.terminal_id(nb.term, LocalPin(nb.pin))?);
                    break compare_paths(&tid_a, &tid_b);
                }
            }
        };
        let mut t = self.lock();
        t.origin_cmp.insert((orig_a, orig_b), ord);
        t.origin_cmp.insert((orig_b, orig_a), ord.reverse());
        Ok(ord)
    }
    pub fn half(&self, end: (TermKey, u32), steps: &[StepSig]) -> u32 {
        let sig = Arc::new(HalfSig {
            end,
            steps: steps.into(),
        });
        let mut t = self.lock();
        if let Some(id) = t.half_ids.get(&sig) {
            return *id;
        }
        let id = t.halves.len() as u32;
        t.halves.push(Arc::clone(&sig));
        t.half_ids.insert(sig, id);
        id
    }
    /// Whether `link` is asked about for the first time (its checks run once per signature).
    pub fn first_check(&self, link: u32) -> bool {
        self.lock().checked.insert(link)
    }

    pub fn half_sig(&self, id: u32) -> Arc<HalfSig> {
        Arc::clone(&self.lock().halves[id as usize])
    }
    /// The half `id` continued by `more` steps.
    pub fn extend(&self, id: u32, more: &[StepSig]) -> u32 {
        if more.is_empty() {
            return id;
        }
        let sig = self.half_sig(id);
        let mut steps = sig.steps.to_vec();
        steps.extend_from_slice(more);
        self.half(sig.end, &steps)
    }
    pub fn link(&self, a: u32, mid: &[StepSig], b: u32) -> u32 {
        let sig = Arc::new(LinkSig {
            a,
            mid: mid.into(),
            b,
        });
        let mut t = self.lock();
        if let Some(id) = t.link_ids.get(&sig) {
            return *id;
        }
        let id = t.links.len() as u32;
        t.links.push(Arc::clone(&sig));
        t.link_ids.insert(sig, id);
        id
    }
    pub fn link_sig(&self, id: u32) -> Arc<LinkSig> {
        Arc::clone(&self.lock().links[id as usize])
    }
    pub fn steps(&self, steps: &[StepSig]) -> u32 {
        let mut t = self.lock();
        if let Some(id) = t.step_ids.get(steps) {
            return *id;
        }
        let key: Arc<[StepSig]> = steps.into();
        let id = t.steps.len() as u32;
        t.steps.push(Arc::clone(&key));
        t.step_ids.insert(key, id);
        id
    }
    pub fn steps_of(&self, id: u32) -> Arc<[StepSig]> {
        Arc::clone(&self.lock().steps[id as usize])
    }
    /// A pattern of halves, interned.
    pub fn pat(&self, ids: &[u32]) -> u32 {
        self.lock().intern_pattern(ids)
    }
    pub fn pat_of(&self, id: u32) -> Arc<[u32]> {
        Arc::clone(&self.lock().pats[id as usize])
    }
    /// The pattern of the `len` bits that start `shift` bits into a run of `pat`: no longer than
    /// `len`, and the same pattern when the shift is a whole number of periods.
    pub fn rot_trim(&self, id: u32, shift: u64, len: u64) -> u32 {
        let mut tables = self.lock();
        let n = tables.pats[id as usize].len();
        if n == 0 {
            return id;
        }
        let phase = (shift % n as u64) as usize;
        let take = len.min(n as u64) as usize;
        if phase == 0 && take == n {
            return id;
        }
        let key = (id, phase, take);
        if let Some(&result) = tables.rotations.get(&key) {
            return result;
        }
        let (before, after) = tables.pats[id as usize].split_at(phase);
        let values: Vec<_> = after.iter().chain(before).take(take).copied().collect();
        let result = tables.intern_pattern(&values);
        tables.rotations.insert(key, result);
        result
    }
    /// The links of two patterns met bit by bit over `len` bits, as (link, count), memoized.
    pub fn pairs(&self, pa: u32, pb: u32, len: u64, hits: &mut usize) -> Arc<Vec<(u32, u64)>> {
        if let Some(found) = self.lock().pairs.get(&(pa, pb, len)) {
            *hits += 1;
            return Arc::clone(found);
        }
        let (a, b) = (self.pat_of(pa), self.pat_of(pb));
        let mut counts: HashMap<(u32, u32), u64> = HashMap::new();
        let cycle = period_lcm(a.len() as u64, b.len() as u64).min(len);
        for i in 0..cycle {
            let times = (len - i).div_ceil(cycle);
            *counts
                .entry((
                    a[(i % a.len() as u64) as usize],
                    b[(i % b.len() as u64) as usize],
                ))
                .or_default() += times;
        }
        let mut out: Vec<(u32, u64)> = counts
            .into_iter()
            .map(|((x, y), n)| (self.link(x, &[], y), n))
            .collect();
        out.sort_unstable();
        let out = Arc::new(out);
        self.lock().pairs.insert((pa, pb, len), Arc::clone(&out));
        out
    }

    /// Oriented pairs `(link, origin_a < origin_b, count)` using `O(depth)` LCA comparison.
    pub fn pairs_oriented(
        &self,
        source: &dyn WireSource,
        pa: u32,
        oa: u32,
        pb: u32,
        ob: u32,
        len: u64,
        hits: &mut usize,
    ) -> Result<Arc<Vec<(u32, bool, u64)>>> {
        if let Some(found) = self.lock().oriented_pairs.get(&(pa, oa, pb, ob, len)) {
            *hits += 1;
            return Ok(Arc::clone(found));
        }
        let (ha, hb) = (self.pat_of(pa), self.pat_of(pb));
        let (orig_a, orig_b) = (self.pat_of(oa), self.pat_of(ob));
        let cycle = period_lcm(
            period_lcm(ha.len() as u64, orig_a.len() as u64),
            period_lcm(hb.len() as u64, orig_b.len() as u64),
        )
        .min(len);
        let mut counts: HashMap<(u32, u32, bool), u64> = HashMap::new();
        for i in 0..cycle {
            let times = (len - i).div_ceil(cycle);
            let x = ha[(i % ha.len() as u64) as usize];
            let y = hb[(i % hb.len() as u64) as usize];
            let o1 = orig_a[(i % orig_a.len() as u64) as usize];
            let o2 = orig_b[(i % orig_b.len() as u64) as usize];
            let a_lt_b = self.compare_origins_lca(source, o1, o2)?.is_lt();
            *counts.entry((x, y, a_lt_b)).or_default() += times;
        }
        let mut out: Vec<(u32, bool, u64)> = counts
            .into_iter()
            .map(|((x, y, dir), n)| (self.link(x, &[], y), dir, n))
            .collect();
        out.sort_unstable();
        let out = Arc::new(out);
        self.lock()
            .oriented_pairs
            .insert((pa, oa, pb, ob, len), Arc::clone(&out));
        Ok(out)
    }
    pub fn halves(&self) -> usize {
        self.lock().halves.len()
    }
    pub fn links(&self) -> usize {
        self.lock().links.len()
    }
}

/// `PathSigs`: the interner of a build.
pub struct PathSigs;

impl Fact for PathSigs {
    type Key = super::constraints::Whole;
    type Value = PathTable;
    const NAME: &'static str = "PathSigs";

    fn compute(_: &BuildCx<'_>, _: super::constraints::Whole) -> Result<PathTable> {
        Ok(PathTable::new())
    }
}

/// What lies behind a range of exposed net bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PKind {
    /// A device end behind every bit of the range: bit `i` of the range has the half
    /// `pattern[i % len]` of the interned pattern (a pattern of one half is a uniform run).
    Half(u32),
    /// The bits lead through the same steps to the bits of `target` (class, first offset),
    /// bit `i` of the range to bit `i` of the target.
    Bridge { steps: u32, target: (u32, u64) },
}

/// A range of the net bits of a class and what lies behind them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PRun {
    pub lo: u64,
    pub hi: u64,
    pub kind: PKind,
}

/// What a term did, for the report.
#[derive(Debug, Default, Clone, Copy)]
pub struct PathStats {
    pub exposed_runs: usize,
    pub edges: usize,
    pub sub_ranges: usize,
    pub edge_nodes: usize,
    /// Multiple cable chains can terminate on the same contact at a branch.
    pub branched: bool,
    pub tuples: usize,
    pub memo_hits: usize,
    pub closed_links: u64,
    pub closed_tuples: usize,
    /// Bits of net that a device end reaches through cable and passive steps and where the path
    /// stops (no other end, no port the parent can continue by), and chains of cable and passive
    /// lanes with a device end at one end and nothing at the other: the flat composition refuses each with
    /// "dangling passive cable path" (`verilog_panels::compose_paths`), worded with the absolute
    /// path of the end, which the fold does not name (RT-ARCH-814 step 6a).
    pub dangling: u64,
    /// Where the first dangling path of the term stops: the net class and offset of the net with
    /// no other end that the path leads to (the terminal the error of the flat build names;
    /// RT-ARCH-1020).
    pub first_dangling: Option<(u32, u64)>,
}

/// The value of [`Paths`].
#[derive(Debug, Default)]
pub struct PathsOf {
    /// Per net class, sorted disjoint runs over the exposed bits.
    pub exposed: Vec<Vec<PRun>>,
    /// Parallel to `exposed`: interned `OriginNode` pattern ID for `PKind::Half` runs.
    pub exposed_origins: Vec<Vec<Option<u32>>>,
    /// Exposed port bits that terminate on an unpopulated harness common-plug lane (RT-ARCH-1000).
    pub open_exposed: std::collections::HashSet<(u32, u64)>,
    /// Exposed port bits that carry a passive cable chain whose other end dead-ended inside this term.
    pub dead_cable_exposed: std::collections::HashMap<(u32, u64), Arc<[StepSig]>>,
    /// Whether `exposed` contains any `PKind::Bridge` run.
    pub has_bridges: bool,
    /// The paths that close in this term, counted per placement of the term, by interned link.
    pub closed: Vec<(u32, u64)>,
    /// Parallel oriented counts `(link_id, a_lt_b, count)` for LCA orientation splits.
    pub closed_oriented: Vec<(u32, bool, u64)>,
    pub stats: PathStats,
}

type Node = (u32, u64);

/// The least common period of two sequences, saturating when the exact period exceeds `u64`.
/// A saturated value remains sufficient for callers that clamp the period to their `len`.
pub(super) fn period_lcm(a: u64, b: u64) -> u64 {
    if a == 0 || b == 0 {
        return 0;
    }
    let (mut x, mut y) = (a, b);
    while y != 0 {
        (x, y) = (y, x % y);
    }
    (a / x).saturating_mul(b)
}

/// A range of net bits with a pattern of halves behind it.
#[derive(Clone, Copy)]
struct HRun {
    lo: u64,
    hi: u64,
    pat: u32,
    origin_pat: u32,
}

/// An exposed range, before runs that continue each other are joined.
enum Ent {
    Run(u32, u32),
    Bit(u32, u32),
    Bridge(Arc<[StepSig]>, Node),
}

pub fn reversed(steps: &[StepSig]) -> Vec<StepSig> {
    steps.iter().rev().map(|s| s.reversed()).collect()
}

/// The half at `bit` of a run (`bit` counted from the run's first net).
fn pat_at(table: &PathTable, pat: u32, bit: u64) -> u32 {
    let p = table.pat_of(pat);
    p[(bit % p.len() as u64) as usize]
}

/// Runs for the ids of consecutive bits: the smallest period, else the whole list.
fn pack(
    table: &PathTable,
    lo: u64,
    ids: &[u32],
    oids: &[u32],
    out: &mut Vec<PRun>,
    out_origins: &mut Vec<Option<u32>>,
) {
    let track = table.track_origins();
    let n = ids.len();
    let mut p = n;
    for q in 1..=n / 2 {
        if (0..n - q).all(|i| ids[i] == ids[i + q] && (!track || oids[i] == oids[i + q])) {
            p = q;
            break;
        }
    }
    out.push(PRun {
        lo,
        hi: lo + n as u64,
        kind: PKind::Half(table.pat(&ids[..p])),
    });
    out_origins.push(track.then(|| table.pat(&oids[..p])));
}

/// `Paths`: see the module.
pub struct Paths;

impl Fact for Paths {
    type Key = TermKey;
    type Value = PathsOf;
    const NAME: &'static str = "Paths";

    fn compute(cx: &BuildCx<'_>, term: TermKey) -> Result<PathsOf> {
        let table = cx.get::<PathSigs>(super::constraints::Whole)?;
        let below = cx.get::<super::reach::BelowDevice>(super::constraints::Whole)?;
        PathFold {
            source: cx,
            table: &table,
            below: below[term.0 as usize],
        }
        .compute(term)
    }
}

pub(super) trait PathInputs {
    fn wires(&self) -> &dyn WireSource;
    fn child_paths(&self, term: TermKey) -> Result<Held<'_, PathsOf>>;
    fn own_bits(&self, term: TermKey) -> Result<Vec<(u32, u64, u32)>>;
    fn lanes(
        &self,
        owner: TermKey,
        cell: LocalCell,
        cable: bool,
        visit: &mut dyn FnMut(LocalPin, LocalPin),
    ) -> Result<()>;
    fn cable_type(&self, term: TermKey) -> Result<Option<Arc<CableTypeRow>>>;
}

impl PathInputs for BuildCx<'_> {
    fn wires(&self) -> &dyn WireSource {
        self
    }

    fn child_paths(&self, term: TermKey) -> Result<Held<'_, PathsOf>> {
        Ok(Held::Shared(self.get::<Paths>(term)?))
    }

    fn own_bits(&self, term: TermKey) -> Result<Vec<(u32, u64, u32)>> {
        super::internal::own_terminal_bits(self, term)
    }

    fn lanes(
        &self,
        owner: TermKey,
        cell: LocalCell,
        cable: bool,
        visit: &mut dyn FnMut(LocalPin, LocalPin),
    ) -> Result<()> {
        let term = self.child(owner, cell);
        if cable {
            if let Some(map) = self.get::<CableMap>(term)?.as_ref() {
                let mut dark = Vec::new();
                if map.harness {
                    for branch in &map.ends[1..] {
                        if harness_branch_is_dark(self, owner, &[cell], branch)? {
                            dark.extend_from_slice(branch);
                        }
                    }
                }
                for &(a, b) in &map.pairs {
                    if !dark.contains(&b) {
                        visit(a, b);
                    }
                }
            }
        } else if let Some(map) = self.get::<PanelMap>(term)?.as_ref() {
            for (i, j) in map.mapping.iter().enumerate() {
                visit(map.front[i], map.back[*j as usize]);
            }
        }
        Ok(())
    }

    fn cable_type(&self, term: TermKey) -> Result<Option<Arc<CableTypeRow>>> {
        Ok(self
            .get::<super::routes::CableTypes>(term)?
            .as_ref()
            .clone())
    }
}

/// Add each connected passive lane from the manufacturing map of this placement.
pub(super) fn add_passive_edges(
    source: &dyn PathInputs,
    term: TermKey,
    inside: bool,
    pins: &super::internal::PinsOf,
    edges: &mut Vec<Edge>,
) -> Result<()> {
    let cx = source.wires();
    for index in 0..cx.cell_count(term) {
        let cell = LocalCell(index as u32);
        let child = cx.child(term, cell);
        let cable = match cx.kind(child)? {
            Some(ComponentKind::Cable) => true,
            Some(ComponentKind::Panel) if !inside => false,
            _ => continue,
        };
        source.lanes(term, cell, cable, &mut |first, last| {
            if let (Some(a), Some(b)) = (pins.net_of_pin(cell, first), pins.net_of_pin(cell, last))
            {
                edges.push(Edge {
                    a: (a.0 .0, a.1),
                    b: (b.0 .0, b.1),
                    steps: Arc::from(vec![StepSig {
                        cable,
                        ty: child,
                        pin_in: first.0,
                        pin_out: last.0,
                    }]),
                });
            }
        })?;
    }
    Ok(())
}

/// Net bits in `term` wired to an unpopulated or dark common-plug lane of a harness (RT-ARCH-1000).
fn collect_open_harness_nodes(
    source: &dyn PathInputs,
    term: TermKey,
    pins: &super::internal::PinsOf,
    open_nodes: &mut std::collections::HashSet<Node>,
) -> Result<()> {
    let cx = source.wires();
    for index in 0..cx.cell_count(term) {
        let cell = LocalCell(index as u32);
        let child = cx.child(term, cell);
        if cx.kind(child)? != Some(ComponentKind::Cable) {
            continue;
        }
        let Some(ty) = source.cable_type(child)? else {
            continue;
        };
        if ty.harness.is_some() {
            let mut active_common = std::collections::HashSet::new();
            source.lanes(term, cell, true, &mut |first, _| {
                active_common.insert(first);
            })?;
            for &pin in &ty.ends[0].pins {
                let pin = LocalPin(pin);
                if !active_common.contains(&pin) {
                    if let Some((net, off)) = pins.net_of_pin(cell, pin) {
                        open_nodes.insert((net.0, off));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Device ends of a pin range in this block. Placements supply their own sites and origins.
pub(super) struct PartHalves<'a> {
    source: &'a dyn WireSource,
    table: &'a PathTable,
    inside: bool,
    by_range: HashMap<(TermKey, u32, u64), Vec<(std::ops::Range<u64>, u32)>>,
}

impl<'a> PartHalves<'a> {
    pub(super) fn new(source: &'a dyn WireSource, table: &'a PathTable, inside: bool) -> Self {
        Self {
            source,
            table,
            inside,
            by_range: HashMap::new(),
        }
    }

    pub(super) fn runs(
        &mut self,
        child: TermKey,
        pin: LocalPin,
        len: u64,
    ) -> Result<&[(std::ops::Range<u64>, u32)]> {
        use std::collections::hash_map::Entry;
        Ok(match self.by_range.entry((child, pin.0, len)) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let mut runs = Vec::new();
                if self.source.kind(child)?.is_some_and(|kind| {
                    is_end(kind)
                        && !matches!(kind, ComponentKind::Cable | ComponentKind::Panel)
                        && (kind.is_device() || (!self.inside && ends_a_cable(kind)))
                }) {
                    let exports = self.source.exports(child)?;
                    let mut at = 0;
                    while at < len {
                        let first = at;
                        while at < len && !exports.contains_key(&(pin.0 + at as u32)) {
                            at += 1;
                        }
                        if first < at {
                            let ids: Vec<_> = (first..at)
                                .map(|i| self.table.half((child, pin.0 + i as u32), &[]))
                                .collect();
                            runs.push((first..at, self.table.pat(&ids)));
                        }
                        // An exported pin is an alias for its child's terminal.
                        if at < len {
                            at += 1;
                        }
                    }
                }
                entry.insert(runs)
            }
        })
    }
}

struct PathFold<'a> {
    source: &'a dyn PathInputs,
    table: &'a PathTable,
    below: (bool, bool),
}

impl PathFold<'_> {
    fn compute(&self, term: TermKey) -> Result<PathsOf> {
        let cx = self.source.wires();
        let table = self.table;
        let track = table.track_origins();
        let pins = cx.pins(term)?;
        let (some_below, some_free) = self.below;
        let device = cx
            .kind(term)?
            .is_some_and(|device_kind| device_kind.is_device());
        let inside = device || (some_below && !some_free);
        let root = term == cx.root();
        let nets = pins.nets.len();
        let mut runs: Vec<Vec<HRun>> = vec![Vec::new(); nets];
        let mut ports: Vec<Vec<(u64, u64)>> = vec![Vec::new(); nets];
        let mut edges: Vec<Edge> = Vec::new();
        let mut open_nodes: std::collections::HashSet<Node> = std::collections::HashSet::new();
        let mut dead_fallback: HashMap<Node, Node> = HashMap::new();
        let dead_class = nets as u32;
        let mut next_dead_off = 0u64;
        let mut stats = PathStats::default();

        // Ports.
        if !root {
            for stub in &pins.stubs {
                ports[stub.net.0 as usize].push((stub.net_offset, stub.net_offset + stub.len));
            }
        }
        let mut part_halves = PartHalves::new(cx, table, inside);
        // The ends of the term's own parts and the exposures of its children.
        for (class, net) in pins.nets.iter().enumerate() {
            let class = class as u32;
            for e in &net.ends {
                match e.end {
                    End::Part { cell, pin } => {
                        let child = cx.child(term, cell);
                        for (span, pat) in part_halves.runs(child, pin, e.len)? {
                            let origin_pat = if track {
                                let origins: Vec<_> = span
                                    .clone()
                                    .map(|i| table.origin(term, Some(cell), None, pin.0 + i as u32))
                                    .collect();
                                table.pat(&origins)
                            } else {
                                0
                            };
                            runs[class as usize].push(HRun {
                                lo: e.offset + span.start,
                                hi: e.offset + span.end,
                                pat: *pat,
                                origin_pat,
                            });
                        }
                    }
                    End::Stub {
                        cell,
                        class: child_class,
                        offset,
                    } => {
                        let child = cx.child(term, cell);
                        let theirs = self.source.child_paths(child)?;
                        if !theirs.open_exposed.is_empty() {
                            for bit in offset..offset + e.len {
                                if theirs.open_exposed.contains(&(child_class.0, bit)) {
                                    open_nodes.insert((class, e.offset + (bit - offset)));
                                }
                            }
                        }
                        let Some(child_runs) = theirs.exposed.get(child_class.0 as usize) else {
                            continue;
                        };
                        let child_origins = theirs.exposed_origins.get(child_class.0 as usize);
                        let start = child_runs.partition_point(|r| r.hi <= offset);
                        for (idx, r) in child_runs[start..].iter().enumerate() {
                            if r.lo >= offset + e.len {
                                break;
                            }
                            let (a, b) = (r.lo.max(offset), r.hi.min(offset + e.len));
                            if let PKind::Half(pat) = r.kind {
                                let origin_pat = if track {
                                    let trimmed_orig = child_origins
                                        .and_then(|v| v.get(start + idx))
                                        .copied()
                                        .flatten()
                                        .expect("Half run has origin pattern");
                                    let trimmed_orig =
                                        table.rot_trim(trimmed_orig, a - r.lo, b - a);
                                    let wrapped: Vec<u32> = table
                                        .pat_of(trimmed_orig)
                                        .iter()
                                        .map(|&child_oid| {
                                            let pin = table.origin_node(child_oid).pin;
                                            table.origin(term, Some(cell), Some(child_oid), pin)
                                        })
                                        .collect();
                                    table.pat(&wrapped)
                                } else {
                                    0
                                };
                                runs[class as usize].push(HRun {
                                    lo: e.offset + (a - offset),
                                    hi: e.offset + (b - offset),
                                    pat: table.rot_trim(pat, a - r.lo, b - a),
                                    origin_pat,
                                });
                            }
                        }
                    }
                }
            }
        }
        // Child passive bridges and half-dead cable chains, including unconnected child ports.
        for index in 0..cx.cell_count(term) {
            let cell = LocalCell(index as u32);
            let child = cx.child(term, cell);
            if cx
                .kind(child)?
                .is_some_and(|k| matches!(k, ComponentKind::Cable | ComponentKind::Panel))
            {
                continue;
            }
            let theirs = self.source.child_paths(child)?;
            if !theirs.dead_cable_exposed.is_empty() {
                let mut dead_list: Vec<_> = theirs
                    .dead_cable_exposed
                    .iter()
                    .map(|(&node, steps)| (node, Arc::clone(steps)))
                    .collect();
                dead_list.sort_by_key(|(node, _)| *node);
                for ((c_class, bit), step_slice) in dead_list {
                    match pins.net_above(cell, LocalNet(c_class), bit) {
                        None => bail!("{}", crate::verilog_panels::CLOSED_LOOP_MESSAGE),
                        Some((anet, aoff)) => {
                            let dead_node = (dead_class, next_dead_off);
                            next_dead_off += 1;
                            dead_fallback.insert(dead_node, (anet.0, aoff));
                            edges.push(Edge {
                                a: (anet.0, aoff),
                                b: dead_node,
                                steps: step_slice,
                            });
                        }
                    }
                }
            }
            if !theirs.has_bridges {
                continue;
            }
            for (c_class, child_runs) in theirs.exposed.iter().enumerate() {
                let c_class = c_class as u32;
                for r in child_runs {
                    let PKind::Bridge { steps, target } = r.kind else {
                        continue;
                    };
                    let step_slice = table.steps_of(steps);
                    let has_cable_and_panel =
                        step_slice.iter().any(|s| s.cable) && step_slice.iter().any(|s| !s.cable);
                    for bit in r.lo..r.hi {
                        let tbit = (target.0, target.1 + (bit - r.lo));
                        if (c_class, bit) >= tbit {
                            continue;
                        }
                        let a_up = pins.net_above(cell, LocalNet(c_class), bit);
                        let b_up = pins.net_above(cell, LocalNet(tbit.0), tbit.1);
                        match (a_up, b_up) {
                            (Some((anet, aoff)), Some((bnet, boff))) => {
                                edges.push(Edge {
                                    a: (anet.0, aoff),
                                    b: (bnet.0, boff),
                                    steps: Arc::clone(&step_slice),
                                });
                            }
                            (None, None) => {
                                if has_cable_and_panel {
                                    bail!("{}", crate::verilog_panels::CLOSED_LOOP_MESSAGE);
                                }
                            }
                            (Some((anet, aoff)), None) => {
                                if has_cable_and_panel {
                                    let dead_node = (dead_class, next_dead_off);
                                    next_dead_off += 1;
                                    dead_fallback.insert(dead_node, (anet.0, aoff));
                                    edges.push(Edge {
                                        a: (anet.0, aoff),
                                        b: dead_node,
                                        steps: Arc::clone(&step_slice),
                                    });
                                }
                            }
                            (None, Some((bnet, boff))) => {
                                if has_cable_and_panel {
                                    let dead_node = (dead_class, next_dead_off);
                                    next_dead_off += 1;
                                    dead_fallback.insert(dead_node, (bnet.0, boff));
                                    edges.push(Edge {
                                        a: (bnet.0, boff),
                                        b: dead_node,
                                        steps: reversed(&step_slice).into(),
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }
        // A device's own terminals that export a leaf are the ends of that leaf.
        if device {
            for (class, offset, pin) in self.source.own_bits(term)? {
                if !cx.exports(term)?.contains_key(&pin) {
                    continue;
                }
                let (ty, _) = super::reach::canonical_below(cx, term, pin)?;
                if !cx.kind(ty)?.is_some_and(is_end) {
                    continue;
                }
                let id = table.half((term, pin), &[]);
                let oid = if track {
                    table.pat(&[table.origin(term, None, None, pin)])
                } else {
                    0
                };
                runs[class as usize].push(HRun {
                    lo: offset,
                    hi: offset + 1,
                    pat: table.pat(&[id]),
                    origin_pat: oid,
                });
            }
        }
        add_passive_edges(self.source, term, inside, &pins, &mut edges)?;
        collect_open_harness_nodes(self.source, term, &pins, &mut open_nodes)?;
        if next_dead_off > 0 {
            runs.push(Vec::new());
            ports.push(Vec::new());
        }
        let sweep = net_segments(&mut runs, ports, &edges, |r| (r.lo, r.hi));
        stats.edges = edges.len();
        stats.edge_nodes = sweep.ends.len();
        stats.branched = sweep.ends.values().any(|ends| ends.len() > 2);
        stats.sub_ranges = sweep.classes.iter().map(Vec::len).sum();

        let items_at = |node: Node| -> (Vec<(u32, u32)>, bool) {
            match sweep.segment_at(node) {
                Some(s) => (
                    sweep
                        .active(s)
                        .iter()
                        .map(|r| {
                            let run = &runs[node.0 as usize][*r as usize];
                            (
                                pat_at(&table, run.pat, node.1 - run.lo),
                                if track {
                                    pat_at(&table, run.origin_pat, node.1 - run.lo)
                                } else {
                                    0
                                },
                            )
                        })
                        .collect(),
                    s.port,
                ),
                None => (Vec::new(), false),
            }
        };

        let mut closed: HashMap<u32, u64> = HashMap::new();
        let mut repeated_pairs = HashMap::new();
        let mut closed_oriented: HashMap<(u32, bool), u64> = HashMap::new();
        let mut walked = vec![false; edges.len()];
        let mut ents: Vec<Vec<(u64, u64, Ent)>> = (0..nets).map(|_| Vec::new()).collect();
        let mut open_exposed: std::collections::HashSet<Node> = std::collections::HashSet::new();
        let mut dead_cable_exposed: HashMap<Node, Arc<[StepSig]>> = HashMap::new();
        let mut has_bridges = false;
        for class in 0..sweep.classes.len() {
            for seg in &sweep.classes[class] {
                let (a, b) = (seg.lo, seg.hi);
                if !seg.edge {
                    // Halves and ports only: by range.
                    let active = sweep.active(seg);
                    match (active.len(), seg.port) {
                        (2, _) => {
                            let (r0, r1) = (
                                &runs[class][active[0] as usize],
                                &runs[class][active[1] as usize],
                            );
                            let pa = table.rot_trim(r0.pat, a - r0.lo, b - a);
                            let pb = table.rot_trim(r1.pat, a - r1.lo, b - a);
                            stats.tuples += 1;
                            if track {
                                let oa = table.rot_trim(r0.origin_pat, a - r0.lo, b - a);
                                let ob = table.rot_trim(r1.origin_pat, a - r1.lo, b - a);
                                let counts = table.pairs_oriented(
                                    cx,
                                    pa,
                                    oa,
                                    pb,
                                    ob,
                                    b - a,
                                    &mut stats.memo_hits,
                                )?;
                                for (link, a_lt_b, n) in counts.iter() {
                                    *closed.entry(*link).or_default() += n;
                                    *closed_oriented.entry((*link, *a_lt_b)).or_default() += n;
                                }
                            } else {
                                let length = b - a;
                                match repeated_pairs.entry((pa, pb, length)) {
                                    std::collections::hash_map::Entry::Vacant(entry) => {
                                        let counts =
                                            table.pairs(pa, pb, length, &mut stats.memo_hits);
                                        // Intern and insert each link at its first encounter.
                                        for &(link, n) in counts.iter() {
                                            *closed.entry(link).or_default() += n;
                                        }
                                        entry.insert((0u64, counts));
                                    }
                                    std::collections::hash_map::Entry::Occupied(mut entry) => {
                                        entry.get_mut().0 += 1;
                                        stats.memo_hits += 1;
                                    }
                                }
                            }
                        }
                        (1, true) => {
                            let r = &runs[class][active[0] as usize];
                            ents[class].push((
                                a,
                                b,
                                Ent::Run(
                                    table.rot_trim(r.pat, a - r.lo, b - a),
                                    if track {
                                        table.rot_trim(r.origin_pat, a - r.lo, b - a)
                                    } else {
                                        0
                                    },
                                ),
                            ));
                        }
                        (1, false) => {
                            // A device end that cable and passive steps lead to a net with no
                            // other end and no port to continue by: a dangling path unless that
                            // net bit mates an unpopulated harness common-plug lane (RT-ARCH-1000).
                            let r = &runs[class][active[0] as usize];
                            let pat = table.rot_trim(r.pat, a - r.lo, b - a);
                            if table
                                .pat_of(pat)
                                .iter()
                                .any(|half| !table.half_sig(*half).steps.is_empty())
                            {
                                if open_nodes.is_empty() {
                                    stats.dangling += b - a;
                                    stats.first_dangling.get_or_insert((class as u32, a));
                                } else {
                                    for bit in a..b {
                                        let half = pat_at(&table, pat, bit - a);
                                        if !table.half_sig(half).steps.is_empty()
                                            && !open_nodes.contains(&(class as u32, bit))
                                        {
                                            stats.dangling += 1;
                                            stats.first_dangling.get_or_insert((class as u32, bit));
                                        }
                                    }
                                }
                            }
                        }
                        (0, true) => {
                            if !open_nodes.is_empty() {
                                for bit in a..b {
                                    if open_nodes.contains(&(class as u32, bit)) {
                                        open_exposed.insert((class as u32, bit));
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                    continue;
                }
                // The end of an edge: follow the chain from here, once.
                let node: Node = (class as u32, a);
                let Some((end_node, steps)) = walk_chain(node, &edges, &sweep.ends, &mut walked)?
                else {
                    continue;
                };
                let (start_halves, start_port) = items_at(node);
                let (end_halves, end_port) = items_at(end_node);
                let start_open = open_nodes.contains(&node);
                let end_open = open_nodes.contains(&end_node);
                let has_cable = steps.iter().any(|s| s.cable);
                let has_panel = steps.iter().any(|s| !s.cable);
                let a_half = (start_halves.len() == 1).then(|| start_halves[0]);
                let b_half = (end_halves.len() == 1).then(|| end_halves[0]);
                match (a_half, b_half) {
                    (Some((x, ox)), Some((y, oy))) => {
                        let id = table.link(x, &steps, y);
                        *closed.entry(id).or_default() += 1;
                        if track {
                            let a_lt_b = table.compare_origins_lca(cx, ox, oy)?.is_lt();
                            *closed_oriented.entry((id, a_lt_b)).or_default() += 1;
                        }
                    }
                    _ => {
                        let a_dangles =
                            a_half.is_some() && !end_port && end_halves.is_empty() && !end_open;
                        let b_dangles = b_half.is_some()
                            && !start_port
                            && start_halves.is_empty()
                            && !start_open;
                        if a_dangles || b_dangles {
                            stats.dangling += 1;
                            let raw = if a_dangles { end_node } else { node };
                            let named = dead_fallback.get(&raw).copied().unwrap_or(raw);
                            stats.first_dangling.get_or_insert(named);
                        }
                        if let Some((x, ox)) = a_half {
                            if end_port && end_halves.is_empty() && !end_open {
                                ents[end_node.0 as usize].push((
                                    end_node.1,
                                    end_node.1 + 1,
                                    Ent::Bit(table.extend(x, &steps), ox),
                                ));
                            }
                        }
                        if let Some((y, oy)) = b_half {
                            if start_port && start_halves.is_empty() && !start_open {
                                ents[node.0 as usize].push((
                                    node.1,
                                    node.1 + 1,
                                    Ent::Bit(table.extend(y, &reversed(&steps)), oy),
                                ));
                            }
                        }
                        if a_half.is_none()
                            && b_half.is_none()
                            && start_halves.is_empty()
                            && end_halves.is_empty()
                        {
                            if start_open || end_open {
                                if start_port && !start_open {
                                    open_exposed.insert(node);
                                }
                                if end_port && !end_open {
                                    open_exposed.insert(end_node);
                                }
                            } else if start_port && end_port {
                                has_bridges = true;
                                ents[node.0 as usize].push((
                                    node.1,
                                    node.1 + 1,
                                    Ent::Bridge(steps.clone().into(), end_node),
                                ));
                                ents[end_node.0 as usize].push((
                                    end_node.1,
                                    end_node.1 + 1,
                                    Ent::Bridge(reversed(&steps).into(), node),
                                ));
                            } else if has_cable && has_panel {
                                if !start_port && !end_port {
                                    bail!("{}", crate::verilog_panels::CLOSED_LOOP_MESSAGE);
                                } else if start_port {
                                    dead_cable_exposed.insert(node, steps.into());
                                } else {
                                    dead_cable_exposed.insert(end_node, reversed(&steps).into());
                                }
                            }
                        }
                    }
                }
            }
        }
        // Edges no chain reached form a cycle: every end of each is the end of another.
        if walked.iter().any(|w| !*w) {
            bail!("{}", crate::verilog_panels::CLOSED_LOOP_MESSAGE);
        }
        // Equal ordered pattern pairs contribute the same counts at every occurrence.
        for (copies, counts) in repeated_pairs
            .into_values()
            .filter(|(copies, _)| *copies != 0)
        {
            for &(link, n) in counts.iter() {
                let total = closed
                    .get_mut(&link)
                    .expect("the first occurrence inserted its links");
                *total = copies
                    .checked_mul(n)
                    .and_then(|extra| total.checked_add(extra))
                    .context("closed path count overflow")?;
            }
        }
        // The cables of one closed path agree on strand count and medium (the flat composition's
        // check), once per distinct path.
        for id in closed.keys() {
            if table.first_check(*id) {
                check_agree(self.source, table, &table.link_sig(*id))?;
            }
        }
        // Join what continues: single bits into periodic runs, runs of one pattern into one.
        let mut exposed: Vec<Vec<PRun>> = Vec::with_capacity(nets);
        let mut exposed_origins: Vec<Vec<Option<u32>>> = Vec::with_capacity(nets);
        for list in ents.iter_mut() {
            list.sort_by_key(|(lo, _, _)| *lo);
            let mut out: Vec<PRun> = Vec::new();
            let mut out_origins: Vec<Option<u32>> = Vec::new();
            let mut i = 0;
            while i < list.len() {
                let (lo, hi, _) = &list[i];
                let (lo, hi) = (*lo, *hi);
                match &list[i].2 {
                    Ent::Bit(_, _) => {
                        let mut ids = Vec::new();
                        let mut oids = Vec::new();
                        let mut end = lo;
                        while i < list.len() && list[i].0 == end {
                            let Ent::Bit(h, o) = &list[i].2 else { break };
                            ids.push(*h);
                            oids.push(*o);
                            end = list[i].1;
                            i += 1;
                        }
                        pack(&table, lo, &ids, &oids, &mut out, &mut out_origins);
                        continue;
                    }
                    Ent::Run(pat, orig_pat) => {
                        let len = table.pat_of(*pat).len() as u64;
                        let olen = if track {
                            table.pat_of(*orig_pat).len() as u64
                        } else {
                            1
                        };
                        let joins = out.last().is_some_and(|last| {
                            last.hi == lo
                                && last.kind == PKind::Half(*pat)
                                && (!track
                                    || out_origins.last().copied().flatten() == Some(*orig_pat))
                                && (last.hi - last.lo) % len == 0
                                && (!track || (last.hi - last.lo) % olen == 0)
                        });
                        if joins {
                            out.last_mut().expect("a run").hi = hi;
                        } else {
                            out.push(PRun {
                                lo,
                                hi,
                                kind: PKind::Half(*pat),
                            });
                            out_origins.push(track.then_some(*orig_pat));
                        }
                    }
                    Ent::Bridge(steps, target) => {
                        let kind = PKind::Bridge {
                            steps: table.steps(steps),
                            target: *target,
                        };
                        let joins = out.last().is_some_and(|last| {
                            last.hi == lo
                                && matches!(
                                    (last.kind, kind),
                                    (
                                        PKind::Bridge { steps: s1, target: t1 },
                                        PKind::Bridge { steps: s2, target: t2 },
                                    ) if s1 == s2 && t1.0 == t2.0 && t1.1 + (last.hi - last.lo) == t2.1
                                )
                        });
                        if joins {
                            out.last_mut().expect("a run").hi = hi;
                        } else {
                            out.push(PRun { lo, hi, kind });
                            out_origins.push(None);
                        }
                    }
                }
                i += 1;
            }
            exposed.push(out);
            exposed_origins.push(out_origins);
        }
        let closed: Vec<(u32, u64)> = {
            let mut v: Vec<_> = closed.into_iter().collect();
            v.sort_unstable();
            v
        };
        let closed_oriented: Vec<(u32, bool, u64)> = {
            let mut v: Vec<_> = closed_oriented
                .into_iter()
                .map(|((id, dir), n)| (id, dir, n))
                .collect();
            v.sort_unstable();
            v
        };
        stats.exposed_runs = exposed.iter().map(Vec::len).sum();
        stats.closed_links = closed.iter().map(|(_, n)| n).sum();
        stats.closed_tuples = closed.len();
        Ok(PathsOf {
            exposed,
            exposed_origins,
            open_exposed,
            dead_cable_exposed,
            has_bridges,
            closed,
            closed_oriented,
            stats,
        })
    }
}

/// The cables of a path agree on strand count and cable medium ("passive path changes strand
/// count or cable medium", the words of the flat composition). A harness leg is not a cable
/// segment of the flat composition and is left out.
fn check_agree(source: &dyn PathInputs, table: &PathTable, link: &LinkSig) -> Result<()> {
    let mut first: Option<(u16, fabric_model::CableMedium)> = None;
    let a = table.half_sig(link.a);
    let b = table.half_sig(link.b);
    let steps = a
        .steps
        .iter()
        .chain(link.mid.iter())
        .chain(b.steps.iter().rev());
    for step in steps.filter(|s| s.cable) {
        let Some(row) = source.cable_type(step.ty)? else {
            continue;
        };
        if row.harness.is_some() {
            continue;
        }
        let this = (row.lane_positions, row.medium);
        match first {
            None => first = Some(this),
            Some(f) => ensure!(
                f == this,
                "{}",
                crate::verilog_panels::STRAND_MEDIUM_MESSAGE
            ),
        }
    }
    Ok(())
}

/// How many placements each term has below the root (top down over the block types).
pub fn placements(cx: &BuildCx<'_>) -> Vec<u128> {
    let ids = cx.ids();
    let mut count = vec![0u128; ids.len()];
    count[ids.root().0 as usize] = 1;
    let mut order: Vec<_> = ids.keys().collect();
    order.sort_by_key(|term| std::cmp::Reverse(ids.block(*term).height));
    for term in order {
        let here = count[term.0 as usize];
        for index in 0..ids.block(term).cells.len() {
            let child = ids.child(term, LocalCell(index as u32));
            count[child.0 as usize] += here;
        }
    }
    count
}

/// The chains of cable and passive lanes that dangle, over every placement of the term that holds
/// them (see [`PathStats::dangling`]).
pub fn dangling(cx: &BuildCx<'_>) -> Result<u128> {
    let counts = placements(cx);
    let mut total = 0u128;
    for term in cx.ids().keys() {
        let paths = cx.get::<Paths>(term)?;
        total += u128::from(paths.stats.dangling) * counts[term.0 as usize];
    }
    Ok(total)
}

/// The closed paths of the whole design by interned link, each counted over every placement of the
/// term it closes in.
pub fn closed_links(cx: &BuildCx<'_>) -> Result<BTreeMap<u32, u128>> {
    let counts = placements(cx);
    let mut out: BTreeMap<u32, u128> = BTreeMap::new();
    for term in cx.ids().keys() {
        let paths = cx.get::<Paths>(term)?;
        for (link, n) in &paths.closed {
            *out.entry(*link).or_default() += u128::from(*n) * counts[term.0 as usize];
        }
    }
    Ok(out)
}

/// A closed path as one list: the end `a`, every step from `a` to `b`, the end `b`. How the fold
/// split the steps between the halves and the middle does not matter to a class.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FlatLink {
    pub a: (TermKey, u32),
    pub steps: Vec<StepSig>,
    pub b: (TermKey, u32),
}

impl FlatLink {
    /// The endpoint and step types of a relative lane, in traversal order.
    pub(crate) fn from_lane(
        source: &(impl Structure + ?Sized),
        root: TermKey,
        lane: &super::wiring::LanePath,
    ) -> Self {
        use super::wiring::Step;
        let steps = lane
            .steps
            .iter()
            .map(|step| {
                let (cable, chain, from, to) = match step {
                    Step::Segment { cable, from, to } => (true, cable, from, to),
                    Step::Crossing { panel, from, to } => (false, panel, from, to),
                };
                StepSig {
                    cable,
                    ty: source.term_at(root, chain),
                    pin_in: from.0,
                    pin_out: to.0,
                }
            })
            .collect();
        Self {
            a: (source.term_at(root, &lane.start.chain), lane.start.pin.0),
            b: (source.term_at(root, &lane.end.chain), lane.end.pin.0),
            steps,
        }
    }

    /// The connection's physical strand width, after checking that each
    /// segment agrees on medium and width and their length can be added.
    pub fn compatible_cable_strands(&self, types: &BTreeMap<TermKey, CableTypeRow>) -> Option<u16> {
        let mut shape = None;
        let mut total = fabric_model::Length::ZERO;
        for step in self.steps.iter().filter(|step| step.cable) {
            let ty = types.get(&step.ty)?;
            let here = (ty.medium, ty.lane_strands(step.pin_in, step.pin_out)?);
            if shape.replace(here).is_some_and(|first| first != here) {
                return None;
            }
            total = total.checked_add(ty.length_nm?)?;
        }
        Some(shape.map_or(0, |(_, strands)| strands))
    }

    pub fn reversed(&self) -> Self {
        Self {
            a: self.b,
            steps: reversed(&self.steps),
            b: self.a,
        }
    }
    /// The smaller of the link and its reverse: one name for both walking directions.
    pub fn canonical(mut self) -> Self {
        self.canonicalize();
        self
    }

    /// Reverse in place if the opposite walking direction sorts first.
    fn canonicalize(&mut self) -> bool {
        let flip = self
            .a
            .cmp(&self.b)
            .then_with(|| {
                self.steps
                    .iter()
                    .copied()
                    .cmp(self.steps.iter().rev().map(|s| s.reversed()))
            })
            .is_gt();
        if flip {
            std::mem::swap(&mut self.a, &mut self.b);
            self.steps.reverse();
            for step in &mut self.steps {
                *step = step.reversed();
            }
        }
        flip
    }

    fn canonical_oriented(mut self, a_before_b: bool) -> (Self, Option<bool>) {
        // A single cable gets its physical direction from its own ends.
        let direct = matches!(self.steps.as_slice(), [step] if step.cable);
        let flip = self.canonicalize();
        (self, (!direct).then_some(a_before_b != flip))
    }
}

/// The flat form of an interned link.
pub fn flat_of(table: &PathTable, link: &LinkSig) -> FlatLink {
    let a = table.half_sig(link.a);
    let b = table.half_sig(link.b);
    let mut steps = Vec::with_capacity(a.steps.len() + link.mid.len() + b.steps.len());
    steps.extend_from_slice(&a.steps);
    steps.extend_from_slice(&link.mid);
    steps.extend(b.steps.iter().rev().map(|step| step.reversed()));
    FlatLink {
        a: a.end,
        steps,
        b: b.end,
    }
}

/// [`closed_links`] by canonical flat link.
pub fn closed_flat(cx: &BuildCx<'_>) -> Result<BTreeMap<FlatLink, u128>> {
    let table = cx.get::<PathSigs>(super::constraints::Whole)?;
    let mut out: BTreeMap<FlatLink, u128> = BTreeMap::new();
    for (id, n) in closed_links(cx)? {
        let flat = flat_of(&table, &table.link_sig(id)).canonical();
        *out.entry(flat).or_default() += n;
    }
    Ok(out)
}

/// The same canonical classes serve every physical check in one build.
struct CanonicalPaths;

impl Fact for CanonicalPaths {
    type Key = super::constraints::Whole;
    type Value = BTreeMap<FlatLink, u128>;
    const NAME: &'static str = "CanonicalPaths";

    fn compute(cx: &BuildCx<'_>, _: Self::Key) -> Result<Self::Value> {
        closed_flat(cx)
    }
}

pub(super) fn shared_closed_flat(cx: &BuildCx<'_>) -> Result<Arc<BTreeMap<FlatLink, u128>>> {
    cx.get::<CanonicalPaths>(super::constraints::Whole)
}

struct OrientedBuildPaths<'a, 'b> {
    cx: &'a BuildCx<'b>,
    paths: HashMap<TermKey, PathsOf>,
}

impl PathInputs for OrientedBuildPaths<'_, '_> {
    fn wires(&self) -> &dyn WireSource {
        self.cx
    }
    fn child_paths(&self, term: TermKey) -> Result<Held<'_, PathsOf>> {
        Ok(Held::Borrowed(&self.paths[&term]))
    }
    fn own_bits(&self, term: TermKey) -> Result<Vec<(u32, u64, u32)>> {
        self.cx.own_bits(term)
    }
    fn lanes(
        &self,
        owner: TermKey,
        cell: LocalCell,
        cable: bool,
        visit: &mut dyn FnMut(LocalPin, LocalPin),
    ) -> Result<()> {
        self.cx.lanes(owner, cell, cable, visit)
    }
    fn cable_type(&self, term: TermKey) -> Result<Option<Arc<CableTypeRow>>> {
        self.cx.cable_type(term)
    }
}

/// [`closed_links`] by `(canonical FlatLink, a_lt_b)` where `a_lt_b` is `Some(true)` when `link.a`
/// precedes `link.b` in natural path order at the LCA closing term (`O(depth)`, zero placement
/// listing), or `None` for direct 1-cable links whose direction is fixed by the cable's `ends[0]`.
pub fn closed_flat_oriented(cx: &BuildCx<'_>) -> Result<BTreeMap<(FlatLink, Option<bool>), u128>> {
    let table = PathTable::new_oriented();
    let below = cx.get::<super::reach::BelowDevice>(super::constraints::Whole)?;
    let counts = placements(cx);
    let mut order: Vec<TermKey> = cx.ids().keys().collect();
    order.sort_by_key(|term| cx.ids().block(*term).height);
    let mut provider = OrientedBuildPaths {
        cx,
        paths: HashMap::with_capacity(order.len()),
    };
    let mut out: BTreeMap<(FlatLink, Option<bool>), u128> = BTreeMap::new();
    for term in order {
        let paths = PathFold {
            source: &provider,
            table: &table,
            below: below[term.0 as usize],
        }
        .compute(term)?;
        let w = counts[term.0 as usize];
        if w > 0 {
            for &(id, a_lt_b, n) in &paths.closed_oriented {
                let key = flat_of(&table, &table.link_sig(id)).canonical_oriented(a_lt_b);
                *out.entry(key).or_default() += u128::from(n) * w;
            }
        }
        provider.paths.insert(term, paths);
    }
    Ok(out)
}

/// The terms in which each closed path closes (RT-ARCH-1020): a path closes in the lowest term
/// that holds both its ends, so two ends lie in one placement of a scope cell exactly when the
/// path closes in the cell's term or below it. By canonical flat link; per term, never per
/// placement.
pub fn closing_terms(cx: &BuildCx<'_>) -> Result<BTreeMap<FlatLink, Vec<TermKey>>> {
    let table = cx.get::<PathSigs>(super::constraints::Whole)?;
    let mut out: BTreeMap<FlatLink, Vec<TermKey>> = BTreeMap::new();
    for term in cx.ids().keys() {
        let paths = cx.get::<Paths>(term)?;
        for (link, _) in &paths.closed {
            let flat = flat_of(&table, &table.link_sig(*link)).canonical();
            let terms = out.entry(flat).or_default();
            if !terms.contains(&term) {
                terms.push(term);
            }
        }
    }
    Ok(out)
}

/// The error of the flat build for the first dangling passive path (RT-ARCH-1020): "dangling
/// passive cable path at {terminal}; connect the mapped panel face". Each term that has a dangling
/// path names the net where it stops (`PathStats::first_dangling`); the panel face on that net, at
/// the first placement of the term in natural path order (`fabric_model::path_order`, one
/// placement per context of the term), is the terminal the words name, as `compose_paths` words
/// it. The path whose start (the cable end at the device) comes first in natural path order is
/// reported, the order in which the flat build visits the starts; the start is found by the lane
/// path from the other face of the panel crossing back to the device. `None`: no path dangles.
pub fn first_dangling_error(cx: &BuildCx<'_>) -> Result<Option<anyhow::Error>> {
    use super::placement_runs::{contexts_of, natural_first_chain};
    use super::wiring::{
        lane_path, render_terminal, resolve_net_in, terms_along, Pinned, Step, WireSource,
    };
    use fabric_model::path_order::compare_paths;
    use fabric_verilog::specification::ComponentKind;
    let root = cx.ids().root();
    let mut best: Option<(String, anyhow::Error)> = None;
    for term in cx.ids().keys() {
        let paths = cx.get::<Paths>(term)?;
        let Some((class, offset)) = paths.stats.first_dangling else {
            continue;
        };
        for context in contexts_of(cx, term) {
            let base: Vec<super::LocalCell> = natural_first_chain(cx, &context)
                .iter()
                .map(|(_, c)| *c)
                .collect();
            for (below, pin) in resolve_net_in(cx, term, super::internal::LocalNet(class), offset)?
            {
                let terms = terms_along(cx, term, &below);
                let part = *terms.last().expect("a part");
                if cx.kind(part)? != Some(ComponentKind::Panel) {
                    continue;
                }
                let mut chain = base.clone();
                chain.extend(below.iter().copied());
                let at = Pinned { chain, pin };
                // The path stops at the face of the panel that no cable continues from: the face
                // across the crossing from the one the path reached.
                let across = cx.panel_across(part, at.pin)?;
                let named = match across {
                    Some(across) => Pinned {
                        chain: at.chain.clone(),
                        pin: across,
                    },
                    None => at.clone(),
                };
                // An inherited net can identify the open face itself. Trace from
                // the cabled face to order this fault by its physical start.
                let (named, lane) = match lane_path(cx, &at)? {
                    Some(lane) => (named, Some(lane)),
                    None if across.is_some() => match lane_path(cx, &named)? {
                        Some(lane) => (at, Some(lane)),
                        None => (named, None),
                    },
                    None => (named, None),
                };
                let error = anyhow::anyhow!(
                    "dangling passive cable path at {}; connect the mapped panel face",
                    render_terminal(cx, root, &named)?
                );
                // The start of the path: the cable end at the device, found by the lane path from
                // the face the path reached back to the device.
                let key = match lane {
                    Some(path) => match path.steps.iter().rev().find_map(|step| match step {
                        Step::Segment { cable, to, .. } => Some(Pinned {
                            chain: cable.clone(),
                            pin: *to,
                        }),
                        Step::Crossing { .. } => None,
                    }) {
                        Some(end) => render_terminal(cx, root, &end)?,
                        None => render_terminal(cx, root, &named)?,
                    },
                    None => render_terminal(cx, root, &named)?,
                };
                if best
                    .as_ref()
                    .is_none_or(|(k, _)| compare_paths(&key, k).is_lt())
                {
                    best = Some((key, error));
                }
            }
        }
    }
    Ok(best.map(|(_, error)| error))
}

#[cfg(test)]
mod lca_tests {
    use super::{period_lcm, PathTable};
    use crate::build::{routes::ModelSource, LocalCell};
    use fabric_model::normalized::{Cell, Model, RowKey, Table, Term, TermKey};
    use serde_json::json;
    use std::cmp::Ordering;
    use std::collections::BTreeMap;

    fn model_fixture() -> Model {
        let mut model = Model {
            terms: BTreeMap::new(),
            placements: Vec::new(),
            placement_counts: BTreeMap::new(),
            variant_contexts: BTreeMap::new(),
            contexts: Default::default(),
            context_overrides: Vec::new(),
            rows: BTreeMap::new(),
            cells: BTreeMap::new(),
            placement_overrides: Vec::new(),
            root: TermKey(0),
            root_facts: BTreeMap::new(),
            present: Default::default(),
            orders: BTreeMap::new(),
            components_indexed: false,
            ranks: BTreeMap::new(),
        };
        for (id, label) in [(0, "rack"), (1, "socket"), (2, "leaf")] {
            model.terms.insert(
                TermKey(id),
                Term {
                    label: label.into(),
                    variant_of: None,
                    reason: None,
                },
            );
            model.placement_counts.insert(TermKey(id), 1);
            model.cells.insert(TermKey(id), Vec::new());
        }
        model.cells.insert(
            TermKey(0),
            vec![
                Cell {
                    name: "ports[2]".into(),
                    child: TermKey(1),
                    specification: None,
                    original_module: "socket".into(),
                    source: String::new(),
                },
                Cell {
                    name: "ports[10]".into(),
                    child: TermKey(1),
                    specification: None,
                    original_module: "socket".into(),
                    source: String::new(),
                },
            ],
        );
        model.cells.insert(
            TermKey(1),
            vec![Cell {
                name: "leaf".into(),
                child: TermKey(2),
                specification: None,
                original_module: "leaf".into(),
                source: String::new(),
            }],
        );
        for (term, pin, tid) in [(TermKey(1), 0, "p0"), (TermKey(2), 0, "p0")] {
            model.rows.insert(
                RowKey {
                    term,
                    table: Table::Faces,
                    key: tid.to_owned(),
                },
                json!({"pin": pin, "fabric_port": false}),
            );
        }
        model
    }

    #[test]
    fn pairs_handles_zero_and_max_length() {
        let table = PathTable::new();
        let ha = table.half((TermKey(0), 0), &[]);
        let hb = table.half((TermKey(0), 1), &[]);
        let pa = table.pat(&[ha]);
        let pb = table.pat(&[hb]);
        let mut hits = 0;
        assert!(table.pairs(pa, pb, 0, &mut hits).is_empty());
        assert_eq!(
            &*table.pairs(pa, pb, u64::MAX, &mut hits),
            &[(table.link(ha, &[], hb), u64::MAX)]
        );
    }

    #[test]
    fn pairs_empty_patterns_with_zero_length() {
        let table = PathTable::new();
        let empty = table.pat(&[]);
        let mut hits = 0;
        assert!(table.pairs(empty, empty, 0, &mut hits).is_empty());
    }

    #[test]
    fn period_lcm_handles_zero_exact_coprime_and_overflow() {
        assert_eq!(period_lcm(0, 0), 0);
        assert_eq!(period_lcm(0, 9), 0);
        assert_eq!(period_lcm(12, 18), 36);
        assert_eq!(period_lcm(7, 11), 77);
        assert_eq!(period_lcm(u64::MAX, 2), u64::MAX);
        assert_eq!(period_lcm(u64::MAX, u64::MAX - 1), u64::MAX);
        assert_eq!(period_lcm(period_lcm(4, 6), 5), 60);
    }

    #[test]
    fn pairs_match_bitwise_oracle_across_multi_period_ranges() {
        let table = PathTable::new();
        let halves: Vec<_> = (0..5)
            .map(|pin| table.half((TermKey(0), pin), &[]))
            .collect();
        let a = [halves[0], halves[1], halves[0], halves[2]];
        let b = [
            halves[3], halves[1], halves[4], halves[0], halves[2], halves[3],
        ];
        let pa = table.pat(&a);
        let pb = table.pat(&b);
        for len in [0, 1, 11, 12, 13, 53] {
            let mut hits = 0;
            let got = table.pairs(pa, pb, len, &mut hits);
            let mut counts = BTreeMap::<(u32, u32), u64>::new();
            for i in 0..len {
                *counts
                    .entry((
                        a[(i % a.len() as u64) as usize],
                        b[(i % b.len() as u64) as usize],
                    ))
                    .or_default() += 1;
            }
            let mut expected: Vec<_> = counts
                .into_iter()
                .map(|((x, y), count)| (table.link(x, &[], y), count))
                .collect();
            expected.sort_unstable();
            assert_eq!(&*got, expected.as_slice(), "length {len}");
        }
    }

    #[test]
    fn pairs_oriented_handles_zero_and_max_length() {
        let model = model_fixture();
        let source = ModelSource::new(&model, &model);
        let table = PathTable::new_oriented();
        let ha = table.half((TermKey(0), 0), &[]);
        let hb = table.half((TermKey(0), 1), &[]);
        let origin_a = table.origin(TermKey(0), Some(LocalCell(0)), None, 0);
        let origin_b = table.origin(TermKey(0), Some(LocalCell(1)), None, 0);
        let pa = table.pat(&[ha]);
        let pb = table.pat(&[hb]);
        let oa = table.pat(&[origin_a]);
        let ob = table.pat(&[origin_b]);
        let mut hits = 0;
        assert!(table
            .pairs_oriented(&source, pa, oa, pb, ob, 0, &mut hits)
            .unwrap()
            .is_empty());
        assert_eq!(
            &*table
                .pairs_oriented(&source, pa, oa, pb, ob, u64::MAX, &mut hits)
                .unwrap(),
            &[(table.link(ha, &[], hb), true, u64::MAX)]
        );
    }

    #[test]
    fn compare_origins_lca_natural_ports_and_partial_prefix_descent() {
        let model = model_fixture();
        let source = ModelSource::new(&model, &model);
        let table = PathTable::new_oriented();

        // Both at same deep cell chain: ports[2]/leaf/p0 < ports[10]/leaf/p0 (natural order).
        let deep_sub = table.origin(TermKey(1), Some(LocalCell(0)), None, 0);
        let deep_p2 = table.origin(TermKey(0), Some(LocalCell(0)), Some(deep_sub), 0);
        let deep_p10 = table.origin(TermKey(0), Some(LocalCell(1)), Some(deep_sub), 0);
        assert_eq!(
            table
                .compare_origins_lca(&source, deep_p2, deep_p10)
                .unwrap(),
            Ordering::Less
        );
        assert_eq!(
            table
                .compare_origins_lca(&source, deep_p10, deep_p2)
                .unwrap(),
            Ordering::Greater
        );

        // Partial prefix descent: (Some(next), None) vs (None, Some(next)).
        // `shallow_p2` ends at socket's terminal `p0` (`ports[2]/p0`), while `deep_p2`
        // descends into `leaf` (`ports[2]/leaf/p0`); `"leaf" < "p0"`!
        let shallow_p2 = table.origin(TermKey(0), Some(LocalCell(0)), None, 0);
        assert_eq!(
            table
                .compare_origins_lca(&source, deep_p2, shallow_p2)
                .unwrap(),
            Ordering::Less
        );
        assert_eq!(
            table
                .compare_origins_lca(&source, shallow_p2, deep_p2)
                .unwrap(),
            Ordering::Greater
        );
        // `ports[2]/leaf/p0` vs `ports[10]/p0` still compares `ports[2] < ports[10]`.
        let shallow_p10 = table.origin(TermKey(0), Some(LocalCell(1)), None, 0);
        assert_eq!(
            table
                .compare_origins_lca(&source, deep_p2, shallow_p10)
                .unwrap(),
            Ordering::Less
        );
    }
}
