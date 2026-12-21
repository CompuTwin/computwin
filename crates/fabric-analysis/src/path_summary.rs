//! Port-to-port shortest-path summaries (RT-ARCH-1007, slice C2path).
//!
//! A term's summary is a square matrix over its boundary ports: entry `(p, q)` is the least
//! [`Label`] (weight, hops) of a path from port `p` to port `q` through the term, or `None`.
//! Summaries compose by the min-plus product, so a term over children is the product of the
//! children's summaries joined by the term's own edges, and a run of `n` identical cells is a
//! power computed by squaring (`O(log n)` products), never `n` shortest-path runs. The size of a
//! summary is the term's boundary port count, never its number of placements.
//!
//! Only the (weight, hops) order is decided here; the residual tie (smallest step sequence, then
//! depth-first term order) is the caller's to add on top of a summary.
use std::cmp::Ordering;

/// What a path costs: weight, then hops. Labels add along a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Label {
    pub weight: u64,
    pub hops: u32,
}

impl Label {
    pub const ZERO: Label = Label { weight: 0, hops: 0 };

    pub fn new(weight: u64, hops: u32) -> Self {
        Label { weight, hops }
    }

    pub fn then(self, next: Label) -> Label {
        Label {
            weight: self.weight.saturating_add(next.weight),
            hops: self.hops.saturating_add(next.hops),
        }
    }
}

/// A square matrix of least labels over `n` ports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    n: usize,
    cells: Vec<Option<Label>>,
}

impl Summary {
    /// No path between any pair.
    pub fn empty(n: usize) -> Self {
        Summary {
            n,
            cells: vec![None; n * n],
        }
    }

    /// The identity of the product: every port reaches itself at no cost.
    pub fn identity(n: usize) -> Self {
        let mut s = Self::empty(n);
        for i in 0..n {
            s.cells[i * n + i] = Some(Label::ZERO);
        }
        s
    }

    pub fn size(&self) -> usize {
        self.n
    }

    pub fn get(&self, from: usize, to: usize) -> Option<Label> {
        self.cells[from * self.n + to]
    }

    /// Keep the lesser of the entry and `label`.
    pub fn relax(&mut self, from: usize, to: usize, label: Label) {
        let slot = &mut self.cells[from * self.n + to];
        if slot.is_none_or(|have| label < have) {
            *slot = Some(label);
        }
    }

    /// The min-plus product: a path through `self` then through `next`.
    pub fn then(&self, next: &Summary) -> Summary {
        assert_eq!(self.n, next.n, "summaries over different port sets");
        let n = self.n;
        let mut out = Summary::empty(n);
        for i in 0..n {
            for k in 0..n {
                let Some(first) = self.cells[i * n + k] else {
                    continue;
                };
                for j in 0..n {
                    if let Some(second) = next.cells[k * n + j] {
                        out.relax(i, j, first.then(second));
                    }
                }
            }
        }
        out
    }

    /// The pointwise least of two summaries (two ways of crossing the same term).
    pub fn meet(&self, other: &Summary) -> Summary {
        assert_eq!(self.n, other.n);
        let mut out = self.clone();
        for i in 0..self.n {
            for j in 0..self.n {
                if let Some(label) = other.cells[i * self.n + j] {
                    out.relax(i, j, label);
                }
            }
        }
        out
    }

    /// `self` applied `times` in a row, by squaring.
    pub fn power(&self, mut times: u64) -> Summary {
        let mut result = Summary::identity(self.n);
        let mut square = self.clone();
        while times > 0 {
            if times & 1 == 1 {
                result = result.then(&square);
            }
            times >>= 1;
            if times > 0 {
                square = square.then(&square);
            }
        }
        result
    }

    /// Shortest paths over any number of steps of `self` (Floyd-Warshall over the ports): the
    /// closure of the summary's own edges. Weights are not negative, so it ends at the least
    /// labels.
    pub fn closure(&self) -> Summary {
        let n = self.n;
        let mut out = Summary::identity(n).meet(self);
        for k in 0..n {
            for i in 0..n {
                let Some(first) = out.cells[i * n + k] else {
                    continue;
                };
                for j in 0..n {
                    if let Some(second) = out.cells[k * n + j] {
                        out.relax(i, j, first.then(second));
                    }
                }
            }
        }
        out
    }

