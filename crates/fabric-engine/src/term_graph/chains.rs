//! `tg_chain`: the closed links of a design, stated at the term each closes in (RT-ARCH-1008).
//!
//! A cable lane joins two ends; a patch panel continues a lane from one of its pins to another
//! (`PassiveMaps`); a link is a chain of lanes and panel continuations between two device
//! terminals. The derivation is bottom-up over the terms, one pass, each term once, and it works
//! on FAMILIES of pieces, never on a piece per cable or per placement:
//!
//! - a family is a template piece over a box with one axis per level of repeated structure
//!   (`dim`): two ends (a cell path and a pin, each component and the pin an affine column of the
//!   box position, or a `^port` bit) and the hops it runs through (cable cells and panel lanes).
//!   Own cable runs are families; the open families of each cell run of a child are re-rooted
//!   under the cell run (one more path component, the cell run is one more axis);
//! - an end that left a child through a port bit is resolved by the exit runs of the term (a
//!   join on `(cell, bit)`);
//! - two families that end at the two pins of one panel lane are joined (a join on the path and
//!   the pin, the panel table entering as a split of the pin column), until nothing joins;
//! - a family whose two ends are device terminals is closed: it is rows of this term. Every
//!   other family stays open and is handed to the parent.
//!
//! The lanes of a link are the cable cells it crosses (a unit: cables that share a cell fail
//! together). Keys are unique over the design. Every step works on the runs of the solutions
//! (`fabric_model::affine`), so a line, a ring or an array of identical cells is a row, not a row
//! per cell.
mod bundle;
pub(crate) use bundle::ClaimBitmap;
mod coalesce;
mod exit_map;
mod fixed_closed;
pub(super) mod native_families;
pub use native_families::NativeClosedFamily;
mod open_routes;
use open_routes::{CachedPanelSource, OrderedRoutes, PanelSource, ResolvedRow, RouteRef};
mod panel_components;
mod panel_join;
mod panel_match;
mod panel_pair;
mod panel_pins;
mod panel_projection;
mod projection;
mod siblings;
mod single_donor;
mod single_donor_match;
mod unit_adjacency;
mod unit_assign;
mod unit_contacts;
use panel_join::*;
pub(super) use unit_assign::UnitEntry;
use unit_assign::*;

#[cfg(test)]
use super::chain_rows::ChainRowBuilder;
use super::chain_rows::ChainValues;
use super::derive::terms_bottom_up;
use super::runs::{edge_runs, Edge, EdgePacker, EdgeRun, End, Link, NAME_COLS};
use super::{TermGraphs, Val};
use anyhow::{anyhow, bail, Context, Result};
use fabric_model::affine::{
    compress_table, enumerated_values, join_runs_n, normalise_segs, split_by_table_n,
    subtract_strided, try_for_each_first_unique_group_join_n, try_for_each_join_n,
    try_for_each_join_n_with_singletons, try_for_each_prepared_join_n_with_singletons, AffN,
    AffineError, FamilyN, IntersectionN, MatchD, PreparedJoinKey, Seg, StridedBox,
};
use fabric_model::normalized::{Model, RowKey, Table, TermKey};
use native_families::OrderedProjection;
use panel_pair::PanelPair;
use panel_projection::{PanelProjection, SlotRoute};
use rayon::prelude::*;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

/// What the join reads of a design: the cells of a term and the continuation of a panel's pins.
pub trait ChainSource {
    fn root(&self) -> TermKey;
    /// The terms in post-order: a term after every term its cells place.
    fn terms_bottom_up(&self) -> Vec<TermKey>;
    /// The child term of each cell of `term`, by cell index.
    fn cells(&self, term: TermKey) -> Vec<TermKey>;
    /// Both directions of the pin continuations of a panel term (`front -> back`, `back ->
    /// front`); `None` for a term that is not a panel.
    fn across(&self, term: TermKey) -> Option<Vec<(u32, u32)>>;
    /// The pins a lane of a plain cable type is entered and left at, by lane index
    /// (`(pin_in, pin_out)`); `None` for a type that states none (a harness, or no row).
    fn cable_pins(&self, cable_type: TermKey) -> Option<Vec<(u32, u32)>>;
}

impl ChainSource for Model {
    fn root(&self) -> TermKey {
        self.root
    }
    fn terms_bottom_up(&self) -> Vec<TermKey> {
        terms_bottom_up(self)
    }
    fn cells(&self, term: TermKey) -> Vec<TermKey> {
        self.cells_of(term).iter().map(|c| c.child).collect()
    }
    fn across(&self, term: TermKey) -> Option<Vec<(u32, u32)>> {
        let map = passive_across(self, term)?;
        Some(map.into_iter().collect())
    }
    fn cable_pins(&self, cable_type: TermKey) -> Option<Vec<(u32, u32)>> {
        let (_, row) = self.rows_of(cable_type, Table::CableTypes).next()?;
        let row: crate::build::routes::CableTypeRow = serde_json::from_value(row.clone()).ok()?;
        if let Some(h) = &row.harness {
            // A harness: lane `k` is leg `k` of the type, from a lane of the common face (end 0) to
            // a lane of its branch face (end `1 + branch`).
            return h
                .legs
                .iter()
                .map(|leg| {
                    let b = h.branches.iter().position(|br| br.id == leg.to_terminal)?;
                    Some((
                        *row.ends.first()?.pins.get(leg.from_pair)?,
                        *row.ends.get(1 + b)?.pins.get(leg.to_pair)?,
                    ))
                })
                .collect();
        }
        if row.ends.len() != 2 {
            return None;
        }
        let (a, b) = (&row.ends[0].pins, &row.ends[1].pins);
        row.lane_map
            .iter()
            .enumerate()
            .map(|(k, to)| Some((*a.get(k)?, *b.get(*to)?)))
            .collect()
    }
}

/// How often each path that is not yet general ran, per process: read by the laws to say which
/// designs reach it when stage timing is enabled.
mod paths {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicU64, Ordering};
    pub static STRIDED_WHOLE: AtomicU64 = AtomicU64::new(0);
    pub static STRIDED_PARTIAL: AtomicU64 = AtomicU64::new(0);
    pub static DIAGONAL: AtomicU64 = AtomicU64::new(0);
    pub static UNITS_ALIGNED: AtomicU64 = AtomicU64::new(0);
    pub static UNIT_PIECES: AtomicU64 = AtomicU64::new(0);
    pub static UNIT_NONBIJECTIVE: AtomicU64 = AtomicU64::new(0);
    pub static UNITS_BY_CARRIER: AtomicU64 = AtomicU64::new(0);
    pub static MAX_AXES: AtomicU64 = AtomicU64::new(0);
    pub static CLOSED_BEFORE_SPLIT: AtomicU64 = AtomicU64::new(0);
    pub static CLOSED_AFTER_SPLIT: AtomicU64 = AtomicU64::new(0);
    pub static PANEL_PIN_SPLITS_REUSED: AtomicU64 = AtomicU64::new(0);
    pub static PANEL_KEYS_BUILT: AtomicU64 = AtomicU64::new(0);
    pub static PANEL_KEYS_REUSED: AtomicU64 = AtomicU64::new(0);
    pub static PANEL_LEAF_BATCHES: AtomicU64 = AtomicU64::new(0);
    pub fn add(c: &AtomicU64, n: usize) {
        c.fetch_add(n as u64, Ordering::Relaxed);
    }
    thread_local! {
        /// The splits that walked axis values (`enumerated_values()` moved), by call.
        pub static WALKED: RefCell<BTreeMap<&'static str, u64>> = const { RefCell::new(BTreeMap::new()) };
        #[cfg(test)]
        pub static PANEL_PIN_SPLITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        #[cfg(test)]
        pub static PANEL_INTERVAL_ENDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        #[cfg(test)]
        pub static PANEL_MATERIALIZED_POINT_KEYS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        #[cfg(test)]
        pub static PANEL_DIRECT_CLOSED_POINTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        #[cfg(test)]
        pub static CLOSED_PANEL_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        #[cfg(test)]
        pub static REPARAMETRIZATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        #[cfg(test)]
        pub static UNIT_MATCH_PROJECTIONS: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
        #[cfg(test)]
        pub static UNIT_JOIN_FAMILIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        #[cfg(test)]
        pub static UNIT_JOIN_PEAK_FAMILIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        #[cfg(all(test, feature = "verilog"))]
        pub static CLOSED_FAMILY_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        #[cfg(all(test, feature = "verilog"))]
        pub static CLOSED_FAMILY_LIST_PROJECTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }
    pub fn hit(c: &AtomicU64) {
        c.fetch_add(1, Ordering::Relaxed);
    }
    pub fn axes(n: usize) {
        MAX_AXES.fetch_max(n as u64, Ordering::Relaxed);
    }
    pub fn walked(what: &'static str, by: u64) {
        WALKED.with(|w| *w.borrow_mut().entry(what).or_default() += by);
    }
    pub fn report() {
        let g = |c: &AtomicU64| c.load(Ordering::Relaxed);
        let walked = WALKED.with(|w| format!("{:?}", w.borrow()));
        let (prior_sorted, sorted) = fabric_model::affine::interval_scoring_rows();
        let (solution_hits, solution_lookups) = fabric_model::affine::prepared_solution_reuse();
        let (shifted_hits, shifted_lookups) = fabric_model::affine::shifted_solution_reuse();
        let equation_shapes = fabric_model::affine::prepared_equation_shapes();
        eprintln!(
            "A3_PATHS strided_whole={} strided_partial={} diagonal_refused={} \
             units_aligned={} unit_matches_in_pieces={} unit_matches_nonbijective={} \
             families_with_carrier_units={} max_axes={} closed_families_before_split={} \
             closed_families_after_split={} panel_pin_splits_reused={} panel_keys_built={} panel_keys_reused={} panel_leaf_batches={} \
             interval_score_rows={sorted} formerly={prior_sorted} prepared_solutions={solution_hits}/{solution_lookups} translated_solutions={shifted_hits}/{shifted_lookups} equation_shapes={equation_shapes} enumerated_values={} residue_classes={} \
             walked_by_call={}",
            g(&STRIDED_WHOLE),
            g(&STRIDED_PARTIAL),
            g(&DIAGONAL),
            g(&UNITS_ALIGNED),
            g(&UNIT_PIECES),
            g(&UNIT_NONBIJECTIVE),
            g(&UNITS_BY_CARRIER),
            g(&MAX_AXES),
            g(&CLOSED_BEFORE_SPLIT),
            g(&CLOSED_AFTER_SPLIT),
            g(&PANEL_PIN_SPLITS_REUSED),
            g(&PANEL_KEYS_BUILT),
            g(&PANEL_KEYS_REUSED),
            g(&PANEL_LEAF_BATCHES),
            super::enumerated_values(),
            fabric_model::affine::residue_classes(),
            walked
        );
    }
}

fn af<T>(r: std::result::Result<T, AffineError>) -> Result<T> {
    r.map_err(|e| anyhow!("{e}"))
}

/// A constant over a box of `d` axes.
fn konst(v: i64, d: usize) -> AffN {
    AffN {
        base: v,
        coef: vec![0; d],
    }
}

fn narrow(x: i128) -> Result<i64> {
    i64::try_from(x).map_err(|_| anyhow!("affine overflow"))
}

/// `f(ax[0](u), ax[1](u), ...)` as an affine function of the new parameters `u`, where `ax[x]` is
/// the index on axis `x` as an affine function of `u`.
fn comp(f: &AffN, ax: &[AffN]) -> Result<AffN> {
    let p = ax.first().map_or(0, |a| a.coef.len());
    let mut base = f.base as i128;
    let mut c = vec![0i128; p];
    for (x, a) in ax.iter().enumerate() {
        let fc = f.coef.get(x).copied().unwrap_or(0) as i128;
        base += fc * a.base as i128;
        for (y, cy) in c.iter_mut().enumerate() {
            *cy += fc * a.coef[y] as i128;
        }
    }
    Ok(AffN {
        base: narrow(base)?,
        coef: c.into_iter().map(narrow).collect::<Result<_>>()?,
    })
}

