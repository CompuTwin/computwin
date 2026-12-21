//! A union-find over integer ranges joined position-wise (RT-ARCH-814 step 4b.3d).
//!
//! `join(a, b, len)` states that `a + k` and `b + k` are the same net for every `k < len`. All
//! joins are collected and resolved once:
//!
//! 1. The cut set starts as the four ends of every join, the ends of every constant range, and
//!    the ends of the universe. A cut at `a + k` inside a join `(a, b, len)` implies a cut at
//!    `b + k` and the reverse; the cut set is closed under that to a fixed point.
//! 2. An atom is the range between two consecutive cuts. After the closure every join, split at
//!    the cuts, pairs atoms of equal length one to one. A class is a set of equal-length atoms
//!    joined position-wise (a union-find over atoms), so it stands for `width` different nets,
//!    and a net is a `(class, offset)`.
//!
//! `cut` adds a boundary of the caller's own. The class representative is the atom with the smallest `first`. A join of a range with an
//! overlapping copy of itself (a shift) and a bit reversal given as one-bit joins degrade to one
//! atom per bit; they are never wrong. Nothing here visits the bits of a range.
use std::collections::BTreeSet;

/// A maximal range of nodes that always belong to the same class position-wise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Atom {
    pub first: u64,
    pub len: u64,
    pub class: u32,
}

#[derive(Debug, Clone)]
pub struct RangeDsu {
    universe: u64,
    joins: Vec<(u64, u64, u64)>,
    fixes: Vec<(u64, u64, bool)>,
    cuts: Vec<u64>,
}

impl RangeDsu {
    /// A union-find over the nodes `0..universe`.
    pub fn new(universe: u64) -> Self {
        Self {
            universe,
            joins: Vec::new(),
            fixes: Vec::new(),
            cuts: Vec::new(),
        }
    }

    /// Append a wire's construction nodes and return its first node.
    pub(crate) fn allocate(&mut self, width: u64) -> u64 {
        let first = self.universe;
        self.universe += width;
        first
    }

    /// Ask for an atom boundary at `at`, whether or not a join ends there (a boundary the caller
    /// needs, such as the end of a port or of a gap in the numbering).
    pub fn cut(&mut self, at: u64) {
        assert!(at <= self.universe, "cut leaves the universe");
        self.cuts.push(at);
    }

    /// `a + k` is `b + k` for `k` in `0..len`.
    pub fn join(&mut self, a: u64, b: u64, len: u64) {
        assert!(
            a + len <= self.universe && b + len <= self.universe,
            "join leaves the universe"
        );
        if len > 0 && a != b {
            self.joins.push((a, b, len));
        }
    }

    /// Every node of `a..a + len` is the constant `value` (a join with a constant node).
    pub fn fix(&mut self, a: u64, len: u64, value: bool) {
        assert!(a + len <= self.universe, "fix leaves the universe");
        if len > 0 {
            self.fixes.push((a, len, value));
        }
    }

