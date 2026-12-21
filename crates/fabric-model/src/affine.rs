//! Affine families, run-compressed tables, composition and key joins.
//!
//! Pure algebra over `i64` with no dependency on the engine. Every operation works on
//! runs: its work and the size of its result depend on the number of arithmetic
//! runs involved, never on the number of items a box or a table denotes.
//!
//! * [`Aff`]: `value(i, j) = base + step*i + outer*j` over a box `i < n`, `j < m`.
//! * [`Seg`]: a table `x -> table[x]` stored as maximal arithmetic runs
//!   ([`compress_table`], [`compress_iter`], [`lookup`]).
//! * [`compose`]: `g(i, j) = table[f(i, j)]`, split into affine pieces on sub-boxes.
//! * [`match_keys`]: the equi-join of two affine key families.
//!
//! Arithmetic is checked (intermediate values are `i128`, results are narrowed with a
//! check): an overflow is [`AffineError::Overflow`], never a wrap. Empty boxes, steps
//! of 0, negative steps and non-injective maps are all defined.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

thread_local! {
    static ENUMERATED: Cell<u64> = const { Cell::new(0) };
    static RESIDUES: Cell<u64> = const { Cell::new(0) };
}

/// Residue classes the join solver has split on this thread, ever: the tuples of residues
/// (mod the smallest coefficient) of a join with three or more live axes and no unit
/// coefficient. Bounded by the strides, never by an axis length; the counter only grows.
pub fn residue_classes() -> u64 {
    RESIDUES.with(|c| c.get())
}

/// Axis values the library has enumerated one by one on this thread, ever. No kernel does
/// per-index work any more (the join of three or more axes with no unit coefficient splits by
/// residue classes, [`residue_classes`]; a key on three or more axes is a slab per table
/// run), so this stays 0; it is kept so callers can assert it. The counter only grows, so a
/// test reads it before and after a call and compares the difference.
pub fn enumerated_values() -> u64 {
    ENUMERATED.with(|c| c.get())
}

/// An error of the affine algebra.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AffineError {
    /// A value, step or count does not fit its integer type.
    #[error("affine arithmetic overflow")]
    Overflow,
    /// `compose` found keys outside the table (use [`compose_partial`] to get the holes).
    #[error("affine composition leaves keys outside the table")]
    Unmapped,
    /// `match_keys_multi` got column lists of different lengths.
    #[error("key join column lists differ in length")]
    ColumnCount,
    /// A segment list has overlapping keys (see [`normalise_segs`]).
    #[error("segments overlap")]
    Overlap,
    /// Origin, dimension, coefficient or stride lists of different lengths, or a strided
    /// box outside its box.
    #[error("affine shapes disagree")]
    Shape,
}

type R<T> = Result<T, AffineError>;

fn mul(a: i128, b: i128) -> R<i128> {
    a.checked_mul(b).ok_or(AffineError::Overflow)
}
fn add(a: i128, b: i128) -> R<i128> {
    a.checked_add(b).ok_or(AffineError::Overflow)
}
fn sub(a: i128, b: i128) -> R<i128> {
    a.checked_sub(b).ok_or(AffineError::Overflow)
}
fn narrow(x: i128) -> R<i64> {
    i64::try_from(x).map_err(|_| AffineError::Overflow)
}
fn narrow_u(x: i128) -> R<u64> {
    u64::try_from(x).map_err(|_| AffineError::Overflow)
}

/// `value(i, j) = base + step*i + outer*j` (`i < n` inner, `j < m` outer).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Aff {
    pub base: i64,
    pub step: i64,
    pub outer: i64,
}

impl Aff {
    /// The value at `(i, j)`, checked.
    pub fn at(&self, i: u64, j: u64) -> R<i64> {
        let v = add(
            add(self.base as i128, mul(self.step as i128, i as i128)?)?,
            mul(self.outer as i128, j as i128)?,
        )?;
        narrow(v)
    }

    /// The least and greatest value over the box `i < n`, `j < m` (the corners), checked;
    /// `None` for an empty box.
    pub fn bounds(&self, n: u64, m: u64) -> R<Option<(i64, i64)>> {
        if n == 0 || m == 0 {
            return Ok(None);
        }
        let si = mul(self.step as i128, (n - 1) as i128)?;
        let so = mul(self.outer as i128, (m - 1) as i128)?;
        let lo = add(add(self.base as i128, si.min(0))?, so.min(0))?;
        let hi = add(add(self.base as i128, si.max(0))?, so.max(0))?;
        Ok(Some((narrow(lo)?, narrow(hi)?)))
    }

    /// Whether an index in this box maps to `key`. Test the bounded lattice
    /// directly, including when opposite signed axes cancel.
    pub fn contains_key(&self, n: u64, m: u64, key: i64) -> R<bool> {
        if n == 0 || m == 0 {
            return Ok(false);
        }
        let offset = i128::from(key) - i128::from(self.base);
        let along = |step: i64, count: u64| {
            let step = i128::from(step);
            offset % step == 0 && (0..i128::from(count)).contains(&(offset / step))
        };
        match (self.step, self.outer) {
            (0, 0) => Ok(offset == 0),
            (step, 0) => Ok(along(step, n)),
            (0, outer) => Ok(along(outer, m)),
            (step, outer) => Ok(lattice(
                i128::from(step),
                i128::from(outer),
                offset,
                (0, i128::from(n - 1)),
                (0, i128::from(m - 1)),
            )?
            .is_some()),
        }
    }
}

/// A table piece: `x` in `[lo, lo+n)` maps to `base + step*(x-lo)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Seg {
    pub lo: i64,
    pub n: u64,
    pub base: i64,
    pub step: i64,
}

impl Seg {
    /// One past the last key, as `i128`.
    pub fn end(&self) -> i128 {
        self.lo as i128 + self.n as i128
    }
    fn value_at(&self, x: i128) -> R<i128> {
        add(
            self.base as i128,
            mul(self.step as i128, sub(x, self.lo as i128)?)?,
        )
    }
}

/// Compress a sequence (`table[x]` for `x = 0, 1, ...`) into arithmetic runs, greedy from
/// the left (an arithmetic sequence of any length is one segment). A step that does not fit
/// `i64` ends the run. Segments are ordered by `lo`, disjoint, `n > 0`, and a one-item
/// segment has step 0.
pub fn compress_iter<I: IntoIterator<Item = i64>>(values: I) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    let mut cur: Option<Seg> = None;
    let mut x: i64 = 0;
    for v in values {
        match cur.as_mut() {
            None => {
                cur = Some(Seg {
                    lo: x,
                    n: 1,
                    base: v,
                    step: 0,
                });
            }
            Some(s) => {
                if s.n == 1 {
                    if let Some(d) = v.checked_sub(s.base) {
                        s.step = d;
                        s.n = 2;
                    } else {
                        out.push(*s);
                        *s = Seg {
                            lo: x,
                            n: 1,
                            base: v,
                            step: 0,
                        };
                    }
                } else if s.base as i128 + s.step as i128 * s.n as i128 == v as i128 {
                    s.n += 1;
                } else {
                    out.push(*s);
                    *s = Seg {
                        lo: x,
                        n: 1,
                        base: v,
                        step: 0,
                    };
                }
            }
        }
        x += 1;
    }
    out.extend(cur);
    out
}

/// [`compress_iter`] over a slice.
pub fn compress_table(table: &[i64]) -> Vec<Seg> {
    compress_iter(table.iter().copied())
}

/// `table[x]` by binary search; `None` outside the segments (or on overflow of a hand-made one).
pub fn lookup(segs: &[Seg], x: i64) -> Option<i64> {
    let (_, _, seg) = container(segs, x as i128);
    narrow(seg?.value_at(x as i128).ok()?).ok()
}

const NEG: i128 = i128::MIN / 4;
const POS: i128 = i128::MAX / 4;

/// The maximal interval `[cl, ch)` around `v` that is one segment (`Some`) or one gap.
fn container(segs: &[Seg], v: i128) -> (i128, i128, Option<&Seg>) {
    let idx = segs.partition_point(|s| (s.lo as i128) <= v);
    if idx > 0 {
        let s = &segs[idx - 1];
        if v < s.end() {
            return (s.lo as i128, s.end(), Some(s));
        }
    }
    let cl = if idx > 0 { segs[idx - 1].end() } else { NEG };
    let ch = if idx < segs.len() {
        segs[idx].lo as i128
    } else {
        POS
    };
    (cl, ch, None)
}

/// A sub-box of the composed box, `i0..i0+n` by `j0..j0+m`, with no image (outside the table).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hole {
    pub i0: u64,
    pub n: u64,
    pub j0: u64,
    pub m: u64,
}

/// A sub-box `i0..i0+n` by `j0..j0+m` on which `g` is affine: `g(i0+i', j0+j') =
/// image.base + image.step*i' + image.outer*j'` (a size-1 axis has step 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Piece {
    pub i0: u64,
    pub n: u64,
    pub j0: u64,
    pub m: u64,
    pub image: Aff,
}

impl Piece {
    /// The least and greatest image value over the sub-box (the corners).
    pub fn bounds(&self) -> R<(i64, i64)> {
        Ok(self
            .image
            .bounds(self.n, self.m)?
            .expect("pieces are non-empty"))
    }
    fn transposed(self) -> Piece {
        Piece {
            i0: self.j0,
            n: self.m,
            j0: self.i0,
            m: self.n,
            image: Aff {
                base: self.image.base,
                step: self.image.outer,
                outer: self.image.step,
            },
        }
    }
}

impl Hole {
    fn transposed(self) -> Hole {
        Hole {
            i0: self.j0,
            n: self.m,
            j0: self.i0,
            m: self.n,
        }
    }
}

#[derive(Default)]
struct Out {
    pieces: Vec<Piece>,
    holes: Vec<Hole>,
}

impl Out {
    /// A box on which the keys start at `v` in `seg` (or have no image).
    #[allow(clippy::too_many_arguments)]
    fn emit(
        &mut self,
        seg: Option<&Seg>,
        v: i128,
        step: i128,
        outer: i128,
        i0: u64,
        n: u64,
        j0: u64,
        m: u64,
    ) -> R<()> {
        match seg {
            None => self.holes.push(Hole { i0, n, j0, m }),
            Some(s) => {
                let base = narrow(s.value_at(v)?)?;
                let st = if n == 1 {
                    0
                } else {
                    narrow(mul(s.step as i128, step)?)?
                };
                let ou = if m == 1 {
                    0
                } else {
                    narrow(mul(s.step as i128, outer)?)?
                };
                // every value of the sub-box must fit (the corners are the extremes)
                Aff {
                    base,
                    step: st,
                    outer: ou,
                }
                .bounds(n, m)?;
                self.pieces.push(Piece {
                    i0,
                    n,
                    j0,
                    m,
                    image: Aff {
                        base,
                        step: st,
                        outer: ou,
                    },
                });
            }
        }
        Ok(())
    }
}

/// Visit the maximal runs of `v0 + s*t` (`s != 0`, `t < c`) that stay in one container.
fn split_1d<F>(segs: &[Seg], v0: i128, s: i128, c: u64, mut cb: F) -> R<()>
where
    F: FnMut(u64, u64, i128, Option<&Seg>) -> R<()>,
{
    let mut t = 0u64;
    while t < c {
        let v = add(v0, mul(s, t as i128)?)?;
        let (cl, ch, seg) = container(segs, v);
        let run = if s > 0 {
            if ch == POS {
                i128::MAX
            } else {
                (ch - 1 - v) / s + 1
            }
        } else if cl == NEG {
            i128::MAX
        } else {
            (v - cl) / (-s) + 1
        };
        let len = run.min((c - t) as i128) as u64;
        cb(t, len, v, seg)?;
        t += len;
    }
    Ok(())
}

fn compose_core(f: Aff, n: u64, m: u64, segs: &[Seg], out: &mut Out) -> R<()> {
    if n == 0 || m == 0 {
        return Ok(());
    }
    let base = f.base as i128;
    let s = if n == 1 { 0 } else { f.step as i128 };
    let o = if m == 1 { 0 } else { f.outer as i128 };
    if s == 0 && o == 0 {
        let (_, _, seg) = container(segs, base);
        return out.emit(seg, base, 0, 0, 0, n, 0, m);
    }
    if o == 0 {
        return split_1d(segs, base, s, n, |t, len, v, seg| {
            out.emit(seg, v, s, 0, t, len, 0, m)
        });
    }
    if s == 0 {
        return split_1d(segs, base, o, m, |t, len, v, seg| {
            out.emit(seg, v, 0, o, 0, n, t, len)
        });
    }
    // Both axes live: rows along the axis whose row span is smaller.
    let span_i = mul(s.abs(), (n - 1) as i128)?;
    let span_j = mul(o.abs(), (m - 1) as i128)?;
    if span_i > span_j {
        let mut tout = Out::default();
        let ft = Aff {
            base: f.base,
            step: f.outer,
            outer: f.step,
        };
        compose_rows(ft, m, n, segs, &mut tout)?;
        out.pieces
            .extend(tout.pieces.into_iter().map(Piece::transposed));
        out.holes
            .extend(tout.holes.into_iter().map(Hole::transposed));
        return Ok(());
    }
    compose_rows(f, n, m, segs, out)
}

/// Both steps nonzero: rows are `j`, a row is the interval of `i`.
fn compose_rows(f: Aff, n: u64, m: u64, segs: &[Seg], out: &mut Out) -> R<()> {
    let base = f.base as i128;
    let s = f.step as i128;
    let o = f.outer as i128;
    let span = mul(s, (n - 1) as i128)?;
    let (lo_off, hi_off) = (span.min(0), span.max(0));
    let mut j = 0u64;
    while j < m {
        let b = add(base, mul(o, j as i128)?)?;
        let rlo = add(b, lo_off)?;
        let rhi = add(b, hi_off)?;
        let (cl, ch, seg) = container(segs, rlo);
        if rhi < ch || ch == POS {
            let extra = if o > 0 {
                if ch == POS {
                    i128::MAX / 2
                } else {
                    (ch - 1 - rhi) / o
                }
            } else if cl == NEG {
                i128::MAX / 2
            } else {
                (rlo - cl) / (-o)
            };
            let cnt = (extra + 1).min((m - j) as i128) as u64;
            out.emit(seg, b, s, o, 0, n, j, cnt)?;
            j += cnt;
        } else {
            split_1d(segs, b, s, n, |t, len, v, sg| {
                out.emit(sg, v, s, 0, t, len, j, 1)
            })?;
            j += 1;
        }
    }
    Ok(())
}

/// Merge pieces that continue each other along `j` (same `i` range, adjacent `j` ranges,
/// linear image), whatever their order in the list.
fn merge_j(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::with_capacity(pieces.len());
    let mut last: HashMap<(u64, u64, i64), usize> = HashMap::new();
    for p in pieces {
        let key = (p.i0, p.n, p.image.step);
        if let Some(&idx) = last.get(&key) {
            let q = out[idx];
            if q.j0 + q.m == p.j0 {
                let outer = if q.m == 1 {
                    let d = p.image.base as i128 - q.image.base as i128;
                    (p.m == 1 || p.image.outer as i128 == d).then_some(d)
                } else {
                    let expect = q.image.base as i128 + q.image.outer as i128 * q.m as i128;
                    (p.image.base as i128 == expect && (p.m == 1 || p.image.outer == q.image.outer))
                        .then_some(q.image.outer as i128)
                };
                if let Some(Ok(outer)) = outer.map(narrow) {
                    out[idx].m += p.m;
                    out[idx].image.outer = outer;
                    continue;
                }
            }
        }
        last.insert(key, out.len());
        out.push(p);
    }
    out
}

/// `g(i, j) = table[f(i, j)]` over the box `i < n`, `j < m`: the mapped sub-boxes (each
/// covered once, `g` affine on each) and the holes (keys outside the table). Work and result
/// size depend on the number of table runs crossed, not on `n*m`. Adjacent pieces that
/// continue each other are merged along both axes.
pub fn compose_partial(f: Aff, n: u64, m: u64, segs: &[Seg]) -> R<(Vec<Piece>, Vec<Hole>)> {
    let mut out = Out::default();
    compose_core(f, n, m, segs, &mut out)?;
    Ok((merge_pieces(out.pieces), out.holes))
}

/// [`compose_partial`] that refuses holes: [`AffineError::Unmapped`] when any key of the
/// box is outside the table.
pub fn compose(f: Aff, n: u64, m: u64, segs: &[Seg]) -> R<Vec<Piece>> {
    let (pieces, holes) = compose_partial(f, n, m, segs)?;
    if holes.is_empty() {
        Ok(pieces)
    } else {
        Err(AffineError::Unmapped)
    }
}

/// One of the four index axes of a join; the slot of an axis is its position in
/// [`AxisId::ALL`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisId {
    /// Inner index of the first family.
    AI,
    /// Outer index of the first family.
    AJ,
    /// Inner index of the second family.
    BK,
    /// Outer index of the second family.
    BL,
}

impl AxisId {
    /// The four axes in slot order.
    pub const ALL: [AxisId; 4] = [AxisId::AI, AxisId::AJ, AxisId::BK, AxisId::BL];
    /// The slot (0..4) of the axis.
    pub fn slot(self) -> usize {
        self as usize
    }
}

/// A part of the equi-join of key families. Four parameters `t[0..N]` range over
/// `0..count[y]`; the index on axis `x` (slot order `i, j, k, l`) is
/// `start[x] + sum_y coef[x][y] * t[y]`. A product axis has its own parameter
/// (`coef[x][x] = 1`); axes that advance together share one (a zipped pair has
/// `coef[q][p] = stride`, `count[q] = 1`); an axis fixed by the others (a column index that
/// is `base + 16*row + col`) has `count = 1` and a coefficient on each of their parameters.
/// The key is equal on every tuple. The parts of one join are disjoint and their union is
/// exactly the join; no count is ever materialised ([`Match::tuples`] multiplies).
/// (Coefficients of a parameter with `count = 1` are reported as 0.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchN<const N: usize> {
    pub count: [u64; N],
    pub start: [u64; N],
    pub coef: [[i64; N]; N],
}

/// The join part of two 2-D families: four parameters (slots `i, j, k, l`).
pub type Match = MatchN<4>;

/// The join part of two 3-D families: six parameters (slots `i, j, k` of the first family,
/// then `i, j, k` of the second).
pub type Match6 = MatchN<6>;

impl<const N: usize> MatchN<N> {
    /// The index in slot `x` at parameters `t` (`t[y] < count[y]`), as an `i128` so a caller
    /// can see a value outside the box (never produced by the library).
    pub fn index_slot(&self, x: usize, t: [u64; N]) -> i128 {
        let mut v = self.start[x] as i128;
        for y in 0..N {
            v += self.coef[x][y] as i128 * t[y] as i128;
        }
        v
    }
    /// All slot indices at parameters `t`.
    pub fn slots(&self, t: [u64; N]) -> [i128; N] {
        std::array::from_fn(|x| self.index_slot(x, t))
    }
    /// Number of tuples (`None` if it exceeds `u128`), without enumerating them.
    pub fn tuples(&self) -> Option<u128> {
        self.count
            .iter()
            .try_fold(1u128, |a, &c| a.checked_mul(c as u128))
    }
}

impl Match {
    /// The index on axis `id` at parameters `t` (`t[y] < count[y]`).
    pub fn index(&self, id: AxisId, t: [u64; 4]) -> i128 {
        self.index_slot(id.slot(), t)
    }
    /// The tuple `(i, j, k, l)` at parameters `t`.
    pub fn tuple(&self, t: [u64; 4]) -> [i128; 4] {
        self.slots(t)
    }
}

/// A map from new parameters to old: `old[x] = start[x] + sum_y coef[x][y] * new[y]`,
/// `new[y] < count[y]`; any number of parameters.
#[derive(Clone)]
struct Frame {
    start: Vec<i128>,
    count: Vec<u64>,
    coefficients: Vec<i128>,
}

impl Frame {
    fn identity(count: &[u64]) -> Frame {
        let n = count.len();
        let mut coefficients = vec![0; n * n];
        for x in 0..n {
            coefficients[x * n + x] = 1;
        }
        Frame {
            start: vec![0; n],
            count: count.to_vec(),
            coefficients,
        }
    }

    fn row(&self, axis: usize) -> &[i128] {
        let width = self.count.len();
        &self.coefficients[axis * width..(axis + 1) * width]
    }

    fn row_mut(&mut self, axis: usize) -> &mut [i128] {
        let width = self.count.len();
        &mut self.coefficients[axis * width..(axis + 1) * width]
    }
    /// `self(inner(t))`: `inner` maps its own parameters to the parameters of `self`.
    fn then(&self, inner: &Frame) -> R<Frame> {
        let n = self.count.len();
        let mut out = Frame {
            start: vec![0; n],
            count: inner.count.clone(),
            coefficients: vec![0; n * inner.count.len()],
        };
        for x in 0..n {
            let mut start = self.start[x];
            for (y, &outer) in self
                .row(x)
                .iter()
                .enumerate()
                .filter(|&(_, &step)| step != 0)
            {
                start = add(start, mul(outer, inner.start[y])?)?;
                for (output, &step) in out.row_mut(x).iter_mut().zip(inner.row(y)) {
                    if step != 0 {
                        *output = add(*output, mul(outer, step)?)?;
                    }
                }
            }
            out.start[x] = start;
        }
        Ok(out)
    }
    fn into_dyn(self) -> R<MatchD> {
        let n = self.count.len();
        let mut m = MatchD {
            count: Vec::new(),
            start: vec![0; n],
            coef: vec![vec![0; n]; n],
        };
        for x in 0..n {
            m.start[x] = narrow_u(self.start[x])?;
            for y in 0..n {
                m.coef[x][y] = if self.count[y] > 1 {
                    narrow(self.row(x)[y])?
                } else {
                    0
                };
            }
        }
        m.count = self.count;
        Ok(m)
    }
}

/// A part of a join with any number of slots (the runtime-sized [`MatchN`]): parameters
/// `t[0..n]` range over `0..count[y]` and the index in slot `x` is
/// `start[x] + sum_y coef[x][y] * t[y]`. Slot order: the axes of the first family, then the
/// axes of the second.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatchD {
    pub count: Vec<u64>,
    pub start: Vec<u64>,
    pub coef: Vec<Vec<i64>>,
}

impl MatchD {
    /// The index in slot `x` at parameters `t`, as `i128`.
    pub fn index_slot(&self, x: usize, t: &[u64]) -> i128 {
        let mut v = self.start[x] as i128;
        for (c, &ty) in self.coef[x].iter().zip(t) {
            v += *c as i128 * ty as i128;
        }
        v
    }
    /// All slot indices at parameters `t`.
    pub fn slots(&self, t: &[u64]) -> Vec<i128> {
        (0..self.start.len())
            .map(|x| self.index_slot(x, t))
            .collect()
    }
    /// Number of tuples (`None` if it exceeds `u128`), without enumerating them.
    pub fn tuples(&self) -> Option<u128> {
        self.count
            .iter()
            .try_fold(1u128, |a, &c| a.checked_mul(c as u128))
    }
    /// The same part as a fixed-size [`MatchN`]; `None` if the slot count is not `N`.
    pub fn to_fixed<const N: usize>(&self) -> Option<MatchN<N>> {
        if self.count.len() != N {
            return None;
        }
        Some(MatchN {
            count: self.count.clone().try_into().ok()?,
            start: self.start.clone().try_into().ok()?,
            coef: std::array::from_fn(|x| std::array::from_fn(|y| self.coef[x][y])),
        })
    }
}

/// One live term of an equation `sum coef * t[slot] = c`, `t[slot]` in `0..ext`.
#[derive(Clone, Copy)]
struct Term {
    slot: usize,
    coef: i128,
    ext: u64,
}

fn floor_div(a: i128, b: i128) -> i128 {
    let q = a / b;
    if (a % b != 0) && ((a < 0) != (b < 0)) {
        q - 1
    } else {
        q
    }
}
fn ceil_div(a: i128, b: i128) -> i128 {
    -floor_div(-a, b)
}

/// Inverse of `a` modulo `m` (`m >= 2`, `gcd(a, m) = 1`), in `[0, m)`.
fn inv_mod(a: i128, m: i128) -> i128 {
    let (mut r0, mut r1) = (m, a.rem_euclid(m));
    let (mut t0, mut t1) = (0i128, 1i128);
    while r1 != 0 {
        let q = r0 / r1;
        (r0, r1) = (r1, r0 - q * r1);
        (t0, t1) = (t1, t0 - q * t1);
    }
    t0.rem_euclid(m)
}

fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Solutions of `cp*x + cq*y = c` with `x` in `[xl, xh]`, `y` in `[yl, yh]` (`cp, cq != 0`):
/// `x = sx + kx*s`, `y = sy + ky*s` for `s` in `0..count`.
struct Line {
    sx: i128,
    kx: i128,
    sy: i128,
    ky: i128,
    count: i128,
}

fn lattice(cp: i128, cq: i128, c: i128, rx: (i128, i128), ry: (i128, i128)) -> R<Option<Line>> {
    let c = sub(sub(c, mul(cp, rx.0)?)?, mul(cq, ry.0)?)?;
    let (nx, ny) = (rx.1 - rx.0 + 1, ry.1 - ry.0 + 1);
    let g = gcd(cp, cq);
    if c % g != 0 {
        return Ok(None);
    }
    let (cp1, cq1, c1) = (cp / g, cq / g, c / g);
    let md = cq1.abs();
    let x0 = if md == 1 {
        0
    } else {
        mul(c1.rem_euclid(md), inv_mod(cp1, md))?.rem_euclid(md)
    };
    let num = sub(c1, mul(cp1, x0)?)?;
    debug_assert_eq!(num % cq1, 0);
    let y0 = num / cq1;
    let (kx, ky) = (cq1, -cp1);
    let range = |v0: i128, k: i128, n: i128| {
        if k > 0 {
            (ceil_div(-v0, k), floor_div(n - 1 - v0, k))
        } else {
            (ceil_div(n - 1 - v0, k), floor_div(-v0, k))
        }
    };
    let (l1, h1) = range(x0, kx, nx);
    let (l2, h2) = range(y0, ky, ny);
    let (tlo, thi) = (l1.max(l2), h1.min(h2));
    if tlo > thi {
        return Ok(None);
    }
    Ok(Some(Line {
        sx: add(rx.0, add(x0, mul(kx, tlo)?)?)?,
        kx,
        sy: add(ry.0, add(y0, mul(ky, tlo)?)?)?,
        ky,
        count: thi - tlo + 1,
    }))
}

