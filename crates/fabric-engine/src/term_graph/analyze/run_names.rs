use crate::term_graph::{connectivity::TermId, local_graph::LocalGraphs};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::ops::Range;
use std::sync::{Arc, Mutex};

std::thread_local! {
    static INDEXED_LOCAL_NAME_ROWS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Existing own-cell rows read into the lazy term-level ordering index.
#[doc(hidden)]
pub fn indexed_local_name_rows() -> u64 {
    INDEXED_LOCAL_NAME_ROWS.get()
}

/// The least stored local name below each interval. The same term run can be
/// queried under several exterior contexts without revisiting its cell rows.
pub(crate) struct RunNames<'g> {
    graph: &'g LocalGraphs,
    term: TermId,
    placement: usize,
    index: Arc<RunMinima>,
}

#[derive(Debug)]
struct RunMinima {
    leaves: usize,
    cells: Vec<u64>,
}

const EMPTY: u64 = u64::MAX;

impl<'g> RunNames<'g> {
    pub(crate) fn new(
        graph: &'g LocalGraphs,
        term: TermId,
        placement: usize,
        cells: Range<u64>,
    ) -> Self {
        let index = graph
            .run_name_indexes
            .get_or_create(term, placement, &cells, || {
                Self::build_minima(graph, term, placement, cells.clone())
            });
        Self {
            graph,
            term,
            placement,
            index,
        }
    }

    fn build_minima(
        graph: &LocalGraphs,
        term: TermId,
        placement: usize,
        cells: Range<u64>,
    ) -> RunMinima {
        // The adapter already stores these own cell rows in addressable memory.
        let leaves = ((cells.end - cells.start) as usize).next_power_of_two();
        let mut minima = vec![EMPTY; 2 * leaves];
        INDEXED_LOCAL_NAME_ROWS.set(indexed_local_name_rows() + cells.end - cells.start);
        for (slot, cell) in cells.enumerate() {
            minima[leaves + slot] = cell;
        }
        let key = |cell| {
            (
                &graph.cell_names[term][graph.cell_of(term, placement, cell) as usize],
                cell,
            )
        };
        for node in (1..leaves).rev() {
            let a = minima[2 * node];
            let b = minima[2 * node + 1];
            minima[node] = match (a, b) {
                (EMPTY, x) | (x, EMPTY) => x,
                _ => key(a).min(key(b)).1,
            };
        }
        RunMinima {
            leaves,
            cells: minima,
        }
    }

    pub(crate) fn name(&self, cell: u64) -> &'g str {
        &self.graph.cell_names[self.term]
            [self.graph.cell_of(self.term, self.placement, cell) as usize]
    }

    pub(crate) fn least(&self) -> Option<u64> {
        (self.index.cells[1] != EMPTY).then_some(self.index.cells[1])
    }

    /// Return cells in bare name order. Prefixes of a fully placed witness bound
    /// it from below, so callers can choose how much of this stream to examine.
    pub(crate) fn ordered(&self) -> impl Iterator<Item = u64> + '_ {
        let mut pending = BinaryHeap::new();
        let push = |pending: &mut BinaryHeap<_>, node| {
            let cell = self.index.cells[node];
            if cell != EMPTY {
                pending.push(Reverse((self.name(cell), cell, node)));
            }
        };
        push(&mut pending, 1);
        std::iter::from_fn(move || loop {
            let Reverse((_, cell, node)) = pending.pop()?;
            if node >= self.index.leaves {
                return Some(cell);
            }
            push(&mut pending, 2 * node);
            push(&mut pending, 2 * node + 1);
        })
    }
}

#[derive(Debug, Default)]
pub(crate) struct RunNameIndexes(Mutex<BTreeMap<(TermId, usize, u64, u64), Arc<RunMinima>>>);

impl RunNameIndexes {
    fn get_or_create(
        &self,
        term: TermId,
        placement: usize,
        cells: &Range<u64>,
        build: impl FnOnce() -> RunMinima,
    ) -> Arc<RunMinima> {
        self.0
            .lock()
            .expect("local cell-name index lock")
            .entry((term, placement, cells.start, cells.end))
            .or_insert_with(|| Arc::new(build()))
            .clone()
    }
}