/// The column moved to the sub-box starting at `lo`.
fn rebase(a: &AffN, lo: &[u64]) -> Result<AffN> {
    Ok(AffN {
        base: af(a.at(lo))?,
        coef: a.coef.clone(),
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A device terminal.
    Dev,
    /// A pin of a panel (the leaf term) whose lanes continue.
    Panel(TermKey),
    /// A `^port` bit, resolved by the parent.
    Port,
}

#[derive(Debug, Clone)]
struct FEnd {
    kind: Kind,
    /// The part type of the leaf the end names (set when tagged).
    leaf: TermKey,
    /// The text of a `^port` end.
    port: String,
    /// The cell of the child a port bit left through (set when re-rooted).
    cell: Option<AffN>,
    comps: Vec<AffN>,
    /// The pin, or the port bit.
    pin: AffN,
}

impl FEnd {
    fn map(&self, f: &dyn Fn(&AffN) -> Result<AffN>) -> Result<FEnd> {
        Ok(FEnd {
            kind: self.kind,
            leaf: self.leaf,
            port: self.port.clone(),
            cell: self.cell.as_ref().map(f).transpose()?,
            comps: self.comps.iter().map(f).collect::<Result<_>>()?,
            pin: f(&self.pin)?,
        })
    }
}

/// A template piece over the box `dim`.
#[derive(Debug, Clone)]
struct Fam {
    dim: Vec<u64>,
    e: [FEnd; 2],
    hops: Vec<Hop>,
}

impl Fam {
    fn map(&self, f: &dyn Fn(&AffN) -> Result<AffN>) -> Result<Fam> {
        Ok(Fam {
            dim: self.dim.clone(),
            e: [self.e[0].map(f)?, self.e[1].map(f)?],
            hops: self.hops.iter().map(|h| h.map(f)).collect::<Result<_>>()?,
        })
    }

    /// The sub-box starting at `lo` with sizes `size`.
    fn sub(&self, lo: &[u64], size: &[u64]) -> Result<Fam> {
        let mut f = self.map(&|a| rebase(a, lo))?;
        f.dim = size.to_vec();
        Ok(f)
    }

    /// The strided sub-box `origin + stride * t`, `t < count`, per axis.
    fn sub_strided(&self, s: &StridedBox) -> Result<Fam> {
        let mut f = self.map(&|a| {
            Ok(AffN {
                base: af(a.at(&s.origin))?,
                coef: a
                    .coef
                    .iter()
                    .zip(&s.stride)
                    .map(|(c, st)| narrow(*c as i128 * *st as i128))
                    .collect::<Result<_>>()?,
            })
        })?;
        f.dim = s.count.clone();
        Ok(f)
    }

    /// The pin first, then the path: the key of an end.
    fn key(&self, s: usize) -> Vec<AffN> {
        let e = &self.e[s];
        let mut k = vec![e.pin.clone()];
        k.extend(e.comps.iter().cloned());
        k
    }

    fn family(&self, cols: Vec<AffN>) -> FamilyN {
        FamilyN::new(self.dim.clone(), cols)
    }

    /// The family re-rooted under `k` cells starting at cell `lo`: one more path component, and
    /// the cell run is one more axis of the box.
    fn lift(mut self, lo: i64, k: u64) -> Self {
        let d = self.dim.len();
        let cell = if k == 1 {
            konst(lo, d)
        } else {
            self.dim.push(k);
            for end in &mut self.e {
                for column in end
                    .comps
                    .iter_mut()
                    .chain(&mut end.cell)
                    .chain(std::iter::once(&mut end.pin))
                {
                    column.coef.push(0);
                }
            }
            for hop in &mut self.hops {
                for column in hop
                    .cell_path
                    .iter_mut()
                    .chain(&mut hop.pin_in)
                    .chain(&mut hop.pin_out)
                {
                    column.coef.push(0);
                }
            }
            let mut c = vec![0; d + 1];
            c[d] = 1;
            AffN { base: lo, coef: c }
        };
        for e in &mut self.e {
            if e.kind == Kind::Port {
                e.cell = Some(cell.clone());
            } else {
                e.comps.insert(0, cell.clone());
            }
        }
        for h in &mut self.hops {
            h.cell_path.insert(0, cell.clone());
        }
        paths::axes(self.dim.len());
        self
    }
}

/// What a derivation holds across terms.
struct Cx<'a> {
    src: &'a dyn ChainSource,
    cells: HashMap<TermKey, Rc<Vec<Seg>>>,
    across: HashMap<TermKey, Option<Arc<Vec<Seg>>>>,
    /// Per cable type, the table `lane -> pin_in` and `lane -> pin_out` as runs.
    pins: HashMap<TermKey, Option<Rc<(Vec<Seg>, Vec<Seg>)>>>,
}

/// [`split_by_table_n`], noting when it walked axis values.
fn split(
    what: &'static str,
    key: &FamilyN,
    table: &[Seg],
) -> Result<(Vec<FamilyN>, Vec<fabric_model::affine::HoleN>)> {
    #[cfg(test)]
    if what == "panel join pin" {
        paths::PANEL_PIN_SPLITS.with(|n| n.set(n.get() + 1));
    }
    let before = enumerated_values();
    let out = af(split_by_table_n(key, 0, table))?;
    let by = enumerated_values() - before;
    if by > 0 {
        paths::walked(what, by);
    }
    Ok(out)
}

impl Cx<'_> {
    /// `cell index -> child term` as runs of equal children (step 0).
    fn cell_segs(&mut self, term: TermKey) -> Rc<Vec<Seg>> {
        let src = self.src;
        self.cells
            .entry(term)
            .or_insert_with(|| {
                let mut segs: Vec<Seg> = Vec::new();
                for (c, child) in src.cells(term).iter().enumerate() {
                    let child = i64::from(child.0);
                    match segs.last_mut() {
                        Some(s) if s.base == child && s.end() == c as i128 => s.n += 1,
                        _ => segs.push(Seg {
                            lo: c as i64,
                            n: 1,
                            base: child,
                            step: 0,
                        }),
                    }
                }
                Rc::new(segs)
            })
            .clone()
    }

    /// `pin -> the pin its panel lane continues at`, for a panel term.
    fn across(&mut self, term: TermKey) -> Result<Option<Arc<Vec<Seg>>>> {
        if let Some(done) = self.across.get(&term) {
            return Ok(done.clone());
        }
        let made = match self.src.across(term) {
            None => None,
            Some(mut pairs) => {
                pairs.sort_unstable();
                Some(Arc::new(af(normalise_segs(
                    pairs
                        .into_iter()
                        .map(|(x, y)| Seg {
                            lo: i64::from(x),
                            n: 1,
                            base: i64::from(y),
                            step: 0,
                        })
                        .collect(),
                ))?))
            }
        };
        self.across.insert(term, made.clone());
        Ok(made)
    }

    /// Split a family of one cable hop where the cable cells change part type, and set the type
    /// and the pins the lane (`lane`, an affine column of the box) is entered and left at.
    fn tag_cable(&mut self, term: TermKey, fam: Fam, lane: AffN) -> Result<Vec<Fam>> {
        let segs = self.cell_segs(term);
        let key = fam.family(vec![fam.hops[0].cell_path[0].clone()]);
        let (pieces, holes) = split("cable cell type", &key, &segs)?;
        if !holes.is_empty() {
            bail!("a cable lane names no cell of term {}", term.0);
        }
        let mut out = Vec::new();
        let mut typed: Vec<(Vec<u64>, Vec<u64>, i64)> = Vec::new();
        for p in pieces {
            typed.extend(constant_boxes(&p.origin, &p.dim, &p.cols[0]));
        }
        for (origin, dim, value) in typed {
            let mut f = fam.sub(&origin, &dim)?;
            let ty = TermKey(value as u32);
            f.hops[0].ty = ty;
            let lane = rebase(&lane, &origin)?;
            let tables = match self.pins.get(&ty) {
                Some(done) => done.clone(),
                None => {
                    let made = self.src.cable_pins(ty).map(|pairs| {
                        let a: Vec<i64> = pairs.iter().map(|p| i64::from(p.0)).collect();
                        let b: Vec<i64> = pairs.iter().map(|p| i64::from(p.1)).collect();
                        Rc::new((compress_table(&a), compress_table(&b)))
                    });
                    self.pins.insert(ty, made.clone());
                    made
                }
            };
            let Some(tables) = tables else {
                out.push(f);
                continue;
            };
            let key = f.family(vec![lane.clone()]);
            let (ins, holes) = split("cable lane pin in", &key, &tables.0)?;
            if !holes.is_empty() {
                bail!("a cable lane is outside the lanes of its type");
            }
            for q in ins {
                let mut g = f.sub(&q.origin, &q.dim)?;
                g.hops[0].pin_in = Some(q.cols[0].clone());
                let lane = rebase(&lane, &q.origin)?;
                let key = g.family(vec![lane]);
                let (outs, _) = split("cable lane pin out", &key, &tables.1)?;
                for r in outs {
                    let mut h = g.sub(&r.origin, &r.dim)?;
                    h.hops[0].pin_out = Some(r.cols[0].clone());
                    out.push(h);
                }
            }
        }
        Ok(out)
    }

    /// Split the family where a cell of the path of hop `hop` (at any level below `term`) is a
    /// cell of a different part: the cells of one term are listed by name, so a component that
    /// steps along an axis can step across cells of different parts, and what the rest of the
    /// path means differs with the part. After the split the part of every cell a hop crosses
    /// is one over the box of a family.
    fn split_hop_levels(&mut self, term: TermKey, fam: Fam, hop: usize) -> Result<Vec<Fam>> {
        if point_family(&fam) {
            self.fixed_path_leaf(term, &fam.hops[hop].cell_path, "hop path component")?;
            return Ok(vec![fam]);
        }
        let depth = fam.hops[hop].cell_path.len();
        let mut states: Vec<(Fam, TermKey)> = vec![(fam, term)];
        for t in 0..depth {
            let mut next = Vec::new();
            for (f, cur) in states {
                let segs = self.cell_segs(cur);
                let key = f.family(vec![f.hops[hop].cell_path[t].clone()]);
                let (pieces, holes) = split("hop path component", &key, &segs)?;
                if !holes.is_empty() {
                    bail!("a hop path component names no cell of term {}", cur.0);
                }
                for p in pieces {
                    for (origin, dim, value) in constant_boxes(&p.origin, &p.dim, &p.cols[0]) {
                        next.push((f.sub(&origin, &dim)?, TermKey(value as u32)));
                    }
                }
            }
            states = next;
        }
        Ok(states.into_iter().map(|(f, _)| f).collect())
    }

    /// A whole box names one child part if its exact extrema lie in one
    /// constant child run. Other boxes use the ordinary ordered path split.
    fn whole_child(
        &mut self,
        term: TermKey,
        base: i64,
        coefficients: &[i64],
        dim: &[u64],
    ) -> Option<TermKey> {
        let (low, high) = fabric_model::affine::affine_bounds(base, coefficients, dim)
            .ok()
            .flatten()?;
        self.child_in_interval(term, low, high)
    }

    fn child_in_interval(&mut self, term: TermKey, low: i64, high: i64) -> Option<TermKey> {
        let cells = self.cell_segs(term);
        let index = cells.partition_point(|segment| segment.end() <= i128::from(low));
        let segment = cells.get(index)?;
        (segment.step == 0 && segment.lo <= low && i128::from(high) < segment.end())
            .then_some(TermKey(segment.base as u32))
    }

    fn packed_hops_are_uniform(
        &mut self,
        term: TermKey,
        route: fixed_closed::FixedRoute<'_>,
    ) -> bool {
        route.hops().all(|hop| {
            let mut current = term;
            for column in 0..hop.cells.len() {
                let (base, coefficients) = hop.column(column);
                let Some(child) = self.whole_child(current, base, coefficients, route.dim()) else {
                    return false;
                };
                current = child;
            }
            true
        })
    }

    fn point_block_hops_are_uniform(
        &mut self,
        term: TermKey,
        route: fixed_closed::FixedRoute<'_>,
    ) -> bool {
        route.hops().all(|hop| {
            let mut current = term;
            for column in 0..hop.cells.len() {
                let Some((low, high)) = hop.cells.point_block_bounds(column) else {
                    return false;
                };
                let Some(child) = self.child_in_interval(current, low, high) else {
                    return false;
                };
                current = child;
            }
            true
        })
    }

    fn fixed_path_leaf(
        &mut self,
        mut term: TermKey,
        path: &[AffN],
        description: &str,
    ) -> Result<TermKey> {
        for column in path {
            let segments = self.cell_segs(term);
            let next = table_value(column.base, &segments)?
                .with_context(|| format!("a {description} names no cell of term {}", term.0))?;
            term = TermKey(next as u32);
        }
        Ok(term)
    }

    /// Tag end `s` (a pin below `term`) of the family with the leaf it names, splitting the family
    /// where the leaf, or the pin's role at it, changes.
    fn tag(&mut self, term: TermKey, mut fam: Fam, s: usize) -> Result<Vec<Fam>> {
        if fam.e[s].kind == Kind::Port {
            return Ok(vec![fam]);
        }
        if point_family(&fam) {
            let end = &mut fam.e[s];
            let leaf = self.fixed_path_leaf(term, &end.comps, "path component")?;
            end.leaf = leaf;
            end.kind = match self.across(leaf)? {
                Some(table) if table_value(end.pin.base, &table)?.is_some() => Kind::Panel(leaf),
                _ => Kind::Dev,
            };
            return Ok(vec![fam]);
        }
        let depth = fam.e[s].comps.len();
        let mut states: Vec<(Fam, TermKey)> = vec![(fam, term)];
        for t in 0..depth {
            let mut next = Vec::new();
            for (f, cur) in states {
                let segs = self.cell_segs(cur);
                let key = f.family(vec![f.e[s].comps[t].clone()]);
                let (pieces, holes) = split("path component", &key, &segs)?;
                if !holes.is_empty() {
                    bail!("a path component names no cell of term {}", cur.0);
                }
                for p in pieces {
                    for (origin, dim, value) in constant_boxes(&p.origin, &p.dim, &p.cols[0]) {
                        next.push((f.sub(&origin, &dim)?, TermKey(value as u32)));
                    }
                }
            }
            states = next;
        }
        let mut out = Vec::new();
        for (mut f, leaf) in states {
            f.e[s].leaf = leaf;
            let Some(table) = self.across(leaf)? else {
                f.e[s].kind = Kind::Dev;
                out.push(f);
                continue;
            };
            let key = f.family(vec![f.e[s].pin.clone()]);
            let (pieces, holes) = split("panel pin", &key, &table)?;
            for p in pieces {
                let mut g = f.sub(&p.origin, &p.dim)?;
                g.e[s].kind = Kind::Panel(leaf);
                out.push(g);
            }
            for h in holes {
                let mut g = f.sub(&h.origin, &h.dim)?;
                g.e[s].kind = Kind::Dev;
                out.push(g);
            }
        }
        Ok(out)
    }
}