/// `v` in `[0, ext-1]` with `c*v >= r`, as an interval (`lo > hi` is empty).
fn ge_iv(c: i128, r: i128, ext: u64) -> (i128, i128) {
    if c > 0 {
        (ceil_div(r, c), ext as i128 - 1)
    } else {
        (0, floor_div(r, c))
    }
}
/// `v` in `[0, ext-1]` with `c*v <= r`.
fn le_iv(c: i128, r: i128, ext: u64) -> (i128, i128) {
    if c > 0 {
        (0, floor_div(r, c))
    } else {
        (ceil_div(r, c), ext as i128 - 1)
    }
}
fn meet(a: (i128, i128), b: (i128, i128), ext: u64) -> (i128, i128) {
    (a.0.max(b.0).max(0), a.1.min(b.1).min(ext as i128 - 1))
}

fn set_fixed(f: &mut Frame, slot: usize, v: i128) {
    f.start[slot] = v;
    f.count[slot] = 1;
}

/// The two-axis solution: a lattice line.
fn solve_two(t: [Term; 2], c: i128, fr: &Frame, out: &mut Vec<Frame>) -> R<()> {
    let [p, q] = t;
    let rng = |t: Term| (0, t.ext as i128 - 1);
    if let Some(l) = lattice(p.coef, q.coef, c, rng(p), rng(q))? {
        let mut f = fr.clone();
        f.start[p.slot] = l.sx;
        f.count[p.slot] = narrow_u(l.count)?;
        f.row_mut(p.slot)[p.slot] = l.kx;
        f.start[q.slot] = l.sy;
        f.count[q.slot] = 1;
        f.row_mut(q.slot)[q.slot] = 0;
        f.row_mut(q.slot)[p.slot] = l.ky;
        out.push(f);
    }
    Ok(())
}

/// An even number (four or more) of terms forming pairs of equal and opposite coefficients,
/// no magnitude shared by more than one pair: `k1*(x1-y1) + k2*(x2-y2) + ... = c`, largest
/// magnitude first.
fn pairs_of(terms: &[Term]) -> Option<Vec<(Term, Term)>> {
    if terms.len() < 4 || terms.len() % 2 != 0 {
        return None;
    }
    let mut pairs: Vec<(Term, Term)> = Vec::new();
    let mut used = vec![false; terms.len()];
    for a in 0..terms.len() {
        if used[a] {
            continue;
        }
        let b = (a + 1..terms.len()).find(|&b| !used[b] && terms[b].coef == -terms[a].coef)?;
        let same = terms
            .iter()
            .filter(|t| t.coef.abs() == terms[a].coef.abs())
            .count();
        if same != 2 {
            return None;
        }
        used[a] = true;
        used[b] = true;
        pairs.push((terms[a], terms[b]));
    }
    pairs.sort_by_key(|p| std::cmp::Reverse(p.0.coef.abs()));
    Some(pairs)
}

/// For a difference `u = x - y`, the pair is the diagonal `x = max(0,u) + t`, `y = x - u`.
fn set_diag(f: &mut Frame, x: Term, y: Term, u: i128) {
    let x0 = u.max(0);
    let y0 = x0 - u;
    let cnt = (x.ext as i128 - x0).min(y.ext as i128 - y0);
    f.start[x.slot] = x0;
    f.count[x.slot] = cnt as u64;
    f.start[y.slot] = y0;
    f.count[y.slot] = 1;
    f.row_mut(y.slot)[y.slot] = 0;
    f.row_mut(y.slot)[x.slot] = 1;
}

fn solve_pairs(pairs: &[(Term, Term)], c: i128, fr: &Frame, out: &mut Vec<Frame>) -> R<()> {
    let r = |x: Term, y: Term| (-(y.ext as i128 - 1), x.ext as i128 - 1);
    if pairs.len() == 2 {
        let [(x1, y1), (x2, y2)] = [pairs[0], pairs[1]];
        let Some(l) = lattice(x1.coef, x2.coef, c, r(x1, y1), r(x2, y2))? else {
            return Ok(());
        };
        for s in 0..narrow_u(l.count)? {
            let u1 = add(l.sx, mul(l.kx, s as i128)?)?;
            let u2 = add(l.sy, mul(l.ky, s as i128)?)?;
            let mut f = fr.clone();
            set_diag(&mut f, x1, y1, u1);
            set_diag(&mut f, x2, y2, u2);
            out.push(f);
        }
        return Ok(());
    }
    // three or more pairs: the first pair's difference takes each value the others can balance
    let (x, y) = pairs[0];
    let (mut mn, mut mx) = (0i128, 0i128);
    for &(px, py) in &pairs[1..] {
        let (lo, hi) = r(px, py);
        let (u, v) = (mul(px.coef, lo)?, mul(px.coef, hi)?);
        mn = add(mn, u.min(v))?;
        mx = add(mx, u.max(v))?;
    }
    let (lo, hi) = r(x, y);
    let iv = meet_range(
        ge_iv_range(x.coef, sub(c, mx)?, lo, hi),
        le_iv_range(x.coef, sub(c, mn)?, lo, hi),
    );
    for u in iv.0..=iv.1 {
        let mut f = fr.clone();
        set_diag(&mut f, x, y, u);
        solve_pairs(&pairs[1..], sub(c, mul(x.coef, u)?)?, &f, out)?;
    }
    Ok(())
}

/// `v` in `[lo, hi]` with `c*v >= r`.
fn ge_iv_range(c: i128, r: i128, lo: i128, hi: i128) -> (i128, i128) {
    if c > 0 {
        (ceil_div(r, c).max(lo), hi)
    } else {
        (lo, floor_div(r, c).min(hi))
    }
}
/// `v` in `[lo, hi]` with `c*v <= r`.
fn le_iv_range(c: i128, r: i128, lo: i128, hi: i128) -> (i128, i128) {
    if c > 0 {
        (lo, floor_div(r, c).min(hi))
    } else {
        (ceil_div(r, c).max(lo), hi)
    }
}
fn meet_range(a: (i128, i128), b: (i128, i128)) -> (i128, i128) {
    (a.0.max(b.0), a.1.min(b.1))
}

struct Slab<'a> {
    z: Term,
    c: i128,
    rest: &'a [Term],
    mn: Vec<i128>,
    mx: Vec<i128>,
}

impl Slab<'_> {
    fn leaf(&self, f: &Frame, out: &mut Vec<Frame>) -> R<()> {
        let z = self.z;
        let mut g = f.clone();
        let mut t = self.c;
        for x in self.rest {
            t = sub(t, mul(x.coef, g.start[x.slot])?)?;
        }
        g.start[z.slot] = mul(z.coef, t)?;
        g.count[z.slot] = 1;
        g.row_mut(z.slot)[z.slot] = 0;
        for x in self.rest {
            g.row_mut(z.slot)[x.slot] = -z.coef * x.coef;
        }
        out.push(g);
        Ok(())
    }

    fn fixed(
        &self,
        k: usize,
        v: i128,
        lo: i128,
        hi: i128,
        f: &Frame,
        out: &mut Vec<Frame>,
    ) -> R<()> {
        let x = self.rest[k];
        let mut g = f.clone();
        set_fixed(&mut g, x.slot, v);
        let d = mul(x.coef, v)?;
        self.rec(k + 1, sub(lo, d)?, sub(hi, d)?, &g, out)
    }

    /// Boxes of the rest axes from position `k` on with `lo <= sum coef*x <= hi`.
    fn rec(&self, k: usize, lo: i128, hi: i128, f: &Frame, out: &mut Vec<Frame>) -> R<()> {
        if k == self.rest.len() {
            if lo <= 0 && 0 <= hi {
                self.leaf(f, out)?;
            }
            return Ok(());
        }
        let x = self.rest[k];
        let (lmn, lmx) = (self.mn[k + 1], self.mx[k + 1]);
        let ext = x.ext;
        let overlap = meet(
            ge_iv(x.coef, sub(lo, lmx)?, ext),
            le_iv(x.coef, sub(hi, lmn)?, ext),
            ext,
        );
        if overlap.0 > overlap.1 {
            return Ok(());
        }
        let inside = meet(
            ge_iv(x.coef, sub(lo, lmn)?, ext),
            le_iv(x.coef, sub(hi, lmx)?, ext),
            ext,
        );
        let has_inside = inside.0 <= inside.1;
        let left_end = if has_inside {
            (inside.0 - 1).min(overlap.1)
        } else {
            overlap.1
        };
        for v in overlap.0..=left_end {
            self.fixed(k, v, lo, hi, f, out)?;
        }
        if has_inside {
            let mut g = f.clone();
            g.start[x.slot] = inside.0;
            g.count[x.slot] = narrow_u(inside.1 - inside.0 + 1)?;
            self.leaf(&g, out)?;
            for v in (inside.1 + 1).max(overlap.0)..=overlap.1 {
                self.fixed(k, v, lo, hi, f, out)?;
            }
        }
        Ok(())
    }
}

/// Three or four live axes with a unit-coefficient axis `z`: `z` is determined by the others
/// (`z = coef_z * (c - T)`), so the join is the set of other-axis tuples whose weighted sum
/// `T` lies in a slab. The slab is cut into boxes digit by digit: the values of the
/// largest-coefficient axis whose whole sub-box is inside are one box; the partially
/// overlapping values are fixed one by one and recursed.
fn solve_slab(z: Term, rest: &[Term], c: i128, fr: &Frame, out: &mut Vec<Frame>) -> R<()> {
    let ez = z.ext as i128 - 1;
    let (lo, hi) = if z.coef == 1 {
        (c - ez, c)
    } else {
        (c, c + ez)
    };
    let n = rest.len();
    let mut mn = vec![0i128; n + 1];
    let mut mx = vec![0i128; n + 1];
    for k in (0..n).rev() {
        let span = mul(rest[k].coef, rest[k].ext as i128 - 1)?;
        mn[k] = add(mn[k + 1], span.min(0))?;
        mx[k] = add(mx[k + 1], span.max(0))?;
    }
    Slab { z, c, rest, mn, mx }.rec(0, lo, hi, fr, out)
}

fn solve_into(terms: &[Term], c: i128, fr: &Frame, out: &mut Vec<Frame>) -> R<()> {
    match terms.len() {
        0 => {
            if c == 0 {
                out.push(fr.clone());
            }
        }
        1 => {
            let t = terms[0];
            if c % t.coef == 0 {
                let x = c / t.coef;
                if x >= 0 && x < t.ext as i128 {
                    let mut f = fr.clone();
                    set_fixed(&mut f, t.slot, x);
                    out.push(f);
                }
            }
        }
        2 => solve_two([terms[0], terms[1]], c, fr, out)?,
        _ => {
            if let Some(pairs) = pairs_of(terms) {
                return solve_pairs(&pairs, c, fr, out);
            }
            let z = terms
                .iter()
                .filter(|t| t.coef.abs() == 1)
                .max_by_key(|t| t.ext)
                .copied();
            if let Some(z) = z {
                let mut rest: Vec<Term> =
                    terms.iter().filter(|t| t.slot != z.slot).copied().collect();
                rest.sort_by_key(|t| std::cmp::Reverse(t.coef.abs()));
                return solve_slab(z, &rest, c, fr, out);
            }
            // No unit coefficient and not paired: divide out the common factor (a unit may
            // appear and the slab applies), else split by residue classes of the smallest
            // coefficient.
            let g = terms.iter().fold(0i128, |a, t| gcd(a, t.coef));
            if c % g != 0 {
                return Ok(());
            }
            if g > 1 {
                let scaled: Vec<Term> = terms
                    .iter()
                    .map(|t| Term {
                        coef: t.coef / g,
                        ..*t
                    })
                    .collect();
                return solve_into(&scaled, c / g, fr, out);
            }
            solve_residues(terms, c, fr, out)?;
        }
    }
    Ok(())
}

/// Three or more live axes, no unit coefficient, no common factor: take the axis `z` with the
/// smallest coefficient magnitude `m`; split every other axis whose coefficient is not a
/// multiple of `m` into residue classes mod `m` (`x = r + m*q`), keep the residue tuples
/// that make the equation divisible by `m`, and solve each in the quotient variables, where
/// `z` has a unit coefficient (a slab). The number of classes is bounded by the strides
/// (`m` to the number of split axes), never by an axis length ([`residue_classes`] counts
/// them); `fr` must be the identity frame.
fn solve_residues(terms: &[Term], c: i128, fr: &Frame, out: &mut Vec<Frame>) -> R<()> {
    let zi = (0..terms.len())
        .min_by_key(|&i| (terms[i].coef.abs(), std::cmp::Reverse(terms[i].ext)))
        .expect("terms");
    let z = terms[zi];
    let m = z.coef.abs();
    let rest: Vec<Term> = terms
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != zi)
        .map(|(_, t)| *t)
        .collect();
    let split: Vec<usize> = (0..rest.len()).filter(|&i| rest[i].coef % m != 0).collect();
    let mut r = vec![0i128; split.len()];
    loop {
        let mut ok = true;
        let mut num = c;
        for (s, &i) in split.iter().enumerate() {
            if r[s] >= rest[i].ext as i128 {
                ok = false;
                break;
            }
            num = sub(num, mul(rest[i].coef, r[s])?)?;
        }
        if ok && num % m == 0 {
            RESIDUES.with(|n| n.set(n.get().saturating_add(1)));
            let mut counts_q = fr.count.clone();
            let mut sm = Frame::identity(&fr.count);
            let mut terms_q = vec![Term {
                coef: z.coef / m,
                ..z
            }];
            for (i, t) in rest.iter().enumerate() {
                match split.iter().position(|&x| x == i) {
                    Some(s) => {
                        let q = (t.ext as i128 - r[s] + m - 1) / m;
                        counts_q[t.slot] = narrow_u(q)?;
                        sm.start[t.slot] = r[s];
                        sm.row_mut(t.slot)[t.slot] = m;
                        terms_q.push(Term {
                            slot: t.slot,
                            coef: t.coef,
                            ext: narrow_u(q)?,
                        });
                    }
                    None => terms_q.push(Term {
                        coef: t.coef / m,
                        ..*t
                    }),
                }
            }
            sm.count = counts_q.clone();
            let mut sols = Vec::new();
            solve_into(&terms_q, num / m, &Frame::identity(&counts_q), &mut sols)?;
            for sol in sols {
                out.push(sm.then(&sol)?);
            }
        }
        // next residue tuple
        let mut d = 0;
        loop {
            if d == r.len() {
                return Ok(());
            }
            r[d] += 1;
            if r[d] < m {
                break;
            }
            r[d] = 0;
            d += 1;
        }
    }
}

/// The equi-join of two affine key families `a(i, j) = a.base + a.step*i + a.outer*j`
/// (`i < na`, `j < ma`) and `b(k, l)` (`k < nb`, `l < mb`): every tuple `(i, j, k, l)` with
/// `a(i, j) == b(k, l)`, as disjoint [`Match`] parts (steps 0, negative steps, overlapping
/// boxes and non-injective maps included: equal keys on both sides pair every tuple, never a
/// count). Work and result size follow the number of runs of the solution, not
/// `na*ma*nb*mb`: an identity or shift of two row-major numberings, a 2-D key against a
/// single column and lattice lines are each O(1) parts; only a join that is a genuine
/// shuffle of two radices has more parts, one per run. There is no unsupported shape.
pub fn match_keys(a: Aff, na: u64, ma: u64, b: Aff, nb: u64, mb: u64) -> R<Vec<Match>> {
    match_keys_multi(&[a], na, ma, &[b], nb, mb)
}

/// [`match_keys`] over several scalar key columns: the tuples where every column agrees
/// (`cols_a[c](i, j) == cols_b[c](k, l)` for all `c`), as disjoint [`Match`] parts. The
/// columns are solved one after the other, each refining the parts of the previous one.
/// `cols_a` and `cols_b` must have the same length ([`AffineError::ColumnCount`] otherwise);
/// no columns is the full product.
pub fn match_keys_multi(
    cols_a: &[Aff],
    na: u64,
    ma: u64,
    cols_b: &[Aff],
    nb: u64,
    mb: u64,
) -> R<Vec<Match>> {
    if cols_a.len() != cols_b.len() {
        return Err(AffineError::ColumnCount);
    }
    if na == 0 || ma == 0 || nb == 0 || mb == 0 {
        return Ok(Vec::new());
    }
    let eqs: Vec<([i128; 4], i128)> = cols_a
        .iter()
        .zip(cols_b)
        .map(|(a, b)| {
            // a.step*i + a.outer*j - b.step*k - b.outer*l = b.base - a.base
            Ok((
                [
                    a.step as i128,
                    a.outer as i128,
                    -(b.step as i128),
                    -(b.outer as i128),
                ],
                sub(b.base as i128, a.base as i128)?,
            ))
        })
        .collect::<R<_>>()?;
    solve_fixed(&eqs, [na, ma, nb, mb])
}

/// All index tuples of a box of slots (extents `counts`) satisfying every equation
/// `sum_x w[x] * index[x] = c`, as disjoint parts. The equations are solved one after the
/// other, each refining the parts of the previous one.
fn solve_equations<W: IntoIterator<Item = i128>>(
    eqs: impl IntoIterator<Item = (W, i128)>,
    counts: &[u64],
) -> R<Vec<MatchD>> {
    solve_equations_using(eqs, counts, &mut EquationScratch::default())
}

#[derive(Default)]
struct EquationScratch {
    frames: Vec<Frame>,
    weights: Vec<(usize, i128)>,
    terms: Vec<Term>,
    solutions: Vec<Frame>,
    next: Vec<Frame>,
}

impl EquationScratch {
    fn reset_frames(&mut self) {
        for frames in [&mut self.frames, &mut self.next, &mut self.solutions] {
            if frames.capacity() > 4096 {
                *frames = Vec::new();
            } else {
                frames.clear();
            }
        }
    }
}

fn solve_equations_using<W: IntoIterator<Item = i128>>(
    eqs: impl IntoIterator<Item = (W, i128)>,
    counts: &[u64],
    scratch: &mut EquationScratch,
) -> R<Vec<MatchD>> {
    let EquationScratch {
        frames,
        weights,
        terms,
        solutions,
        next,
    } = scratch;
    // A preceding solve can stop partway through the equations.
    frames.clear();
    next.clear();
    solutions.clear();
    frames.push(Frame::identity(counts));
    for (w, c0) in eqs {
        weights.clear();
        weights.extend(
            w.into_iter()
                .enumerate()
                .filter(|&(_, coefficient)| coefficient != 0),
        );
        if weights.is_empty() {
            if c0 != 0 {
                return Ok(Vec::new());
            }
            continue;
        }
        for mut f in frames.drain(..) {
            // the equation in the parameters of `f`
            let mut cc = c0;
            terms.clear();
            for &(axis, weight) in weights.iter() {
                cc = sub(cc, mul(weight, f.start[axis])?)?;
            }
            for (slot, &count) in f.count.iter().enumerate().filter(|&(_, &count)| count > 1) {
                let mut coefficient = 0i128;
                for &(axis, weight) in weights.iter() {
                    coefficient = add(coefficient, mul(weight, f.row(axis)[slot])?)?;
                }
                if coefficient != 0 {
                    terms.push(Term {
                        slot,
                        coef: coefficient,
                        ext: count,
                    });
                }
            }
            match terms.as_slice() {
                [] => {
                    if cc == 0 {
                        next.push(f);
                    }
                    continue;
                }
                [term] => {
                    let slot = cc / term.coef;
                    if cc % term.coef == 0 && (0..i128::from(term.ext)).contains(&slot) {
                        // Composing with a fixed parameter shifts the origin.
                        // The coefficients stay dormant at extent one.
                        for (start, row) in
                            f.start.iter_mut().zip(f.coefficients.chunks(f.count.len()))
                        {
                            *start = add(*start, mul(row[term.slot], slot)?)?;
                        }
                        f.count[term.slot] = 1;
                        next.push(f);
                    }
                    continue;
                }
                _ => {}
            }
            solve_into(terms, cc, &Frame::identity(&f.count), solutions)?;
            for g in solutions.drain(..) {
                next.push(f.then(&g)?);
            }
        }
        std::mem::swap(frames, next);
        if frames.is_empty() {
            break;
        }
    }
    frames.drain(..).map(Frame::into_dyn).collect()
}

/// [`solve_equations`] with a fixed slot count.
fn solve_fixed<const N: usize>(eqs: &[([i128; N], i128)], counts: [u64; N]) -> R<Vec<MatchN<N>>> {
    solve_equations(eqs.iter().copied(), &counts)?
        .into_iter()
        .map(|m| m.to_fixed::<N>().ok_or(AffineError::Overflow))
        .collect()
}

/// A run of keys: a box `n` by `m` placed at `(i0, j0)` of some larger numbering, with one
/// affine key per column in the box's own coordinates (`i < n`, `j < m`). The join of two
/// run lists reports indices in the larger numbering (the origins are added).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Family {
    pub i0: u64,
    pub j0: u64,
    pub n: u64,
    pub m: u64,
    pub cols: Vec<Aff>,
}

impl Family {
    /// A family at origin `(0, 0)`.
    pub fn new(n: u64, m: u64, cols: Vec<Aff>) -> Family {
        Family {
            i0: 0,
            j0: 0,
            n,
            m,
            cols,
        }
    }
}

/// A part of the join of family `a` (index into the first list) with family `b`: `m` indexes
/// `(i, j, k, l)` in the numbering of the families' origins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Joined {
    pub a: usize,
    pub b: usize,
    pub m: Match,
}

thread_local! {
    static PAIR_TESTS: Cell<u64> = const { Cell::new(0) };
    #[cfg(test)]
    static PAIR_WINDOW_CHECKS: Cell<usize> = const { Cell::new(0) };
    #[cfg(test)]
    static PAIR_SOLVES: Cell<usize> = const { Cell::new(0) };
    #[cfg(test)]
    static INTERVAL_SCORE_SORTED_ROWS: Cell<usize> = const { Cell::new(0) };
}

/// Candidate pairs of runs examined on this thread. Interval candidates overlap on the
/// selected column. N-axis point candidates share their complete key.
pub fn run_pair_tests() -> u64 {
    PAIR_TESTS.with(|c| c.get())
}

type BoundRow<'a> = Option<Cow<'a, [(i64, i64)]>>;
type Bounds<'a> = Vec<BoundRow<'a>>;

static INTERVAL_SCORE_RIGHT_ROWS: AtomicU64 = AtomicU64::new(0);
static INTERVAL_SCORE_ACTUAL_ROWS: AtomicU64 = AtomicU64::new(0);

/// Rows that interval scoring would sort using only right events, and rows
/// it sorted using the smaller side. Recorded when stage timing is enabled.
pub fn interval_scoring_rows() -> (u64, u64) {
    (
        INTERVAL_SCORE_RIGHT_ROWS.load(Ordering::Relaxed),
        INTERVAL_SCORE_ACTUAL_ROWS.load(Ordering::Relaxed),
    )
}

/// Count intersecting pairs on one axis without listing them. Each left interval intersects
/// the right intervals that started by its end, less those already finished before its start.
fn overlap_count(ba: &Bounds, bb: &Bounds, col: usize, counts: [usize; 2]) -> u128 {
    score_interval_overlap(
        ba.iter().flatten().map(|r| r[col]),
        bb.iter().flatten().map(|r| r[col]),
        counts,
    )
}

fn score_interval_overlap(
    left: impl Iterator<Item = (i64, i64)>,
    right: impl Iterator<Item = (i64, i64)>,
    [left_count, right_count]: [usize; 2],
) -> u128 {
    if crate::stage_timing::enabled() {
        INTERVAL_SCORE_RIGHT_ROWS.fetch_add(right_count as u64, Ordering::Relaxed);
        INTERVAL_SCORE_ACTUAL_ROWS.fetch_add(left_count.min(right_count) as u64, Ordering::Relaxed);
    }
    // Overlap cardinality is symmetric. Sorting the smaller set is
    // especially useful when a sparse changed frontier drives the join.
    if left_count < right_count {
        interval_overlap_count(right, left)
    } else {
        interval_overlap_count(left, right)
    }
}

fn interval_overlap_count(
    left: impl Iterator<Item = (i64, i64)>,
    right: impl Iterator<Item = (i64, i64)>,
) -> u128 {
    let (mut starts, mut ends): (Vec<_>, Vec<_>) = right.unzip();
    #[cfg(test)]
    INTERVAL_SCORE_SORTED_ROWS.with(|count| count.set(count.get() + starts.len()));
    if starts.is_empty() {
        return 0;
    }
    starts.sort_unstable();
    ends.sort_unstable();
    left.map(|(lo, hi)| {
        let started = starts.partition_point(|start| *start <= hi);
        let finished = ends.partition_point(|end| *end < lo);
        (started - finished) as u128
    })
    .sum()
}

/// Visit overlapping boxes as the sweep encounters them, using the axis with the fewest
/// interval overlaps. A shared parent path can be constant across every child range.
fn visit_candidate_pairs(
    ba: &Bounds,
    bb: &Bounds,
    k: usize,
    mut visit: impl FnMut(usize, usize) -> R<()>,
) -> R<()> {
    if k == 0 {
        for (x, _) in ba.iter().enumerate().filter(|(_, r)| r.is_some()) {
            for (y, _) in bb.iter().enumerate().filter(|(_, r)| r.is_some()) {
                PAIR_TESTS.with(|c| c.set(c.get() + 1));
                #[cfg(test)]
                PAIR_SOLVES.with(|c| c.set(c.get() + 1));
                visit(x, y)?;
            }
        }
    } else {
        let col = if k == 1 {
            0
        } else {
            let counts = [ba.iter().flatten().count(), bb.iter().flatten().count()];
            (0..k)
                .min_by_key(|&c| overlap_count(ba, bb, c, counts))
                .unwrap()
        };
        let mut consider = |x: usize, y: usize| {
            PAIR_TESTS.with(|c| c.set(c.get() + 1));
            let (Some(a), Some(b)) = (&ba[x], &bb[y]) else {
                return Ok(());
            };
            if a.iter()
                .zip(b.iter())
                .all(|(p, q)| p.0 <= q.1 && q.0 <= p.1)
            {
                #[cfg(test)]
                PAIR_SOLVES.with(|c| c.set(c.get() + 1));
                visit(x, y)?;
            }
            Ok(())
        };
        // (lower bound, is_b, index): a runs and b runs in one order
        let mut ev: Vec<(i64, bool, usize)> = Vec::new();
        for (x, r) in ba.iter().enumerate() {
            if let Some(r) = r {
                ev.push((r[col].0, false, x));
            }
        }
        for (y, r) in bb.iter().enumerate() {
            if let Some(r) = r {
                ev.push((r[col].0, true, y));
            }
        }
        ev.sort_unstable();
        // active runs (start <= now); expired ones are dropped when next scanned
        let (mut act_a, mut act_b): (Vec<usize>, Vec<usize>) = (Vec::new(), Vec::new());
        for (lo, is_b, idx) in ev {
            #[cfg(test)]
            PAIR_WINDOW_CHECKS
                .with(|c| c.set(c.get() + if is_b { act_a.len() } else { act_b.len() }));
            if is_b {
                act_a.retain(|&x| ba[x].as_ref().is_some_and(|r| r[col].1 >= lo));
                for &x in &act_a {
                    consider(x, idx)?;
                }
                act_b.push(idx);
            } else {
                act_b.retain(|&y| bb[y].as_ref().is_some_and(|r| r[col].1 >= lo));
                for &y in &act_b {
                    consider(idx, y)?;
                }
                act_a.push(idx);
            }
        }
    }
    Ok(())
}

