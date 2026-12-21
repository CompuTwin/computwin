//! The valley-free routing rule as a summary over states (RT-ARCH-1029, slice B3).
//!
//! A term's port-to-port summary for `computwin trace` carries the routing state in its indices:
//! a boundary port `p` in routing state `(phase, last rank)` is the index `p * 8 + phase * 4 +
//! last`. A hop is allowed from a state when the vertex left transits (a source's first hop is
//! the exception, taken apart) and the vertex entered accepts the move ([`enter`], the rule of
//! [`crate::RoutingView`]). Because the state is part of the index, the min-plus product and the
//! closure of path summaries compose valley-free paths with no change: a term's summary is a
//! matrix over `(port, state)` and the product of two is the summary of the two in a row.
//!
//! [`EntryMatrix`] is that matrix over [`Entry`] (label, tie key, witness): the least entry per
//! pair under (hops, then the edge-key sequence from the source end). The order is monotone under
//! concatenation, so the product and the Floyd-Warshall closure give the least path.
use crate::path_summary::{EdgeKey, EdgeOrder, Entry, Label};

/// States per vertex: 2 phases times 4 last-rank slots (none, leaf, spine, core).
pub const STATES: usize = 8;
const UP: usize = 0;
const DOWN: usize = 1;

/// What a vertex is to valley-free routing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VertexClass {
    /// A compute NIC or device-owned endpoint: reached and left, never transited.
    Endpoint,
    /// Owned by a compute, GPU or NVSwitch device: never transits.
    Blocked,
    /// A patch panel port or a conductor: passive, keeps the phase.
    Passive,
    /// A switch port of tier rank 0 (leaf), 1 (spine) or 2 (core).
    Rank(u8),
}

impl VertexClass {
    /// Whether a path may pass through the vertex (it may always end at one).
    pub fn transits(self) -> bool {
        !matches!(self, Self::Endpoint | Self::Blocked)
    }

    /// The last-rank slot a path leaves a source of this class with.
    pub fn start_last(self) -> usize {
        match self {
            Self::Rank(rank) => rank as usize + 1,
            _ => 0,
        }
    }
}

/// The state index of a vertex in a phase with a last-rank slot.
pub fn state(vertex: usize, phase: usize, last: usize) -> usize {
    vertex * STATES + phase * 4 + last
}

/// The start state of a path from `vertex`.
pub fn start_state(vertex: usize, class: VertexClass) -> usize {
    state(vertex, UP, class.start_last())
}

/// Phase and last-rank slot after entering a vertex of `class`, or `None` for a valley (climbing
/// after descending). The rule of `RoutingView::enter`.
pub fn enter(class: VertexClass, phase: usize, last: usize) -> Option<(usize, usize)> {
    match class {
        VertexClass::Endpoint | VertexClass::Blocked | VertexClass::Passive => Some((phase, last)),
        VertexClass::Rank(rank) => {
            let slot = rank as usize + 1;
            if last == 0 {
                // An endpoint's first ranked hop counts as up.
                Some((UP, slot))
            } else if slot > last {
                (phase == UP).then_some((UP, slot))
            } else if slot < last {
                Some((DOWN, slot))
            } else {
                Some((phase, slot))
            }
        }
    }
}

/// A square matrix of least entries over `n` indices.
#[derive(Clone, Debug)]
pub struct EntryMatrix {
    n: usize,
    cells: Vec<Option<Entry>>,
}

impl EntryMatrix {
    pub fn empty(n: usize) -> Self {
        Self {
            n,
            cells: vec![None; n * n],
        }
    }

    pub fn size(&self) -> usize {
        self.n
    }

    pub fn get(&self, from: usize, to: usize) -> Option<&Entry> {
        self.cells[from * self.n + to].as_ref()
    }

    /// Keep the lesser of the cell and `entry`.
    pub fn relax(&mut self, from: usize, to: usize, entry: Entry, order: &dyn EdgeOrder) {
        let slot = &mut self.cells[from * self.n + to];
        if slot
            .as_ref()
            .is_none_or(|have| entry.compare(have, order).is_lt())
        {
            *slot = Some(entry);
        }
    }