/// The sub-boxes of a split piece on which its image (the part type of each cell, a table of
/// runs of equal children) is one value: a piece the split merged along an axis where the
/// image steps (each cell a part of its own) is cut into one box per value along it. The
/// number of boxes is the number of distinct values along those axes, never the box size on
/// axes the image does not follow.
fn constant_boxes(origin: &[u64], dim: &[u64], image: &AffN) -> Vec<(Vec<u64>, Vec<u64>, i64)> {
    let varying: Vec<usize> = (0..dim.len())
        .filter(|x| dim[*x] > 1 && image.coef[*x] != 0)
        .collect();
    let mut out = Vec::new();
    let mut idx = vec![0u64; varying.len()];
    loop {
        let (mut o, mut d) = (origin.to_vec(), dim.to_vec());
        let mut value = image.base;
        for (k, x) in varying.iter().enumerate() {
            o[*x] += idx[k];
            d[*x] = 1;
            value += image.coef[*x] * idx[k] as i64;
        }
        out.push((o, d, value));
        // odometer over the varying axes
        let mut k = 0;
        loop {
            if k == varying.len() {
                return out;
            }
            idx[k] += 1;
            if idx[k] < dim[varying[k]] {
                break;
            }
            idx[k] = 0;
            k += 1;
        }
    }
}

/// A two-axis run column as a column over a box of `d` axes (the run's two axes first).
fn lift_col(a: &fabric_model::affine::Aff) -> AffN {
    AffN {
        base: a.base,
        coef: vec![a.step, a.outer],
    }
}

/// An end of a stored edge run, from its columns (the components of `a`, its vertex, then the
/// components of `b`, its vertex), as a family end. `None` when it is null or an own vertex.
fn run_end(run: &EdgeRun, side: usize) -> Option<FEnd> {
    let e = if side == 0 { &run.tpl.a } else { &run.tpl.b };
    if e.null || e.vertex.is_none() {
        return None;
    }
    let la = run.tpl.a.comps.len();
    let (at, len) = if side == 0 {
        (0, la)
    } else {
        (la + 1, run.tpl.b.comps.len())
    };
    let pin = lift_col(&run.cols[at + len]);
    if let Some(port) = e.head.strip_prefix('^') {
        return Some(FEnd {
            kind: Kind::Port,
            leaf: TermKey(0),
            port: port.to_owned(),
            cell: None,
            comps: Vec::new(),
            pin,
        });
    }
    if len == 0 {
        return None;
    }
    Some(FEnd {
        kind: Kind::Dev,
        leaf: TermKey(0),
        port: String::new(),
        cell: None,
        comps: run.cols[at..at + len].iter().map(lift_col).collect(),
        pin,
    })
}

#[derive(Clone)]
struct ExitRun {
    port: String,
    dim: Vec<u64>,
    cell: AffN,
    bit: AffN,
    b: FEnd,
}

/// The new box of a join part and the slot indices (the axes of the first family, then those of
/// the second) as affine functions of the new box position.
pub(super) fn reparam(m: &MatchD) -> Result<(Vec<u64>, Vec<AffN>)> {
    #[cfg(test)]
    paths::REPARAMETRIZATIONS.with(|n| n.set(n.get() + 1));
    let ps: Vec<usize> = (0..m.count.len()).filter(|y| m.count[*y] > 1).collect();
    let mut dim: Vec<u64> = ps.iter().map(|p| m.count[*p]).collect();
    let mut axes: Vec<AffN> = Vec::with_capacity(m.start.len());
    for x in 0..m.start.len() {
        axes.push(AffN {
            base: i64::try_from(m.start[x]).map_err(|_| anyhow!("affine overflow"))?,
            coef: ps.iter().map(|p| m.coef[x][*p]).collect(),
        });
    }
    // Merge parameters that continue each other (the outer one steps by `dim` times as much of
    // every index as the inner one): a row-major range is one parameter.
    loop {
        let n = dim.len();
        let mut hit = None;
        'find: for x in 0..n {
            for y in 0..n {
                if x != y
                    && dim[x] > 1
                    && dim[y] > 1
                    && axes
                        .iter()
                        .all(|a| a.coef[y] as i128 == a.coef[x] as i128 * dim[x] as i128)
                {
                    hit = Some((x, y));
                    break 'find;
                }
            }
        }
        let Some((x, y)) = hit else { break };
        dim[y] *= dim[x];
        for a in &mut axes {
            a.coef[y] = a.coef[x];
            a.coef.remove(x);
        }
        dim.remove(x);
    }
    if dim.is_empty() {
        // a single item: one axis of size 1
        dim.push(1);
        for a in &mut axes {
            a.coef.push(0);
        }
    }
    paths::axes(dim.len());
    Ok((dim, axes))
}

/// The positions of a family that a part of a join consumes (`ax` are its axis indices as
/// functions of the part's box `dim`) as a strided box, when each axis follows one parameter of
/// its own. `Err` for a diagonal (two axes on one parameter, or an axis on two parameters).
pub(super) fn consumed_box(ax: &[AffN], dim: &[u64]) -> Result<StridedBox> {
    let n = ax.len();
    let (mut origin, mut stride, mut count) = (vec![0u64; n], vec![1u64; n], vec![1u64; n]);
    let mut used = vec![false; dim.len()];
    for (x, a) in ax.iter().enumerate() {
        let live: Vec<usize> = (0..dim.len())
            .filter(|y| dim[*y] > 1 && a.coef[*y] != 0)
            .collect();
        // Parameters that continue each other (the outer steps by `dim` times the inner) are
        // one range: `2 + i + 2*j` over 2 by 2 is the run 2..6.
        let mut by_step: Vec<usize> = live.clone();
        by_step.sort_by_key(|y| a.coef[*y].unsigned_abs());
        let radix = by_step.len() > 1
            && by_step.iter().all(|y| !used[*y])
            && by_step.windows(2).all(|w| {
                a.coef[w[0]].signum() == a.coef[w[1]].signum()
                    && a.coef[w[1]] as i128 == a.coef[w[0]] as i128 * dim[w[0]] as i128
            });
        if radix {
            let c = a.coef[by_step[0]];
            let total: u64 = by_step.iter().map(|y| dim[*y]).product();
            for y in &by_step {
                used[*y] = true;
            }
            count[x] = total;
            stride[x] = c.unsigned_abs();
            origin[x] = if c > 0 {
                a.base as u64
            } else {
                (a.base - (c.abs() * (total as i64 - 1))) as u64
            };
            continue;
        }
        match live.as_slice() {
            [] => origin[x] = a.base as u64,
            [y] if !used[*y] => {
                used[*y] = true;
                let c = a.coef[*y];
                count[x] = dim[*y];
                stride[x] = c.unsigned_abs();
                origin[x] = if c > 0 {
                    a.base as u64
                } else {
                    (a.base - (c.abs() * (dim[*y] as i64 - 1))) as u64
                };
            }
            _ => bail!("a join part consumes a diagonal of a family"),
        }
    }
    Ok(StridedBox {
        origin,
        stride,
        count,
    })
}

pub(super) type BoxN = (Vec<u64>, Vec<u64>);

/// The boxes left of `0..dim` after taking out the unit-stride boxes `taken`.
pub(super) fn subtract(dim: &[u64], taken: &[BoxN]) -> Vec<BoxN> {
    let n = dim.len();
    if dim.contains(&0) {
        return Vec::new();
    }
    if taken.len() > 128 {
        return subtract_kd_many(dim, taken);
    }
    let mut free: Vec<BoxN> = vec![(vec![0; n], dim.to_vec())];
    for (tl, ts) in taken {
        let mut next = Vec::new();
        for (fl, fs) in free {
            let mut lo = vec![0u64; n];
            let mut hi = vec![0u64; n];
            let mut meets = true;
            for a in 0..n {
                lo[a] = fl[a].max(tl[a]);
                hi[a] = (fl[a] + fs[a]).min(tl[a] + ts[a]);
                if lo[a] >= hi[a] {
                    meets = false;
                }
            }
            if !meets {
                next.push((fl, fs));
                continue;
            }
            // Axis by axis: the parts below and above the intersection, the earlier axes
            // clamped to the intersection, the later ones whole.
            for a in 0..n {
                for side in 0..2 {
                    let (mut pl, mut ps) = (fl.clone(), fs.clone());
                    for b in 0..a {
                        pl[b] = lo[b];
                        ps[b] = hi[b] - lo[b];
                    }
                    if side == 0 {
                        if lo[a] <= fl[a] {
                            continue;
                        }
                        ps[a] = lo[a] - fl[a];
                    } else {
                        if hi[a] >= fl[a] + fs[a] {
                            continue;
                        }
                        pl[a] = hi[a];
                        ps[a] = fl[a] + fs[a] - hi[a];
                    }
                    next.push((pl, ps));
                }
            }
        }
        free = next;
    }
    free
}