    /// Order two entries as the fold does: `None` (no path) is the greatest.
    pub fn compare(a: Option<Label>, b: Option<Label>) -> Ordering {
        match (a, b) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The tie order and the witness (the interface the tracers build on).

/// The interned id of an edge's key. The edge key itself (an edge's step vector, compared
/// elementwise by (type name, step index)) is the caller's; the order of two keys is the caller's
/// [`EdgeOrder`], so the natural order of names (`fabric_model::path_order`) is plugged in there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EdgeKey(pub u32);

/// The total order on edge keys.
pub trait EdgeOrder {
    fn compare(&self, a: EdgeKey, b: EdgeKey) -> Ordering;
}

/// Edge keys ordered by their id: the order of the interner.
pub struct IdOrder;

impl EdgeOrder for IdOrder {
    fn compare(&self, a: EdgeKey, b: EdgeKey) -> Ordering {
        a.0.cmp(&b.0)
    }
}

/// The edge-key sequence of a path from its source end, as runs `(block, count)`: the block
/// repeated `count` times. A stretch of identical cells is one run, never expanded.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PathKey(pub Vec<(Vec<EdgeKey>, u64)>);

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

impl PathKey {
    pub fn single(key: EdgeKey) -> Self {
        PathKey(vec![(vec![key], 1)])
    }

    /// The key of a path through `self` then `next`; a run that continues the last one merges.
    pub fn then(&self, next: &PathKey) -> PathKey {
        let mut runs = self.0.clone();
        for (block, count) in &next.0 {
            match runs.last_mut() {
                Some((last, c)) if last == block => *c += count,
                _ => runs.push((block.clone(), *count)),
            }
        }
        PathKey(runs)
    }

    /// The number of edges, in the sum of the runs.
    pub fn len(&self) -> u64 {
        self.0.iter().map(|(b, c)| b.len() as u64 * c).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The first differing edge decides; a path that ends first sorts first (with equal total hops
    /// this never decides, every edge has a hop). Runs are compared without expansion: over a
    /// stretch where both are periodic with periods `p` and `q`, the first `p + q - gcd(p, q)`
    /// elements decide the whole stretch (Fine and Wilf), so a comparison costs O(p + q) per
    /// stretch.
    pub fn compare(&self, other: &PathKey, order: &dyn EdgeOrder) -> Ordering {
        let (mut ia, mut ib) = (0usize, 0usize);
        // Elements consumed within the current run of each side.
        let (mut oa, mut ob) = (0u64, 0u64);
        loop {
            let (ra, rb) = (self.0.get(ia), other.0.get(ib));
            let ((ba, ca), (bb, cb)) = match (ra, rb) {
                (None, None) => return Ordering::Equal,
                (None, Some(_)) => return Ordering::Less,
                (Some(_), None) => return Ordering::Greater,
                (Some(x), Some(y)) => ((&x.0, x.1), (&y.0, y.1)),
            };
            let (p, q) = (ba.len() as u64, bb.len() as u64);
            if p == 0 || ca == 0 {
                ia += 1;
                oa = 0;
                continue;
            }
            if q == 0 || cb == 0 {
                ib += 1;
                ob = 0;
                continue;
            }
            let (left_a, left_b) = (p * ca - oa, q * cb - ob);
            let stretch = left_a.min(left_b);
            let look = stretch.min(p + q - gcd(p, q));
            for k in 0..look {
                let x = ba[((oa + k) % p) as usize];
                let y = bb[((ob + k) % q) as usize];
                if x != y {
                    return order.compare(x, y);
                }
            }
            oa += stretch;
            ob += stretch;
            if oa == p * ca {
                ia += 1;
                oa = 0;
            }
            if ob == q * cb {
                ib += 1;
                ob = 0;
            }
        }
    }
}

/// One segment of a path inside a term, composable and lazily unfoldable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// An edge of the term's own graph: its class id in that term, its key, and whether it is
    /// walked from the high end to the low end.
    Own {
        class: u32,
        key: EdgeKey,
        reversed: bool,
    },
    /// A crossing of a child placement: unfold by asking the child term's summary for the witness
    /// of `(entry, exit)`.
    Child {
        cell: u32,
        child: u32,
        entry: u32,
        exit: u32,
    },
    /// `count` repeats of `body`, one cell step each (a run of identical cells).
    Repeat {
        body: std::sync::Arc<Witness>,
        count: u64,
    },
}

/// The segments of a path, source end first.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Witness(pub Vec<Segment>);

impl Witness {
    pub fn then(&self, next: &Witness) -> Witness {
        let mut all = self.0.clone();
        all.extend(next.0.iter().cloned());
        Witness(all)
    }

    /// The segments in order, every `Repeat` yielded `count` times, one body at a time: nothing is
    /// built for a run of a million cells until it is walked.
    pub fn unfold(&self) -> Box<dyn Iterator<Item = Segment> + '_> {
        Box::new(self.0.iter().flat_map(|segment| {
            let out: Box<dyn Iterator<Item = Segment> + '_> = match segment {
                Segment::Repeat { body, count } => {
                    let count = *count;
                    Box::new((0..count).flat_map(move |_| body.unfold().collect::<Vec<_>>()))
                }
                other => Box::new(std::iter::once(other.clone())),
            };
            out
        }))
    }
}

/// A summary entry: the cost, the tie key and the witness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub label: Label,
    pub key: PathKey,
    pub witness: std::sync::Arc<Witness>,
}