    pub fn resolve(self) -> Resolved {
        let mut cuts: BTreeSet<u64> = BTreeSet::new();
        cuts.insert(0);
        cuts.insert(self.universe);
        cuts.extend(self.cuts.iter().copied());
        for &(a, b, len) in &self.joins {
            for c in [a, a + len, b, b + len] {
                cuts.insert(c);
            }
        }
        for &(a, len, _) in &self.fixes {
            cuts.insert(a);
            cuts.insert(a + len);
        }
        // Close the cuts under the mirror of every join. Within one join the newly added cuts are
        // chased until none lies inside its own window, so a shift costs one visit per cut.
        let mut work = Vec::new();
        loop {
            let mut added = false;
            for &(a, b, len) in &self.joins {
                for (a, b) in [(a, b), (b, a)] {
                    work.clear();
                    work.extend(cuts.range(a + 1..a + len).copied());
                    while let Some(cut) = work.pop() {
                        let mirror = cut - a + b;
                        if cuts.insert(mirror) {
                            added = true;
                            if mirror > a && mirror < a + len {
                                work.push(mirror);
                            }
                        }
                    }
                }
            }
            if !added {
                break;
            }
        }
        let bounds: Vec<u64> = cuts.into_iter().collect();
        let count = bounds.len() - 1;
        // Union-find over atoms.
        let mut parent: Vec<u32> = (0..count as u32).collect();
        fn find(parent: &mut [u32], x: u32) -> u32 {
            let mut r = x;
            while parent[r as usize] != r {
                r = parent[r as usize];
            }
            let mut c = x;
            while parent[c as usize] != r {
                let n = parent[c as usize];
                parent[c as usize] = r;
                c = n;
            }
            r
        }
        let atom_at = |id: u64| bounds.partition_point(|&f| f <= id) - 1;
        for &(a, b, len) in &self.joins {
            let (mut i, mut j) = (atom_at(a), atom_at(b));
            let mut done = 0;
            while done < len {
                let len_i = bounds[i + 1] - bounds[i];
                debug_assert_eq!(
                    len_i,
                    bounds[j + 1] - bounds[j],
                    "cut closure left unequal atoms"
                );
                let (ri, rj) = (find(&mut parent, i as u32), find(&mut parent, j as u32));
                if ri != rj {
                    // the smaller index (smaller `first`) stays the root
                    let (lo, hi) = (ri.min(rj), ri.max(rj));
                    parent[hi as usize] = lo;
                }
                done += len_i;
                i += 1;
                j += 1;
            }
        }
        // Classes in the order of their representative.
        let mut class_of_root: Vec<u32> = vec![u32::MAX; count];
        let mut reps: Vec<u32> = Vec::new();
        let mut atoms = Vec::with_capacity(count);
        for i in 0..count {
            let root = find(&mut parent, i as u32) as usize;
            if class_of_root[root] == u32::MAX {
                class_of_root[root] = reps.len() as u32;
                reps.push(root as u32);
            }
            atoms.push(Atom {
                first: bounds[i],
                len: bounds[i + 1] - bounds[i],
                class: class_of_root[root],
            });
        }
        // Constants: a fixed atom makes its whole class that constant.
        let mut zero = vec![false; reps.len()];
        let mut one = vec![false; reps.len()];
        for &(a, len, value) in &self.fixes {
            let mut i = atom_at(a);
            let mut done = 0;
            while done < len {
                let class = atoms[i].class as usize;
                if value {
                    one[class] = true;
                } else {
                    zero[class] = true;
                }
                done += atoms[i].len;
                i += 1;
            }
        }
        Resolved {
            atoms,
            reps,
            zero,
            one,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Resolved {
    atoms: Vec<Atom>,
    /// The atom (index) that represents each class.
    reps: Vec<u32>,
    zero: Vec<bool>,
    one: Vec<bool>,
}

impl Resolved {
    /// Sorted disjoint ranges covering the whole universe.
    pub fn atoms(&self) -> &[Atom] {
        &self.atoms
    }
    /// The class of a node and its offset inside the class.
    pub fn class_of(&self, id: u64) -> (u32, u64) {
        let i = self.atoms.partition_point(|a| a.first <= id) - 1;
        let atom = &self.atoms[i];
        debug_assert!(id < atom.first + atom.len, "node outside the universe");
        (atom.class, id - atom.first)
    }
    pub fn classes(&self) -> u32 {
        self.reps.len() as u32
    }
    pub fn width(&self, class: u32) -> u64 {
        self.atoms[self.reps[class as usize] as usize].len
    }
    /// The first node of the representative atom of a class.
    pub fn representative(&self, class: u32) -> u64 {
        self.atoms[self.reps[class as usize] as usize].first
    }
    /// The constant a class is fixed to: `Some(false)` or `Some(true)`, `None` when free.
    /// A class fixed to both constants reports `None` and is flagged by [`Resolved::conflicts`].
    pub fn constant(&self, class: u32) -> Option<bool> {
        let c = class as usize;
        match (self.zero[c], self.one[c]) {
            (true, false) => Some(false),
            (false, true) => Some(true),
            _ => None,
        }
    }
    /// True when some class is fixed to both constants (the two constant nodes are one net).
    pub fn conflicts(&self) -> bool {
        self.zero.iter().zip(&self.one).any(|(z, o)| *z && *o)
    }
    /// True when a class is fixed to some constant (either, or both).
    pub fn is_fixed(&self, class: u32) -> bool {
        self.zero[class as usize] || self.one[class as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The per-bit oracle.
    struct Bitwise(Vec<usize>);
    impl Bitwise {
        fn new(n: u64) -> Self {
            Self((0..n as usize).collect())
        }
        fn find(&mut self, x: usize) -> usize {
            let mut r = x;
            while self.0[r] != r {
                r = self.0[r];
            }
            self.0[x] = r;
            r
        }
        fn union(&mut self, a: usize, b: usize) {
            let (a, b) = (self.find(a), self.find(b));
            if a != b {
                self.0[b] = a;
            }
        }
    }

    /// Together exactly when the per-bit union-find says so.
    fn agree(universe: u64, joins: &[(u64, u64, u64)], fixes: &[(u64, u64, bool)]) {
        let mut dsu = RangeDsu::new(universe);
        let mut bits = Bitwise::new(universe + 2);
        let (z, o) = (universe as usize, universe as usize + 1);
        for &(a, b, len) in joins {
            dsu.join(a, b, len);
            for k in 0..len as usize {
                bits.union(a as usize + k, b as usize + k);
            }
        }
        for &(a, len, v) in fixes {
            dsu.fix(a, len, v);
            for k in 0..len as usize {
                bits.union(a as usize + k, if v { o } else { z });
            }
        }
        let resolved = dsu.resolve();
        // atoms cover the universe, disjoint and sorted
        let mut at = 0;
        for atom in resolved.atoms() {
            assert_eq!(atom.first, at);
            at += atom.len;
        }
        assert_eq!(at, universe);
        for x in 0..universe {
            let (cx, ox) = resolved.class_of(x);
            assert!(ox < resolved.width(cx));
            for y in 0..universe {
                let (cy, oy) = resolved.class_of(y);
                // two nodes fixed to the same constant are one net and are read as that constant,
                // not by class
                if resolved.is_fixed(cx) || resolved.is_fixed(cy) {
                    continue;
                }
                let together = bits.find(x as usize) == bits.find(y as usize);
                assert_eq!(
                    cx == cy && ox == oy,
                    together,
                    "{x} and {y} for joins {joins:?} fixes {fixes:?}"
                );
            }
            // constants
            let (zr, or) = (bits.find(z), bits.find(o));
            let r = bits.find(x as usize);
            let model = if zr == or {
                (r == zr, r == zr)
            } else {
                (r == zr, r == or)
            };
            let got = (resolved.is_fixed(cx), resolved.is_fixed(cx));
            assert_eq!(model.0 || model.1, got.0, "constant {x}");
            if zr != or {
                assert_eq!(
                    resolved.constant(cx),
                    if r == zr {
                        Some(false)
                    } else if r == or {
                        Some(true)
                    } else {
                        None
                    },
                    "constant {x}"
                );
            }
        }
        assert_eq!(resolved.conflicts(), bits.find(z) == bits.find(o));
        // representatives are the smallest first
        for class in 0..resolved.classes() {
            let rep = resolved.representative(class);
            assert!(resolved
                .atoms()
                .iter()
                .filter(|a| a.class == class)
                .all(|a| a.first >= rep));
        }
    }

    #[test]
    fn a_requested_cut_splits_an_atom_that_no_join_ends_in() {
        let mut dsu = RangeDsu::new(100);
        dsu.join(10, 50, 20);
        dsu.cut(15);
        dsu.cut(80);
        let resolved = dsu.resolve();
        // the cut at 15 is mirrored into the join's other side (55), the cut at 80 stands alone
        let firsts: Vec<u64> = resolved.atoms().iter().map(|a| a.first).collect();
        assert_eq!(firsts, vec![0, 10, 15, 30, 50, 55, 70, 80]);
        assert_eq!(resolved.class_of(12).0, resolved.class_of(52).0);
        assert_ne!(resolved.class_of(12).0, resolved.class_of(17).0);
    }

    #[test]
    fn disjoint_slices() {
        let mut dsu = RangeDsu::new(32);
        dsu.join(0, 16, 8);
        dsu.join(8, 24, 8);
        let r = dsu.resolve();
        assert_eq!(r.class_of(3).0, r.class_of(19).0);
        assert_eq!(r.class_of(3).1, 3);
        assert_ne!(r.class_of(3).0, r.class_of(11).0);
        // two joined ranges of 8 and the rest: 8 + 8 joined pairs are 2 classes of width 8
        assert_eq!(r.width(r.class_of(0).0), 8);
        agree(32, &[(0, 16, 8), (8, 24, 8)], &[]);
    }

    #[test]
    fn nested_slices() {
        // a slice of a slice: [0,16) = [32,48); [4,8) = [40,44) is implied, [4,8) = [20,24) added
        agree(64, &[(0, 32, 16), (4, 20, 4)], &[]);
        let mut dsu = RangeDsu::new(64);
        dsu.join(0, 32, 16);
        dsu.join(4, 20, 4);
        let r = dsu.resolve();
        // atoms [0,4) [4,8) [8,16) are joined to [32,36) [36,40) [40,48); [20,24) joins [4,8)
        assert_eq!(r.class_of(36).0, r.class_of(20).0);
    }

    #[test]
    fn transpose_of_four_bit_groups() {
        // out[(i*S + j)*4 +: 4] = in[(j*R + i)*4 +: 4] for a 3 x 5 grid of 4-bit groups
        let (s, r) = (3u64, 5u64);
        let mut joins = Vec::new();
        for i in 0..r {
            for j in 0..s {
                joins.push(((i * s + j) * 4, 100 + (j * r + i) * 4, 4));
            }
        }
        agree(160, &joins, &[]);
        let mut dsu = RangeDsu::new(160);
        for &(a, b, l) in &joins {
            dsu.join(a, b, l);
        }
        let resolved = dsu.resolve();
        // 15 groups of width 4 joined pairwise (the gaps are wider atoms)
        let joined: Vec<_> = (0..resolved.classes())
            .filter(|c| resolved.width(*c) == 4)
            .collect();
        assert_eq!(joined.len(), 15);
    }

    #[test]
    fn rotation_one_bit_joins() {
        // spines[((x + C*i) % S)*4 + i] one bit at a time: no run structure to exploit
        let (c, s) = (3u64, 5u64);
        let mut joins = Vec::new();
        for x in 0..s {
            for i in 0..4u64 {
                joins.push((x * 4 + i, 40 + ((x + c * i) % s) * 4 + i, 1));
            }
        }
        agree(80, &joins, &[]);
    }

    #[test]
    fn shift_by_one_and_reversal() {
        agree(24, &[(0, 1, 16)], &[]);
        // overlapping and a longer shift
        agree(40, &[(3, 5, 20), (0, 2, 10)], &[]);
        let reversal: Vec<_> = (0..8u64).map(|k| (k, 15 - k, 1)).collect();
        agree(16, &reversal, &[]);
        // a shift does not blow the closure up beyond one atom per bit
        let mut dsu = RangeDsu::new(5000);
        dsu.join(0, 1, 4000);
        let r = dsu.resolve();
        // one chain of 4001 single-bit atoms (one class) and the untouched tail (one atom)
        assert_eq!(r.classes(), 2);
        assert_eq!(r.atoms().len(), 4001 + 1);
        assert_eq!(r.class_of(0).0, r.class_of(4000).0);
    }

    #[test]
    fn constants() {
        agree(20, &[(0, 8, 4)], &[(8, 2, false), (10, 2, true)]);
        // a class fixed to both constants
        agree(10, &[(0, 4, 2)], &[(0, 2, false), (4, 2, true)]);
        let mut dsu = RangeDsu::new(10);
        dsu.join(0, 4, 2);
        dsu.fix(4, 2, true);
        let r = dsu.resolve();
        assert_eq!(r.constant(r.class_of(1).0), Some(true));
        assert!(!r.conflicts());
    }

    /// A tiny deterministic generator (no external crate).
    struct Lcg(u64);
    impl Lcg {
        fn next(&mut self, n: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (self.0 >> 33) % n
        }
    }

    #[test]
    fn law_random_join_sets() {
        let mut rng = Lcg(7);
        for round in 0..400 {
            let universe = 8 + rng.next(40);
            let mut joins = Vec::new();
            let mut fixes = Vec::new();
            for _ in 0..rng.next(8) {
                let len = 1 + rng.next(universe.min(10));
                let a = rng.next(universe - len + 1);
                let b = rng.next(universe - len + 1);
                joins.push((a, b, len));
            }
            if round % 3 == 0 {
                for _ in 0..rng.next(3) {
                    let len = 1 + rng.next(universe.min(5));
                    fixes.push((rng.next(universe - len + 1), len, rng.next(2) == 1));
                }
            }
            agree(universe, &joins, &fixes);
        }
    }
}