    /// Paths through `self` then through `next`.
    pub fn then(&self, next: &EntryMatrix, order: &dyn EdgeOrder) -> EntryMatrix {
        assert_eq!(self.n, next.n);
        let mut out = EntryMatrix::empty(self.n);
        for i in 0..self.n {
            for k in 0..self.n {
                let Some(first) = self.get(i, k) else {
                    continue;
                };
                for j in 0..self.n {
                    if let Some(second) = next.get(k, j) {
                        out.relax(i, j, first.then(second), order);
                    }
                }
            }
        }
        out
    }

    /// The least path over any number of steps of `self` (zero steps give no entry: a path of
    /// no hop is the caller's), by Floyd-Warshall. Weights are not negative and every step has a
    /// hop, so a cycle never wins.
    pub fn closure(&self, order: &dyn EdgeOrder) -> EntryMatrix {
        let n = self.n;
        let mut out = self.clone();
        for k in 0..n {
            for i in 0..n {
                let Some(first) = out.get(i, k).cloned() else {
                    continue;
                };
                for j in 0..n {
                    if let Some(second) = out.get(k, j).cloned() {
                        out.relax(i, j, first.then(&second), order);
                    }
                }
            }
        }
        out
    }
}

/// A hop of a term's own graph: from vertex to vertex through the edge `class` with its key.
#[derive(Clone, Copy, Debug)]
pub struct Hop {
    pub from: usize,
    pub to: usize,
    pub class: u32,
    pub key: EdgeKey,
    pub reversed: bool,
}

/// The one-step matrix over `(vertex, phase, last)` states of `vertices` classes and the directed
/// `hops`: a hop leaves only a vertex that transits.
pub fn step_matrix(classes: &[VertexClass], hops: &[Hop], order: &dyn EdgeOrder) -> EntryMatrix {
    let mut matrix = EntryMatrix::empty(classes.len() * STATES);
    for hop in hops {
        if !classes[hop.from].transits() {
            continue;
        }
        for phase in [UP, DOWN] {
            for last in 0..4 {
                if let Some((next_phase, next_last)) = enter(classes[hop.to], phase, last) {
                    matrix.relax(
                        state(hop.from, phase, last),
                        state(hop.to, next_phase, next_last),
                        Entry::own(Label::new(0, 1), hop.class, hop.key, hop.reversed),
                        order,
                    );
                }
            }
        }
    }
    matrix
}

/// The least valley-free path from `source` to `target` over a single term's graph: the first
/// hop leaves the source whatever its class, the rest follows `closure` (the closure of
/// [`step_matrix`]). `None` when there is none.
pub fn least_path(
    classes: &[VertexClass],
    hops: &[Hop],
    closure: &EntryMatrix,
    source: usize,
    target: usize,
    order: &dyn EdgeOrder,
) -> Option<Entry> {
    let start = start_state(source, classes[source]);
    let mut best: Option<Entry> = None;
    let mut offer = |entry: Entry| {
        if best
            .as_ref()
            .is_none_or(|have| entry.compare(have, order).is_lt())
        {
            best = Some(entry);
        }
    };
    let (phase, last) = (start % STATES / 4, start % 4);
    for hop in hops.iter().filter(|hop| hop.from == source) {
        let Some((next_phase, next_last)) = enter(classes[hop.to], phase, last) else {
            continue;
        };
        let first = Entry::own(Label::new(0, 1), hop.class, hop.key, hop.reversed);
        let at = state(hop.to, next_phase, next_last);
        if hop.to == target {
            offer(first.clone());
        }
        for end_phase in [UP, DOWN] {
            for end_last in 0..4 {
                if let Some(rest) = closure.get(at, state(target, end_phase, end_last)) {
                    offer(first.then(rest));
                }
            }
        }
    }
    best
}