impl Entry {
    pub fn own(label: Label, class: u32, key: EdgeKey, reversed: bool) -> Self {
        Entry {
            label,
            key: PathKey::single(key),
            witness: std::sync::Arc::new(Witness(vec![Segment::Own {
                class,
                key,
                reversed,
            }])),
        }
    }

    /// A path through `self` then through `next`.
    pub fn then(&self, next: &Entry) -> Entry {
        Entry {
            label: self.label.then(next.label),
            key: self.key.then(&next.key),
            witness: std::sync::Arc::new(self.witness.then(&next.witness)),
        }
    }

    /// The lesser of two entries: (weight, hops), then the edge-key sequence.
    pub fn compare(&self, other: &Entry, order: &dyn EdgeOrder) -> Ordering {
        self.label
            .cmp(&other.label)
            .then_with(|| self.key.compare(&other.key, order))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{rngs::StdRng, Rng, SeedableRng};

    /// The reference: the closure of an explicit graph.
    fn naive(n: usize, edges: &[(usize, usize, Label)]) -> Summary {
        let mut s = Summary::empty(n);
        for &(a, b, l) in edges {
            s.relax(a, b, l);
        }
        s.closure()
    }

    #[test]
    fn product_is_associative_and_identity_neutral() {
        let mut rng = StdRng::seed_from_u64(7);
        let mut random = |n: usize| {
            let mut s = Summary::empty(n);
            for i in 0..n {
                for j in 0..n {
                    if rng.gen_bool(0.5) {
                        s.relax(i, j, Label::new(rng.gen_range(0..5), rng.gen_range(1..4)));
                    }
                }
            }
            s
        };
        for _ in 0..50 {
            let (a, b, c) = (random(5), random(5), random(5));
            assert_eq!(a.then(&b).then(&c), a.then(&b.then(&c)));
            assert_eq!(a.then(&Summary::identity(5)), a);
        }
    }

    /// A line of `cells` identical cells: port 0 is the near side, port 1 the far side of a cell;
    /// crossing a cell costs (3, 2) and the joint to the next cell (1, 1). The run is a power of
    /// one cell-and-joint step and equals the shortest path over the explicit graph.
    #[test]
    fn a_run_of_cells_is_a_power_not_a_search() {
        for cells in [1u64, 2, 3, 7, 64, 1000] {
            let mut cross = Summary::empty(2);
            cross.relax(0, 1, Label::new(3, 2));
            let mut joint = Summary::empty(2);
            joint.relax(1, 0, Label::new(1, 1));
            let run = cross.then(&joint).power(cells - 1).then(&cross);
            let mut edges = Vec::new();
            for c in 0..cells as usize {
                edges.push((2 * c, 2 * c + 1, Label::new(3, 2)));
                if c + 1 < cells as usize {
                    edges.push((2 * c + 1, 2 * c + 2, Label::new(1, 1)));
                }
            }
            let reference = naive(2 * cells as usize, &edges);
            let last = 2 * cells as usize - 1;
            assert_eq!(run.get(0, 1), reference.get(0, last), "{cells} cells");
            assert_eq!(
                run.get(0, 1),
                Some(Label::new(4 * cells - 1, 3 * cells as u32 - 1))
            );
        }
    }

    #[test]
    fn a_power_of_a_million_cells_takes_log_products() {
        let mut one = Summary::empty(2);
        one.relax(0, 1, Label::new(5, 3));
        one.relax(1, 0, Label::new(1, 1));
        let far = one.power(1_000_000);
        assert_eq!(far.get(0, 0), Some(Label::new(3_000_000, 2_000_000)));
    }

    #[test]
    fn closure_equals_bounded_products_on_random_graphs() {
        let mut rng = StdRng::seed_from_u64(11);
        for _ in 0..50 {
            let n = rng.gen_range(2..9);
            let edges: Vec<_> = (0..rng.gen_range(1..20))
                .map(|_| {
                    (
                        rng.gen_range(0..n),
                        rng.gen_range(0..n),
                        Label::new(rng.gen_range(0..6), rng.gen_range(1..3)),
                    )
                })
                .collect();
            let mut s = Summary::empty(n);
            for &(a, b, l) in &edges {
                s.relax(a, b, l);
            }
            let mut reach = Summary::identity(n);
            for _ in 0..n {
                reach = reach.meet(&reach.then(&s));
            }
            assert_eq!(reach, naive(n, &edges));
        }
    }

    fn key(blocks: &[(&[u32], u64)]) -> PathKey {
        PathKey(
            blocks
                .iter()
                .map(|(b, c)| (b.iter().map(|&k| EdgeKey(k)).collect(), *c))
                .collect(),
        )
    }

    /// The expansion of a key, the reference of the run comparison.
    fn flat(k: &PathKey) -> Vec<u32> {
        let mut out = Vec::new();
        for (block, count) in &k.0 {
            for _ in 0..*count {
                out.extend(block.iter().map(|e| e.0));
            }
        }
        out
    }

    #[test]
    fn the_first_differing_edge_decides_and_a_prefix_sorts_first() {
        let a = key(&[(&[1, 2], 1)]);
        let b = key(&[(&[1, 3], 1)]);
        assert_eq!(a.compare(&b, &IdOrder), Ordering::Less);
        let c = key(&[(&[1, 2, 5], 1)]);
        assert_eq!(a.compare(&c, &IdOrder), Ordering::Less);
        assert_eq!(c.compare(&a, &IdOrder), Ordering::Greater);
        assert_eq!(a.compare(&a, &IdOrder), Ordering::Equal);
    }

    #[test]
    fn runs_compare_as_their_expansions_without_expanding() {
        let mut rng = StdRng::seed_from_u64(23);
        let random = |rng: &mut StdRng| {
            let runs = rng.gen_range(1..4);
            PathKey(
                (0..runs)
                    .map(|_| {
                        let len = rng.gen_range(1..4);
                        let block: Vec<EdgeKey> =
                            (0..len).map(|_| EdgeKey(rng.gen_range(0..3))).collect();
                        (block, rng.gen_range(1..6))
                    })
                    .collect(),
            )
        };
        for _ in 0..2000 {
            let (a, b) = (random(&mut rng), random(&mut rng));
            let want = flat(&a).cmp(&flat(&b));
            assert_eq!(a.compare(&b, &IdOrder), want, "{a:?} {b:?}");
        }
    }

    #[test]
    fn two_runs_of_a_million_cells_compare_in_constant_work() {
        let a = key(&[(&[1, 2], 1_000_000)]);
        let b = key(&[(&[1, 2, 1, 2], 500_000)]);
        assert_eq!(a.compare(&b, &IdOrder), Ordering::Equal);
        let c = key(&[(&[1, 2], 999_999), (&[1, 3], 1)]);
        assert_eq!(a.compare(&c, &IdOrder), Ordering::Less);
        assert_eq!(a.len(), 2_000_000);
    }

    /// The counterexample of the flattened step order does not arise: the edge sequence composes.
    #[test]
    fn the_edge_key_order_survives_a_common_suffix() {
        let (a, b) = (key(&[(&[4], 1)]), key(&[(&[5], 1), (&[1], 1)]));
        let suffix = key(&[(&[9], 1)]);
        let before = a.compare(&b, &IdOrder);
        let after = a.then(&suffix).compare(&b.then(&suffix), &IdOrder);
        assert_eq!(before, after);
    }

    #[test]
    fn a_witness_unfolds_a_repeat_lazily() {
        let body = std::sync::Arc::new(Witness(vec![Segment::Own {
            class: 3,
            key: EdgeKey(1),
            reversed: false,
        }]));
        let w = Witness(vec![Segment::Repeat {
            body,
            count: 1_000_000_000_000,
        }]);
        assert_eq!(w.unfold().take(3).count(), 3);
        let e = Entry::own(Label::new(1, 1), 3, EdgeKey(1), false);
        let two = e.then(&e);
        assert_eq!(two.label, Label::new(2, 2));
        assert_eq!(two.key, key(&[(&[1], 2)]));
    }
}