fn subtract_kd_many(dim: &[u64], taken: &[BoxN]) -> Vec<BoxN> {
    let n = dim.len();
    let mut boxes: Vec<(Vec<u64>, Vec<u64>)> = Vec::with_capacity(taken.len());
    for (tl, ts) in taken {
        let mut lo = Vec::with_capacity(n);
        let mut hi = Vec::with_capacity(n);
        let mut valid = true;
        for a in 0..n {
            let l = tl[a].min(dim[a]);
            let h = tl[a].saturating_add(ts[a]).min(dim[a]);
            if l >= h {
                valid = false;
                break;
            }
            lo.push(l);
            hi.push(h);
        }
        if valid {
            boxes.push((lo, hi));
        }
    }
    fn rec(
        fl: &[u64],
        fh: &[u64],
        active: &[usize],
        boxes: &[(Vec<u64>, Vec<u64>)],
        out: &mut Vec<BoxN>,
    ) {
        let n = fl.len();
        if active.is_empty() {
            let sz = (0..n).map(|a| fh[a] - fl[a]).collect();
            out.push((fl.to_vec(), sz));
            return;
        }
        for &idx in active {
            let (bl, bh) = &boxes[idx];
            if (0..n).all(|a| bl[a] <= fl[a] && fh[a] <= bh[a]) {
                return;
            }
        }
        if active.len() == 1 {
            let (bl, bh) = &boxes[active[0]];
            let mut ilo = vec![0u64; n];
            let mut ihi = vec![0u64; n];
            for a in 0..n {
                ilo[a] = fl[a].max(bl[a]);
                ihi[a] = fh[a].min(bh[a]);
            }
            for a in 0..n {
                if ilo[a] > fl[a] {
                    let mut pl = fl.to_vec();
                    let mut ps: Vec<u64> = (0..n).map(|k| fh[k] - fl[k]).collect();
                    for b in 0..a {
                        pl[b] = ilo[b];
                        ps[b] = ihi[b] - ilo[b];
                    }
                    ps[a] = ilo[a] - fl[a];
                    out.push((pl, ps));
                }
                if ihi[a] < fh[a] {
                    let mut pl = fl.to_vec();
                    let mut ps: Vec<u64> = (0..n).map(|k| fh[k] - fl[k]).collect();
                    for b in 0..a {
                        pl[b] = ilo[b];
                        ps[b] = ihi[b] - ilo[b];
                    }
                    pl[a] = ihi[a];
                    ps[a] = fh[a] - ihi[a];
                    out.push((pl, ps));
                }
            }
            return;
        }
        let mut best_axis = 0usize;
        let mut best_span = 0u64;
        let mut best_cut = 0u64;
        for a in 0..n {
            let span = fh[a] - fl[a];
            if span <= best_span || span <= 1 {
                continue;
            }
            let mid = fl[a] + span / 2;
            let mut candidate: Option<u64> = None;
            for &idx in active {
                let (bl, bh) = &boxes[idx];
                for &c in &[bl[a], bh[a]] {
                    if fl[a] < c && c < fh[a] {
                        candidate = Some(match candidate {
                            None => c,
                            Some(prev) => {
                                if c.abs_diff(mid) < prev.abs_diff(mid) {
                                    c
                                } else {
                                    prev
                                }
                            }
                        });
                    }
                }
            }
            if let Some(cut) = candidate {
                best_axis = a;
                best_span = span;
                best_cut = cut;
            }
        }
        let mut left_active = Vec::new();
        let mut right_active = Vec::new();
        for &idx in active {
            if boxes[idx].0[best_axis] < best_cut {
                left_active.push(idx);
            }
            if boxes[idx].1[best_axis] > best_cut {
                right_active.push(idx);
            }
        }
        let mut mid_fh = fh.to_vec();
        mid_fh[best_axis] = best_cut;
        rec(fl, &mid_fh, &left_active, boxes, out);
        let mut mid_fl = fl.to_vec();
        mid_fl[best_axis] = best_cut;
        rec(&mid_fl, fh, &right_active, boxes, out);
    }

    let fl = vec![0u64; n];
    let fh = dim.to_vec();
    let active: Vec<usize> = (0..boxes.len()).collect();
    let mut out = Vec::new();
    rec(&fl, &fh, &active, &boxes, &mut out);
    // Coalesce adjacent output boxes along each axis.
    for axis in 0..n {
        if out.len() < 2 {
            break;
        }
        out.sort_by(|(la, sa), (lb, sb)| {
            for k in 0..n {
                if k != axis {
                    match la[k].cmp(&lb[k]).then_with(|| sa[k].cmp(&sb[k])) {
                        std::cmp::Ordering::Equal => {}
                        ord => return ord,
                    }
                }
            }
            la[axis].cmp(&lb[axis])
        });
        let mut merged: Vec<BoxN> = Vec::with_capacity(out.len());
        for (lo, sz) in out {
            if let Some((plo, psz)) = merged.last_mut() {
                let same_other = (0..n).all(|k| k == axis || (plo[k] == lo[k] && psz[k] == sz[k]));
                if same_other && plo[axis] + psz[axis] == lo[axis] {
                    psz[axis] += sz[axis];
                    continue;
                }
            }
            merged.push((lo, sz));
        }
        out = merged;
    }
    out
}

/// What the derivation found beyond the rows.
#[derive(Debug, Default)]
pub struct ChainStats {
    /// Cable lanes with an end that resolves to nothing.
    pub open_lanes: usize,
    /// Families still open at the root (a lane that dangles).
    pub dangling: usize,
    /// Families made in all, the most in one term, and the open families kept at the end.
    pub families: usize,
    pub most_families: usize,
    pub closed: usize,
    pub open_kept: usize,
    /// The most unresolved child families retained at the same time.
    #[cfg(test)]
    peak_open: usize,
}

/// An end of a closed link: the part type of the device, the cell path below the closing term and
/// the pin, as affine columns of the family's box position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainEnd {
    pub ty: TermKey,
    pub comps: Vec<AffN>,
    pub pin: AffN,
}

/// One hop of a closed link, in walk order from `a` to `b`: a cable cell (`cable`) or a panel
/// lane it crosses. `cell_path` is the cell below the closing term, `ty` its part type;
/// a panel hop names the pin it is entered at (`pin_in`) and left at (`pin_out`); a cable hop
/// carries the pins of its lane when its type states them (a harness does not yet).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hop {
    pub cell_path: Vec<AffN>,
    pub ty: TermKey,
    pub cable: bool,
    pub pin_in: Option<AffN>,
    pub pin_out: Option<AffN>,
}

impl Hop {
    fn map(&self, f: &dyn Fn(&AffN) -> Result<AffN>) -> Result<Hop> {
        Ok(Hop {
            cell_path: self.cell_path.iter().map(f).collect::<Result<_>>()?,
            ty: self.ty,
            cable: self.cable,
            pin_in: self.pin_in.as_ref().map(f).transpose()?,
            pin_out: self.pin_out.as_ref().map(f).transpose()?,
        })
    }

    /// The hop walked the other way.
    fn reversed(mut self) -> Hop {
        std::mem::swap(&mut self.pin_in, &mut self.pin_out);
        self
    }
}

/// A run of closed links at the term they close in: the items of the box `dim` (one axis per
/// level of repeated structure), each with its two ends, the hops it crosses, its unit `link`
/// and its `lane` in the unit, as affine columns of the box position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedFamily {
    pub dim: Vec<u64>,
    pub link: AffN,
    pub lane: AffN,
    pub a: ChainEnd,
    pub b: ChainEnd,
    pub hops: Vec<Hop>,
}

impl ClosedFamily {
    /// The number of links of the family.
    pub fn uses(&self) -> u128 {
        self.dim.iter().map(|d| *d as u128).product()
    }
}

/// Stable ordinals across fixed and affine closed families.
#[derive(Default)]
pub(super) struct ClosedFamilies {
    order: Vec<ClosedIndex>,
    fixed: fixed_closed::FixedClosed,
    affine: Vec<Option<ClosedFamily>>,
    free_affine: Vec<usize>,
    units: UnitKeys,
    single_donor: bool,
}

#[derive(Clone, Copy)]
struct RouteOrdinal(usize);

impl RouteOrdinal {
    fn new(index: usize, kind: usize) -> Self {
        Self(index.checked_mul(8).expect("a route index fits its arena") | kind)
    }

    fn parts(self) -> (usize, usize) {
        (self.0 & 7, self.0 >> 3)
    }
}

#[derive(Clone, Copy)]
struct ClosedIndex(RouteOrdinal);

enum ClosedLocation {
    Fixed(usize),
    PointBlock(usize, u8),
    PendingAffine(usize),
    PackedAffine(usize),
    Affine(usize),
}

impl ClosedIndex {
    fn fixed(index: usize) -> Self {
        Self(RouteOrdinal::new(index, 0))
    }

    fn pending_affine(index: usize) -> Self {
        Self(RouteOrdinal::new(index, 1))
    }

    fn packed_affine(index: usize) -> Self {
        Self(RouteOrdinal::new(index, 2))
    }

    fn affine(index: usize) -> Self {
        Self(RouteOrdinal::new(index, 3))
    }

    fn point_block(index: usize, at: u8) -> Self {
        let ordinal = index
            .checked_mul(fixed_closed::POINT_BLOCK_LENGTH)
            .expect("a point block fits its arena");
        Self(RouteOrdinal::new(ordinal | usize::from(at), 4))
    }