/// The join of two run lists: every `(family a, family b)` pair, as [`Match`] parts, on which
/// all columns agree (`a.cols[c](i, j) == b.cols[c](k, l)` for every `c`). All families of both
/// lists must have the same number of columns ([`AffineError::ColumnCount`]). The candidate
/// pairs come from an interval sweep on the column with the fewest overlapping ranges.
/// [`run_pair_tests`] counts these pairs. A pair that overlaps in every column is solved immediately. The result is ordered by `(a, b)`.
pub fn join_runs(a: &[Family], b: &[Family]) -> R<Vec<Joined>> {
    let k = a.first().or(b.first()).map_or(0, |f| f.cols.len());
    if a.iter().chain(b).any(|f| f.cols.len() != k) {
        return Err(AffineError::ColumnCount);
    }
    let bounds = |fs: &[Family]| -> R<Bounds<'static>> {
        fs.iter()
            .map(|f| {
                f.cols
                    .iter()
                    .map(|c| c.bounds(f.n, f.m))
                    .collect::<R<Vec<_>>>()
                    .map(|v| v.into_iter().collect::<Option<Vec<_>>>().map(Cow::Owned))
            })
            .collect()
    };
    let (ba, bb): (Bounds, Bounds) = (bounds(a)?, bounds(b)?);
    let mut out = Vec::new();
    visit_candidate_pairs(&ba, &bb, k, |x, y| {
        let (fa, fb) = (&a[x], &b[y]);
        for mut m in match_keys_multi(&fa.cols, fa.n, fa.m, &fb.cols, fb.n, fb.m)? {
            for (slot, o) in [fa.i0, fa.j0, fb.i0, fb.j0].into_iter().enumerate() {
                m.start[slot] = m.start[slot].checked_add(o).ok_or(AffineError::Overflow)?;
            }
            out.push(Joined { a: x, b: y, m });
        }
        Ok(())
    })?;
    out.sort_by_key(|pair| (pair.a, pair.b));
    Ok(out)
}

/// Split a family where the table is affine on column `col` and replace that column with
/// its image: the key is `table[family.cols[col]]`. Returns the sub-families (origins and
/// the other columns re-based, so their indices stay in the original numbering) and the
/// holes (sub-boxes, in the family's local coordinates, whose key is outside the table; no
/// key can match there). This is how a panel `mapping` enters a join.
pub fn split_by_table(fam: &Family, col: usize, segs: &[Seg]) -> R<(Vec<Family>, Vec<Hole>)> {
    let (pieces, holes) = compose_partial(fam.cols[col], fam.n, fam.m, segs)?;
    let mut out = Vec::with_capacity(pieces.len());
    for p in pieces {
        let mut cols = Vec::with_capacity(fam.cols.len());
        for (c, a) in fam.cols.iter().enumerate() {
            cols.push(if c == col {
                p.image
            } else {
                Aff {
                    base: a.at(p.i0, p.j0)?,
                    step: a.step,
                    outer: a.outer,
                }
            });
        }
        out.push(Family {
            i0: fam.i0.checked_add(p.i0).ok_or(AffineError::Overflow)?,
            j0: fam.j0.checked_add(p.j0).ok_or(AffineError::Overflow)?,
            n: p.n,
            m: p.m,
            cols,
        });
    }
    Ok((out, holes))
}

/// Merge `b` into `a` when `a` and `b` are adjacent and one arithmetic run.
fn merge_segs(a: Seg, b: Seg) -> Option<Seg> {
    if a.end() != b.lo as i128 {
        return None;
    }
    let step = if a.n > 1 {
        a.step as i128
    } else if b.n > 1 {
        b.step as i128
    } else {
        b.base as i128 - a.base as i128
    };
    if a.n > 1 && b.n > 1 && a.step != b.step {
        return None;
    }
    if b.base as i128 != a.base as i128 + step * a.n as i128 {
        return None;
    }
    Some(Seg {
        lo: a.lo,
        n: a.n.checked_add(b.n)?,
        base: a.base,
        step: i64::try_from(step).ok()?,
    })
}

/// Sort a segment list by key and merge adjacent runs that continue each other; the result
/// is a table in the form [`compress_table`] makes. Segments must not overlap
/// ([`AffineError::Overlap`]); gaps are keys with no entry.
pub fn normalise_segs(mut segs: Vec<Seg>) -> R<Vec<Seg>> {
    segs.retain(|s| s.n > 0);
    segs.sort_by_key(|s| s.lo);
    let mut out: Vec<Seg> = Vec::with_capacity(segs.len());
    for mut s in segs {
        if s.n == 1 {
            s.step = 0;
        }
        if let Some(last) = out.last_mut() {
            if last.end() > s.lo as i128 {
                return Err(AffineError::Overlap);
            }
            if let Some(m) = merge_segs(*last, s) {
                *last = m;
                continue;
            }
        }
        out.push(s);
    }
    Ok(out)
}

/// A piece list as a table over the flat index `x = row_len*j + i`: each piece covers
/// `x = row_len*(j0+j') + i0 + i'` and maps it to its image. A piece of whole rows
/// (`n == row_len`, `i0 == 0`) whose rows continue each other is one segment; any other piece
/// is one segment per row (use `row_len = n` and `m = 1` pieces for a plain 1-D table).
/// The result is normalised, so chaining [`compose`] over levels keeps run lists small.
pub fn segs_from_pieces(pieces: &[Piece], row_len: u64) -> R<Vec<Seg>> {
    let mut segs = Vec::new();
    for p in pieces {
        let flat = |j: u64| -> R<i64> {
            narrow(add(
                mul(row_len as i128, (p.j0 + j) as i128)?,
                p.i0 as i128,
            )?)
        };
        let whole_rows = p.i0 == 0 && p.n == row_len;
        let step_ok = p.n == 1 || p.image.outer as i128 == p.image.step as i128 * row_len as i128;
        if p.m == 1 || (whole_rows && step_ok) {
            let step = if p.n > 1 || p.m == 1 {
                p.image.step
            } else {
                p.image.outer
            };
            let n = p.n.checked_mul(p.m).ok_or(AffineError::Overflow)?;
            segs.push(Seg {
                lo: flat(0)?,
                n,
                base: p.image.base,
                step,
            });
        } else {
            for j in 0..p.m {
                let base = narrow(add(
                    p.image.base as i128,
                    mul(p.image.outer as i128, j as i128)?,
                )?)?;
                segs.push(Seg {
                    lo: flat(j)?,
                    n: p.n,
                    base,
                    step: p.image.step,
                });
            }
        }
    }
    normalise_segs(segs)
}

/// Sort a piece list and merge pieces that continue each other along either axis.
pub fn normalise_pieces(mut pieces: Vec<Piece>) -> Vec<Piece> {
    pieces.sort_by_key(|p| (p.j0, p.i0));
    merge_pieces(pieces)
}

/// Merge pieces that continue each other along either axis.
fn merge_pieces(pieces: Vec<Piece>) -> Vec<Piece> {
    let a = merge_j(pieces);
    let b = merge_j(a.into_iter().map(Piece::transposed).collect());
    b.into_iter().map(Piece::transposed).collect()
}

/// `value(i, j, k) = base + step*i + outer*j + cell*k` over a box `i < n`, `j < m`, `k < p`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Aff3 {
    pub base: i64,
    pub step: i64,
    pub outer: i64,
    pub cell: i64,
}

impl Aff3 {
    fn coefs(&self) -> [i64; 3] {
        [self.step, self.outer, self.cell]
    }
    fn with(base: i64, c: [i64; 3]) -> Aff3 {
        Aff3 {
            base,
            step: c[0],
            outer: c[1],
            cell: c[2],
        }
    }
    /// The value at `(i, j, k)`, checked.
    pub fn at(&self, i: u64, j: u64, k: u64) -> R<i64> {
        let mut v = self.base as i128;
        for (c, x) in self.coefs().into_iter().zip([i, j, k]) {
            v = add(v, mul(c as i128, x as i128)?)?;
        }
        narrow(v)
    }
    /// The least and greatest value over the box (the corners); `None` for an empty box.
    pub fn bounds(&self, n: u64, m: u64, p: u64) -> R<Option<(i64, i64)>> {
        if n == 0 || m == 0 || p == 0 {
            return Ok(None);
        }
        let (mut lo, mut hi) = (self.base as i128, self.base as i128);
        for (c, e) in self.coefs().into_iter().zip([n, m, p]) {
            let s = mul(c as i128, (e - 1) as i128)?;
            lo = add(lo, s.min(0))?;
            hi = add(hi, s.max(0))?;
        }
        Ok(Some((narrow(lo)?, narrow(hi)?)))
    }
}

/// A three-axis run: a box `n` by `m` by `p` (typically a child family `n x m` under a cell run
/// of `p` cells) placed at `(i0, j0, k0)` of a larger numbering, with one [`Aff3`] key per
/// column in the box's own coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Family3 {
    pub i0: u64,
    pub j0: u64,
    pub k0: u64,
    pub n: u64,
    pub m: u64,
    pub p: u64,
    pub cols: Vec<Aff3>,
}

impl Family3 {
    /// A family at origin `(0, 0, 0)`.
    pub fn new(n: u64, m: u64, p: u64, cols: Vec<Aff3>) -> Family3 {
        Family3 {
            i0: 0,
            j0: 0,
            k0: 0,
            n,
            m,
            p,
            cols,
        }
    }
}

/// A part of the join of 3-axis family `a` with family `b`: `m` indexes `(i, j, k)` of `a`
/// then `(i, j, k)` of `b` (slots 0..6), in the numbering of the origins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Joined3 {
    pub a: usize,
    pub b: usize,
    pub m: Match6,
}

/// A sub-box of a [`Family3`] (local coordinates) whose key is outside the table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hole3 {
    pub i0: u64,
    pub n: u64,
    pub j0: u64,
    pub m: u64,
    pub k0: u64,
    pub p: u64,
}

/// [`join_runs`] for three-axis families: every pair of families, as [`Match6`] parts, on which
/// all columns agree. The same sweep over the most selective column, the same counters
/// ([`run_pair_tests`], [`enumerated_values`]), the same `(a, b)` order.
pub fn join_runs3(a: &[Family3], b: &[Family3]) -> R<Vec<Joined3>> {
    let k = a.first().or(b.first()).map_or(0, |f| f.cols.len());
    if a.iter().chain(b).any(|f| f.cols.len() != k) {
        return Err(AffineError::ColumnCount);
    }
    let bounds = |fs: &[Family3]| -> R<Bounds<'static>> {
        fs.iter()
            .map(|f| {
                f.cols
                    .iter()
                    .map(|c| c.bounds(f.n, f.m, f.p))
                    .collect::<R<Vec<_>>>()
                    .map(|v| v.into_iter().collect::<Option<Vec<_>>>().map(Cow::Owned))
            })
            .collect()
    };
    let (ba, bb) = (bounds(a)?, bounds(b)?);
    let mut out = Vec::new();
    visit_candidate_pairs(&ba, &bb, k, |x, y| {
        let (fa, fb) = (&a[x], &b[y]);
        let eqs: Vec<([i128; 6], i128)> = fa
            .cols
            .iter()
            .zip(&fb.cols)
            .map(|(p, q)| {
                let (cp, cq) = (p.coefs(), q.coefs());
                let w = [0, 1, 2, 3, 4, 5].map(|s| {
                    if s < 3 {
                        cp[s] as i128
                    } else {
                        -(cq[s - 3] as i128)
                    }
                });
                Ok((w, sub(q.base as i128, p.base as i128)?))
            })
            .collect::<R<_>>()?;
        let counts = [fa.n, fa.m, fa.p, fb.n, fb.m, fb.p];
        if counts.contains(&0) {
            return Ok(());
        }
        for mut m in solve_fixed(&eqs, counts)? {
            let origins = [fa.i0, fa.j0, fa.k0, fb.i0, fb.j0, fb.k0];
            for (slot, o) in origins.into_iter().enumerate() {
                m.start[slot] = m.start[slot].checked_add(o).ok_or(AffineError::Overflow)?;
            }
            out.push(Joined3 { a: x, b: y, m });
        }
        Ok(())
    })?;
    out.sort_by_key(|pair| (pair.a, pair.b));
    Ok(out)
}

/// [`split_by_table`] for a three-axis family: the key is `table[cols[col](i, j, k)]`.
/// Sub-families carry the image in column `col` and re-based other columns (indices stay in
/// the original numbering); holes are in local coordinates. This is [`split_by_table_n`] on
/// three axes: the parts follow the table's runs, not the axis lengths.
pub fn split_by_table3(fam: &Family3, col: usize, segs: &[Seg]) -> R<(Vec<Family3>, Vec<Hole3>)> {
    let nf = FamilyN {
        origin: vec![fam.i0, fam.j0, fam.k0],
        dim: vec![fam.n, fam.m, fam.p],
        cols: fam
            .cols
            .iter()
            .map(|c| AffN {
                base: c.base,
                coef: c.coefs().to_vec(),
            })
            .collect(),
    };
    let (fs, hs) = split_by_table_n(&nf, col, segs)?;
    let fams = fs
        .into_iter()
        .map(|f| Family3 {
            i0: f.origin[0],
            j0: f.origin[1],
            k0: f.origin[2],
            n: f.dim[0],
            m: f.dim[1],
            p: f.dim[2],
            cols: f
                .cols
                .iter()
                .map(|c| Aff3::with(c.base, [c.coef[0], c.coef[1], c.coef[2]]))
                .collect(),
        })
        .collect();
    let holes = hs
        .into_iter()
        .map(|h| Hole3 {
            i0: h.origin[0],
            n: h.dim[0],
            j0: h.origin[1],
            m: h.dim[1],
            k0: h.origin[2],
            p: h.dim[2],
        })
        .collect();
    Ok((fams, holes))
}

/// `value(t) = base + sum_x coef[x] * t[x]` over a box with one axis per coefficient.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AffN {
    pub base: i64,
    pub coef: Vec<i64>,
}

impl AffN {
    /// The value at `t` (one index per axis), checked.
    pub fn at(&self, t: &[u64]) -> R<i64> {
        if t.len() != self.coef.len() {
            return Err(AffineError::Shape);
        }
        let mut v = self.base as i128;
        for (c, &x) in self.coef.iter().zip(t) {
            v = add(v, mul(*c as i128, x as i128)?)?;
        }
        narrow(v)
    }
    /// The least and greatest value over the box `dim` (the corners); `None` for an empty box.
    pub fn bounds(&self, dim: &[u64]) -> R<Option<(i64, i64)>> {
        affine_bounds(self.base, &self.coef, dim)
    }
}

/// The least and greatest value of a borrowed affine column over its input box.
pub fn affine_bounds(base: i64, coefficients: &[i64], dim: &[u64]) -> R<Option<(i64, i64)>> {
    if dim.len() != coefficients.len() {
        return Err(AffineError::Shape);
    }
    if dim.contains(&0) {
        return Ok(None);
    }
    let (mut lo, mut hi) = (base as i128, base as i128);
    for (&coefficient, &extent) in coefficients.iter().zip(dim) {
        let span = mul(coefficient as i128, (extent - 1) as i128)?;
        lo = add(lo, span.min(0))?;
        hi = add(hi, span.max(0))?;
    }
    Ok(Some((narrow(lo)?, narrow(hi)?)))
}

/// A run with any number of axes (one per level of nesting): a box `dim` placed at `origin`
/// of a larger numbering, with one [`AffN`] key per column in the box's own coordinates
/// (every `coef` has one entry per axis). [`Family`] and [`Family3`] are the 2- and 3-axis
/// forms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyN {
    pub origin: Vec<u64>,
    pub dim: Vec<u64>,
    pub cols: Vec<AffN>,
}

impl FamilyN {
    /// A family at the origin.
    pub fn new(dim: Vec<u64>, cols: Vec<AffN>) -> FamilyN {
        FamilyN {
            origin: vec![0; dim.len()],
            dim,
            cols,
        }
    }
    fn check(&self) -> R<()> {
        if self.origin.len() != self.dim.len()
            || self.cols.iter().any(|c| c.coef.len() != self.dim.len())
        {
            return Err(AffineError::Shape);
        }
        Ok(())
    }
}

/// A part of the join of family `a` with family `b` (indices into the two lists): `m` has one
/// slot per axis of `a`, then one per axis of `b`, in the numbering of the origins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinedN {
    pub a: usize,
    pub b: usize,
    pub m: MatchD,
}

/// A join restricted to one slot tuple can borrow its indices directly from the two families.
pub enum IntersectionN<'a> {
    Singleton { left: &'a [u64], right: &'a [u64] },
    Affine(MatchD),
    SharedAffine(Arc<MatchD>),
}

impl IntersectionN<'_> {
    /// Materialize the same slot matrix, including original slice offsets, as the equation solver.
    pub fn into_match(self) -> MatchD {
        match self {
            Self::Affine(m) => m,
            Self::SharedAffine(m) => Arc::unwrap_or_clone(m),
            Self::Singleton { left, right } => {
                let slots = left.len() + right.len();
                MatchD {
                    count: vec![1; slots],
                    start: left.iter().chain(right).copied().collect(),
                    coef: vec![vec![0; slots]; slots],
                }
            }
        }
    }
}

/// A sub-box of a [`FamilyN`] (local coordinates) whose key is outside the table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoleN {
    pub origin: Vec<u64>,
    pub dim: Vec<u64>,
}

/// Right intervals sorted by their starts. Subtree maxima let an ordered left run
/// skip a range whose intervals all end before its start. On a grouped self-join
/// a second maximum skips subtrees containing only earlier input indices.
struct RightJoinIntervals {
    by_start: Vec<(i64, i64, usize)>,
    max_end: Vec<i64>,
    max_index: Option<Vec<usize>>,
    first_leaf: usize,
}

#[cfg(test)]
thread_local! {
    static INTERVAL_JOIN_LEAVES: Cell<usize> = const { Cell::new(0) };
}

impl RightJoinIntervals {
    fn new(
        bounds: &Bounds,
        column: usize,
        fixed: &[usize],
        ordered_indices: bool,
        include: impl Fn(&[(i64, i64)]) -> bool,
    ) -> Self {
        let mut by_start: Vec<_> = bounds
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let (start, end) = row.as_deref().filter(|bounds| include(bounds))?[column];
                Some((start, end, index))
            })
            .collect();
        by_start.sort_unstable_by(|a, b| {
            if fixed.is_empty() {
                return a.cmp(b);
            }
            compare_fixed_columns(
                bounds[a.2].as_deref().unwrap(),
                bounds[b.2].as_deref().unwrap(),
                fixed,
            )
            .then_with(|| a.cmp(b))
        });
        let first_leaf = by_start.len().next_power_of_two();
        let mut max_end = vec![i64::MIN; 2 * first_leaf];
        let mut max_index = ordered_indices.then(|| vec![0; first_leaf]);
        for (slot, &(_, end, index)) in by_start.iter().enumerate() {
            let leaf = first_leaf + slot;
            max_end[leaf] = end;
            if let Some(max_index) = &mut max_index {
                let parent = leaf / 2;
                max_index[parent] = max_index[parent].max(index);
            }
        }
        for node in (1..first_leaf).rev() {
            max_end[node] = max_end[2 * node].max(max_end[2 * node + 1]);
        }
        if let Some(max_index) = &mut max_index {
            for node in (1..first_leaf / 2).rev() {
                max_index[node] = max_index[2 * node].max(max_index[2 * node + 1]);
            }
        }
        Self {
            by_start,
            max_end,
            max_index,
            first_leaf,
        }
    }

    fn overlapping(
        &self,
        row: &[(i64, i64)],
        right: &Bounds,
        column: usize,
        fixed: &[usize],
        first_index: usize,
        out: &mut Vec<usize>,
    ) {
        let (start, end) = row[column];
        let within = if fixed.is_empty() {
            0..self.by_start.len()
        } else {
            let compare = |&(_, _, index): &(i64, i64, usize)| {
                compare_fixed_columns(right[index].as_deref().unwrap(), row, fixed)
            };
            let first = self
                .by_start
                .partition_point(|entry| compare(entry).is_lt());
            let count = self.by_start[first..].partition_point(|entry| compare(entry).is_eq());
            first..first + count
        };
        let started =
            within.start + self.by_start[within.clone()].partition_point(|&(lo, _, _)| lo <= end);
        if within.start < started {
            self.append_ending_after(
                1,
                0..self.first_leaf,
                &(within.start..started),
                start,
                first_index,
                out,
            );
        }
    }

    fn append_ending_after(
        &self,
        node: usize,
        range: std::ops::Range<usize>,
        query: &std::ops::Range<usize>,
        start: i64,
        first_index: usize,
        out: &mut Vec<usize>,
    ) {
        if range.end <= query.start || range.start >= query.end || self.max_end[node] < start {
            return;
        }
        if range.len() == 1 {
            let index = self.by_start[range.start].2;
            if index >= first_index {
                #[cfg(test)]
                INTERVAL_JOIN_LEAVES.with(|count| count.set(count.get() + 1));
                out.push(index);
            }
            return;
        }
        if self
            .max_index
            .as_ref()
            .is_some_and(|max| max[node] < first_index)
        {
            return;
        }
        let mid = (range.start + range.end) / 2;
        self.append_ending_after(2 * node, range.start..mid, query, start, first_index, out);
        self.append_ending_after(2 * node + 1, mid..range.end, query, start, first_index, out);
    }
}

fn compare_fixed_columns(
    left: &[(i64, i64)],
    right: &[(i64, i64)],
    fixed: &[usize],
) -> std::cmp::Ordering {
    fixed
        .iter()
        .map(|&c| left[c].0)
        .cmp(fixed.iter().map(|&c| right[c].0))
}

fn mixed_fixed_columns(bounds: &Bounds, columns: usize) -> Vec<usize> {
    let Some(first) = bounds.iter().flatten().next() else {
        return Vec::new();
    };
    (0..columns)
        .filter(|&c| {
            let mut discriminates = false;
            let only_points = bounds.iter().flatten().all(|row| {
                let (lo, hi) = row[c];
                discriminates |= lo != first[c].0;
                lo == hi
            });
            only_points && discriminates
        })
        .collect()
}

fn is_point(bounds: &[(i64, i64)]) -> bool {
    bounds.iter().all(|&(min, max)| min == max)
}

/// Point-to-point pairs are looked up by their full key. Score each column
/// only for the two interval searches that use it.
fn mixed_join_column(left: &Bounds, right: &Bounds, columns: usize, fixed: &[usize]) -> usize {
    let (right_points, right_ranges): (Vec<_>, Vec<_>) =
        right.iter().flatten().partition(|row| is_point(row));
    let left_ranges: Vec<_> = left.iter().flatten().filter(|row| !is_point(row)).collect();
    let left_count = left.iter().flatten().count();
    (0..columns)
        .filter(|c| !fixed.contains(c))
        .min_by_key(|&column| {
            let from_all_left = score_interval_overlap(
                left.iter().flatten().map(|row| row[column]),
                right_ranges.iter().map(|row| row[column]),
                [left_count, right_ranges.len()],
            );
            let to_right_points = if left_ranges.is_empty() {
                0
            } else {
                score_interval_overlap(
                    left_ranges.iter().map(|row| row[column]),
                    right_points.iter().map(|row| row[column]),
                    [left_ranges.len(), right_points.len()],
                )
            };
            from_all_left + to_right_points
        })
        .unwrap()
}

fn family_bounds(family: &FamilyN) -> R<Option<Vec<(i64, i64)>>> {
    if family.dim.iter().all(|&n| n == 1) {
        return Ok(Some(family.cols.iter().map(|c| (c.base, c.base)).collect()));
    }
    family
        .cols
        .iter()
        .map(|c| c.bounds(&family.dim))
        .collect::<R<Vec<_>>>()
        .map(|bounds| bounds.into_iter().collect::<Option<Vec<_>>>())
}

/// An immutable join input with reusable exact bounds. The join still validates
/// column counts before shapes, then bounds, for all inputs on both sides.
#[derive(Clone)]
pub struct PreparedJoinKey {
    family: FamilyN,
    first_residue: FirstColumnResidue,
    bounds: OnceLock<Option<Vec<(i64, i64)>>>,
    equation_shape: OnceLock<u64>,
}

/// A cheap necessary equality condition for the first column. An unknown
/// residue has a zero mask. Restrict this proof to at most one live term
/// on each side: the ordinary first equation then checks divisibility
/// before it can reach any arithmetic that could fail.
#[derive(Clone, Copy, Default)]
struct FirstColumnResidue {
    mask: u16,
    base: u16,
}

impl FirstColumnResidue {
    fn of(family: &FamilyN) -> Self {
        let Some(first) = family.cols.first() else {
            return Self::default();
        };
        let mut steps = first
            .coef
            .iter()
            .zip(&family.dim)
            .filter(|&(&step, &extent)| step != 0 && extent > 1)
            .map(|(&step, _)| step);
        let mask = match steps.next() {
            Some(step) if steps.next().is_none() => {
                ((1u32 << step.trailing_zeros().min(u16::BITS)) - 1) as u16
            }
            Some(_) => 0,
            None => u16::MAX,
        };
        Self {
            mask,
            base: first.base as u16,
        }
    }

    fn disjoint(self, other: Self) -> bool {
        (self.base ^ other.base) & self.mask & other.mask != 0
    }
}

impl From<FamilyN> for PreparedJoinKey {
    fn from(family: FamilyN) -> Self {
        Self {
            first_residue: FirstColumnResidue::of(&family),
            family,
            bounds: OnceLock::new(),
            equation_shape: OnceLock::new(),
        }
    }
}