    fn location(self) -> ClosedLocation {
        match self.0.parts() {
            (0, index) => ClosedLocation::Fixed(index),
            (1, index) => ClosedLocation::PendingAffine(index),
            (2, index) => ClosedLocation::PackedAffine(index),
            (3, index) => ClosedLocation::Affine(index),
            (4, index) => ClosedLocation::PointBlock(index >> u8::BITS, index as u8),
            _ => unreachable!("invalid closed route kind"),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ClosedRoute<'a> {
    Fixed(fixed_closed::FixedRoute<'a>, Option<&'a UnitEntry>),
    PackedAffine(fixed_closed::FixedRoute<'a>, Option<&'a UnitEntry>),
    Affine(&'a ClosedFamily),
}

#[derive(Clone, Copy)]
pub(super) enum ClosedHop<'a> {
    Fixed(fixed_closed::FixedHop<'a>),
    PackedAffine(fixed_closed::FixedHop<'a>),
    Affine(&'a Hop),
}

impl ClosedFamilies {
    pub(super) fn len(&self) -> usize {
        self.order.len()
    }

    fn push(&mut self, family: ClosedFamily, compact: bool) {
        let index = self.insert(family, compact);
        self.order.push(index);
    }

    fn insert_closed_point(
        &mut self,
        family: Fam,
        from_block: Option<(usize, u8)>,
        compact: bool,
    ) -> ClosedIndex {
        let family = ClosedFamily::unassigned(family);
        if let Some((block, at)) = from_block {
            if self.fixed.store_point(block, at, &family) {
                return ClosedIndex::point_block(block, at);
            }
        }
        self.insert(family, compact)
    }

    fn insert(&mut self, family: ClosedFamily, compact: bool) -> ClosedIndex {
        const MAX_EARLY_SHAPES: usize = 256;
        let family = if compact {
            let index = self.fixed.len();
            let family = match self.fixed.push(family) {
                Ok(()) => return ClosedIndex::fixed(index),
                Err(family) => family,
            };
            match self.fixed.push_variable(family, MAX_EARLY_SHAPES) {
                Ok(()) => return ClosedIndex::pending_affine(index),
                Err(family) => family,
            }
        } else {
            family
        };
        let index = if let Some(index) = self.free_affine.pop() {
            self.affine[index] = Some(family);
            index
        } else {
            let index = self.affine.len();
            self.affine.push(Some(family));
            index
        };
        ClosedIndex::affine(index)
    }

    fn take_affine(&mut self, index: usize) -> ClosedFamily {
        self.free_affine.push(index);
        self.affine[index].take().unwrap()
    }

    fn take_packed_affine(&mut self, index: usize) -> ClosedFamily {
        let family = self.fixed.get(index).unwrap().to_family();
        self.fixed.release(index);
        family
    }

    fn apply_units(&mut self, mut units: UnitKeys) {
        for (index, unit) in self.order.iter().zip(&mut units) {
            if let ClosedLocation::Affine(slot) = index.location() {
                let family = self.affine[slot].as_mut().unwrap();
                let UnitEntry {
                    bases,
                    coefficients,
                } = std::mem::take(unit);
                [family.link.base, family.lane.base] = bases;
                if let Some(coefficients) = coefficients {
                    [family.link.coef, family.lane.coef] = *coefficients;
                } else {
                    family.link.coef.fill(0);
                    family.lane.coef.fill(0);
                }
            }
        }
        self.units = units;
    }

    /// The unit pass borrows the geometry; only families selected for a
    /// refinement cut need to be materialized again.
    fn pack_unassigned_affines(&mut self) -> usize {
        self.pack_variable_affines(ClosedIndex::pending_affine)
    }

    fn pack_assigned_affines(&mut self) -> usize {
        self.pack_variable_affines(ClosedIndex::packed_affine)
    }

    fn pack_variable_affines(&mut self, packed_index: fn(usize) -> ClosedIndex) -> usize {
        if self.affine.is_empty() {
            return 0;
        }
        let initial = self.fixed.len();
        let shape_limit = self.fixed.variable_shape_limit();
        let mut original = std::mem::take(&mut self.affine);
        self.free_affine = Vec::new();
        for index in &mut self.order {
            let ClosedLocation::Affine(slot) = index.location() else {
                continue;
            };
            let family = original[slot].take().unwrap();
            let record = self.fixed.len();
            match self.fixed.push_variable(family, shape_limit) {
                Ok(()) => {
                    *index = packed_index(record);
                }
                Err(family) => {
                    *index = ClosedIndex::affine(self.affine.len());
                    self.affine.push(Some(family));
                }
            }
        }
        self.fixed.len() - initial
    }

    pub(super) fn get(&self, index: usize) -> ClosedRoute<'_> {
        match self.order[index].location() {
            ClosedLocation::Fixed(record) => {
                ClosedRoute::Fixed(self.fixed.get(record).unwrap(), self.units.get(index))
            }
            ClosedLocation::PointBlock(block, at) => {
                ClosedRoute::Fixed(self.fixed.get_point(block, at), self.units.get(index))
            }
            ClosedLocation::PendingAffine(record) => {
                ClosedRoute::PackedAffine(self.fixed.get(record).unwrap(), self.units.get(index))
            }
            ClosedLocation::PackedAffine(record) => {
                ClosedRoute::PackedAffine(self.fixed.get(record).unwrap(), None)
            }
            ClosedLocation::Affine(record) => {
                ClosedRoute::Affine(self.affine[record].as_ref().unwrap())
            }
        }
    }

    pub(super) fn iter(&self) -> impl ExactSizeIterator<Item = ClosedRoute<'_>> {
        (0..self.len()).map(|index| self.get(index))
    }

    #[cfg(test)]
    fn release_geometry(&mut self, index: usize) {
        match self.order[index].location() {
            ClosedLocation::Fixed(slot)
            | ClosedLocation::PackedAffine(slot)
            | ClosedLocation::PendingAffine(slot) => self.fixed.release(slot),
            ClosedLocation::PointBlock(block, _) => self.fixed.release_point(block),
            ClosedLocation::Affine(slot) => self.affine[slot] = None,
        }
    }
}

impl ClosedFamily {
    fn unassigned(family: Fam) -> ClosedFamily {
        let Fam {
            dim,
            e: [a, b],
            hops,
        } = family;
        let end = |FEnd {
                       leaf, comps, pin, ..
                   }| ChainEnd {
            ty: leaf,
            comps,
            pin,
        };
        ClosedFamily {
            link: konst(0, dim.len()),
            lane: konst(0, dim.len()),
            dim,
            a: end(a),
            b: end(b),
            hops,
        }
    }

    fn into_fam(self) -> Fam {
        let end = |ChainEnd { ty, comps, pin }| FEnd {
            kind: Kind::Dev,
            leaf: ty,
            port: String::new(),
            cell: None,
            comps,
            pin,
        };
        Fam {
            dim: self.dim,
            e: [end(self.a), end(self.b)],
            hops: self.hops,
        }
    }
}

impl<'a> ClosedRoute<'a> {
    pub(super) fn dim(self) -> &'a [u64] {
        match self {
            Self::Fixed(route, _) | Self::PackedAffine(route, _) => route.dim(),
            Self::Affine(route) => &route.dim,
        }
    }

    pub(super) fn hops(self) -> impl Iterator<Item = ClosedHop<'a>> {
        let (packed, affine) = match self {
            Self::Fixed(route, _) => (Some((route, false)), &[][..]),
            Self::PackedAffine(route, _) => (Some((route, true)), &[][..]),
            Self::Affine(route) => (None, route.hops.as_slice()),
        };
        packed
            .into_iter()
            .flat_map(|(route, variable)| {
                route.hops().map(move |hop| {
                    if variable {
                        ClosedHop::PackedAffine(hop)
                    } else {
                        ClosedHop::Fixed(hop)
                    }
                })
            })
            .chain(affine.iter().map(ClosedHop::Affine))
    }

    pub(super) fn hop(self, index: usize) -> ClosedHop<'a> {
        self.hops().nth(index).unwrap()
    }

    pub(super) fn link(self) -> Cow<'a, AffN> {
        match self {
            Self::Affine(family) => Cow::Borrowed(&family.link),
            Self::Fixed(route, Some(unit)) | Self::PackedAffine(route, Some(unit)) => {
                Cow::Owned(unit.column(0, route.rank()))
            }
            Self::Fixed(route, None) | Self::PackedAffine(route, None) => Cow::Owned(route.link()),
        }
    }

    pub(super) fn link_base(self) -> i64 {
        match self {
            Self::Affine(family) => family.link.base,
            Self::Fixed(_, Some(unit)) | Self::PackedAffine(_, Some(unit)) => unit.bases[0],
            Self::Fixed(route, None) | Self::PackedAffine(route, None) => route.unit().0,
        }
    }

    pub(super) fn family(self) -> Cow<'a, ClosedFamily> {
        match self {
            Self::Fixed(fixed, units) | Self::PackedAffine(fixed, units) => {
                let mut family = fixed.to_family();
                if let Some(unit) = units {
                    let rank = family.dim.len();
                    family.link = unit.column(0, rank);
                    family.lane = unit.column(1, rank);
                }
                Cow::Owned(family)
            }
            Self::Affine(affine) => Cow::Borrowed(affine),
        }
    }
}

impl<'a> ClosedHop<'a> {
    pub(super) fn kind(self) -> (TermKey, bool) {
        match self {
            Self::Fixed(hop) | Self::PackedAffine(hop) => (hop.ty, hop.cable),
            Self::Affine(hop) => (hop.ty, hop.cable),
        }
    }

    pub(super) fn depth(self) -> usize {
        match self {
            Self::Fixed(hop) | Self::PackedAffine(hop) => hop.cells.len(),
            Self::Affine(hop) => hop.cell_path.len(),
        }
    }

    pub(super) fn fixed_cells(self) -> Option<fixed_closed::Coordinates<'a>> {
        match self {
            Self::Fixed(hop) => Some(hop.cells),
            Self::Affine(_) | Self::PackedAffine(_) => None,
        }
    }

    pub(super) fn path(self) -> Cow<'a, [AffN]> {
        match self {
            Self::Affine(hop) => Cow::Borrowed(&hop.cell_path),
            Self::Fixed(_) | Self::PackedAffine(_) => Cow::Owned(
                (0..self.depth())
                    .map(|index| {
                        let (base, coef) = self.column(index);
                        AffN {
                            base,
                            coef: coef.to_vec(),
                        }
                    })
                    .collect(),
            ),
        }
    }

    pub(super) fn column_bounds(
        self,
        index: usize,
        dim: &[u64],
    ) -> std::result::Result<Option<(i64, i64)>, AffineError> {
        match self {
            Self::Fixed(hop) => {
                let base = hop.cells.get(index);
                Ok(Some((base, base)))
            }
            Self::Affine(hop) => hop.cell_path[index].bounds(dim),
            Self::PackedAffine(hop) => {
                let (base, coef) = hop.column(index);
                if dim.len() != coef.len() {
                    return Err(AffineError::Shape);
                }
                if dim.contains(&0) {
                    return Ok(None);
                }
                let (mut lo, mut hi) = (i128::from(base), i128::from(base));
                for (&step, &n) in coef.iter().zip(dim) {
                    let extent = i128::from(step) * i128::from(n - 1);
                    lo = lo.checked_add(extent.min(0)).ok_or(AffineError::Overflow)?;
                    hi = hi.checked_add(extent.max(0)).ok_or(AffineError::Overflow)?;
                }
                Ok(Some((
                    i64::try_from(lo).map_err(|_| AffineError::Overflow)?,
                    i64::try_from(hi).map_err(|_| AffineError::Overflow)?,
                )))
            }
        }
    }

    pub(super) fn column(self, index: usize) -> (i64, &'a [i64]) {
        match self {
            Self::Fixed(hop) | Self::PackedAffine(hop) => hop.column(index),
            Self::Affine(hop) => {
                let col = &hop.cell_path[index];
                (col.base, &col.coef)
            }
        }
    }
}

/// The closed links of every term, as families, bottom-up over the terms; the unit keys are
/// unique over the design.
pub fn closed_families(
    src: &dyn ChainSource,
    edges: &BTreeMap<TermKey, Vec<Edge>>,
) -> Result<(BTreeMap<TermKey, Vec<ClosedFamily>>, ChainStats)> {
    let (families, stats) = closed_families_for(
        src,
        |term| Cow::Owned(edge_runs(edges.get(&term).map_or(&[], Vec::as_slice))),
        false,
    )?;
    Ok((materialize_families(&families), stats))
}

pub(super) fn closed_families_from_runs(
    src: &dyn ChainSource,
    edges: &BTreeMap<TermKey, Vec<EdgeRun>>,
) -> Result<(BTreeMap<TermKey, Vec<ClosedFamily>>, ChainStats)> {
    let (families, stats) = closed_families_compact_from_runs(src, edges, false)?;
    Ok((materialize_families(&families), stats))
}

pub(super) fn closed_families_compact_from_runs(
    src: &dyn ChainSource,
    edges: &BTreeMap<TermKey, Vec<EdgeRun>>,
    bundle_routes: bool,
) -> Result<(BTreeMap<TermKey, ClosedFamilies>, ChainStats)> {
    #[cfg(all(test, feature = "verilog"))]
    paths::CLOSED_FAMILY_PASSES.with(|n| n.set(n.get() + 1));
    closed_families_for(
        src,
        |term| Cow::Borrowed(edges.get(&term).map_or(&[], Vec::as_slice)),
        bundle_routes,
    )
}

fn materialize_families(
    families: &BTreeMap<TermKey, ClosedFamilies>,
) -> BTreeMap<TermKey, Vec<ClosedFamily>> {
    #[cfg(all(test, feature = "verilog"))]
    paths::CLOSED_FAMILY_LIST_PROJECTIONS.with(|n| n.set(n.get() + 1));
    families
        .iter()
        .map(|(&term, list)| {
            (
                term,
                list.iter()
                    .map(|route| route.family().into_owned())
                    .collect(),
            )
        })
        .collect()
}

fn closed_families_for<'a>(
    src: &dyn ChainSource,
    runs: impl Fn(TermKey) -> Cow<'a, [EdgeRun]>,
    bundle_routes: bool,
) -> Result<(BTreeMap<TermKey, ClosedFamilies>, ChainStats)> {
    let made = closed_families_inner(src, runs, bundle_routes);
    if fabric_model::stage_timing::enabled() {
        paths::report();
    }
    made
}

fn closed_families_inner<'a>(
    src: &dyn ChainSource,
    runs: impl Fn(TermKey) -> Cow<'a, [EdgeRun]>,
    bundle_routes: bool,
) -> Result<(BTreeMap<TermKey, ClosedFamilies>, ChainStats)> {
    let mut stats = ChainStats::default();
    let mut out: BTreeMap<TermKey, ClosedFamilies> = BTreeMap::new();
    let mut cx = Cx {
        src,
        cells: HashMap::new(),
        across: HashMap::new(),
        pins: HashMap::new(),
    };
    let mut open: BTreeMap<TermKey, Vec<Fam>> = BTreeMap::new();
    let mut fixed_children = HashMap::new();
    let mut next_key: i64 = 0;
    let mut retained = 0;
    let profile = fabric_model::stage_timing::enabled();
    let profile_variable_geometry = profile
        && std::env::var_os("COMPUTWIN_PROFILE_VARIABLE_GEOMETRY")
            .is_some_and(|value| value == "1");
    let terms = src.terms_bottom_up();
    // A child may occur in several parents and in separated cell runs of one parent.
    // Only its last actual placement can take ownership of the open families.
    let mut last_use = HashMap::new();
    for &term in &terms {
        for (slot, child) in src.cells(term).into_iter().enumerate() {
            last_use.insert(child, (term, slot));
        }
    }
    let mut any_panel_seen = false;
    for term in terms {
        let started = std::time::Instant::now();
        let runs = runs(term);
        let mut exits: Vec<ExitRun> = Vec::new();
        let mut fams: Vec<Fam> = Vec::new();
        for run in runs.iter() {
            match run.tpl.kind {
                "exit" => {
                    let (Link::Text(port), Some(b)) = (&run.tpl.link, run_end(run, 1)) else {
                        continue;
                    };
                    exits.push(ExitRun {
                        port: port.clone(),
                        dim: vec![run.n, run.outer],
                        cell: lift_col(&run.cols[0]),
                        bit: lift_col(&run.cols[1]),
                        b,
                    });
                }
                "cable" => {
                    let Link::Int(_) = run.tpl.link else { continue };
                    let (Some(a), Some(b)) = (run_end(run, 0), run_end(run, 1)) else {
                        stats.open_lanes += (run.n * run.outer) as usize;
                        continue;
                    };
                    let link = lift_col(&run.cols[run.cols.len() - 2]);
                    let lane = lift_col(&run.cols[run.cols.len() - 1]);
                    let fam = Fam {
                        dim: vec![run.n, run.outer],
                        e: [a, b],
                        hops: vec![Hop {
                            cell_path: vec![link],
                            ty: TermKey(0),
                            cable: true,
                            pin_in: None,
                            pin_out: None,
                        }],
                    };
                    for f in cx.tag_cable(term, fam, lane)? {
                        for g in cx.tag(term, f, 0)? {
                            fams.extend(cx.tag(term, g, 1)?);
                        }
                    }
                }
                _ => {}
            }
        }
        // The open families of each run of cells of one child, re-rooted under the run.
        let cells = cx.cell_segs(term);
        for seg in cells.iter() {
            let child = TermKey(seg.base as u32);
            let last_slot = seg.lo as usize + seg.n as usize - 1;
            if last_use[&child] == (term, last_slot) {
                if let Some(below) = open.remove(&child) {
                    retained -= below.len();
                    fams.extend(below.into_iter().map(|f| f.lift(seg.lo, seg.n)));
                }
            } else if let Some(below) = open.get(&child) {
                fams.extend(below.iter().cloned().map(|f| f.lift(seg.lo, seg.n)));
            }
        }
        let detail =
            profile && (fams.len().saturating_add(exits.len()) >= 4096 || term == src.root());
        if detail {
            super::stage_mark(
                &format!(
                    "chains term {} input {} families {} exits {} open retained",
                    term.0,
                    fams.len(),
                    exits.len(),
                    retained
                ),
                started,
            );
        }
        any_panel_seen |= fams
            .iter()
            .any(|f| f.e.iter().any(|e| matches!(e.kind, Kind::Panel(_))))
            || exits.iter().any(|e| matches!(e.b.kind, Kind::Panel(_)));
        let term_bundle = bundle_routes && any_panel_seen;
        let exits = if term_bundle {
            bundle::bundle_exits(exits)
        } else {
            exits
        };
        let exits = exit_map::ExitMap::new(exits, &cells);
        let fams = resolve_for_panels(&mut cx, term, fams, &exits, term_bundle)?;
        if detail && fams.point_count() != 0 {
            let (shapes, bytes) = fams.point_storage();
            let widths = fams.point_coordinate_counts();
            super::stage_mark(
                &format!("chains term {} keeps {} resolved panel points in {shapes} shapes and {bytes} buffer bytes ({widths:?} i16/i32/i64 coordinates), {} copied from exit geometry", term.0, fams.point_count(), fams.copied_exit_points),
                started,
            );
        }
        if detail {
            let (count, shapes, bytes) = fams.affine_storage();
            if count != 0 {
                super::stage_mark(
                    &format!("chains term {} keeps {count} resolved affine panel families in {shapes} shapes and {bytes} buffer bytes", term.0),
                    started,
                );
            }
        }
        stats.families += fams.len();
        stats.most_families = stats.most_families.max(fams.len());
        if detail {
            super::stage_mark(
                &format!("chains term {} resolved {} families", term.0, fams.len()),
                started,
            );
        }
        let (mut closed, rest) = join_panel_families(&mut cx, fams, true, term_bundle)?;
        if detail {
            super::stage_mark(
                &format!(
                    "chains term {} joined {} closed {} open",
                    term.0,
                    closed.len(),
                    rest.len()
                ),
                started,
            );
        }
        if detail && closed.len() != 0 {
            let (shapes, bytes) = closed.fixed.storage_profile();
            let widths = closed.fixed.coordinate_counts();
            let (blocks, points, block_bytes) = closed.fixed.point_block_profile();
            let variables = closed
                .order
                .iter()
                .filter(|index| matches!(index.location(), ClosedLocation::PendingAffine(_)))
                .count();
            super::stage_mark(
                &format!("chains term {} retained {} fixed and {variables} affine closed routes in {shapes} shapes and {bytes} numeric buffer bytes ({widths:?} i16/i32/i64 coordinates)", term.0, closed.fixed.len() - variables),
                started,
            );
            if blocks != 0 {
                super::stage_mark(
                    &format!("chains term {} kept {points} fixed points in {blocks} affine coordinate blocks ({block_bytes} numeric bytes)", term.0),
                    started,
                );
            }
        }
        stats.closed += closed.len();
        stats.open_kept += rest.len();
        if term == src.root() {
            stats.dangling += rest.len();
        } else if !rest.is_empty() && last_use.contains_key(&term) {
            retained += rest.len();
            #[cfg(test)]
            {
                stats.peak_open = stats.peak_open.max(retained);
            }
            open.insert(term, rest);
        }
        // The part of every cell of every hop is one over the box of a family.
        paths::add(&paths::CLOSED_BEFORE_SPLIT, closed.len());
        let mut split_order = Vec::with_capacity(closed.len());
        let mut whole_packed = 0;
        let mut whole_points = 0;
        let mut point_box_checked = vec![None; closed.fixed.point_block_count()];
        for index in std::mem::take(&mut closed.order) {
            let family = match index.location() {
                location @ (ClosedLocation::Fixed(_) | ClosedLocation::PointBlock(..)) => {
                    let route = match location {
                        ClosedLocation::Fixed(record) => closed.fixed.get(record).unwrap(),
                        ClosedLocation::PointBlock(block, at) => {
                            let route = closed.fixed.get_point(block, at);
                            if *point_box_checked[block]
                                .get_or_insert_with(|| cx.point_block_hops_are_uniform(term, route))
                            {
                                whole_points += 1;
                                split_order.push(index);
                                continue;
                            }
                            route
                        }
                        _ => unreachable!(),
                    };
                    for hop in route.hops() {
                        let mut current = term;
                        for coordinate in hop.cells.iter() {
                            // A fixed coordinate reads the declaring term's
                            // own child table directly.
                            let children = fixed_children
                                .entry(current)
                                .or_insert_with(|| src.cells(current));
                            current = usize::try_from(coordinate)
                                .ok()
                                .and_then(|index| children.get(index))
                                .copied()
                                .with_context(|| {
                                    format!(
                                        "a hop path component names no cell of term {}",
                                        current.0
                                    )
                                })?;
                        }
                    }
                    split_order.push(index);
                    continue;
                }
                ClosedLocation::PendingAffine(record) => {
                    let route = closed.fixed.get(record).unwrap();
                    if cx.packed_hops_are_uniform(term, route) {
                        whole_packed += 1;
                        split_order.push(index);
                        continue;
                    }
                    closed.take_packed_affine(record)
                }
                ClosedLocation::Affine(slot) => closed.take_affine(slot),
                ClosedLocation::PackedAffine(_) => unreachable!("the routes are not assigned yet"),
            };
            let mut pieces = vec![family.into_fam()];
            for hop in 0..pieces[0].hops.len() {
                let mut next = Vec::new();
                for family in pieces {
                    next.extend(cx.split_hop_levels(term, family, hop)?);
                }
                pieces = next;
            }
            split_order.extend(
                pieces
                    .into_iter()
                    .map(|family| closed.insert(ClosedFamily::unassigned(family), true)),
            );
        }
        closed.order = split_order;
        paths::add(&paths::CLOSED_AFTER_SPLIT, closed.len());
        if detail {
            super::stage_mark(
                &format!(
                    "chains term {} split {} closed ({whole_packed} whole packed hop paths, {whole_points} points covered by whole blocks)",
                    term.0,
                    closed.len()
                ),
                started,
            );
        }
        if detail && profile_variable_geometry && !closed.affine.is_empty() {
            let families = closed.affine.iter().flatten();
            let population = families.clone().count();
            let geometry = fixed_closed::profile_variable_geometry(population, families);
            super::stage_mark(
                &format!("chains term {} variable geometry: {geometry}", term.0),
                started,
            );
        }
        let packed = closed.pack_unassigned_affines();
        if detail && packed != 0 {
            super::stage_mark(
                &format!(
                    "chains term {} packed {packed} variable routes for unit assignment ({} affine fallback)",
                    term.0,
                    closed.affine.len()
                ),
                started,
            );
        }
        let units = assign_closed_units(&mut closed, &mut next_key)?;
        closed.apply_units(units);
        if detail {
            super::stage_mark(
                &format!(
                    "chains term {} assigned {} units",
                    term.0,
                    closed.units.len()
                ),
                started,
            );
        }
        let packed = closed.pack_assigned_affines();
        if detail && packed != 0 {
            super::stage_mark(
                &format!(
                    "chains term {} packed {packed} assigned variable routes ({} affine fallback)",
                    term.0,
                    closed.affine.len()
                ),
                started,
            );
        }
        if closed.len() != 0 {
            out.insert(term, closed);
        }
    }
    Ok((out, stats))
}