#[derive(Default)]
struct EquationShapes {
    ids: HashMap<Box<[u64]>, u64>,
    next: u64,
}

static EQUATION_SHAPES: OnceLock<Mutex<EquationShapes>> = OnceLock::new();

/// Number of exact affine shape IDs created by prepared joins.
pub fn prepared_equation_shapes() -> u64 {
    EQUATION_SHAPES.get().map_or(0, |shapes| {
        shapes.lock().unwrap_or_else(|lock| lock.into_inner()).next
    })
}

impl EquationShapes {
    fn intern(family: &FamilyN) -> u64 {
        const MAX_SHAPES: usize = 4096;
        let mut signature = Vec::with_capacity(2 + family.dim.len() * (family.cols.len() + 1));
        signature.push(family.dim.len() as u64);
        signature.extend_from_slice(&family.dim);
        for column in &family.cols {
            signature.extend(column.coef.iter().map(|&step| step as u64));
        }
        // Rank zero has no coefficient words, so record the column count
        // explicitly even for keys with no live dimensions.
        signature.push(family.cols.len() as u64);
        let mut shapes = EQUATION_SHAPES
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(|lock| lock.into_inner());
        if let Some(&id) = shapes.ids.get(signature.as_slice()) {
            return id;
        }
        if shapes.ids.len() == MAX_SHAPES {
            shapes.ids.clear();
        }
        // Carried keys retain their original IDs after an eviction.
        let id = shapes.next;
        shapes.next = id.checked_add(1).expect("prepared equation shape index");
        shapes.ids.insert(signature.into_boxed_slice(), id);
        id
    }
}

trait JoinGeometry {
    fn family(&self) -> &FamilyN;

    fn first_residue(&self) -> FirstColumnResidue {
        FirstColumnResidue::default()
    }

    fn equation_shape(&self) -> Option<u64> {
        None
    }

    fn check_shape(&self) -> R<()> {
        self.family().check()
    }

    fn bounds(&self) -> R<BoundRow<'_>> {
        Ok(family_bounds(self.family())?.map(Cow::Owned))
    }
}

impl JoinGeometry for FamilyN {
    fn family(&self) -> &FamilyN {
        self
    }
}

impl JoinGeometry for Cow<'_, FamilyN> {
    fn family(&self) -> &FamilyN {
        self.as_ref()
    }
}

impl JoinGeometry for Cow<'_, PreparedJoinKey> {
    fn first_residue(&self) -> FirstColumnResidue {
        self.as_ref().first_residue
    }

    fn family(&self) -> &FamilyN {
        &self.as_ref().family
    }

    fn equation_shape(&self) -> Option<u64> {
        Some(
            *self
                .equation_shape
                .get_or_init(|| EquationShapes::intern(self.family())),
        )
    }

    fn check_shape(&self) -> R<()> {
        // Successful bounds are recorded only after the ordered shape checks.
        if self.bounds.get().is_none() {
            self.family().check()?;
        }
        Ok(())
    }

    fn bounds(&self) -> R<BoundRow<'_>> {
        if self.bounds.get().is_none() {
            let bounds = family_bounds(self.family())?;
            let _ = self.bounds.set(bounds);
        }
        Ok(self.bounds.get().unwrap().as_deref().map(Cow::Borrowed))
    }
}

fn run_bounds_n(fs: &[impl JoinGeometry]) -> R<Bounds<'_>> {
    fs.iter().map(JoinGeometry::bounds).collect()
}

fn check_join_shapes<F: JoinGeometry>(a: &[F], b: &[F]) -> R<usize> {
    let k = a.first().or(b.first()).map_or(0, |f| f.family().cols.len());
    let inputs = || a.iter().chain(b);
    if inputs().any(|f| f.family().cols.len() != k) {
        return Err(AffineError::ColumnCount);
    }
    for family in inputs() {
        family.check_shape()?;
    }
    Ok(k)
}

/// Checked bounding boxes for partitioning a prepared join. Empty runs have no
/// box. Column counts and shapes are checked for both operands before bounds.
pub fn prepared_join_bounding_boxes<'a>(
    a: &'a [Cow<'_, PreparedJoinKey>],
    b: &'a [Cow<'_, PreparedJoinKey>],
) -> R<(Bounds<'a>, Bounds<'a>)> {
    check_join_shapes(a, b)?;
    Ok((run_bounds_n(a)?, run_bounds_n(b)?))
}

fn visit_join_pair_n<E: From<AffineError>, F: JoinGeometry>(
    a: &[F],
    b: &[F],
    x: usize,
    y: usize,
    visit: &mut impl FnMut(JoinedN) -> Result<(), E>,
) -> Result<(), E> {
    let (fa, fb) = (a[x].family(), b[y].family());
    for mut m in solve_family_pair(fa, fb)? {
        offset_match_origins(&mut m, fa, fb)?;
        visit(JoinedN { a: x, b: y, m })?;
    }
    Ok(())
}

fn solve_family_pair(fa: &FamilyN, fb: &FamilyN) -> R<Vec<MatchD>> {
    solve_family_pair_using(fa, fb, &mut EquationScratch::default())
}

fn solve_family_pair_using(
    fa: &FamilyN,
    fb: &FamilyN,
    scratch: &mut EquationScratch,
) -> R<Vec<MatchD>> {
    let eqs = fa
        .cols
        .iter()
        .zip(&fb.cols)
        .map(|(a, b)| (equal_axes(a, b), i128::from(b.base) - i128::from(a.base)));
    let dim = || fa.dim.iter().chain(&fb.dim).copied();
    let rank = fa.dim.len() + fb.dim.len();
    let mut counts = [0u64; 16];
    let result = if rank <= counts.len() {
        for (slot, extent) in counts.iter_mut().zip(dim()) {
            *slot = extent;
        }
        solve_equations_using(eqs, &counts[..rank], scratch)
    } else {
        let counts: Vec<_> = dim().collect();
        solve_equations(eqs, &counts)
    };
    scratch.reset_frames();
    result
}

fn offset_match_origins(m: &mut MatchD, fa: &FamilyN, fb: &FamilyN) -> R<()> {
    for (slot, &origin) in m.start.iter_mut().zip(fa.origin.iter().chain(&fb.origin)) {
        *slot = slot.checked_add(origin).ok_or(AffineError::Overflow)?;
    }
    Ok(())
}

/// Visit the equi-join of N-axis families in `(a, b)` order and each pair's solver order.
/// Point families with multiple columns look up their complete key. Pairs involving a
/// varying family use the column with the fewest overlapping bounds. Only the current left
/// run's candidate list is retained. After shape and bounds validation, stop on the first
/// solver or visitor error.
pub fn try_for_each_join_n<E: From<AffineError>>(
    a: &[FamilyN],
    b: &[FamilyN],
    mut visit: impl FnMut(JoinedN) -> Result<(), E>,
) -> Result<(), E> {
    try_for_each_join_n_with_singletons(a, b, |a, b, hit| {
        visit(JoinedN {
            a,
            b,
            m: hit.into_match(),
        })
    })
}

/// Visit the first uniquely solved pair for each pair of distinct groups.
/// Families are grouped by nondecreasing group number. Pairs are visited in
/// input order. An ambiguous intersection is reported as None and leaves the
/// group pair eligible for a later hop.
pub fn try_for_each_first_unique_group_join_n<E: From<AffineError>>(
    families: &[FamilyN],
    group_of: impl Fn(usize) -> usize,
    mut visit: impl FnMut(usize, usize, Option<MatchD>) -> Result<(), E>,
) -> Result<(), E> {
    debug_assert!((1..families.len()).all(|i| group_of(i - 1) <= group_of(i)));
    let mut source = None;
    let mut seen = std::collections::HashSet::new();
    let mut line_slots = SingletonScratch::default();
    let forward = |x, y| group_of(x) < group_of(y);
    visit_join_candidates(families, families, true, None, forward, |x, y, overlaps| {
        let from = group_of(x);
        let to = group_of(y);
        if source != Some(from) {
            source = Some(from);
            seen.clear();
        }
        if seen.contains(&to) {
            return Ok(());
        }
        PAIR_TESTS.with(|c| c.set(c.get() + 1));
        if !overlaps {
            return Ok(());
        }
        let mut one = None;
        let mut ambiguous = false;
        visit_join_pair_with_singletons(families, families, x, y, &mut line_slots, |_, _, hit| {
            if one.is_some() {
                ambiguous = true;
            } else {
                one = Some(hit.into_match());
            }
            Ok::<_, E>(())
        })?;
        if ambiguous {
            visit(x, y, None)?;
        } else if one.is_some() {
            seen.insert(to);
            visit(x, y, one)?;
        }
        Ok(())
    })
}

enum PointOnLine {
    Empty,
    Slot { axis: usize, offset: u64 },
    General,
}

/// Solve a fixed key against a box with one varying axis. A constant key can match
/// every slot of the line and must keep that multiplicity through the general solver.
fn point_on_line(point: &FamilyN, line: &FamilyN) -> PointOnLine {
    let mut live = line.dim.iter().enumerate().filter(|(_, n)| **n > 1);
    let Some((axis, &extent)) = live.next() else {
        return PointOnLine::General;
    };
    if live.next().is_some() {
        return PointOnLine::General;
    }
    let mut fixed = None;
    for (target, col) in point.cols.iter().zip(&line.cols) {
        let delta = i128::from(target.base) - i128::from(col.base);
        let step = i128::from(col.coef[axis]);
        if step == 0 {
            if delta != 0 {
                return PointOnLine::Empty;
            }
            continue;
        }
        let offset = delta / step;
        if delta % step != 0
            || !(0..i128::from(extent)).contains(&offset)
            || fixed.is_some_and(|prior| prior != offset)
        {
            return PointOnLine::Empty;
        }
        fixed = Some(offset);
    }
    fixed.map_or(PointOnLine::General, |offset| PointOnLine::Slot {
        axis,
        offset: offset as u64,
    })
}

enum SeparableMatch {
    Empty,
    Exact,
    General,
}

/// Many routed boxes expose a coordinate for each independent slot axis.
/// Resolve every axis that an exact equation fixes. A remaining lattice
/// uses the general solver, including its original multiplicity.
fn match_separable_boxes(
    left: &FamilyN,
    right: &FamilyN,
    offsets: &mut Vec<Option<u64>>,
) -> R<SeparableMatch> {
    let dimensions = left.dim.iter().chain(&right.dim).copied();
    let columns = || left.cols.iter().zip(&right.cols);
    offsets.clear();
    offsets.extend(dimensions.clone().map(|extent| (extent == 1).then_some(0)));
    let mut unresolved = offsets.iter().filter(|slot| slot.is_none()).count();
    if unresolved <= 1 {
        return Ok(SeparableMatch::General);
    }
    while unresolved > 0 {
        let pending = unresolved;
        'columns: for (left, right) in columns() {
            let mut residual = i128::from(right.base) - i128::from(left.base);
            let mut variable = None;
            for (axis, (coefficient, slot)) in
                equal_axes(left, right).zip(offsets.iter()).enumerate()
            {
                if coefficient == 0 {
                    continue;
                }
                if let Some(offset) = slot {
                    residual = sub(residual, mul(coefficient, i128::from(*offset))?)?;
                } else if variable.replace((axis, coefficient)).is_some() {
                    continue 'columns;
                }
            }
            if let Some((axis, coefficient)) = variable {
                let index = residual / coefficient;
                let extent = dimensions.clone().nth(axis).unwrap();
                if residual % coefficient != 0 || !(0..i128::from(extent)).contains(&index) {
                    return Ok(SeparableMatch::Empty);
                }
                offsets[axis] = Some(index as u64);
                unresolved -= 1;
            } else if residual != 0 {
                return Ok(SeparableMatch::Empty);
            }
        }
        if pending == unresolved {
            return Ok(SeparableMatch::General);
        }
    }
    // An earlier column may have had several unresolved coordinates on
    // the last pass. Check the candidate against every original equation.
    for (left, right) in columns() {
        let value = equal_axes(left, right)
            .zip(offsets.iter())
            .try_fold(i128::from(left.base), |value, (step, slot)| {
                add(value, mul(step, i128::from(slot.unwrap()))?)
            })?;
        if value != i128::from(right.base) {
            return Ok(SeparableMatch::Empty);
        }
    }
    Ok(SeparableMatch::Exact)
}

fn equal_axes<'a>(left: &'a AffN, right: &'a AffN) -> impl Iterator<Item = i128> + 'a {
    left.coef
        .iter()
        .map(|&step| i128::from(step))
        .chain(right.coef.iter().map(|&step| -i128::from(step)))
}

#[derive(Default)]
struct SingletonScratch<'a> {
    slots: Vec<u64>,
    offsets: Vec<Option<u64>>,
    repeated: Option<&'a mut JoinSolutions>,
    shifted: Option<&'a mut ShiftedSolutions>,
}

#[derive(Default)]
struct JoinSolutions {
    hasher: RandomState,
    key: Vec<i128>,
    entries: HashMap<u64, Vec<(Vec<i128>, Vec<Arc<MatchD>>)>>,
    len: usize,
    reuse_across_calls: bool,
    warm: Vec<WarmSolutions>,
    scratch: EquationScratch,
    hits: u64,
    lookups: u64,
}

const SOLUTION_SETS: usize = 1024;
const SOLUTIONS_PER_SET: usize = 4;

#[derive(Default)]
struct WarmSolutions {
    ways: [WarmSolution; SOLUTIONS_PER_SET],
    next: usize,
}

#[derive(Default)]
struct WarmSolution {
    hash: u64,
    key: Vec<i128>,
    parts: Vec<Arc<MatchD>>,
}

#[derive(Default)]
struct ShiftedSolutions {
    matches: HashMap<usize, ShiftedSolution>,
    hits: u64,
    lookups: u64,
}

struct ShiftedSolution {
    _original: Arc<MatchD>,
    offsets: Box<[u64]>,
    translated: Arc<MatchD>,
}

impl ShiftedSolutions {
    fn shift(&mut self, original: &Arc<MatchD>, left: &FamilyN, right: &FamilyN) -> R<Arc<MatchD>> {
        const MAX_ENTRIES: usize = 512;
        let address = Arc::as_ptr(original) as usize;
        let offsets = || left.origin.iter().chain(&right.origin).copied();
        self.lookups += 1;
        if let Some(entry) = self
            .matches
            .get(&address)
            .filter(|entry| entry.offsets.iter().copied().eq(offsets()))
        {
            self.hits += 1;
            return Ok(Arc::clone(&entry.translated));
        }

        let mut translated = MatchD::clone(original);
        offset_match_origins(&mut translated, left, right)?;
        let translated = Arc::new(translated);
        if self.matches.len() >= MAX_ENTRIES {
            self.matches.clear();
        }
        self.matches.insert(
            address,
            ShiftedSolution {
                // Keep the original identity alive while its address is indexed.
                _original: Arc::clone(original),
                offsets: offsets().collect(),
                translated: Arc::clone(&translated),
            },
        );
        Ok(translated)
    }
}

struct PreparedSolutions {
    equations: JoinSolutions,
    shifted: ShiftedSolutions,
}

thread_local! {
    static PREPARED_SOLUTIONS: RefCell<PreparedSolutions> = RefCell::new(PreparedSolutions {
        equations: JoinSolutions { reuse_across_calls: true, ..JoinSolutions::default() },
        shifted: ShiftedSolutions::default(),
    });
}

static PREPARED_SOLUTION_HITS: AtomicU64 = AtomicU64::new(0);
static PREPARED_SOLUTION_LOOKUPS: AtomicU64 = AtomicU64::new(0);
static SHIFTED_SOLUTION_HITS: AtomicU64 = AtomicU64::new(0);
static SHIFTED_SOLUTION_LOOKUPS: AtomicU64 = AtomicU64::new(0);

/// Reuse of exact equation solutions by prepared joins during stage profiling.
pub fn prepared_solution_reuse() -> (u64, u64) {
    (
        PREPARED_SOLUTION_HITS.load(Ordering::Relaxed),
        PREPARED_SOLUTION_LOOKUPS.load(Ordering::Relaxed),
    )
}

/// Reuse of a shared result with the original slice offsets already applied.
pub fn shifted_solution_reuse() -> (u64, u64) {
    (
        SHIFTED_SOLUTION_HITS.load(Ordering::Relaxed),
        SHIFTED_SOLUTION_LOOKUPS.load(Ordering::Relaxed),
    )
}

enum Solutions<'a> {
    Owned(Vec<MatchD>),
    Shared(&'a [Arc<MatchD>]),
}

impl JoinSolutions {
    fn prepare_key(
        &mut self,
        left: &FamilyN,
        right: &FamilyN,
        shapes: impl FnOnce() -> Option<[u64; 2]>,
    ) -> Option<u64> {
        const MAX_RANK: usize = 12;
        const MAX_COLUMNS: usize = 16;
        let rank = left.dim.len() + right.dim.len();
        if rank > MAX_RANK || left.cols.len() > MAX_COLUMNS {
            return None;
        }
        // Equal displacements leave the equations unchanged under common
        // translation. Input origins only offset the resulting slot indices.
        self.key.clear();
        if let Some([left_shape, right_shape]) = shapes() {
            self.key
                .extend([-1, i128::from(left_shape), i128::from(right_shape)]);
            self.key.extend(
                left.cols
                    .iter()
                    .zip(&right.cols)
                    .map(|(a, b)| i128::from(b.base) - i128::from(a.base)),
            );
        } else {
            self.key.push(rank as i128);
            self.key
                .extend(left.dim.iter().chain(&right.dim).copied().map(i128::from));
            for (a, b) in left.cols.iter().zip(&right.cols) {
                self.key.push(i128::from(b.base) - i128::from(a.base));
                self.key.extend(equal_axes(a, b));
            }
        }
        Some(self.hasher.hash_one(&self.key))
    }

    fn position(&mut self, hash: u64) -> Option<usize> {
        self.lookups += 1;
        let index = if self.reuse_across_calls {
            self.warm.get(Self::set(hash)).and_then(|set| {
                set.ways
                    .iter()
                    .position(|entry| entry.hash == hash && entry.key == self.key)
            })
        } else {
            self.entries
                .get(&hash)
                .and_then(|bucket| bucket.iter().position(|(key, _)| key == &self.key))
        };
        if index.is_some() {
            self.hits += 1;
        }
        index
    }

    fn set(hash: u64) -> usize {
        hash as usize & (SOLUTION_SETS - 1)
    }

    fn parts(&self, hash: u64, at: usize) -> &[Arc<MatchD>] {
        if self.reuse_across_calls {
            &self.warm[Self::set(hash)].ways[at].parts
        } else {
            &self.entries[&hash][at].1
        }
    }

    fn solve(
        &mut self,
        left: &FamilyN,
        right: &FamilyN,
        already_probed: Option<u64>,
    ) -> R<Solutions<'_>> {
        const MAX_ENTRIES: usize = 512;
        const MAX_PARTS: usize = 4;
        let hash = if let Some(hash) = already_probed {
            hash
        } else {
            let Some(hash) = self.prepare_key(left, right, || None) else {
                return solve_family_pair_using(left, right, &mut self.scratch)
                    .map(Solutions::Owned);
            };
            if let Some(index) = self.position(hash) {
                return Ok(Solutions::Shared(self.parts(hash, index)));
            }
            hash
        };
        let parts = solve_family_pair_using(left, right, &mut self.scratch)?;
        if parts.len() > MAX_PARTS {
            return Ok(Solutions::Owned(parts));
        }
        if self.reuse_across_calls {
            if self.warm.is_empty() {
                self.warm.resize_with(SOLUTION_SETS, WarmSolutions::default);
            }
            // Only these four possible collisions can evict one another. A
            // full set keeps the other prepared equations resident.
            let set = &mut self.warm[Self::set(hash)];
            let entry = &mut set.ways[set.next];
            set.next = (set.next + 1) % SOLUTIONS_PER_SET;
            entry.hash = hash;
            entry.key.clear();
            entry.key.extend_from_slice(&self.key);
            entry.parts.clear();
            entry.parts.extend(parts.into_iter().map(Arc::new));
            return Ok(Solutions::Shared(&entry.parts));
        }
        if self.len == MAX_ENTRIES {
            return Ok(Solutions::Owned(parts));
        }
        let parts = parts.into_iter().map(Arc::new).collect();
        self.len += 1;
        let bucket = self.entries.entry(hash).or_default();
        bucket.push((self.key.clone(), parts));
        Ok(Solutions::Shared(&bucket.last().unwrap().1))
    }
}