/// The `tg_chain` rows and the `link` rows of `tg_name` of every term.
#[derive(Debug, Default)]
pub struct Chains {
    pub chains: BTreeMap<TermKey, Vec<Vec<Val>>>,
    pub names: BTreeMap<TermKey, Vec<Vec<Val>>>,
}

impl Chains {
    pub(super) fn append_to(self, out: &mut TermGraphs) {
        for rows in self.chains.into_values() {
            out.append_rows("tg_chain", rows);
        }
        for rows in self.names.into_values() {
            debug_assert!(rows.iter().all(|row| row.len() == NAME_COLS.len()));
            out.append_rows("tg_name", rows);
        }
    }
}

pub(super) fn path_text(v: &[i64]) -> Val {
    Val::text(v.iter().map(i64::to_string).collect::<Vec<_>>().join("/"))
}

/// The columns of a set of affine columns as the two axes of a stored row: axes of size 1 are
/// dropped and, when more than two axes remain, an axis that continues another (the columns step
/// by `dim` times as much along the outer one) is merged into it. `None` when three axes stay.
pub(super) fn fold(dim: &[u64], cols: &[&AffN]) -> Option<([u64; 2], Vec<[i64; 2]>)> {
    fold_steps(dim, cols.iter().map(|column| column.coef.as_slice()))
}

fn fold_steps<'a>(
    dim: &[u64],
    columns: impl Iterator<Item = &'a [i64]>,
) -> Option<([u64; 2], Vec<[i64; 2]>)> {
    let mut live: Vec<usize> = (0..dim.len()).filter(|x| dim[*x] > 1).collect();
    if live.len() <= 2 {
        let a = live.first().copied();
        let b = live.get(1).copied();
        let sizes = [a.map_or(1, |axis| dim[axis]), b.map_or(1, |axis| dim[axis])];
        let steps = columns
            .map(|coef| {
                [
                    a.map_or(0, |axis| coef[axis]),
                    b.map_or(0, |axis| coef[axis]),
                ]
            })
            .collect();
        return Some((sizes, steps));
    }
    let mut dim = dim.to_vec();
    let mut co: Vec<Vec<i64>> = columns.map(<[_]>::to_vec).collect();
    while live.len() > 2 {
        let mut merged = false;
        'pairs: for &x in &live {
            for &y in &live {
                if x != y
                    && co
                        .iter()
                        .all(|c| c[y] as i128 == c[x] as i128 * dim[x] as i128)
                {
                    dim[y] *= dim[x];
                    dim[x] = 1;
                    for c in co.iter_mut() {
                        c[y] = c[x];
                        c[x] = 0;
                    }
                    merged = true;
                    break 'pairs;
                }
            }
        }
        if !merged {
            return None;
        }
        live = (0..dim.len()).filter(|x| dim[*x] > 1).collect();
    }
    let pick = |a: usize| live.get(a).copied();
    let sizes = [pick(0).map_or(1, |x| dim[x]), pick(1).map_or(1, |x| dim[x])];
    let steps = co
        .iter()
        .map(|c| [pick(0).map_or(0, |x| c[x]), pick(1).map_or(0, |x| c[x])])
        .collect();
    Some((sizes, steps))
}

/// The rows of `tg_chain` of the closed families of a term.
#[cfg(test)]
fn closed_rows(
    term: TermKey,
    closed: &[ClosedFamily],
    compact: bool,
    chains: &mut Vec<Vec<Val>>,
) -> Result<()> {
    closed_rows_for(
        term,
        closed.len(),
        |index| ClosedRoute::Affine(&closed[index]),
        compact,
        chains,
    )
}

#[cfg(test)]
fn closed_rows_for<'a>(
    term: TermKey,
    len: usize,
    get: impl Fn(usize) -> ClosedRoute<'a>,
    compact: bool,
    chains: &mut Vec<Vec<Val>>,
) -> Result<()> {
    emit_closed_rows(
        term,
        len,
        get,
        &OrderedProjection::default(),
        compact,
        |row| chains.push(row.into()),
    )
}

fn emit_closed_rows<'a>(
    term: TermKey,
    len: usize,
    get: impl Fn(usize) -> ClosedRoute<'a>,
    order: &OrderedProjection,
    compact: bool,
    emit: impl FnMut(ChainValues),
) -> Result<()> {
    let mut emitter = ClosedRowEmitter::new(term, compact, emit);
    for index in 0..len {
        emitter.push_ordered(index, get(index), order)?;
    }
    emitter.finish_points();
    Ok(())
}

#[cfg(test)]
fn emit_final_closed_rows(
    term: TermKey,
    mut families: ClosedFamilies,
    order: &OrderedProjection,
    compact: bool,
    emit: impl FnMut(ChainValues),
) -> Result<()> {
    let mut emitter = ClosedRowEmitter::new(term, compact, emit);
    for index in 0..families.len() {
        emitter.push_ordered(index, families.get(index), order)?;
        families.release_geometry(index);
    }
    emitter.finish_points();
    Ok(())
}

struct ClosedRowEmitter<F> {
    term: TermKey,
    compact: bool,
    points: Option<EdgePacker>,
    emit: F,
}

impl<F: FnMut(ChainValues)> ClosedRowEmitter<F> {
    fn new(term: TermKey, compact: bool, emit: F) -> Self {
        Self {
            term,
            compact,
            points: None,
            emit,
        }
    }

    fn push_ordered(
        &mut self,
        index: usize,
        ordered: ClosedRoute<'_>,
        projection: &OrderedProjection,
    ) -> Result<()> {
        if let Ok(Some(route)) = projection.at(index, || ordered.family().into_owned()) {
            self.push(ClosedRoute::Affine(&route))
        } else {
            self.push(ordered)
        }
    }

    fn push(&mut self, route: ClosedRoute<'_>) -> Result<()> {
        let singleton_panel = self.compact
            && route.dim().iter().all(|&n| n == 1)
            && route.hops().any(|hop| !hop.kind().1);
        if singleton_panel {
            let packer = self
                .points
                .get_or_insert_with(|| EdgePacker::new(i64::from(self.term.0)));
            let (endpoints, link, lane) = match route {
                ClosedRoute::Fixed(route, units) => {
                    let (link, lane) = units.map_or_else(|| route.unit(), UnitEntry::unit);
                    let ends = route.ends().map(|end| End {
                        head: String::new(),
                        comps: end.cells.to_vec(),
                        vertex: Some(end.pin),
                        null: false,
                    });
                    (ends, link, lane)
                }
                ClosedRoute::PackedAffine(_, _) => {
                    unreachable!("the panel group contains only points")
                }
                ClosedRoute::Affine(f) => {
                    let end = |e: &ChainEnd| End {
                        head: String::new(),
                        comps: e.comps.iter().map(|c| c.base).collect(),
                        vertex: Some(e.pin.base),
                        null: false,
                    };
                    ([end(&f.a), end(&f.b)], f.link.base, f.lane.base)
                }
            };
            let [a, b] = endpoints;
            let mut edge = Edge::new("chain", Link::Int(link), a, b);
            edge.lane = lane;
            packer.push(edge);
            packer.emit_completed(&mut |run| (self.emit)(packed_point_chain_row(self.term, run)));
            return Ok(());
        }
        self.finish_points();
        emit_single_closed_row(self.term, route, &mut self.emit)
    }

    fn finish_points(&mut self) {
        if let Some(packer) = self.points.take() {
            for run in packer.finish_runs() {
                (self.emit)(packed_point_chain_row(self.term, run));
            }
        }
    }
}

fn packed_point_chain_row(term: TermKey, run: EdgeRun) -> ChainValues {
    let widths = [run.tpl.a.comps.len(), run.tpl.b.comps.len()];
    let at = |i: usize| {
        let col = run.cols[i];
        (col.base, col.step, col.outer)
    };
    let end_columns = widths.iter().sum::<usize>() + 2;
    closed_row(
        term,
        [run.n, run.outer],
        [at(end_columns), at(end_columns + 1)],
        widths,
        at,
    )
}

fn emit_single_closed_row<'a>(
    term: TermKey,
    route: ClosedRoute<'a>,
    emit: &mut impl FnMut(ChainValues),
) -> Result<()> {
    let mut cols = Vec::<(i64, &[i64])>::new();
    let widths = match route {
        ClosedRoute::Fixed(route, units) => {
            let (link, lane) = units.map_or_else(|| route.unit(), UnitEntry::unit);
            emit(closed_row(
                term,
                [1, 1],
                [(link, 0, 0), (lane, 0, 0)],
                route.ends().map(|end| end.cells.len()),
                |index| (route.endpoint_column(index), 0, 0),
            ));
            return Ok(());
        }
        ClosedRoute::PackedAffine(route, units) => {
            let widths = route.ends().map(|end| end.cells.len());
            let zero = &[0i64; fixed_closed::PROFILE_RANK][..route.rank()];
            cols.extend((0..4 + widths.iter().sum::<usize>()).map(|index| {
                if let Some(unit) = units.filter(|_| index < 2) {
                    let coefficients = unit
                        .coefficients
                        .as_ref()
                        .map_or(zero, |columns| columns[index].as_slice());
                    (unit.bases[index], coefficients)
                } else {
                    route.affine_column(index)
                }
            }));
            widths
        }
        ClosedRoute::Affine(family) => {
            let col = |affine: &'a AffN| (affine.base, affine.coef.as_slice());
            cols.extend([col(&family.link), col(&family.lane)]);
            for endpoint in [&family.a, &family.b] {
                cols.extend(endpoint.comps.iter().chain([&endpoint.pin]).map(col));
            }
            [family.a.comps.len(), family.b.comps.len()]
        }
    };
    let stored_columns = cols.len();
    for hop in route.hops().filter(|hop| hop.kind().1) {
        cols.extend((0..hop.depth()).map(|index| hop.column(index)));
    }
    let dim = route.dim();
    // Keep the original axis order when the cable paths agree with it.
    // Cable cells are stored independently as unit names, so only the
    // chain's link, lane and endpoint columns need to fit this row.
    let folded = fold_steps(dim, cols.iter().map(|column| column.1))
        .or_else(|| fold_steps(dim, cols[..stored_columns].iter().map(|column| column.1)));
    let Some((dim, st)) = folded else {
        let live: Vec<_> = (0..dim.len()).filter(|&axis| dim[axis] > 1).collect();
        let axes = super::runs::ChainAxes {
            dim: live.iter().map(|&axis| dim[axis]).collect(),
            steps: cols[..stored_columns]
                .iter()
                .map(|column| live.iter().map(|&axis| column.1[axis]).collect())
                .collect(),
        };
        axes.count()?;
        let mut row = closed_row(
            term,
            [1, 1],
            [(cols[0].0, 0, 0), (cols[1].0, 0, 0)],
            widths,
            |at| (cols[at + 2].0, 0, 0),
        );
        row[7] = Val::Text(serde_json::to_string(&axes)?);
        emit(row);
        return Ok(());
    };
    let step = |at: usize| (cols[at].0, st[at][0], st[at][1]);
    emit(closed_row(term, dim, [step(0), step(1)], widths, |at| {
        step(at + 2)
    }));
    Ok(())
}

fn closed_row(
    term: TermKey,
    dim: [u64; 2],
    [(link, l_step, l_outer), (lane, ln_step, ln_outer)]: [(i64, i64, i64); 2],
    [a_width, b_width]: [usize; 2],
    col: impl Fn(usize) -> (i64, i64, i64),
) -> ChainValues {
    let side = |at, width| {
        let path = |column: &dyn Fn(usize) -> i64| {
            path_text(&(at..at + width).map(column).collect::<Vec<_>>())
        };
        let (pin, step, outer) = col(at + width);
        [
            path(&|c| col(c).0),
            Val::Int(pin),
            path(&|c| col(c).1),
            Val::Int(step),
            path(&|c| col(c).2),
            Val::Int(outer),
        ]
    };
    let [ap, av, aps, avs, apo, avo] = side(0, a_width);
    let [bp, bv, bps, bvs, bpo, bvo] = side(a_width + 1, b_width);
    [
        Val::Int(i64::from(term.0)),
        Val::Int(link),
        Val::Int(lane),
        ap,
        av,
        bp,
        bv,
        Val::Int(dim[0] as i64),
        Val::Int(dim[1] as i64),
        Val::Int(l_step),
        Val::Int(l_outer),
        Val::Int(ln_step),
        Val::Int(ln_outer),
        aps,
        avs,
        apo,
        avo,
        bps,
        bvs,
        bpo,
        bvo,
    ]
}

/// The closed links of every term, as `tg_chain` and `link` name rows, from the derived edge
/// lists of each term.
pub fn derive_chains(
    model: &Model,
    edges: &BTreeMap<TermKey, Vec<Edge>>,
) -> Result<(Chains, ChainStats)> {
    let (families, stats) = closed_families_for(
        model,
        |term| Cow::Owned(edge_runs(edges.get(&term).map_or(&[], Vec::as_slice))),
        false,
    )?;
    let paths = CablePaths::new(families)?;
    Ok((paths.chain_rows(model, false, false, false)?, stats))
}

/// The single composition shared by chain identities and manufacturing modes.
pub(crate) struct CablePaths {
    pub(super) families: BTreeMap<TermKey, ClosedFamilies>,
    pub(super) runs: BTreeMap<TermKey, Vec<super::cable_runs::PackedCableRun>>,
    pub(super) compact: BTreeMap<TermKey, super::cable_runs::CompactLocalOwners>,
    #[cfg(feature = "verilog")]
    pub(super) local_modes: Option<super::folds::LocalCableModePlan>,
}

impl CablePaths {
    pub(super) fn new(families: BTreeMap<TermKey, ClosedFamilies>) -> Result<Self> {
        Self::with_local_modes(families, &BTreeSet::new(), false)
    }

    pub(super) fn with_local_modes(
        families: BTreeMap<TermKey, ClosedFamilies>,
        local_types: &BTreeSet<TermKey>,
        compact_names: bool,
    ) -> Result<Self> {
        let mut compact = BTreeMap::new();
        if compact_names && !local_types.is_empty() {
            for (&term, list) in &families {
                if let Some(owners) = super::cable_runs::compact_local_owners(
                    term,
                    list.len(),
                    |index| list.get(index),
                    local_types,
                ) {
                    compact.insert(term, owners);
                }
            }
        }
        let runs = super::cable_runs::packed_cable_cell_runs(
            families
                .iter()
                .filter(|&(&term, _)| !compact.contains_key(&term)),
            local_types,
        )?;
        Ok(Self {
            families,
            runs,
            compact,
            #[cfg(feature = "verilog")]
            local_modes: None,
        })
    }

    pub(super) fn chain_rows(
        &self,
        model: &Model,
        compact_chains: bool,
        compact_names: bool,
        pack_siblings: bool,
    ) -> Result<Chains> {
        let mut out = Chains::default();
        for (term, list) in &self.families {
            let mut chains = Vec::new();
            let order =
                OrderedProjection::for_writer(model, *term, list.single_donor, list.len(), |i| {
                    list.get(i).family()
                });
            emit_closed_rows(
                *term,
                list.len(),
                |index| list.get(index),
                &order,
                compact_chains,
                |row| chains.push(row.into()),
            )?;
            if pack_siblings {
                siblings::pack(&mut chains, model.cells_of(*term));
            }
            out.chains.insert(*term, chains);
            out.names
                .insert(*term, self.name_rows(model, *term, list, compact_names)?);
        }
        Ok(out)
    }

    #[cfg(all(test, feature = "verilog"))]
    pub(super) fn append_build_chain_rows(
        mut self,
        model: &Model,
        compact_chains: bool,
        compact_names: bool,
        pack_siblings: bool,
        out: &mut TermGraphs,
    ) -> Result<Self> {
        let mut chains = ChainRowBuilder::default();
        for (term, list) in std::mem::take(&mut self.families) {
            let start = chains.len();
            let order =
                OrderedProjection::for_writer(model, term, list.single_donor, list.len(), |i| {
                    list.get(i).family()
                });
            let retained = if self.compact.contains_key(&term) {
                // Both name geometries are held by the local-mode proof. The
                // mode fold only reads its coverage and the original run count.
                emit_final_closed_rows(term, list, &order, compact_chains, |row| chains.push(row))?;
                None
            } else {
                emit_closed_rows(
                    term,
                    list.len(),
                    |index| list.get(index),
                    &order,
                    compact_chains,
                    |row| chains.push(row),
                )?;
                Some(list)
            };
            if pack_siblings {
                siblings::pack_compact(&mut chains, start, model.cells_of(term));
            }
            let names = if let Some(list) = retained {
                let names = self.name_rows(model, term, &list, compact_names)?;
                self.families.insert(term, list);
                names
            } else {
                self.compact
                    .get_mut(&term)
                    .unwrap()
                    .take_name_rows(model, term)?
            };
            out.append_rows("tg_name", names);
        }
        if chains.len() != 0 {
            out.retain_produced_chains(chains.finish());
        }
        Ok(self)
    }

    fn name_rows(
        &self,
        model: &Model,
        term: TermKey,
        list: &ClosedFamilies,
        compact_names: bool,
    ) -> Result<Vec<Vec<Val>>> {
        if let Some(compact) = self.compact.get(&term) {
            compact.name_rows(model, term)
        } else if compact_names {
            super::cable_runs::packed_compact_link_name_rows(model, term, list, &self.runs[&term])
        } else {
            super::cable_runs::packed_link_name_rows(model, term, list, &self.runs[&term])
        }
    }
}

/// A closed family seen from the term above: the family of a term `P` placed as cells `lo ..
/// lo + k` of its parent (a run of cells of one child, `k` placements), as a family of the
/// parent. One component more on every end and hop cell path, one axis more (size `k`, the
/// placement) on every column. The `link` and `lane` columns do not move with the placement:
/// they name the unit and lane within one placement of `P`.
pub fn lift_family_under(f: &ClosedFamily, lo: i64, k: u64) -> Result<ClosedFamily> {
    let d = f.dim.len();
    let (dim, cell) = if k == 1 {
        (f.dim.clone(), konst(lo, d))
    } else {
        let mut dim = f.dim.clone();
        dim.push(k);
        let mut c = vec![0; d + 1];
        c[d] = 1;
        (dim, AffN { base: lo, coef: c })
    };
    let pad = |a: &AffN| -> AffN {
        let mut coef = a.coef.clone();
        if k != 1 {
            coef.push(0);
        }
        AffN { base: a.base, coef }
    };
    let end = |e: &ChainEnd| ChainEnd {
        ty: e.ty,
        comps: std::iter::once(cell.clone())
            .chain(e.comps.iter().map(pad))
            .collect(),
        pin: pad(&e.pin),
    };
    Ok(ClosedFamily {
        dim,
        link: pad(&f.link),
        lane: pad(&f.lane),
        a: end(&f.a),
        b: end(&f.b),
        hops: f
            .hops
            .iter()
            .map(|h| Hop {
                cell_path: std::iter::once(cell.clone())
                    .chain(h.cell_path.iter().map(pad))
                    .collect(),
                ty: h.ty,
                cable: h.cable,
                pin_in: h.pin_in.as_ref().map(pad),
                pin_out: h.pin_out.as_ref().map(pad),
            })
            .collect(),
    })
}

/// The invariant of a closed family: along every axis of its box, every cell of the path of an
/// end or of a hop, at every level, is a cell of one and the same child term (so the part type
/// of the end and of the hop is one over the family). `Err` names the family, the level and the
/// first two cells that differ. Walks every item: for laws on small designs.
pub fn check_one_part_per_axis(
    src: &dyn ChainSource,
    term: TermKey,
    f: &ClosedFamily,
) -> Result<()> {
    let paths: Vec<(String, &Vec<AffN>)> = std::iter::once(("end a".to_owned(), &f.a.comps))
        .chain(std::iter::once(("end b".to_owned(), &f.b.comps)))
        .chain(
            f.hops
                .iter()
                .enumerate()
                .map(|(i, h)| (format!("hop {i}"), &h.cell_path)),
        )
        .collect();
    let types_of = |comps: &[AffN], at: &[u64]| -> Result<Vec<TermKey>> {
        let mut here = term;
        let mut out = Vec::with_capacity(comps.len());
        for c in comps {
            let idx = c.at(at).map_err(|e| anyhow!("{e}"))?;
            let cells = src.cells(here);
            let child = *cells
                .get(idx as usize)
                .ok_or_else(|| anyhow!("a path names no cell {idx} of term {}", here.0))?;
            out.push(child);
            here = child;
        }
        Ok(out)
    };
    let total = f.uses() as usize;
    for (what, comps) in paths {
        let first = types_of(comps, &vec![0; f.dim.len()])?;
        for n in 1..total {
            let mut at = vec![0u64; f.dim.len()];
            let mut rest = n as u64;
            for (x, d) in f.dim.iter().enumerate() {
                at[x] = rest % d;
                rest /= d;
            }
            let here = types_of(comps, &at)?;
            if here != first {
                bail!(
                    "a closed family of {:?} items spans cells of different parts along its \
                     axes: {what}, item {at:?} crosses {here:?}, item 0 crosses {first:?}",
                    f.dim
                );
            }
        }
    }
    Ok(())
}

/// The two-way pin continuation of a panel term: front pin `k` continues into back pin
/// `mapping[k]`; `None` for a term that is not a panel.
fn passive_across(model: &Model, term: TermKey) -> Option<HashMap<u32, u32>> {
    let row = model.rows.get(&RowKey {
        term,
        table: Table::PassiveMaps,
        key: String::new(),
    })?;
    let list = |name: &str| -> Option<Vec<u32>> {
        row[name]
            .as_array()?
            .iter()
            .map(|v| v.as_u64().map(|n| n as u32))
            .collect()
    };
    let (front, back, mapping) = (list("front")?, list("back")?, list("mapping")?);
    let mut map = HashMap::new();
    for (k, j) in mapping.iter().enumerate() {
        let (f, b) = (*front.get(k)?, *back.get(*j as usize)?);
        map.insert(f, b);
        map.insert(b, f);
    }
    Some(map)
}

/// Push the `tg_chain` rows and the `link` rows of `tg_name` of every term to `out`.
pub fn push_chain_rows(_model: &Model, out: &mut TermGraphs, chains: &Chains) -> Result<()> {
    for rows in chains.chains.values() {
        for row in rows {
            out.push("tg_chain", row.clone());
        }
    }
    for rows in chains.names.values() {
        for row in rows {
            debug_assert_eq!(row.len(), NAME_COLS.len());
            out.push("tg_name", row.clone());
        }
    }
    Ok(())
}

/// The names of the cells along `path` from `term`, joined by `/`.
pub fn name_of(model: &Model, term: TermKey, path: &[u32]) -> Result<String> {
    let mut here = term;
    let mut names = Vec::with_capacity(path.len());
    for step in path {
        let cell = model
            .cells_of(here)
            .get(*step as usize)
            .with_context(|| format!("cell {step} of term {}", here.0))?;
        names.push(cell.name.clone());
        here = cell.child;
    }
    Ok(names.join("/"))
}

#[cfg(test)]
mod tests;