/// Visit in the same order as [`try_for_each_join_n`], borrowing singleton slot tuples.
/// Constant keys over a non-singleton input still go through the solver: every index counts.
pub fn try_for_each_join_n_with_singletons<E: From<AffineError>>(
    a: &[FamilyN],
    b: &[FamilyN],
    visit: impl FnMut(usize, usize, IntersectionN<'_>) -> Result<(), E>,
) -> Result<(), E> {
    try_for_each_join_n_with_singletons_where(a, b, |_, _| true, visit)
}

/// Apply the caller's input-index predicate before solving the pair.
pub fn try_for_each_join_n_with_singletons_where<E: From<AffineError>>(
    a: &[FamilyN],
    b: &[FamilyN],
    allow: impl Fn(usize, usize) -> bool,
    visit: impl FnMut(usize, usize, IntersectionN<'_>) -> Result<(), E>,
) -> Result<(), E> {
    visit_join_with_singletons(a, b, None, allow, visit)
}

/// Visit the same ordered join on the suffix of right indices starting at
/// `first_right(a)` for each left run. Every input shape and bound is checked.
pub fn try_for_each_join_n_with_singletons_from<E: From<AffineError>>(
    a: &[FamilyN],
    b: &[FamilyN],
    first_right: impl Fn(usize) -> usize,
    visit: impl FnMut(usize, usize, IntersectionN<'_>) -> Result<(), E>,
) -> Result<(), E> {
    visit_join_with_singletons(a, b, Some(&first_right), |_, _| true, visit)
}

/// Apply the ordered join to keys borrowed from stable immutable input geometry.
pub fn try_for_each_borrowed_join_n_with_singletons<E: From<AffineError>>(
    a: &[Cow<'_, FamilyN>],
    b: &[Cow<'_, FamilyN>],
    first_right: Option<&dyn Fn(usize) -> usize>,
    allow: impl Fn(usize, usize) -> bool,
    visit: impl FnMut(usize, usize, IntersectionN<'_>) -> Result<(), E>,
) -> Result<(), E> {
    visit_join_with_singletons(a, b, first_right, allow, visit)
}

/// Apply the same ordered join while reusing unchanged inputs' successful checks and bounds.
pub fn try_for_each_prepared_join_n_with_singletons<E: From<AffineError>>(
    a: &[Cow<'_, PreparedJoinKey>],
    b: &[Cow<'_, PreparedJoinKey>],
    first_right: Option<&dyn Fn(usize) -> usize>,
    allow: impl Fn(usize, usize) -> bool,
    visit: impl FnMut(usize, usize, IntersectionN<'_>) -> Result<(), E>,
) -> Result<(), E> {
    PREPARED_SOLUTIONS.with(|cache| {
        let Ok(mut cache) = cache.try_borrow_mut() else {
            return visit_join_with_singletons(a, b, first_right, allow, visit);
        };
        let PreparedSolutions { equations, shifted } = &mut *cache;
        let (hits, lookups) = (equations.hits, equations.lookups);
        let (shifted_hits, shifted_lookups) = (shifted.hits, shifted.lookups);
        let scratch = SingletonScratch {
            repeated: Some(equations),
            shifted: Some(shifted),
            ..SingletonScratch::default()
        };
        let result = visit_singletons_with_cache(a, b, first_right, allow, visit, scratch);
        if crate::stage_timing::enabled() {
            PREPARED_SOLUTION_HITS.fetch_add(equations.hits - hits, Ordering::Relaxed);
            PREPARED_SOLUTION_LOOKUPS.fetch_add(equations.lookups - lookups, Ordering::Relaxed);
            SHIFTED_SOLUTION_HITS.fetch_add(shifted.hits - shifted_hits, Ordering::Relaxed);
            SHIFTED_SOLUTION_LOOKUPS
                .fetch_add(shifted.lookups - shifted_lookups, Ordering::Relaxed);
        }
        result
    })
}

fn visit_join_with_singletons<E: From<AffineError>, F: JoinGeometry>(
    a: &[F],
    b: &[F],
    first_right: Option<&dyn Fn(usize) -> usize>,
    allow: impl Fn(usize, usize) -> bool,
    visit: impl FnMut(usize, usize, IntersectionN<'_>) -> Result<(), E>,
) -> Result<(), E> {
    let mut repeated = (a.len() >= 32 && b.len() >= 32).then(JoinSolutions::default);
    let scratch = SingletonScratch {
        repeated: repeated.as_mut(),
        ..SingletonScratch::default()
    };
    visit_singletons_with_cache(a, b, first_right, allow, visit, scratch)
}

fn visit_singletons_with_cache<E: From<AffineError>, F: JoinGeometry>(
    a: &[F],
    b: &[F],
    first_right: Option<&dyn Fn(usize) -> usize>,
    allow: impl Fn(usize, usize) -> bool,
    mut visit: impl FnMut(usize, usize, IntersectionN<'_>) -> Result<(), E>,
    mut slots: SingletonScratch<'_>,
) -> Result<(), E> {
    visit_join_candidates(a, b, false, first_right, allow, |x, y, overlaps| {
        PAIR_TESTS.with(|c| c.set(c.get() + 1));
        // The candidate sweep has already checked every shape and bound.
        if overlaps && !a[x].first_residue().disjoint(b[y].first_residue()) {
            visit_join_pair_with_singletons(a, b, x, y, &mut slots, &mut visit)?;
        }
        Ok(())
    })
}

fn visit_join_pair_with_singletons<E: From<AffineError>, F: JoinGeometry>(
    a: &[F],
    b: &[F],
    x: usize,
    y: usize,
    scratch: &mut SingletonScratch<'_>,
    mut visit: impl FnMut(usize, usize, IntersectionN<'_>) -> Result<(), E>,
) -> Result<(), E> {
    let (left, right) = (a[x].family(), b[y].family());
    let left_point = left.dim.iter().all(|&n| n == 1);
    let right_point = right.dim.iter().all(|&n| n == 1);
    if left_point && right_point {
        // Overlapping one-point bounds are equal in every column. With zero columns
        // equality is vacuous; an empty box still follows the regular solver.
        return visit(
            x,
            y,
            IntersectionN::Singleton {
                left: &left.origin,
                right: &right.origin,
            },
        );
    }
    if left_point || right_point {
        let (point, line) = if left_point {
            (left, right)
        } else {
            (right, left)
        };
        match point_on_line(point, line) {
            PointOnLine::Empty => return Ok(()),
            PointOnLine::Slot { axis, offset } => {
                scratch.slots.clone_from(&line.origin);
                scratch.slots[axis] = scratch.slots[axis]
                    .checked_add(offset)
                    .ok_or(AffineError::Overflow)?;
                let (left, right) = if left_point {
                    (point.origin.as_slice(), scratch.slots.as_slice())
                } else {
                    (scratch.slots.as_slice(), point.origin.as_slice())
                };
                return visit(x, y, IntersectionN::Singleton { left, right });
            }
            PointOnLine::General => {}
        }
    }
    let mut probed = None;
    if let Some(cache) = &mut scratch.repeated {
        if cache.reuse_across_calls {
            probed = cache.prepare_key(left, right, || {
                Some([a[x].equation_shape()?, b[y].equation_shape()?])
            });
            if let Some(hash) = probed {
                if let Some(index) = cache.position(hash) {
                    // These equations were already found to require the
                    // general solver and its exact solution was recorded.
                    return visit_shared_matches(
                        cache.parts(hash, index),
                        left,
                        right,
                        scratch.shifted.as_deref_mut(),
                        |hit| visit(x, y, hit),
                    );
                }
            }
        }
    }
    match match_separable_boxes(left, right, &mut scratch.offsets)? {
        SeparableMatch::Empty => Ok(()),
        SeparableMatch::Exact => {
            scratch.slots.clear();
            for (&start, offset) in left
                .origin
                .iter()
                .chain(&right.origin)
                .zip(&scratch.offsets)
            {
                scratch.slots.push(
                    start
                        .checked_add(offset.unwrap())
                        .ok_or(AffineError::Overflow)?,
                );
            }
            let (left, right) = scratch.slots.split_at(left.dim.len());
            visit(x, y, IntersectionN::Singleton { left, right })
        }
        SeparableMatch::General => {
            let Some(cache) = &mut scratch.repeated else {
                return visit_join_pair_n(a, b, x, y, &mut |hit| {
                    visit(x, y, IntersectionN::Affine(hit.m))
                });
            };
            match cache.solve(left, right, probed)? {
                Solutions::Owned(parts) => {
                    for mut part in parts {
                        offset_match_origins(&mut part, left, right)?;
                        visit(x, y, IntersectionN::Affine(part))?;
                    }
                }
                Solutions::Shared(parts) => {
                    visit_shared_matches(
                        parts,
                        left,
                        right,
                        scratch.shifted.as_deref_mut(),
                        |hit| visit(x, y, hit),
                    )?;
                }
            }
            Ok(())
        }
    }
}

fn visit_shared_matches<E: From<AffineError>>(
    parts: &[Arc<MatchD>],
    left: &FamilyN,
    right: &FamilyN,
    mut translations: Option<&mut ShiftedSolutions>,
    mut visit: impl FnMut(IntersectionN<'_>) -> Result<(), E>,
) -> Result<(), E> {
    let shifted = left.origin.iter().chain(&right.origin).any(|&n| n != 0);
    for part in parts {
        let hit = if !shifted {
            IntersectionN::SharedAffine(Arc::clone(part))
        } else if let Some(cache) = &mut translations {
            IntersectionN::SharedAffine(cache.shift(part, left, right)?)
        } else {
            let mut part = MatchD::clone(part);
            offset_match_origins(&mut part, left, right)?;
            IntersectionN::Affine(part)
        };
        visit(hit)?;
    }
    Ok(())
}

fn visit_join_candidates<E: From<AffineError>, F: JoinGeometry>(
    a: &[F],
    b: &[F],
    group_fixed: bool,
    first_right: Option<&dyn Fn(usize) -> usize>,
    allow: impl Fn(usize, usize) -> bool,
    mut visit: impl FnMut(usize, usize, bool) -> Result<(), E>,
) -> Result<(), E> {
    let same = std::ptr::eq(a, b);
    let k = check_join_shapes(a, if same { &[] } else { b })?;
    let left = run_bounds_n(a)?;
    let right_bounds;
    let right = if same {
        &left
    } else {
        right_bounds = run_bounds_n(b)?;
        &right_bounds
    };
    if k == 0 {
        for (x, _) in a.iter().enumerate() {
            let first = first_right.map_or(0, |first| first(x));
            for (y, _) in b.iter().enumerate().skip(first) {
                if !allow(x, y) {
                    continue;
                }
                visit(x, y, true)?;
            }
        }
        return Ok(());
    }

    // Point keys are commonly unique. Store the first right index in the map and
    // link duplicates by their input indices, without a heap allocation per key.
    let mut point_heads: HashMap<&[(i64, i64)], usize> = HashMap::new();
    let mut next_point = Vec::new();
    let end_of_points = right.len();
    if k > 1
        && left.iter().flatten().any(|bounds| is_point(bounds))
        && right.iter().flatten().any(|bounds| is_point(bounds))
    {
        next_point.resize(right.len(), end_of_points);
        for (index, bounds) in right.iter().enumerate().rev() {
            if let Some(point) = bounds.as_deref().filter(|bounds| is_point(bounds)) {
                if let Some(next) = point_heads.insert(point, index) {
                    next_point[index] = next;
                }
            }
        }
    }
    let indexed_points = !point_heads.is_empty();
    let left_has_ranges = indexed_points && left.iter().flatten().any(|bounds| !is_point(bounds));
    let right_has_ranges = indexed_points && right.iter().flatten().any(|bounds| !is_point(bounds));
    // An equal join must agree in every universally fixed coordinate.
    // Use their tuple as an interval bucket only for the mixed unit self-join.
    let fixed = if group_fixed && left_has_ranges && right_has_ranges && k >= 3 {
        mixed_fixed_columns(&left, k)
    } else {
        Vec::new()
    };
    let column = if k == 1 || (indexed_points && !left_has_ranges && !right_has_ranges) {
        0
    } else if indexed_points {
        mixed_join_column(&left, right, k, &fixed)
    } else {
        let counts = [
            left.iter().flatten().count(),
            right.iter().flatten().count(),
        ];
        (0..k)
            .min_by_key(|&c| overlap_count(&left, right, c, counts))
            .unwrap()
    };
    // The grouped self-join only admits a later group. Explicit right
    // suffixes can skip earlier subtrees for distinct input lists as well.
    let grouped_self = group_fixed && same;
    let ordered_indices = grouped_self || first_right.is_some();
    let ranges = RightJoinIntervals::new(right, column, &fixed, ordered_indices, |bounds| {
        !indexed_points || !is_point(bounds)
    });
    // A varying left run needs point intervals too. The interval indices cover
    // disjoint right families, so a candidate is never visited twice.
    let point_ranges = (indexed_points && left_has_ranges)
        .then(|| RightJoinIntervals::new(right, column, &fixed, ordered_indices, is_point));
    let mut candidates = Vec::new();
    for (x, bounds) in left.iter().enumerate() {
        let Some(bounds) = bounds else { continue };
        candidates.clear();
        let group_start = if grouped_self { x + 1 } else { 0 };
        let first_index = first_right.map_or(group_start, |first| first(x).max(group_start));
        ranges.overlapping(bounds, right, column, &fixed, first_index, &mut candidates);
        if indexed_points && is_point(bounds) {
            if let Some(&head) = point_heads.get(bounds.as_ref()) {
                let mut index = head;
                while index != end_of_points {
                    if index >= first_index {
                        candidates.push(index);
                    }
                    index = next_point[index];
                }
            }
        } else if let Some(index) = &point_ranges {
            index.overlapping(bounds, right, column, &fixed, first_index, &mut candidates);
        }
        candidates.sort_unstable();
        for &y in &candidates {
            if !allow(x, y) {
                continue;
            }
            let other = right[y].as_ref().expect("indexed nonempty bounds");
            visit(x, y, boxes_overlap(bounds, other))?;
        }
    }
    Ok(())
}

fn boxes_overlap(left: &[(i64, i64)], right: &[(i64, i64)]) -> bool {
    left.iter()
        .zip(right)
        .all(|(a, b)| a.0 <= b.1 && b.0 <= a.1)
}

/// Collect the equi-join of N-axis run lists in `(a, b)` and per-pair solver order.
pub fn join_runs_n(a: &[FamilyN], b: &[FamilyN]) -> R<Vec<JoinedN>> {
    let mut out = Vec::new();
    try_for_each_join_n(a, b, |part| {
        out.push(part);
        Ok::<_, AffineError>(())
    })?;
    Ok(out)
}

/// A sub-box of the key's box with its image (`None`: the key is outside the table).
struct KeyPiece {
    o: Vec<u64>,
    d: Vec<u64>,
    image: Option<(i64, Vec<i64>)>,
}

/// The table split of the key `base + sum coef[x]*t[x]` over the box `ext`.
fn key_pieces(base: i64, coef: &[i64], ext: &[u64], segs: &[Seg]) -> R<Vec<KeyPiece>> {
    let n = ext.len();
    if ext.contains(&0) {
        return Ok(Vec::new());
    }
    let nz: Vec<usize> = (0..n).filter(|&x| coef[x] != 0).collect();
    if nz.len() <= 2 {
        // compose over (at most) two axes; the others are carried whole with coefficient 0
        let (x, y) = (nz.first().copied(), nz.get(1).copied());
        let f = Aff {
            base,
            step: x.map_or(0, |x| coef[x]),
            outer: y.map_or(0, |y| coef[y]),
        };
        let (en, em) = (x.map_or(1, |x| ext[x]), y.map_or(1, |y| ext[y]));
        let (pieces, holes) = compose_partial(f, en, em, segs)?;
        let boxed = |i0: u64, nn: u64, j0: u64, mm: u64| {
            let mut o = vec![0u64; n];
            let mut d = ext.to_vec();
            if let Some(x) = x {
                o[x] = i0;
                d[x] = nn;
            }
            if let Some(y) = y {
                o[y] = j0;
                d[y] = mm;
            }
            (o, d)
        };
        let mut out = Vec::new();
        for p in pieces {
            let (o, d) = boxed(p.i0, p.n, p.j0, p.m);
            let mut cf = vec![0i64; n];
            if let Some(x) = x {
                cf[x] = p.image.step;
            }
            if let Some(y) = y {
                cf[y] = p.image.outer;
            }
            out.push(KeyPiece {
                o,
                d,
                image: Some((p.image.base, cf)),
            });
        }
        for h in holes {
            let (o, d) = boxed(h.i0, h.n, h.j0, h.m);
            out.push(KeyPiece { o, d, image: None });
        }
        return Ok(out);
    }
    // three or more axes carry the key: closed form. For every run of the table (or gap) that
    // the key crosses, the box points whose key lies in it are a slab; it is cut into boxes
    // digit by digit, so the parts follow the table's runs and never the length of an axis.
    let mut rest: Vec<(usize, i128, u64)> =
        nz.iter().map(|&a| (a, coef[a] as i128, ext[a])).collect();
    rest.sort_by_key(|r| std::cmp::Reverse(r.1.abs()));
    let m = rest.len();
    let (mut mn, mut mx) = (vec![0i128; m + 1], vec![0i128; m + 1]);
    for k in (0..m).rev() {
        let span = mul(rest[k].1, rest[k].2 as i128 - 1)?;
        mn[k] = add(mn[k + 1], span.min(0))?;
        mx[k] = add(mx[k + 1], span.max(0))?;
    }
    let (kmin, kmax) = (add(base as i128, mn[0])?, add(base as i128, mx[0])?);
    let mut out: Vec<KeyPiece> = Vec::new();
    let mut v = kmin;
    while v <= kmax {
        let (cl, ch, seg) = container(segs, v);
        let lo = cl.max(kmin) - base as i128;
        let hi = (ch - 1).min(kmax) - base as i128;
        let mut cur: Vec<(i128, u64)> = rest.iter().map(|r| (0, r.2)).collect();
        slab_boxes(&rest, &mn, &mx, 0, lo, hi, &mut cur, &mut |bx| {
            let mut o = vec![0u64; n];
            let mut d = ext.to_vec();
            let mut key0 = base as i128;
            for (r, &(start, cnt)) in rest.iter().zip(bx) {
                o[r.0] = narrow_u(start)?;
                d[r.0] = cnt;
                key0 = add(key0, mul(r.1, start)?)?;
            }
            let image = match seg {
                None => None,
                Some(sg) => {
                    let mut cf = vec![0i64; n];
                    for r in &rest {
                        cf[r.0] = narrow(mul(sg.step as i128, r.1)?)?;
                    }
                    let img = (narrow(sg.value_at(key0)?)?, cf);
                    AffN {
                        base: img.0,
                        coef: img.1.clone(),
                    }
                    .bounds(&d)?;
                    Some(img)
                }
            };
            out.push(KeyPiece { o, d, image });
            Ok(())
        })?;
        if ch >= POS {
            break;
        }
        v = ch;
    }
    Ok(out)
}

/// Boxes of the axes `rest[k..]` (sorted by coefficient magnitude, largest first) with
/// `lo <= sum coef*x <= hi`: the values of the first axis whose whole sub-box is inside are one
/// box, the partially overlapping values are fixed one by one and recursed. `cur` holds the
/// (start, count) of each axis; each box is passed to `emit`.
#[allow(clippy::too_many_arguments)]
fn slab_boxes(
    rest: &[(usize, i128, u64)],
    mn: &[i128],
    mx: &[i128],
    k: usize,
    lo: i128,
    hi: i128,
    cur: &mut Vec<(i128, u64)>,
    emit: &mut dyn FnMut(&[(i128, u64)]) -> R<()>,
) -> R<()> {
    let reset = |cur: &mut Vec<(i128, u64)>, from: usize| {
        for (j, r) in rest.iter().enumerate().skip(from) {
            cur[j] = (0, r.2);
        }
    };
    if k == rest.len() {
        if lo <= 0 && 0 <= hi {
            emit(cur)?;
        }
        return Ok(());
    }
    let (_, c, ext) = rest[k];
    let (lmn, lmx) = (mn[k + 1], mx[k + 1]);
    let overlap = meet(
        ge_iv(c, sub(lo, lmx)?, ext),
        le_iv(c, sub(hi, lmn)?, ext),
        ext,
    );
    if overlap.0 > overlap.1 {
        return Ok(());
    }
    let inside = meet(
        ge_iv(c, sub(lo, lmn)?, ext),
        le_iv(c, sub(hi, lmx)?, ext),
        ext,
    );
    let has_inside = inside.0 <= inside.1;
    let left_end = if has_inside {
        (inside.0 - 1).min(overlap.1)
    } else {
        overlap.1
    };
    let fix = |v: i128,
               cur: &mut Vec<(i128, u64)>,
               emit: &mut dyn FnMut(&[(i128, u64)]) -> R<()>|
     -> R<()> {
        reset(cur, k + 1);
        cur[k] = (v, 1);
        let d = mul(c, v)?;
        slab_boxes(rest, mn, mx, k + 1, sub(lo, d)?, sub(hi, d)?, cur, emit)
    };
    for v in overlap.0..=left_end {
        fix(v, cur, emit)?;
    }
    if has_inside {
        reset(cur, k + 1);
        cur[k] = (inside.0, narrow_u(inside.1 - inside.0 + 1)?);
        emit(cur)?;
        for v in (inside.1 + 1).max(overlap.0)..=overlap.1 {
            fix(v, cur, emit)?;
        }
    }
    reset(cur, k);
    Ok(())
}

/// [`split_by_table`] for a family with any number of axes: the key is
/// `table[cols[col](t)]`. Sub-families carry the image in column `col` and re-based other
/// columns (indices stay in the original numbering); holes are in local coordinates. A key
/// that depends on at most two axes is one [`compose_partial`]; each further axis that
/// carries the key is closed form: for each run of the table (or gap) the key crosses, the
/// box points inside it are a slab, cut into boxes digit by digit. The parts follow the
/// table's runs, never an axis length, and [`enumerated_values`] is not touched.
pub fn split_by_table_n(fam: &FamilyN, col: usize, segs: &[Seg]) -> R<(Vec<FamilyN>, Vec<HoleN>)> {
    fam.check()?;
    let key = &fam.cols[col];
    let mut fams = Vec::new();
    let mut holes = Vec::new();
    for kp in key_pieces(key.base, &key.coef, &fam.dim, segs)? {
        match kp.image {
            None => holes.push(HoleN {
                origin: kp.o,
                dim: kp.d,
            }),
            Some((base, coef)) => {
                let mut cols = Vec::with_capacity(fam.cols.len());
                for (ci, a) in fam.cols.iter().enumerate() {
                    cols.push(if ci == col {
                        AffN {
                            base,
                            coef: coef.clone(),
                        }
                    } else {
                        AffN {
                            base: a.at(&kp.o)?,
                            coef: a.coef.clone(),
                        }
                    });
                }
                let mut origin = Vec::with_capacity(kp.o.len());
                for (o, f) in kp.o.iter().zip(&fam.origin) {
                    origin.push(o.checked_add(*f).ok_or(AffineError::Overflow)?);
                }
                fams.push(FamilyN {
                    origin,
                    dim: kp.d,
                    cols,
                });
            }
        }
    }
    Ok((fams, holes))
}

/// A box of points `origin[x] + stride[x]*t[x]`, `t[x] < count[x]`, on each axis.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StridedBox {
    pub origin: Vec<u64>,
    pub stride: Vec<u64>,
    pub count: Vec<u64>,
}

/// The complement of the strided box `s` in the box `0..dim[x]` per axis, as disjoint strided
/// boxes: for each axis in turn, the points of `s` on the earlier axes, the coordinates
/// outside `s`'s progression on this axis (a prefix, a tail, and one progression per residue
/// class between its points) and everything on the later axes. At most `sum over axes of
/// (stride + 1)` boxes plus one. `s` must lie inside the box ([`AffineError::Shape`]).
pub fn subtract_strided(dim: &[u64], s: &StridedBox) -> R<Vec<StridedBox>> {
    let n = dim.len();
    if s.origin.len() != n || s.stride.len() != n || s.count.len() != n {
        return Err(AffineError::Shape);
    }
    let full = |a: usize| (0u64, 1u64, dim[a]);
    if dim.contains(&0) {
        return Ok(Vec::new());
    }
    if s.count.contains(&0) {
        return Ok(vec![StridedBox {
            origin: vec![0; n],
            stride: vec![1; n],
            count: dim.to_vec(),
        }]);
    }
    // the progression of `s` per axis, normalised: a single point has stride 1
    let mut prog = Vec::with_capacity(n);
    for a in 0..n {
        let st = if s.count[a] == 1 { 1 } else { s.stride[a] };
        let last = (s.origin[a] as i128) + (st as i128) * (s.count[a] as i128 - 1);
        if st == 0 || last >= dim[a] as i128 {
            return Err(AffineError::Shape);
        }
        prog.push((s.origin[a], st, s.count[a]));
    }
    let mut out = Vec::new();
    for a in 0..n {
        let (o, st, c) = prog[a];
        let d = dim[a];
        // coordinates on axis `a` outside the progression, as (start, stride, count)
        let mut outside: Vec<(u64, u64, u64)> = Vec::new();
        if o > 0 {
            outside.push((0, 1, o));
        }
        if st == 1 {
            if o + c < d {
                outside.push((o + c, 1, d - (o + c)));
            }
        } else {
            for r in 0..st {
                let start = o + r + if r == 0 { st * c } else { 0 };
                if start < d {
                    outside.push((start, st, (d - start).div_ceil(st)));
                }
            }
        }
        for (os, ost, oc) in outside {
            let mut b = StridedBox {
                origin: Vec::with_capacity(n),
                stride: Vec::with_capacity(n),
                count: Vec::with_capacity(n),
            };
            for x in 0..n {
                let (p, q, r) = if x < a {
                    prog[x]
                } else if x == a {
                    (os, ost, oc)
                } else {
                    full(x)
                };
                b.origin.push(p);
                b.stride.push(q);
                b.count.push(r);
            }
            out.push(b);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local! {
        /// Items expanded by the oracle helpers below; the library never calls them.
        static EXPANDED: Cell<u64> = const { Cell::new(0) };
    }
    fn expanded() -> u64 {
        EXPANDED.with(|c| c.get())
    }
    fn count_expanded(k: u64) {
        EXPANDED.with(|c| c.set(c.get() + k));
    }

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn range(&mut self, lo: i64, hi: i64) -> i64 {
            lo + (self.next() % (hi - lo + 1) as u64) as i64
        }
    }

    fn expand_table(segs: &[Seg]) -> Vec<i64> {
        let mut v = Vec::new();
        for s in segs {
            for t in 0..s.n {
                count_expanded(1);
                v.push(s.base + s.step * t as i64);
            }
        }
        v
    }

    fn random_table(r: &mut Rng) -> Vec<i64> {
        let mut t = Vec::new();
        let runs = r.range(0, 5);
        for _ in 0..runs {
            let (base, step, len) = (r.range(-20, 20), r.range(-3, 3), r.range(1, 6));
            for x in 0..len {
                t.push(base + step * x);
            }
        }
        t
    }

    // Law 1
    #[test]
    fn compress_round_trips() {
        let mut r = Rng(0x9e3779b97f4a7c15);
        for _ in 0..3000 {
            let t = random_table(&mut r);
            let segs = compress_table(&t);
            assert_eq!(expand_table(&segs), t);
            for (x, v) in t.iter().enumerate() {
                assert_eq!(lookup(&segs, x as i64), Some(*v));
            }
            assert_eq!(lookup(&segs, -1), None);
            assert_eq!(lookup(&segs, t.len() as i64), None);
            let mut lo = 0;
            for s in &segs {
                assert_eq!(s.lo, lo);
                assert!(s.n > 0);
                if s.n == 1 {
                    assert_eq!(s.step, 0);
                }
                lo += s.n as i64;
            }
        }
        assert!(compress_table(&[]).is_empty());
    }

    #[test]
    fn arithmetic_table_of_ten_million_is_one_segment() {
        let before = expanded();
        let segs = compress_iter((0..10_000_000i64).map(|x| 7 - 3 * x));
        assert_eq!(
            segs,
            vec![Seg {
                lo: 0,
                n: 10_000_000,
                base: 7,
                step: -3
            }]
        );
        assert_eq!(lookup(&segs, 9_999_999), Some(7 - 3 * 9_999_999));
        assert_eq!(lookup(&segs, 10_000_000), None);
        assert_eq!(compress_iter(std::iter::repeat_n(5, 1000)).len(), 1);
        assert_eq!(expanded(), before);
    }

    #[test]
    fn compress_step_overflow_ends_the_run() {
        let segs = compress_table(&[i64::MIN, i64::MAX, 0]);
        assert_eq!(expand_table(&segs), vec![i64::MIN, i64::MAX, 0]);
        assert!(segs.len() >= 2);
    }

    // Law 2
    fn check_compose(f: Aff, n: u64, m: u64, table: &[i64]) {
        let segs = compress_table(table);
        let (pieces, holes) = compose_partial(f, n, m, &segs).unwrap();
        let mut seen: HashMap<(u64, u64), Option<i64>> = HashMap::new();
        for p in &pieces {
            for i in 0..p.n {
                for j in 0..p.m {
                    count_expanded(1);
                    let v = p.image.at(i, j).unwrap();
                    assert!(
                        seen.insert((p.i0 + i, p.j0 + j), Some(v)).is_none(),
                        "covered twice"
                    );
                }
            }
        }
        for h in &holes {
            for i in 0..h.n {
                for j in 0..h.m {
                    count_expanded(1);
                    assert!(
                        seen.insert((h.i0 + i, h.j0 + j), None).is_none(),
                        "covered twice"
                    );
                }
            }
        }
        assert_eq!(seen.len() as u64, n * m, "{f:?} {n}x{m} {table:?}");
        for i in 0..n {
            for j in 0..m {
                let key = f.at(i, j).unwrap();
                let want = if key >= 0 {
                    table.get(key as usize).copied()
                } else {
                    None
                };
                assert_eq!(seen[&(i, j)], want, "{f:?} {n}x{m} ({i},{j}) {table:?}");
            }
        }
        assert_eq!(compose(f, n, m, &segs).is_ok(), holes.is_empty());
    }

    #[test]
    fn compose_matches_brute_force() {
        let mut r = Rng(0x1234_5678_9abc_def1);
        for _ in 0..6000 {
            let table = random_table(&mut r);
            let f = Aff {
                base: r.range(-4, 12),
                step: r.range(-3, 3),
                outer: r.range(-6, 6),
            };
            check_compose(f, r.range(0, 6) as u64, r.range(0, 6) as u64, &table);
        }
    }

    #[test]
    fn compose_hits_every_axis_regime() {
        let table: Vec<i64> = (0..400).map(|x| (x * 7) % 31).collect();
        for (s, o) in [
            (1, 0),
            (0, 1),
            (0, 0),
            (1, 10),
            (10, 1),
            (-1, 10),
            (3, -7),
            (-2, -9),
        ] {
            for (n, m) in [(0, 3), (3, 0), (1, 1), (1, 5), (5, 1), (6, 7)] {
                check_compose(
                    Aff {
                        base: 150,
                        step: s,
                        outer: o,
                    },
                    n,
                    m,
                    &table,
                );
            }
        }
    }

    #[test]
    fn compose_merges_continuing_rows() {
        let table: Vec<i64> = (0..1000).collect();
        let segs = compress_table(&table);
        let p = compose(
            Aff {
                base: 0,
                step: 1,
                outer: 100,
            },
            100,
            10,
            &segs,
        )
        .unwrap();
        assert_eq!(p.len(), 1);
        assert_eq!(
            p[0].image,
            Aff {
                base: 0,
                step: 1,
                outer: 100
            }
        );
    }

    #[test]
    fn shuffle_compose_pieces_independent_of_length() {
        for (s, l) in [(4i64, 64i64), (4, 4096), (4, 400_000), (16, 16_384)] {
            let w = l / s;
            // shuffle: x = r + q*w -> r*s + q
            let segs = compress_iter((0..l).map(|x| (x % w) * s + x / w));
            assert_eq!(segs.len() as i64, s);
            let p = compose(
                Aff {
                    base: 0,
                    step: 1,
                    outer: 0,
                },
                l as u64,
                1,
                &segs,
            )
            .unwrap();
            assert_eq!(p.len() as i64, s);
            let p2 = compose(
                Aff {
                    base: 0,
                    step: 1,
                    outer: w,
                },
                w as u64,
                s as u64,
                &segs,
            )
            .unwrap();
            assert!(p2.len() as i64 <= s);
        }
        let table: Vec<i64> = (0..24).map(|x| (x % 6) * 4 + x / 6).collect();
        check_compose(
            Aff {
                base: 0,
                step: 1,
                outer: 6,
            },
            6,
            4,
            &table,
        );
        check_compose(
            Aff {
                base: 0,
                step: 6,
                outer: 1,
            },
            4,
            6,
            &table,
        );
    }

    #[test]
    fn compose_unmapped_and_overflow() {
        let segs = compress_table(&[1, 2, 3]);
        let f = Aff {
            base: 0,
            step: 1,
            outer: 0,
        };
        assert_eq!(compose(f, 5, 1, &segs), Err(AffineError::Unmapped));
        assert_eq!(compose(f, 3, 1, &segs).unwrap().len(), 1);
        assert!(compose(f, 0, 9, &segs).unwrap().is_empty());
        let big = [Seg {
            lo: 0,
            n: 3,
            base: i64::MAX,
            step: 1,
        }];
        assert_eq!(compose(f, 3, 1, &big), Err(AffineError::Overflow));
        let huge = Aff {
            base: 0,
            step: i64::MAX,
            outer: i64::MAX,
        };
        let r = compose_partial(huge, u64::MAX, u64::MAX, &segs);
        assert!(r.is_ok() || r == Err(AffineError::Overflow));
    }

    // Law 3
    fn expand_match(mt: &Match, dims: [u64; 4]) -> Vec<[u64; 4]> {
        let mut out = Vec::new();
        let total: u64 = mt.count.iter().product();
        for mut c in 0..total {
            let mut t = [0u64; 4];
            for y in 0..4 {
                t[y] = c % mt.count[y];
                c /= mt.count[y];
            }
            count_expanded(1);
            let tup = mt.tuple(t);
            let mut o = [0u64; 4];
            for x in 0..4 {
                assert!(
                    tup[x] >= 0 && tup[x] < dims[x] as i128,
                    "index out of the box"
                );
                o[x] = tup[x] as u64;
            }
            out.push(o);
        }
        out
    }

    fn brute_join(cols: &[(Aff, Aff)], dims: [u64; 4]) -> Vec<[u64; 4]> {
        let mut v = Vec::new();
        for i in 0..dims[0] {
            for j in 0..dims[1] {
                for k in 0..dims[2] {
                    for l in 0..dims[3] {
                        count_expanded(1);
                        if cols
                            .iter()
                            .all(|(a, b)| a.at(i, j).unwrap() == b.at(k, l).unwrap())
                        {
                            v.push([i, j, k, l]);
                        }
                    }
                }
            }
        }
        v
    }

    fn check_join(cols: &[(Aff, Aff)], dims: [u64; 4]) -> usize {
        let ca: Vec<Aff> = cols.iter().map(|c| c.0).collect();
        let cb: Vec<Aff> = cols.iter().map(|c| c.1).collect();
        let ms = match_keys_multi(&ca, dims[0], dims[1], &cb, dims[2], dims[3]).unwrap();
        let mut got: Vec<[u64; 4]> = ms.iter().flat_map(|m| expand_match(m, dims)).collect();
        let before = got.len();
        got.sort();
        got.dedup();
        assert_eq!(got.len(), before, "parts overlap {cols:?} {dims:?}");
        let mut want = brute_join(cols, dims);
        want.sort();
        assert_eq!(got, want, "{cols:?} {dims:?}");
        for m in &ms {
            assert_eq!(m.tuples().unwrap() as usize, expand_match(m, dims).len());
        }
        ms.len()
    }

    #[test]
    fn match_keys_equals_brute_force_join() {
        let mut r = Rng(0xdead_beef_cafe_f00d);
        for _ in 0..20000 {
            let aff = |r: &mut Rng| Aff {
                base: r.range(-6, 6),
                step: r.range(-3, 3),
                outer: r.range(-6, 6),
            };
            let (a, b) = (aff(&mut r), aff(&mut r));
            let dims = [0; 4].map(|_| r.range(0, 5) as u64);
            check_join(&[(a, b)], dims);
        }
    }

    #[test]
    fn match_keys_row_major_numberings() {
        let mut r = Rng(0x0bad_cafe_1234_5678);
        let mut max_parts = 0;
        for _ in 0..6000 {
            // dense numberings base + W*row + col, possibly transposed, shifted, mixed
            let num = |r: &mut Rng| {
                let w = r.range(1, 6);
                let base = r.range(-3, 8);
                if r.range(0, 1) == 0 {
                    Aff {
                        base,
                        step: 1,
                        outer: w,
                    }
                } else {
                    Aff {
                        base,
                        step: w,
                        outer: 1,
                    }
                }
            };
            let (a, b) = (num(&mut r), num(&mut r));
            let dims = [0; 4].map(|_| r.range(1, 6) as u64);
            max_parts = max_parts.max(check_join(&[(a, b)], dims));
        }
        assert!(max_parts >= 1);
        // 2-D key against a single column, either side
        for (w, nc) in [(4, 30), (16, 7), (3, 3), (5, 40)] {
            let a = Aff {
                base: 0,
                step: 1,
                outer: w,
            };
            let col = Aff {
                base: 2,
                step: 1,
                outer: 0,
            };
            check_join(&[(a, col)], [w as u64, 5, nc, 1]);
            check_join(&[(col, a)], [nc, 1, w as u64, 5]);
            let rev = Aff {
                base: 40,
                step: -1,
                outer: 0,
            };
            check_join(&[(a, rev)], [w as u64, 5, nc, 3]);
        }
    }

    #[test]
    fn match_keys_multi_columns() {
        let mut r = Rng(0x1357_9bdf_2468_ace0);
        for _ in 0..8000 {
            let ncol = r.range(0, 3) as usize;
            let cols: Vec<(Aff, Aff)> = (0..ncol)
                .map(|_| {
                    let aff = |r: &mut Rng| Aff {
                        base: r.range(-3, 3),
                        step: r.range(-2, 2),
                        outer: r.range(-3, 3),
                    };
                    (aff(&mut r), aff(&mut r))
                })
                .collect();
            let dims = [0; 4].map(|_| r.range(0, 5) as u64);
            check_join(&cols, dims);
        }
        assert_eq!(
            match_keys_multi(
                &[],
                1,
                1,
                &[Aff {
                    base: 0,
                    step: 0,
                    outer: 0
                }],
                1,
                1
            ),
            Err(AffineError::ColumnCount)
        );
    }

    #[test]
    fn match_keys_lattice_lines_and_corners() {
        let a = Aff {
            base: 0,
            step: 3,
            outer: 0,
        };
        let b = Aff {
            base: -1,
            step: 5,
            outer: 0,
        };
        assert_eq!(check_join(&[(a, b)], [40, 1, 40, 1]), 1);
        let a2 = Aff {
            base: 1,
            step: 6,
            outer: 0,
        };
        let b2 = Aff {
            base: 0,
            step: 3,
            outer: 0,
        };
        assert_eq!(check_join(&[(a2, b2)], [10, 2, 10, 2]), 0);
        let big = Aff {
            base: i64::MAX,
            step: i64::MAX,
            outer: 0,
        };
        let small = Aff {
            base: i64::MIN,
            step: i64::MIN,
            outer: 0,
        };
        let r = match_keys(big, 2, 1, small, 2, 1);
        assert!(r.is_ok() || r == Err(AffineError::Overflow));
        // no unit coefficient and not paired: still answered
        let a3 = Aff {
            base: 0,
            step: 6,
            outer: 10,
        };
        let b3 = Aff {
            base: 4,
            step: 15,
            outer: 0,
        };
        check_join(&[(a3, b3)], [5, 4, 6, 1]);
    }

    #[test]
    fn enumeration_counter_stays_zero_and_residues_follow_strides_not_lengths() {
        let n: u64 = 1_000;
        let before = enumerated_values();
        // row-major identity and shift, transposed, 2-D against a column, 1-D, lattice line
        let rm = Aff {
            base: 0,
            step: 1,
            outer: 1000,
        };
        let rm3 = Aff {
            base: 3,
            step: 1,
            outer: 1000,
        };
        let tr = Aff {
            base: 0,
            step: 1000,
            outer: 1,
        };
        let col = Aff {
            base: 5,
            step: 1,
            outer: 0,
        };
        let line = Aff {
            base: 0,
            step: 3,
            outer: 0,
        };
        let line2 = Aff {
            base: -1,
            step: 5,
            outer: 0,
        };
        assert!(!match_keys(rm, n, n, rm3, n, n).unwrap().is_empty());
        assert!(!match_keys(rm, n, n, tr, n, n).unwrap().is_empty());
        assert!(!match_keys(rm, n, n, col, n * n, 1).unwrap().is_empty());
        assert!(!match_keys(col, n * n, 1, rm, n, n).unwrap().is_empty());
        assert!(!match_keys(line, 400, 1, line2, 400, 1).unwrap().is_empty());
        match_keys_multi(&[rm, col], n, n, &[rm3, col], n, n).unwrap();
        assert_eq!(enumerated_values(), before);
        // no unit coefficient, three live axes, not paired
        let a = Aff {
            base: 0,
            step: 6,
            outer: 10,
        };
        let b = Aff {
            base: 4,
            step: 15,
            outer: 0,
        };
        let res0 = residue_classes();
        check_join(&[(a, b)], [5, 4, 6, 1]);
        assert!(residue_classes() > res0);
        assert_eq!(enumerated_values(), before);
        // the residue classes depend on the strides, not on the axis lengths
        let mut counts = Vec::new();
        for e in [6u64, 60, 600, 6000] {
            let r0 = residue_classes();
            let ms = match_keys(a, e, e, b, e, 1).unwrap();
            counts.push((residue_classes() - r0, ms.len()));
            let total: u128 = ms.iter().map(|m| m.tuples().unwrap()).sum();
            assert!(total > 0);
        }
        assert!(counts.iter().all(|c| c.0 == counts[0].0), "{counts:?}");
        assert_eq!(enumerated_values(), before);
    }

    // Law 4
    #[test]
    fn work_depends_on_runs_not_on_box_size() {
        let before = expanded();
        let n: u64 = 1_000_000;
        let t0 = std::time::Instant::now();
        // table of two huge runs; f walks it row by row
        let half = 500_000_000_000i64;
        let segs = vec![
            Seg {
                lo: 0,
                n: half as u64,
                base: 0,
                step: 2,
            },
            Seg {
                lo: half,
                n: half as u64,
                base: 7,
                step: -1,
            },
        ];
        let f = Aff {
            base: 0,
            step: 1,
            outer: 1_000_000,
        };
        let p = compose(f, n, n, &segs).unwrap();
        assert_eq!(p.len(), 2);
        assert_eq!(
            p[0].image,
            Aff {
                base: 0,
                step: 2,
                outer: 2_000_000
            }
        );
        let e = compose(
            Aff {
                base: 0,
                step: 1,
                outer: 0,
            },
            n,
            n,
            &segs[..1],
        );
        assert!(e.is_ok());
        let e = compose(f, n, n, &segs[..1]);
        assert_eq!(e, Err(AffineError::Unmapped));
        let q = compose(
            Aff {
                base: 0,
                step: 0,
                outer: 1,
            },
            n,
            n,
            &segs,
        )
        .unwrap();
        assert_eq!(q.len(), 1);
        // 1-D keys over huge boxes: one part, count by product
        let ms = match_keys(
            Aff {
                base: 0,
                step: 1,
                outer: 0,
            },
            n,
            n,
            Aff {
                base: 5,
                step: 1,
                outer: 0,
            },
            n,
            n,
        )
        .unwrap();
        assert_eq!(ms.len(), 1);
        assert_eq!(
            ms[0].tuples().unwrap(),
            (n as u128 - 5) * n as u128 * n as u128
        );
        // identity (shifted) of two row-major numberings n x n: two pairs, O(1) parts
        let w = n as i64;
        let a = Aff {
            base: 0,
            step: 1,
            outer: w,
        };
        let b = Aff {
            base: 3,
            step: 1,
            outer: w,
        };
        let ms = match_keys(a, n, n, b, n, n).unwrap();
        assert!(ms.len() <= 3);
        let total: u128 = ms.iter().map(|m| m.tuples().unwrap()).sum();
        assert_eq!(total, (n as u128) * (n as u128) - 3);
        // transposed numberings: one part
        let a = Aff {
            base: 0,
            step: 1,
            outer: 1000,
        };
        let b = Aff {
            base: 0,
            step: 1000,
            outer: 1,
        };
        let ms = match_keys(a, 1000, 1000, b, 1000, 1000).unwrap();
        assert_eq!(
            ms.iter().map(|m| m.tuples().unwrap()).sum::<u128>(),
            1_000_000
        );
        // a 2-D key against a single column of 16 million
        let a = Aff {
            base: 0,
            step: 1,
            outer: 16,
        };
        let col = Aff {
            base: 5,
            step: 1,
            outer: 0,
        };
        let ms = match_keys(a, 16, n, col, 16 * n, 1).unwrap();
        assert!(ms.len() <= 4, "{}", ms.len());
        let total: u128 = ms.iter().map(|m| m.tuples().unwrap()).sum();
        assert_eq!(total, 16 * n as u128 - 5);
        // two columns at once: the identity of two row-major numberings in two columns
        let ms = match_keys_multi(&[a, col], 16, n, &[a, col], 16, n).unwrap();
        assert!(ms.len() <= 4, "{}", ms.len());
        assert!(t0.elapsed().as_millis() < 2000, "{:?}", t0.elapsed());
        assert_eq!(expanded(), before, "the library expanded items");
    }

    // Run-list kernels
    fn rand_family(r: &mut Rng, ncols: usize, span: i64) -> Family {
        let cols = (0..ncols)
            .map(|_| Aff {
                base: r.range(-span, span),
                step: r.range(-2, 2),
                outer: r.range(-3, 3),
            })
            .collect();
        Family {
            i0: r.range(0, 5) as u64,
            j0: r.range(0, 5) as u64,
            n: r.range(0, 4) as u64,
            m: r.range(0, 4) as u64,
            cols,
        }
    }

    fn brute_runs(a: &[Family], b: &[Family]) -> Vec<(usize, usize, [u64; 4])> {
        let mut v = Vec::new();
        for (x, fa) in a.iter().enumerate() {
            for (y, fb) in b.iter().enumerate() {
                for i in 0..fa.n {
                    for j in 0..fa.m {
                        for k in 0..fb.n {
                            for l in 0..fb.m {
                                count_expanded(1);
                                if fa
                                    .cols
                                    .iter()
                                    .zip(&fb.cols)
                                    .all(|(p, q)| p.at(i, j).unwrap() == q.at(k, l).unwrap())
                                {
                                    v.push((x, y, [fa.i0 + i, fa.j0 + j, fb.i0 + k, fb.j0 + l]));
                                }
                            }
                        }
                    }
                }
            }
        }
        v
    }

    fn expand_joined(js: &[Joined]) -> Vec<(usize, usize, [u64; 4])> {
        let mut out = Vec::new();
        for jn in js {
            let m = &jn.m;
            let total: u64 = m.count.iter().product();
            for mut c in 0..total {
                let mut t = [0u64; 4];
                for y in 0..4 {
                    t[y] = c % m.count[y];
                    c /= m.count[y];
                }
                count_expanded(1);
                let tup = m.tuple(t);
                out.push((jn.a, jn.b, tup.map(|v| u64::try_from(v).unwrap())));
            }
        }
        out
    }

    fn check_runs(a: &[Family], b: &[Family]) {
        let js = join_runs(a, b).unwrap();
        let mut got = expand_joined(&js);
        let n = got.len();
        got.sort();
        got.dedup();
        assert_eq!(got.len(), n, "overlap");
        let mut want = brute_runs(a, b);
        want.sort();
        assert_eq!(got, want, "{a:?} {b:?}");
    }

    #[test]
    fn join_runs_equals_brute_force() {
        let mut r = Rng(0x7777_1234_abcd_0001);
        for _ in 0..3000 {
            let k = r.range(0, 3) as usize;
            let a: Vec<Family> = (0..r.range(0, 3))
                .map(|_| rand_family(&mut r, k, 4))
                .collect();
            let b: Vec<Family> = (0..r.range(0, 3))
                .map(|_| rand_family(&mut r, k, 4))
                .collect();
            check_runs(&a, &b);
        }
        let one = vec![Family::new(1, 1, vec![])];
        let two = vec![Family::new(
            1,
            1,
            vec![Aff {
                base: 0,
                step: 0,
                outer: 0,
            }],
        )];
        assert_eq!(join_runs(&one, &two), Err(AffineError::ColumnCount));
    }

    #[test]
    fn split_by_table_and_mapped_join_equal_brute_force() {
        let mut r = Rng(0x5151_5151_2222_3333);
        for _ in 0..3000 {
            let table = random_table(&mut r);
            let segs = compress_table(&table);
            let fam = rand_family(&mut r, 2, 6);
            let (subs, holes) = split_by_table(&fam, 0, &segs).unwrap();
            // coverage once, and the new column is table[old column]
            let mut seen: HashMap<(u64, u64), ()> = HashMap::new();
            for s in &subs {
                for i in 0..s.n {
                    for j in 0..s.m {
                        count_expanded(1);
                        let (gi, gj) = (s.i0 + i, s.j0 + j);
                        assert!(seen.insert((gi, gj), ()).is_none());
                        let (li, lj) = (gi - fam.i0, gj - fam.j0);
                        let key = fam.cols[0].at(li, lj).unwrap();
                        assert_eq!(
                            table.get(key as usize).filter(|_| key >= 0).copied(),
                            Some(s.cols[0].at(i, j).unwrap())
                        );
                        assert_eq!(fam.cols[1].at(li, lj).unwrap(), s.cols[1].at(i, j).unwrap());
                    }
                }
            }
            for h in &holes {
                for i in 0..h.n {
                    for j in 0..h.m {
                        assert!(seen
                            .insert((fam.i0 + h.i0 + i, fam.j0 + h.j0 + j), ())
                            .is_none());
                    }
                }
            }
            assert_eq!(seen.len() as u64, fam.n * fam.m);
            // join: a.col0 == table[b.col0] and col1 equal, brute force over the original
            let a = vec![rand_family(&mut r, 2, 6)];
            let (bs, _) = split_by_table(&fam, 0, &segs).unwrap();
            let js = join_runs(&a, &bs).unwrap();
            let mut got: Vec<(u64, u64, u64, u64)> = expand_joined(&js)
                .into_iter()
                .map(|(_, _, t)| (t[0], t[1], t[2], t[3]))
                .collect();
            got.sort();
            let mut want = Vec::new();
            for i in 0..a[0].n {
                for j in 0..a[0].m {
                    for k in 0..fam.n {
                        for l in 0..fam.m {
                            let key = fam.cols[0].at(k, l).unwrap();
                            let Some(mapped) =
                                (key >= 0).then(|| table.get(key as usize)).flatten()
                            else {
                                continue;
                            };
                            if a[0].cols[0].at(i, j).unwrap() == *mapped
                                && a[0].cols[1].at(i, j).unwrap() == fam.cols[1].at(k, l).unwrap()
                            {
                                want.push((a[0].i0 + i, a[0].j0 + j, fam.i0 + k, fam.j0 + l));
                            }
                        }
                    }
                }
            }
            want.sort();
            assert_eq!(got, want);
        }
    }

    #[test]
    fn segs_from_pieces_and_normalise_round_trip() {
        let mut r = Rng(0x4242_4242_9999_0001);
        for _ in 0..3000 {
            // a table, cut into random arithmetic parts, shuffled, then normalised
            let table = random_table(&mut r);
            let mut parts = Vec::new();
            for s in compress_table(&table) {
                let mut lo = 0u64;
                while lo < s.n {
                    let len = (r.range(1, 4) as u64).min(s.n - lo);
                    parts.push(Seg {
                        lo: s.lo + lo as i64,
                        n: len,
                        base: s.base + s.step * lo as i64,
                        step: if len == 1 { r.range(-3, 3) } else { s.step },
                    });
                    lo += len;
                }
            }
            parts.reverse();
            assert_eq!(normalise_segs(parts).unwrap(), compress_table(&table));
            // pieces of a composed table are a table
            let segs = compress_table(&table);
            let (n, m) = (r.range(1, 5) as u64, r.range(1, 5) as u64);
            let f = Aff {
                base: r.range(0, 4),
                step: r.range(0, 2),
                outer: r.range(0, 3),
            };
            let (pieces, _) = compose_partial(f, n, m, &segs).unwrap();
            let flat = segs_from_pieces(&pieces, n);
            let Ok(flat) = flat else {
                // pieces from a non-injective f can overlap in the flat index only if they
                // overlapped in the box, which compose never does
                panic!("overlap from disjoint pieces");
            };
            for i in 0..n {
                for j in 0..m {
                    let key = f.at(i, j).unwrap();
                    let want = (key >= 0)
                        .then(|| table.get(key as usize))
                        .flatten()
                        .copied();
                    assert_eq!(
                        lookup(&flat, (j * n + i) as i64),
                        want,
                        "{f:?} {n}x{m} {table:?}"
                    );
                }
            }
        }
        let overlap = [
            Seg {
                lo: 0,
                n: 3,
                base: 0,
                step: 1,
            },
            Seg {
                lo: 2,
                n: 3,
                base: 0,
                step: 1,
            },
        ];
        assert_eq!(normalise_segs(overlap.to_vec()), Err(AffineError::Overlap));
    }

    #[test]
    fn normalise_pieces_merges_contiguous_pieces() {
        let ps = vec![
            Piece {
                i0: 0,
                n: 4,
                j0: 2,
                m: 1,
                image: Aff {
                    base: 20,
                    step: 1,
                    outer: 0,
                },
            },
            Piece {
                i0: 0,
                n: 4,
                j0: 0,
                m: 1,
                image: Aff {
                    base: 0,
                    step: 1,
                    outer: 0,
                },
            },
            Piece {
                i0: 0,
                n: 4,
                j0: 1,
                m: 1,
                image: Aff {
                    base: 10,
                    step: 1,
                    outer: 0,
                },
            },
        ];
        let merged = normalise_pieces(ps);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].image.outer, 10);
        let total: u64 = merged.iter().map(|p| p.n * p.m).sum();
        assert_eq!(total, 12);
    }

    #[test]
    fn shared_parent_paths_do_not_pair_every_distinct_child() {
        let n = 512;
        let families: Vec<_> = (0..n)
            .map(|child| {
                FamilyN::new(
                    vec![1],
                    [17, child]
                        .into_iter()
                        .map(|base| AffN {
                            base,
                            coef: vec![0],
                        })
                        .collect(),
                )
            })
            .collect();
        let before = run_pair_tests();
        let joined = join_runs_n(&families, &families).unwrap();
        assert_eq!(joined.len(), n as usize);
        assert!(joined
            .iter()
            .enumerate()
            .all(|(i, pair)| (pair.a, pair.b) == (i, i)));
        assert_eq!(run_pair_tests() - before, n as u64);
    }

    #[test]
    fn join_runs_work_follows_overlapping_pairs_not_the_product() {
        let n: i64 = 100_000;
        let mk = |shift: i64, other: i64| -> Vec<Family> {
            (0..n)
                .map(|g| {
                    Family::new(
                        4,
                        1,
                        vec![
                            Aff {
                                base: 10 * g + shift,
                                step: 1,
                                outer: 0,
                            },
                            Aff {
                                base: other,
                                step: 0,
                                outer: 0,
                            },
                        ],
                    )
                })
                .collect()
        };
        let measured_join = |a: &[Family], b: &[Family]| {
            PAIR_WINDOW_CHECKS.set(0);
            PAIR_SOLVES.set(0);
            let before = run_pair_tests();
            let joined = join_runs(a, b).unwrap();
            (
                joined,
                run_pair_tests() - before,
                PAIR_WINDOW_CHECKS.get(),
                PAIR_SOLVES.get(),
            )
        };
        let (a, b) = (mk(0, 1), mk(2, 1));
        let (js, tests, window_checks, solves) = measured_join(&a, &b);
        // keys 10g..10g+3 against 10g+2..10g+5: two shared keys per family, one pair each
        assert_eq!(js.len(), n as usize);
        assert!(js.iter().all(|j| j.a == j.b && j.m.tuples() == Some(2)));
        assert_eq!(solves, n as usize);
        // Each new left interval expires its right predecessor. The next
        // right interval checks the previous and the current left intervals.
        assert!(
            window_checks <= 3 * n as usize,
            "{window_checks} active-interval checks for {n} overlapping pairs"
        );
        assert_eq!(tests, n as u64);
        // a disjoint second column avoids examining any pair
        let c = mk(2, 9);
        let (js, tests, window_checks, solves) = measured_join(&a, &c);
        assert!(js.is_empty());
        assert_eq!((tests, solves), (0, 0));
        assert!(window_checks <= n as usize);
        // all-overlapping lists: pair tests equal the product, as they must
        let few: Vec<Family> = (0..30)
            .map(|g| {
                Family::new(
                    4,
                    1,
                    vec![Aff {
                        base: g % 3,
                        step: 1,
                        outer: 0,
                    }],
                )
            })
            .collect();
        let (_, tests, _, solves) = measured_join(&few, &few);
        assert_eq!((tests, solves), (900, 900));
    }

    #[test]
    fn run_lists_of_a_thousand_families_join_without_enumeration() {
        let before = expanded();
        let enum_before = enumerated_values();
        let t0 = std::time::Instant::now();
        let f = 1000i64;
        // a-family g: 4 columns, keys overlap with the b-family of the same index only
        let a: Vec<Family> = (0..f)
            .map(|g| {
                Family::new(
                    16,
                    8,
                    vec![
                        Aff {
                            base: 5000 * g,
                            step: 1,
                            outer: 16,
                        },
                        Aff {
                            base: g,
                            step: 0,
                            outer: 0,
                        },
                        Aff {
                            base: 7,
                            step: 0,
                            outer: 0,
                        },
                        Aff {
                            base: 0,
                            step: 1,
                            outer: 0,
                        },
                    ],
                )
            })
            .collect();
        let b: Vec<Family> = (0..f)
            .map(|g| {
                Family::new(
                    16,
                    8,
                    vec![
                        Aff {
                            base: 5000 * g + 64,
                            step: 1,
                            outer: 16,
                        },
                        Aff {
                            base: g,
                            step: 0,
                            outer: 0,
                        },
                        Aff {
                            base: 7,
                            step: 0,
                            outer: 0,
                        },
                        Aff {
                            base: 64 % 16,
                            step: 1,
                            outer: 0,
                        },
                    ],
                )
            })
            .collect();
        let js = join_runs(&a, &b).unwrap();
        assert!(js.iter().all(|j| j.a == j.b));
        assert_eq!(js.len(), f as usize);
        let total: u128 = js.iter().map(|j| j.m.tuples().unwrap()).sum();
        // 64 shared keys per family; column 3 pins i against k-offset: k = i, so 16 i-values
        // pair with the 64 keys of which every 16th column agrees
        assert!(total > 0);
        // a stride-shuffle table of 10^4 entries splits each of 1000 families into few pieces
        let (s, l) = (100i64, 10_000i64);
        let w = l / s;
        let segs = compress_iter((0..l).map(|x| (x % w) * s + x / w));
        assert_eq!(segs.len() as i64, s);
        let fams: Vec<Family> = (0..f)
            .map(|g| {
                Family::new(
                    10,
                    1,
                    vec![
                        Aff {
                            base: 10 * g,
                            step: 1,
                            outer: 0,
                        },
                        Aff {
                            base: 0,
                            step: 0,
                            outer: 0,
                        },
                    ],
                )
            })
            .collect();
        let mut mapped = Vec::new();
        for fam in &fams {
            let (subs, holes) = split_by_table(fam, 0, &segs).unwrap();
            assert!(holes.is_empty());
            assert!(subs.len() <= 2, "{}", subs.len());
            mapped.extend(subs);
        }
        let target = vec![Family::new(
            l as u64,
            1,
            vec![
                Aff {
                    base: 0,
                    step: 1,
                    outer: 0,
                },
                Aff {
                    base: 0,
                    step: 0,
                    outer: 0,
                },
            ],
        )];
        let js = join_runs(&target, &mapped).unwrap();
        let total: u128 = js.iter().map(|j| j.m.tuples().unwrap()).sum();
        assert_eq!(total, l as u128);
        assert!(t0.elapsed().as_millis() < 5000, "{:?}", t0.elapsed());
        assert_eq!(expanded(), before);
        assert_eq!(enumerated_values(), enum_before);
    }

    // Three-axis families
    fn rand_family3(r: &mut Rng, ncols: usize, span: i64) -> Family3 {
        let cols = (0..ncols)
            .map(|_| Aff3 {
                base: r.range(-span, span),
                step: r.range(-2, 2),
                outer: r.range(-2, 2),
                cell: r.range(-2, 2),
            })
            .collect();
        Family3 {
            i0: r.range(0, 3) as u64,
            j0: r.range(0, 3) as u64,
            k0: r.range(0, 3) as u64,
            n: r.range(0, 3) as u64,
            m: r.range(0, 3) as u64,
            p: r.range(0, 3) as u64,
            cols,
        }
    }

    fn brute_runs3(a: &[Family3], b: &[Family3]) -> Vec<(usize, usize, [u64; 6])> {
        let mut v = Vec::new();
        for (x, fa) in a.iter().enumerate() {
            for (y, fb) in b.iter().enumerate() {
                for i in 0..fa.n {
                    for j in 0..fa.m {
                        for k in 0..fa.p {
                            for i2 in 0..fb.n {
                                for j2 in 0..fb.m {
                                    for k2 in 0..fb.p {
                                        count_expanded(1);
                                        if fa.cols.iter().zip(&fb.cols).all(|(p, q)| {
                                            p.at(i, j, k).unwrap() == q.at(i2, j2, k2).unwrap()
                                        }) {
                                            v.push((
                                                x,
                                                y,
                                                [
                                                    fa.i0 + i,
                                                    fa.j0 + j,
                                                    fa.k0 + k,
                                                    fb.i0 + i2,
                                                    fb.j0 + j2,
                                                    fb.k0 + k2,
                                                ],
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        v
    }

    fn expand_joined3(js: &[Joined3]) -> Vec<(usize, usize, [u64; 6])> {
        let mut out = Vec::new();
        for jn in js {
            let m = &jn.m;
            let total: u64 = m.count.iter().product();
            for mut c in 0..total {
                let mut t = [0u64; 6];
                for y in 0..6 {
                    t[y] = c % m.count[y];
                    c /= m.count[y];
                }
                count_expanded(1);
                out.push((jn.a, jn.b, m.slots(t).map(|v| u64::try_from(v).unwrap())));
            }
        }
        out
    }

    fn check_runs3(a: &[Family3], b: &[Family3]) {
        let js = join_runs3(a, b).unwrap();
        let mut got = expand_joined3(&js);
        let n = got.len();
        got.sort();
        got.dedup();
        assert_eq!(got.len(), n, "overlap");
        let mut want = brute_runs3(a, b);
        want.sort();
        assert_eq!(got, want, "{a:?} {b:?}");
    }

    #[test]
    fn join_runs3_equals_brute_force() {
        let mut r = Rng(0x3333_aaaa_5555_0001);
        for _ in 0..1500 {
            let k = r.range(0, 3) as usize;
            let a: Vec<Family3> = (0..r.range(0, 2))
                .map(|_| rand_family3(&mut r, k, 4))
                .collect();
            let b: Vec<Family3> = (0..r.range(0, 2))
                .map(|_| rand_family3(&mut r, k, 4))
                .collect();
            check_runs3(&a, &b);
        }
    }

    #[test]
    fn join_runs3_row_major_numberings() {
        let mut r = Rng(0x2222_cccc_7777_0009);
        for _ in 0..800 {
            // base + i + n*j + n*m*k, shifted, possibly with the axes permuted
            let num = |r: &mut Rng, n: i64, m: i64| {
                let mut w = [1, n, n * m];
                if r.range(0, 1) == 1 {
                    w.swap(0, 2);
                }
                Aff3 {
                    base: r.range(-2, 6),
                    step: w[0],
                    outer: w[1],
                    cell: w[2],
                }
            };
            let dims: Vec<i64> = (0..3).map(|_| r.range(1, 3)).collect();
            let mk = |r: &mut Rng, num: &mut dyn FnMut(&mut Rng) -> Aff3| Family3 {
                i0: r.range(0, 2) as u64,
                j0: 0,
                k0: r.range(0, 2) as u64,
                n: dims[0] as u64,
                m: dims[1] as u64,
                p: dims[2] as u64,
                cols: vec![
                    num(r),
                    Aff3 {
                        base: r.range(0, 1),
                        step: 0,
                        outer: 0,
                        cell: 0,
                    },
                ],
            };
            let mut nm = |r: &mut Rng| num(r, dims[0], dims[1]);
            let a = vec![mk(&mut r, &mut nm)];
            let b = vec![mk(&mut r, &mut nm)];
            check_runs3(&a, &b);
        }
    }

    #[test]
    fn split_by_table3_equals_brute_force() {
        let mut r = Rng(0x6060_6060_1111_2222);
        for _ in 0..3000 {
            let table = random_table(&mut r);
            let segs = compress_table(&table);
            let fam = rand_family3(&mut r, 2, 6);
            let (subs, holes) = split_by_table3(&fam, 0, &segs).unwrap();
            let mut seen: HashMap<(u64, u64, u64), ()> = HashMap::new();
            for s in &subs {
                for i in 0..s.n {
                    for j in 0..s.m {
                        for k in 0..s.p {
                            count_expanded(1);
                            let g = (s.i0 + i, s.j0 + j, s.k0 + k);
                            assert!(seen.insert(g, ()).is_none(), "covered twice");
                            let (li, lj, lk) = (g.0 - fam.i0, g.1 - fam.j0, g.2 - fam.k0);
                            let key = fam.cols[0].at(li, lj, lk).unwrap();
                            let want = (key >= 0)
                                .then(|| table.get(key as usize))
                                .flatten()
                                .copied();
                            assert_eq!(
                                want,
                                Some(s.cols[0].at(i, j, k).unwrap()),
                                "{fam:?} {table:?}"
                            );
                            assert_eq!(
                                fam.cols[1].at(li, lj, lk).unwrap(),
                                s.cols[1].at(i, j, k).unwrap()
                            );
                        }
                    }
                }
            }
            for h in &holes {
                for i in 0..h.n {
                    for j in 0..h.m {
                        for k in 0..h.p {
                            let g = (fam.i0 + h.i0 + i, fam.j0 + h.j0 + j, fam.k0 + h.k0 + k);
                            assert!(seen.insert(g, ()).is_none(), "covered twice");
                        }
                    }
                }
            }
            assert_eq!(
                seen.len() as u64,
                fam.n * fam.m * fam.p,
                "{fam:?} {table:?}"
            );
        }
    }

    #[test]
    fn cell_runs_over_two_dimensional_children_join_in_few_parts() {
        let enum_before = enumerated_values();
        let before = expanded();
        let t0 = std::time::Instant::now();
        // a child 16 x 8 under a run of 1000 cells; the cell column and a pin column that
        // depends on the cell and on the child's (i, j)
        let child = |shift: i64| -> Family3 {
            Family3::new(
                16,
                8,
                1000,
                vec![
                    Aff3 {
                        base: 0,
                        step: 0,
                        outer: 0,
                        cell: 1,
                    },
                    Aff3 {
                        base: shift,
                        step: 1,
                        outer: 16,
                        cell: 128,
                    },
                ],
            )
        };
        let (a, b) = (vec![child(0)], vec![child(0)]);
        let js = join_runs3(&a, &b).unwrap();
        // identity: cells equal and pins equal
        assert!(js.len() <= 2, "{}", js.len());
        let total: u128 = js.iter().map(|j| j.m.tuples().unwrap()).sum();
        assert_eq!(total, 16 * 8 * 1000);
        // a shift of the pin numbering by 5 keeps the cell pairing identity only where it can
        let js = join_runs3(&a, &[child(5)]).unwrap();
        assert!(js.len() <= 8, "{}", js.len());
        assert!(t0.elapsed().as_millis() < 2000, "{:?}", t0.elapsed());
        assert_eq!(expanded(), before);
        assert_eq!(enumerated_values(), enum_before);
    }

    // Families with any number of axes
    fn rand_family_n(r: &mut Rng, axes: usize, ncols: usize, span: i64) -> FamilyN {
        FamilyN {
            origin: (0..axes).map(|_| r.range(0, 2) as u64).collect(),
            dim: (0..axes).map(|_| r.range(0, 3) as u64).collect(),
            cols: (0..ncols)
                .map(|_| AffN {
                    base: r.range(-span, span),
                    coef: (0..axes).map(|_| r.range(-2, 2)).collect(),
                })
                .collect(),
        }
    }

    fn points(dim: &[u64]) -> Vec<Vec<u64>> {
        let mut v = vec![vec![]];
        for &e in dim {
            v = v
                .into_iter()
                .flat_map(|p| {
                    (0..e).map(move |x| {
                        let mut q = p.clone();
                        q.push(x);
                        q
                    })
                })
                .collect();
        }
        v
    }

    fn brute_runs_n(a: &[FamilyN], b: &[FamilyN]) -> Vec<(usize, usize, Vec<u64>)> {
        let mut out = Vec::new();
        for (x, fa) in a.iter().enumerate() {
            for (y, fb) in b.iter().enumerate() {
                for pa in points(&fa.dim) {
                    for pb in points(&fb.dim) {
                        count_expanded(1);
                        if fa
                            .cols
                            .iter()
                            .zip(&fb.cols)
                            .all(|(p, q)| p.at(&pa).unwrap() == q.at(&pb).unwrap())
                        {
                            let g: Vec<u64> = pa
                                .iter()
                                .zip(&fa.origin)
                                .chain(pb.iter().zip(&fb.origin))
                                .map(|(t, o)| t + o)
                                .collect();
                            out.push((x, y, g));
                        }
                    }
                }
            }
        }
        out
    }

    fn expand_joined_n(js: &[JoinedN]) -> Vec<(usize, usize, Vec<u64>)> {
        let mut out = Vec::new();
        for jn in js {
            for t in points(&jn.m.count) {
                count_expanded(1);
                let g =
                    jn.m.slots(&t)
                        .into_iter()
                        .map(|v| u64::try_from(v).unwrap())
                        .collect();
                out.push((jn.a, jn.b, g));
            }
        }
        out
    }

    #[test]
    fn grouped_self_join_keeps_the_order_of_the_selected_affine_matches() {
        let line = |base, step, count| {
            FamilyN::new(
                vec![count],
                vec![
                    AffN {
                        base: 6,
                        coef: vec![0],
                    },
                    AffN {
                        base,
                        coef: vec![step],
                    },
                ],
            )
        };
        let families = [line(0, 1, 5), line(2, 0, 1), line(4, -2, 3), line(8, 1, 3)];
        let groups = [0, 1, 1, 2];
        let all = join_runs_n(&families, &families).unwrap();
        let mut seen = std::collections::BTreeSet::new();
        let expected: Vec<_> = all
            .chunk_by(|a, b| (a.a, a.b) == (b.a, b.b))
            .filter_map(|rows| {
                let row = &rows[0];
                let pair = (groups[row.a], groups[row.b]);
                (rows.len() == 1 && pair.0 < pair.1 && seen.insert(pair)).then(|| row.clone())
            })
            .collect();
        assert!(!expected.is_empty());
        let mut matches = Vec::new();
        try_for_each_first_unique_group_join_n(
            &families,
            |row| groups[row],
            |a, b, hit| {
                if let Some(m) = hit {
                    matches.push(JoinedN { a, b, m });
                }
                Ok::<_, AffineError>(())
            },
        )
        .unwrap();
        assert_eq!(matches, expected);
    }

    #[test]
    fn two_affine_boxes_can_fix_every_axis_without_a_matrix() {
        let f = |base, coef| AffN { base, coef };
        let left = FamilyN {
            dim: vec![4, 7],
            origin: vec![11, 15],
            cols: vec![
                f(1, vec![2, 0]),
                f(1, vec![1, 1]),
                f(17, vec![0, 0]),
                f(1, vec![0, 0]),
                f(1, vec![1, -2]),
            ],
        };
        let right = FamilyN {
            dim: vec![5, 4],
            origin: vec![7, 9],
            cols: vec![
                f(5, vec![0, 0]),
                f(8, vec![0, 0]),
                f(11, vec![3, 0]),
                f(-9, vec![2, 3]),
                f(-9, vec![1, 0]),
            ],
        };
        let mut incompatible = right.clone();
        incompatible.cols[4].base += 1;
        let left = [left];
        let right = [right, incompatible];
        let expected = join_runs_n(&left, &right).unwrap();
        assert_eq!(expected.len(), 1);
        assert_eq!(expected[0].m.start, [13, 20, 9, 11]);
        let mut actual = Vec::new();
        try_for_each_join_n_with_singletons(&left, &right, |a, b, hit| {
            assert!(matches!(hit, IntersectionN::Singleton { .. }));
            actual.push(JoinedN {
                a,
                b,
                m: hit.into_match(),
            });
            Ok::<_, AffineError>(())
        })
        .unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn singleton_join_solves_a_separable_multiaxis_box_without_a_matrix() {
        let f = |base, coef| AffN { base, coef };
        let block = FamilyN {
            dim: vec![5, 6, 1, 4],
            origin: vec![21, 7, 9, 40],
            cols: vec![
                f(12, vec![2, 0, 17, 1]),
                f(20, vec![0, -3, -19, 0]),
                f(-4, vec![0, 3, 22, 5]),
                f(-3, vec![1, 0, 0, 0]),
            ],
        };
        let point = FamilyN {
            dim: vec![1],
            origin: vec![2],
            cols: [19, 14, 7, 0].map(|base| f(base, vec![0])).to_vec(),
        };
        let mut incompatible = point.clone();
        incompatible.cols[3].base = 1;
        let points = [point, incompatible];
        for (left, right, original) in [
            (
                &points[..],
                std::slice::from_ref(&block),
                vec![2, 24, 9, 9, 41],
            ),
            (
                std::slice::from_ref(&block),
                &points[..],
                vec![24, 9, 9, 41, 2],
            ),
        ] {
            let expected = join_runs_n(left, right).unwrap();
            assert_eq!(expected.len(), 1);
            assert_eq!(expected[0].m.start, original);
            let mut actual = Vec::new();
            try_for_each_join_n_with_singletons(left, right, |a, b, hit| {
                assert!(matches!(hit, IntersectionN::Singleton { .. }));
                actual.push(JoinedN {
                    a,
                    b,
                    m: hit.into_match(),
                });
                Ok::<_, AffineError>(())
            })
            .unwrap();
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn singleton_join_defers_its_matrix_and_preserves_sliced_origins() {
        let left = FamilyN {
            dim: vec![1, 1],
            origin: vec![3, 5],
            cols: vec![AffN {
                base: 9,
                coef: vec![7, -4],
            }],
        };
        let right = FamilyN {
            dim: vec![1],
            origin: vec![2],
            cols: vec![AffN {
                base: 9,
                coef: vec![8],
            }],
        };
        let mut expected = Vec::new();
        visit_join_pair_n(
            std::slice::from_ref(&left),
            std::slice::from_ref(&right),
            0,
            0,
            &mut |hit| {
                expected.push(hit);
                Ok::<_, AffineError>(())
            },
        )
        .unwrap();
        let mut different = right.clone();
        different.cols[0].base += 1;
        let mut hits = Vec::new();
        try_for_each_join_n_with_singletons(&[left], &[right, different], |a, b, intersection| {
            assert!(matches!(intersection, IntersectionN::Singleton { .. }));
            hits.push(JoinedN {
                a,
                b,
                m: intersection.into_match(),
            });
            Ok::<_, AffineError>(())
        })
        .unwrap();
        assert_eq!(hits, expected);
        assert_eq!(hits[0].m.start, [3, 5, 2]);
    }

    #[test]
    fn translated_box_joins_share_only_identical_affine_solutions() {
        let left = (0..64)
            .map(|placement| {
                FamilyN::new(
                    vec![4, 2],
                    vec![
                        AffN {
                            base: placement * 32,
                            coef: vec![0, 0],
                        },
                        AffN {
                            base: 0,
                            coef: vec![1, 0],
                        },
                        AffN {
                            base: 0,
                            coef: vec![0, -1],
                        },
                    ],
                )
            })
            .collect::<Vec<_>>();
        let mut right = left.clone();
        right[32].cols[1].base += 1;
        right[63].origin = vec![19, 7];
        let mut expected = Vec::new();
        for index in 0..left.len() {
            visit_join_pair_n(&left, &right, index, index, &mut |hit| {
                expected.push(hit);
                Ok::<_, AffineError>(())
            })
            .unwrap();
        }

        let mut hits = Vec::new();
        let mut first = None;
        try_for_each_join_n_with_singletons(&left, &right, |a, b, hit| {
            if a == 63 {
                assert!(matches!(hit, IntersectionN::Affine(_)));
            } else if let IntersectionN::SharedAffine(part) = &hit {
                if let Some(original) = &first {
                    assert_eq!(Arc::ptr_eq(original, part), a != 32);
                } else {
                    first = Some(Arc::clone(part));
                }
            } else {
                panic!("translated affine box did not share its solution");
            }
            hits.push(JoinedN {
                a,
                b,
                m: hit.into_match(),
            });
            Ok::<_, AffineError>(())
        })
        .unwrap();
        assert_eq!(hits, expected);
        assert_eq!(
            &hits.last().unwrap().m.start[2..],
            &[hits[0].m.start[2] + 19, hits[0].m.start[3] + 7]
        );
    }

    #[test]
    fn prepared_first_column_residues_reject_impossible_solves_in_order() {
        let line = |base, step| {
            FamilyN::new(
                vec![1, 6],
                vec![AffN {
                    base,
                    coef: vec![i64::MIN, step],
                }],
            )
        };
        let left = [line(-10, 4)];
        let impossible = [line(9, -4)];
        let prepared = |family: &FamilyN| Cow::Owned(PreparedJoinKey::from(family.clone()));
        let before = PREPARED_SOLUTIONS.with(|cache| cache.borrow().equations.lookups);
        let before_pairs = run_pair_tests();
        try_for_each_prepared_join_n_with_singletons(
            &left.each_ref().map(prepared),
            &impossible.each_ref().map(prepared),
            None,
            |_, _| true,
            |_, _, _| -> Result<(), AffineError> { panic!("different residues cannot join") },
        )
        .unwrap();
        assert_eq!(run_pair_tests() - before_pairs, 1);
        assert_eq!(
            PREPARED_SOLUTIONS.with(|cache| cache.borrow().equations.lookups) - before,
            0,
            "an overlapping pair with different pin residues still reached the solver"
        );

        let right = [
            impossible[0].clone(),
            line(10, -4),
            FamilyN::new(
                vec![4, 4],
                vec![AffN {
                    base: -2,
                    coef: vec![2, 4],
                }],
            ),
            line(0, 6),
        ];
        let expected = join_runs_n(&left, &right).unwrap();
        assert!(!expected.is_empty());
        let mut actual = Vec::new();
        try_for_each_prepared_join_n_with_singletons(
            &left.each_ref().map(prepared),
            &right.each_ref().map(prepared),
            None,
            |_, _| true,
            |a, b, hit| {
                actual.push(JoinedN {
                    a,
                    b,
                    m: hit.into_match(),
                });
                Ok::<_, AffineError>(())
            },
        )
        .unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn prepared_first_column_residues_preserve_shape_bound_and_slot_errors() {
        let line = |base, step| {
            FamilyN::new(
                vec![6],
                vec![AffN {
                    base,
                    coef: vec![step],
                }],
            )
        };
        let left = line(-10, 4);
        let mut wrong_shape = line(9, -4);
        wrong_shape.cols[0].coef.clear();
        let wrong_bounds = line(i64::MAX, 4);
        let mut wrong_origin = line(10, -4);
        wrong_origin.origin[0] = u64::MAX;
        for (right, expected) in [
            (wrong_shape, AffineError::Shape),
            (wrong_bounds, AffineError::Overflow),
            (wrong_origin, AffineError::Overflow),
        ] {
            let original = join_runs_n(std::slice::from_ref(&left), std::slice::from_ref(&right));
            assert_eq!(original, Err(expected.clone()));
            let result = try_for_each_prepared_join_n_with_singletons(
                &[Cow::Owned(PreparedJoinKey::from(left.clone()))],
                &[Cow::Owned(PreparedJoinKey::from(right))],
                None,
                |_, _| true,
                |_, _, _| Ok::<_, AffineError>(()),
            );
            assert_eq!(result, Err(expected));
        }
    }

    #[test]
    fn prepared_joins_reuse_the_exact_solution_across_independent_groups() {
        let row = |placement, delta, origin| FamilyN {
            origin,
            dim: vec![9, 2],
            cols: vec![
                AffN {
                    base: placement,
                    coef: vec![0, 0],
                },
                AffN {
                    base: delta,
                    coef: vec![1, 0],
                },
                AffN {
                    base: 0,
                    coef: vec![0, -1],
                },
            ],
        };
        let hit_count = || PREPARED_SOLUTIONS.with(|cache| cache.borrow().equations.hits);
        let shift_count = || PREPARED_SOLUTIONS.with(|cache| cache.borrow().shifted.hits);
        let mut same_equation = None;
        let mut same_translation = None;
        for (placement, delta, offsets) in [
            (10, 0, [0, 0]),
            (1000, 0, [0, 0]),
            (15, 1, [0, 0]),
            (1100, 0, [5, 3]),
            (1200, 0, [5, 3]),
        ] {
            let left = row(placement, 0, vec![0, 0]);
            let right = row(placement, delta, offsets.to_vec());
            let expected =
                join_runs_n(std::slice::from_ref(&left), std::slice::from_ref(&right)).unwrap();
            let prepared_left = [Cow::Owned(left.into())];
            let prepared_right = [Cow::Owned(right.into())];
            let before = hit_count();
            let translated_before = shift_count();
            let mut actual = Vec::new();
            try_for_each_prepared_join_n_with_singletons(
                &prepared_left,
                &prepared_right,
                None,
                |_, _| true,
                |a, b, hit| {
                    if delta == 0 && offsets == [0, 0] {
                        let IntersectionN::SharedAffine(part) = &hit else {
                            panic!("expected a shared solution")
                        };
                        if let Some(original) = &same_equation {
                            assert!(Arc::ptr_eq(original, part));
                        } else {
                            same_equation = Some(Arc::clone(part));
                        }
                    }
                    if offsets == [5, 3] {
                        let IntersectionN::SharedAffine(part) = &hit else {
                            panic!("expected shared translated slots")
                        };
                        if let Some(original) = &same_translation {
                            assert!(Arc::ptr_eq(original, part));
                        } else {
                            same_translation = Some(Arc::clone(part));
                        }
                    }
                    actual.push(JoinedN {
                        a,
                        b,
                        m: hit.into_match(),
                    });
                    Ok::<_, AffineError>(())
                },
            )
            .unwrap();
            assert_eq!(actual, expected);
            assert_eq!(
                hit_count() - before,
                u64::from(placement == 1000 || placement >= 1100)
            );
            assert_eq!(
                shift_count() - translated_before,
                u64::from(placement == 1200)
            );
        }
    }

    #[test]
    fn prepared_equation_shape_ignores_only_bases_and_origins() {
        let first = FamilyN {
            origin: vec![2, 5],
            dim: vec![12, 9],
            cols: vec![AffN {
                base: 7,
                coef: vec![3, -2],
            }],
        };
        let mut translated = first.clone();
        translated.origin = vec![0, 3];
        translated.cols[0].base = i64::MIN + 50;
        let shape = |key: FamilyN| {
            let prepared: Cow<'_, PreparedJoinKey> = Cow::Owned(key.into());
            prepared.equation_shape().unwrap()
        };
        assert_eq!(shape(first.clone()), shape(translated));
        let mut different = first.clone();
        different.cols[0].coef[1] = 2;
        assert_ne!(shape(first.clone()), shape(different));
        let mut shorter = first.clone();
        shorter.dim[1] -= 1;
        assert_ne!(shape(first), shape(shorter));
    }

    #[test]
    fn warmed_solver_checks_complete_keys_on_a_hash_collision() {
        let line = |base| {
            FamilyN::new(
                vec![8],
                vec![AffN {
                    base,
                    coef: vec![1],
                }],
            )
        };
        let left = line(0);
        let mut cache = JoinSolutions {
            reuse_across_calls: true,
            ..JoinSolutions::default()
        };
        let forced_hash = 123;
        for delta in 0..=4 {
            cache.key = vec![i128::from(delta)];
            assert_eq!(cache.position(forced_hash), None);
            let right = line(delta);
            let expected = solve_family_pair(&left, &right).unwrap();
            let Solutions::Shared(hits) = cache.solve(&left, &right, Some(forced_hash)).unwrap()
            else {
                panic!("expected a reusable exact solution");
            };
            assert_eq!(
                hits.iter().map(Arc::as_ref).collect::<Vec<_>>(),
                expected.iter().collect::<Vec<_>>()
            );
        }
        cache.key = vec![0];
        assert_eq!(cache.position(forced_hash), None);
        for delta in 1..=4 {
            cache.key = vec![delta];
            let position = cache.position(forced_hash).unwrap();
            assert_eq!(cache.parts(forced_hash, position).len(), 1);
        }
    }

    #[test]
    fn reused_equation_scratch_keeps_the_same_order_after_overflow() {
        let mut scratch = EquationScratch::default();
        let big = [([1, 0], 2), ([i128::MAX, 0], 0)];
        assert_eq!(
            solve_equations_using(big, &[4, 4], &mut scratch),
            Err(AffineError::Overflow)
        );
        let valid = [([1, -1], 0), ([1, 1], 4)];
        let expected = solve_equations(valid, &[4, 4]).unwrap();
        assert_eq!(
            solve_equations_using(valid, &[4, 4], &mut scratch).unwrap(),
            expected
        );
        assert_eq!(expected[0].start, [2, 2]);
    }

    #[test]
    fn skewed_interval_axis_scores_sort_only_the_small_side() {
        let left: Bounds = (0..64)
            .map(|index| (index % 5 == 0).then(|| Cow::Owned(vec![(-100 + index, index + 1)])))
            .collect();
        let right: Bounds = (0..4096)
            .map(|index| (index % 11 != 0).then(|| Cow::Owned(vec![(index - 2100, index - 2080)])))
            .collect();
        let expected = left
            .iter()
            .flatten()
            .flat_map(|a| right.iter().flatten().map(move |b| (a[0], b[0])))
            .filter(|&((lo, hi), (start, end))| lo <= end && start <= hi)
            .count() as u128;
        let before = INTERVAL_SCORE_SORTED_ROWS.with(Cell::get);
        let counts = [
            left.iter().flatten().count(),
            right.iter().flatten().count(),
        ];
        assert_eq!(overlap_count(&left, &right, 0, counts), expected);
        assert_eq!(INTERVAL_SCORE_SORTED_ROWS.with(Cell::get) - before, 13);
    }

    #[test]
    fn prepared_keys_reuse_checked_bounds_and_keep_join_order_and_error_precedence() {
        let row = |base, step, length| {
            let mut family = FamilyN::new(
                vec![length],
                vec![
                    AffN {
                        base,
                        coef: vec![step],
                    },
                    AffN {
                        base: -3,
                        coef: vec![0],
                    },
                ],
            );
            family.origin[0] = 11;
            family
        };
        let left = [row(4, -2, 3), row(2, 0, 1)];
        let right = [row(2, 0, 1), row(0, 1, 0), row(2, 0, 1), row(0, 2, 3)];
        let mut expected = Vec::new();
        let first = |index| index + 1;
        try_for_each_join_n_with_singletons_from(&left, &right, first, |a, b, hit| {
            expected.push((a, b, hit.into_match()));
            Ok::<_, AffineError>(())
        })
        .unwrap();
        assert_eq!(
            expected
                .iter()
                .map(|(a, b, _)| (*a, *b))
                .collect::<Vec<_>>(),
            [(0, 2), (0, 3), (1, 2), (1, 3)]
        );

        let left = left.map(PreparedJoinKey::from);
        let right = right.map(PreparedJoinKey::from);
        let borrowed_left = left.each_ref().map(Cow::Borrowed);
        let borrowed_right = right.each_ref().map(Cow::Borrowed);
        let visit = || {
            let mut matches = Vec::new();
            try_for_each_prepared_join_n_with_singletons(
                &borrowed_left,
                &borrowed_right,
                Some(&first),
                |_, _| true,
                |a, b, hit| {
                    matches.push((a, b, hit.into_match()));
                    Ok::<_, AffineError>(())
                },
            )
            .unwrap();
            matches
        };
        assert!(left[0].bounds.get().is_none());
        assert_eq!(visit(), expected);
        let original = left[0].bounds.get().unwrap().as_ref().unwrap();
        assert_eq!(visit(), expected);
        assert!(std::ptr::eq(
            original,
            left[0].bounds.get().unwrap().as_ref().unwrap()
        ));

        let overflowing = [Cow::Owned(row(i64::MAX, 1, 2).into())];
        let mut malformed = row(0, 0, 1);
        malformed.origin.clear();
        let malformed = [Cow::Owned(malformed.into())];
        fn never(_: usize, _: usize, _: IntersectionN<'_>) -> Result<(), AffineError> {
            panic!("invalid input produced a match")
        }
        assert_eq!(
            try_for_each_prepared_join_n_with_singletons(
                &overflowing,
                &malformed,
                Some(&first),
                |_, _| true,
                never
            ),
            Err(AffineError::Shape),
        );
        assert_eq!(
            try_for_each_prepared_join_n_with_singletons(
                &overflowing,
                &borrowed_right,
                Some(&first),
                |_, _| true,
                never
            ),
            Err(AffineError::Overflow),
        );
    }

    #[test]
    fn interval_join_skips_early_ordinals_before_collecting_overlapping_leaves() {
        let run = |n, base, step| {
            FamilyN::new(
                vec![n],
                vec![
                    AffN {
                        base,
                        coef: vec![step],
                    },
                    AffN {
                        base: -4,
                        coef: vec![0],
                    },
                ],
            )
        };
        let left = [run(6, 0, 1), run(1, 2, 0), run(3, 0, 1)];
        let right = (0..256)
            .map(|index| {
                if index % 11 == 0 {
                    run(0, 0, 1)
                } else if index % 13 == 0 {
                    run(6, 30, 1)
                } else if index % 7 == 0 {
                    run(1, 2, 0)
                } else {
                    run(5, 1, 1)
                }
            })
            .collect::<Vec<_>>();
        let starts = [150, 64, 300];
        let run_ordinary = |output: &mut Vec<_>| {
            try_for_each_join_n_with_singletons_where(
                &left,
                &right,
                |a, b| b >= starts[a],
                |a, b, hit| {
                    output.push((a, b, hit.into_match()));
                    Ok::<_, AffineError>(())
                },
            )
            .unwrap();
        };
        let mut expected = Vec::new();
        let before = INTERVAL_JOIN_LEAVES.with(Cell::get);
        run_ordinary(&mut expected);
        let ordinary_leaves = INTERVAL_JOIN_LEAVES.with(Cell::get) - before;
        assert!(!expected.is_empty());
        assert!(expected
            .iter()
            .all(|&(a, b, _)| a < 2 && b >= starts[a] && b % 11 != 0));
        let mut actual = Vec::new();
        let before = INTERVAL_JOIN_LEAVES.with(Cell::get);
        try_for_each_join_n_with_singletons_from(
            &left,
            &right,
            |a| starts[a],
            |a, b, hit| {
                actual.push((a, b, hit.into_match()));
                Ok::<_, AffineError>(())
            },
        )
        .unwrap();
        assert_eq!(actual, expected);
        assert!(INTERVAL_JOIN_LEAVES.with(Cell::get) - before < ordinary_leaves);

        let mut invalid = run(5, 1, 1);
        invalid.cols[0].coef.clear();
        let error = try_for_each_join_n_with_singletons_from(
            &left,
            &[invalid],
            |_| usize::MAX,
            |_, _, _| Ok::<_, AffineError>(()),
        )
        .unwrap_err();
        assert!(matches!(error, AffineError::Shape));
    }

    #[test]
    fn grouped_self_join_reads_only_forward_interval_leaves() {
        let groups = 64;
        let ranges = vec![
            FamilyN::new(
                vec![2],
                vec![AffN {
                    base: 0,
                    coef: vec![1]
                }]
            );
            groups
        ];
        let mut hits = Vec::new();
        let before = INTERVAL_JOIN_LEAVES.with(Cell::get);
        try_for_each_first_unique_group_join_n(
            &ranges,
            |index| index,
            |left, right, matched| {
                assert!(matched.is_some());
                hits.push((left, right));
                Ok::<_, AffineError>(())
            },
        )
        .unwrap();
        let expected: Vec<_> = (0..groups)
            .flat_map(|left| (left + 1..groups).map(move |right| (left, right)))
            .collect();
        assert_eq!(hits, expected);
        assert_eq!(
            INTERVAL_JOIN_LEAVES.with(Cell::get) - before,
            expected.len()
        );
    }

    #[test]
    fn mixed_units_screen_a_single_fixed_coordinate_and_a_varying_interval() {
        for side in [8, 32] {
            let mut families = Vec::new();
            let mut expected = Vec::new();
            for row in 0..side {
                for lane in (0..side).rev() {
                    let start = families.len();
                    let mut uses = [(2, 3 * lane, 1), (1, 3 * lane + 1, 0)];
                    let mut offsets = vec![1, 0];
                    if (row + lane) % 2 != 0 {
                        uses.reverse();
                        offsets.reverse();
                    }
                    for (size, base, step) in uses {
                        let column = |base, coef| AffN {
                            base,
                            coef: vec![coef],
                        };
                        families.push(FamilyN::new(
                            vec![size],
                            vec![
                                column(17, 0),
                                column(row, 0),
                                column(34, 0),
                                column(51, 0),
                                column(base, step),
                            ],
                        ));
                    }
                    expected.push((start, start + 1, offsets));
                }
            }
            let before = run_pair_tests();
            let mut matches = Vec::new();
            try_for_each_first_unique_group_join_n(
                &families,
                |i| i,
                |a, b, hit| {
                    matches.push((a, b, hit.unwrap().start));
                    Ok::<_, AffineError>(())
                },
            )
            .unwrap();
            assert_eq!(matches, expected);
            assert_eq!(run_pair_tests() - before, expected.len() as u64);
        }
    }

    #[test]
    fn mixed_units_join_only_within_the_same_fixed_path_coordinates() {
        for side in [8, 32] {
            let mut families = Vec::new();
            let mut expected = Vec::new();
            for row in 0..side {
                for rack in (0..side).rev() {
                    let start = families.len();
                    let mut uses = [(3, 0, 1), (1, 2, 0)];
                    let mut offsets = vec![2, 0];
                    if (row + rack) % 2 != 0 {
                        uses.reverse();
                        offsets.reverse();
                    }
                    for (size, pin, step) in uses {
                        let column = |base, coef| AffN {
                            base,
                            coef: vec![coef],
                        };
                        families.push(FamilyN::new(
                            vec![size],
                            vec![
                                column(row, 0),
                                column(rack, 0),
                                column(17, 0),
                                column(23, 0),
                                column(pin, step),
                            ],
                        ));
                    }
                    expected.push((start, start + 1, offsets));
                }
            }
            let before = run_pair_tests();
            let mut hits = Vec::new();
            try_for_each_first_unique_group_join_n(
                &families,
                |i| i,
                |a, b, matched| {
                    hits.push((a, b, matched.unwrap().start));
                    Ok::<_, AffineError>(())
                },
            )
            .unwrap();
            assert_eq!(hits, expected);
            assert_eq!(run_pair_tests() - before, expected.len() as u64);
        }
    }

    #[test]
    fn indexed_point_collisions_do_not_choose_the_mixed_join_column() {
        let column = |base, step| AffN {
            base,
            coef: vec![step],
        };
        let points = (0..256)
            .map(|pin| FamilyN::new(vec![1], vec![column(0, 0), column(pin, 0)]))
            .collect::<Vec<_>>();
        let mut right = points.clone();
        for placement in 1..=128 {
            right.push(FamilyN::new(
                vec![2],
                vec![column(placement, 0), column(0, 255)],
            ));
        }
        for (left, right) in [(&points, &right), (&right, &points)] {
            let before = run_pair_tests();
            let hits = join_runs_n(left, right).unwrap();
            assert_eq!(hits.len(), points.len());
            for (index, hit) in hits.iter().enumerate() {
                assert_eq!(
                    (hit.a, hit.b, hit.m.start.as_slice()),
                    (index, index, &[0, 0][..])
                );
            }
            assert_eq!(
                run_pair_tests() - before,
                points.len() as u64,
                "disjoint ranges should not be tested against point keys"
            );
        }
    }

    #[test]
    fn a_point_meeting_one_varying_axis_keeps_only_its_exact_slice_offsets() {
        let line = FamilyN {
            dim: vec![1, 4],
            origin: vec![2, 7],
            cols: vec![
                AffN {
                    base: 15,
                    coef: vec![99, -3],
                },
                AffN {
                    base: 2,
                    coef: vec![0, 4],
                },
            ],
        };
        let point = |x, y| FamilyN {
            dim: vec![1],
            origin: vec![11],
            cols: vec![
                AffN {
                    base: x,
                    coef: vec![0],
                },
                AffN {
                    base: y,
                    coef: vec![77],
                },
            ],
        };
        for (p, expected_count) in [(point(9, 10), 1), (point(8, 10), 0), (point(9, 6), 0)] {
            for (a, b) in [(&line, &p), (&p, &line)] {
                let mut oracle = Vec::new();
                visit_join_pair_n(
                    std::slice::from_ref(a),
                    std::slice::from_ref(b),
                    0,
                    0,
                    &mut |hit| {
                        oracle.push(hit.m);
                        Ok::<_, AffineError>(())
                    },
                )
                .unwrap();
                let mut actual = Vec::new();
                try_for_each_join_n_with_singletons(
                    std::slice::from_ref(a),
                    std::slice::from_ref(b),
                    |_, _, hit| {
                        assert!(
                            matches!(hit, IntersectionN::Singleton { .. }),
                            "a single selected index allocated the general equation matrix"
                        );
                        actual.push(hit.into_match());
                        Ok::<_, AffineError>(())
                    },
                )
                .unwrap();
                assert_eq!(oracle.len(), expected_count);
                assert_eq!(actual, oracle);
            }
        }
    }

    #[test]
    fn join_n_callback_stops_before_testing_the_remaining_pairs() {
        let run = FamilyN::new(
            vec![1],
            vec![AffN {
                base: 0,
                coef: vec![0],
            }],
        );
        let left = vec![run.clone(); 64];
        let right = vec![run; 128];
        let before = run_pair_tests();
        let mut callbacks = 0;
        let result = try_for_each_join_n(&left, &right, |join| {
            callbacks += 1;
            assert_eq!((join.a, join.b), (0, 0));
            Err(AffineError::Unmapped)
        });
        assert_eq!(result, Err(AffineError::Unmapped));
        assert_eq!(callbacks, 1);
        assert_eq!(run_pair_tests() - before, 1);
    }

    #[test]
    fn multi_column_panel_points_skip_near_misses_and_keep_affine_matches() {
        // A panel key is the pin followed by the component path. Both halves
        // cover the same instances and pins individually, but opposing parity
        // means the complete tuples disagree.
        let point = |pin, row, tray| {
            FamilyN::new(
                vec![1],
                [pin, 12, row, tray]
                    .into_iter()
                    .map(|base| AffN {
                        base,
                        coef: vec![0],
                    })
                    .collect(),
            )
        };
        let mut left = Vec::new();
        let mut right = Vec::new();
        for row in 0..16 {
            for tray in 0..16 {
                let pin = (row + tray) % 2;
                left.push(point(pin, row, tray));
                right.push(point(1 - pin, row, tray));
            }
        }
        right.reverse();
        right.push(left[17].clone());
        right.insert(0, left[17].clone());
        let before = run_pair_tests();
        let actual = join_runs_n(&left, &right).unwrap();
        assert_eq!(run_pair_tests() - before, 2);
        let pairs: Vec<_> = actual.iter().map(|part| (part.a, part.b)).collect();
        assert_eq!(pairs, [(17, 0), (17, right.len() - 1)]);
        assert_eq!(expand_joined_n(&actual), brute_runs_n(&left, &right));

        // A varying run can still coincide with a point on either side.
        let mut row_run = point(0, 2, 0);
        row_run.dim[0] = 16;
        row_run.cols[3].base = 15;
        row_run.cols[3].coef[0] = -1;
        left.insert(5, row_run.clone());
        right.insert(7, row_run);
        let mut actual = expand_joined_n(&join_runs_n(&left, &right).unwrap());
        let mut expected = brute_runs_n(&left, &right);
        actual.sort_unstable();
        expected.sort_unstable();
        assert_eq!(actual, expected);
    }

    #[test]
    fn streamed_join_n_preserves_the_sweep_and_solver_order() {
        let mut r = Rng(0xd9b0_9d07_46bc_8c22);
        for _ in 0..750 {
            let (xa, xb) = (r.range(0, 3) as usize, r.range(0, 3) as usize);
            let k = r.range(0, 2) as usize;
            let a: Vec<_> = (0..r.range(3, 8))
                .map(|_| rand_family_n(&mut r, xa, k, 5))
                .collect();
            let b: Vec<_> = (0..r.range(3, 8))
                .map(|_| rand_family_n(&mut r, xb, k, 5))
                .collect();
            let (left, right) = (run_bounds_n(&a).unwrap(), run_bounds_n(&b).unwrap());
            let mut expected = Vec::new();
            let before = run_pair_tests();
            visit_candidate_pairs(&left, &right, k, |x, y| {
                visit_join_pair_n(&a, &b, x, y, &mut |part| {
                    expected.push(part);
                    Ok(())
                })
            })
            .unwrap();
            let sweep_tests = run_pair_tests() - before;
            expected.sort_by_key(|part| (part.a, part.b));

            let before = run_pair_tests();
            let mut actual = Vec::new();
            try_for_each_join_n(&a, &b, |part| {
                actual.push(part);
                Ok::<_, AffineError>(())
            })
            .unwrap();
            let examined = run_pair_tests() - before;
            assert!(examined <= sweep_tests);
            if k <= 1 {
                assert_eq!(examined, sweep_tests);
            }
            assert_eq!(actual, expected, "{a:?} {b:?}");
        }
    }

    #[test]
    fn join_runs_n_equals_brute_force() {
        let mut r = Rng(0x9999_0000_1234_4321);
        for _ in 0..1500 {
            let (xa, xb) = (r.range(0, 4) as usize, r.range(0, 4) as usize);
            let k = r.range(0, 2) as usize;
            let a: Vec<FamilyN> = (0..r.range(0, 2))
                .map(|_| rand_family_n(&mut r, xa, k, 4))
                .collect();
            let b: Vec<FamilyN> = (0..r.range(0, 2))
                .map(|_| rand_family_n(&mut r, xb, k, 4))
                .collect();
            let js = join_runs_n(&a, &b).unwrap();
            let mut got = expand_joined_n(&js);
            let n = got.len();
            got.sort();
            got.dedup();
            assert_eq!(got.len(), n, "overlap");
            let mut want = brute_runs_n(&a, &b);
            want.sort();
            assert_eq!(got, want, "{a:?} {b:?}");
        }
        let bad = FamilyN {
            origin: vec![0],
            dim: vec![2, 2],
            cols: vec![],
        };
        assert_eq!(join_runs_n(&[bad], &[]), Err(AffineError::Shape));
    }

    #[test]
    fn split_by_table_n_equals_brute_force() {
        let mut r = Rng(0x1010_2020_3030_4040);
        for _ in 0..2500 {
            let table = random_table(&mut r);
            let segs = compress_table(&table);
            let axes = r.range(0, 4) as usize;
            let fam = rand_family_n(&mut r, axes, 2, 6);
            let (subs, holes) = split_by_table_n(&fam, 0, &segs).unwrap();
            let mut seen: HashMap<Vec<u64>, ()> = HashMap::new();
            for s in &subs {
                for t in points(&s.dim) {
                    count_expanded(1);
                    let g: Vec<u64> = t.iter().zip(&s.origin).map(|(a, b)| a + b).collect();
                    assert!(seen.insert(g.clone(), ()).is_none(), "covered twice");
                    let l: Vec<u64> = g.iter().zip(&fam.origin).map(|(a, b)| a - b).collect();
                    let key = fam.cols[0].at(&l).unwrap();
                    let want = (key >= 0)
                        .then(|| table.get(key as usize))
                        .flatten()
                        .copied();
                    assert_eq!(want, Some(s.cols[0].at(&t).unwrap()), "{fam:?} {table:?}");
                    assert_eq!(fam.cols[1].at(&l).unwrap(), s.cols[1].at(&t).unwrap());
                }
            }
            for h in &holes {
                for t in points(&h.dim) {
                    let g: Vec<u64> = t
                        .iter()
                        .zip(&h.origin)
                        .zip(&fam.origin)
                        .map(|((a, b), c)| a + b + c)
                        .collect();
                    assert!(seen.insert(g, ()).is_none(), "covered twice");
                }
            }
            let total: u64 = fam.dim.iter().product();
            assert_eq!(seen.len() as u64, total, "{fam:?} {table:?}");
        }
    }

    #[test]
    fn subtract_strided_equals_brute_force() {
        let mut r = Rng(0x5a5a_a5a5_0f0f_f0f0);
        for _ in 0..4000 {
            let n = r.range(1, 3) as usize;
            let dim: Vec<u64> = (0..n).map(|_| r.range(1, 7) as u64).collect();
            let mut s = StridedBox {
                origin: vec![],
                stride: vec![],
                count: vec![],
            };
            for &d in &dim {
                let o = r.range(0, d as i64 - 1) as u64;
                let st = r.range(1, 3) as u64;
                let maxc = (d - 1 - o) / st + 1;
                let c = r.range(0, maxc as i64) as u64;
                s.origin.push(o);
                s.stride.push(st);
                s.count.push(c);
            }
            let parts = subtract_strided(&dim, &s).unwrap();
            let mut got: Vec<Vec<u64>> = Vec::new();
            for p in &parts {
                for t in points(&p.count) {
                    count_expanded(1);
                    got.push(
                        t.iter()
                            .enumerate()
                            .map(|(x, &q)| p.origin[x] + p.stride[x] * q)
                            .collect(),
                    );
                }
            }
            let total = got.len();
            got.sort();
            got.dedup();
            assert_eq!(got.len(), total, "overlap {dim:?} {s:?}");
            let inside = |pt: &Vec<u64>| {
                s.count.iter().all(|&c| c > 0)
                    && (0..n).all(|x| {
                        pt[x] >= s.origin[x]
                            && (pt[x] - s.origin[x]) % s.stride[x] == 0
                            && (pt[x] - s.origin[x]) / s.stride[x] < s.count[x]
                    })
            };
            let mut want: Vec<Vec<u64>> = points(&dim).into_iter().filter(|p| !inside(p)).collect();
            want.sort();
            assert_eq!(got, want, "{dim:?} {s:?}");
        }
        let bad = StridedBox {
            origin: vec![5],
            stride: vec![1],
            count: vec![3],
        };
        assert_eq!(subtract_strided(&[6], &bad), Err(AffineError::Shape));
    }

    #[test]
    fn depth_five_runs_join_in_few_parts_without_enumeration() {
        let enum_before = enumerated_values();
        let before = expanded();
        // axes: three child axes (8, 4, 2) under cell runs of 4 and 3: five axes
        let dim = vec![8u64, 4, 2, 4, 3];
        let radix = [1i64, 8, 32, 64, 256];
        let fam = |shift: i64| {
            FamilyN::new(
                dim.clone(),
                vec![
                    AffN {
                        base: 0,
                        coef: vec![0, 0, 0, 1, 3],
                    },
                    AffN {
                        base: shift,
                        coef: radix.to_vec(),
                    },
                ],
            )
        };
        let (a, b) = (vec![fam(0)], vec![fam(0)]);
        let js = join_runs_n(&a, &b).unwrap();
        assert!(js.len() <= 2, "{}", js.len());
        let total: u128 = js.iter().map(|j| j.m.tuples().unwrap()).sum();
        assert_eq!(total, dim.iter().product::<u64>() as u128);
        // many levels: eight axes of 10 on both sides, identity of a row-major numbering
        let d8 = vec![10u64; 8];
        let mut rad = vec![1i64];
        for _ in 1..8 {
            rad.push(rad.last().unwrap() * 10);
        }
        let big = |shift: i64| {
            FamilyN::new(
                d8.clone(),
                vec![AffN {
                    base: shift,
                    coef: rad.clone(),
                }],
            )
        };
        let js = join_runs_n(&[big(0)], &[big(0)]).unwrap();
        assert!(js.len() <= 4, "{}", js.len());
        let total: u128 = js.iter().map(|j| j.m.tuples().unwrap()).sum();
        assert_eq!(total, 100_000_000);
        assert_eq!(expanded(), before);
        assert_eq!(enumerated_values(), enum_before);
    }

    #[test]
    fn deep_key_split_is_closed_form_at_every_size() {
        // a key on four axes (row-major numbering) through a table of a few runs: the counter
        // is untouched and the parts follow the table's runs, not the axis lengths
        let runs = [
            Seg {
                lo: 0,
                n: 3_000_000_000,
                base: 5,
                step: 3,
            },
            Seg {
                lo: 4_000_000_000,
                n: 1_000_000_000,
                base: 0,
                step: -2,
            },
        ];
        let mut sizes = Vec::new();
        let before = enumerated_values();
        for e in [4u64, 40, 400] {
            let ei = e as i64;
            let fam = FamilyN::new(
                vec![e, e, e, e],
                vec![
                    AffN {
                        base: 7,
                        coef: vec![1, ei, ei * ei, ei * ei * ei],
                    },
                    AffN {
                        base: 0,
                        coef: vec![1, 0, 0, 0],
                    },
                ],
            );
            let (subs, holes) = split_by_table_n(&fam, 0, &runs).unwrap();
            let covered: u128 = subs
                .iter()
                .map(|f| f.dim.iter().map(|&d| d as u128).product::<u128>())
                .chain(
                    holes
                        .iter()
                        .map(|h| h.dim.iter().map(|&d| d as u128).product::<u128>()),
                )
                .sum();
            assert_eq!(covered, (e as u128).pow(4));
            sizes.push(subs.len());
        }
        assert_eq!(enumerated_values(), before, "closed form never enumerates");
        assert!(sizes.iter().all(|&n| n <= 64), "{sizes:?}");
        // a table whose runs cut the key's range: the parts grow with the runs crossed
        let cut: Vec<Seg> = (0..10)
            .map(|r| Seg {
                lo: r * 1000,
                n: 1000,
                base: r * 7,
                step: 1,
            })
            .collect();
        let fam = FamilyN::new(
            vec![10, 10, 10],
            vec![AffN {
                base: 0,
                coef: vec![1, 10, 100],
            }],
        );
        let (subs, _) = split_by_table_n(&fam, 0, &cut).unwrap();
        assert!(subs.len() <= 12, "{}", subs.len());
        assert_eq!(enumerated_values(), before);
    }
}
