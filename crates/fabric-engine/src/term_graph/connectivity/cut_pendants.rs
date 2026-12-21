//! Affine singleton attachments in a local cut graph.

use super::{
    exterior_weights::{self, Span, WireSpan},
    Class, Counts, Part, WireRun,
};
use std::collections::BTreeMap;

struct Column {
    image: WireSpan,
    // The original edges for this run fall between two retained edges.
    edge_gap: usize,
    run: usize,
    class: usize,
    counts: Counts,
    prefix_end: usize,
}

#[derive(Default)]
pub(super) struct Projection {
    by_stride: BTreeMap<usize, BTreeMap<usize, Vec<Column>>>,
    runs: usize,
}

pub(super) struct Leaf<'a> {
    order: (usize, usize, usize, usize),
    counts: &'a Counts,
}

impl Leaf<'_> {
    pub(super) fn before(&self, edge: usize) -> bool {
        self.order.0 <= edge
    }

    pub(super) fn part(self) -> Part {
        Part {
            counts: self.counts.clone(),
            ports: Vec::new(),
        }
    }
}

impl Projection {
    /// Interior components containing two live wires can bypass an owned
    /// cut. Check the complete run before removing any of its attachments.
    pub(super) fn add_run(
        &mut self,
        classes: &[Class],
        run: &WireRun,
        vertices: usize,
        edge_gap: usize,
    ) -> bool {
        let Some(steps) = run.len.checked_sub(1) else {
            return true;
        };
        let mut columns = Vec::new();
        for (class, row) in classes.iter().enumerate() {
            let mut wires = row
                .ports
                .iter()
                .filter_map(|&port| run.wires[port as usize]);
            let Some(wire) = wires.next() else {
                continue;
            };
            if wires.next().is_some() || wire.step == 0 {
                return false;
            }
            let Some(image) = WireSpan::new(wire, steps, vertices) else {
                return false;
            };
            columns.push(Column {
                image,
                edge_gap,
                run: self.runs,
                class,
                counts: row.counts.clone(),
                prefix_end: 0,
            });
        }
        self.runs += 1;
        for column in columns {
            self.by_stride
                .entry(column.image.stride)
                .or_default()
                .entry(column.image.first % column.image.stride)
                .or_default()
                .push(column);
        }
        true
    }

    pub(super) fn finish(&mut self, counts: &mut [Counts]) {
        let mut weights = Vec::new();
        for columns in self
            .by_stride
            .values_mut()
            .flat_map(|phases| phases.values_mut())
        {
            columns.sort_unstable_by_key(|column| column.image.first);
            let mut end = 0;
            for column in columns {
                end = end.max(column.image.last);
                column.prefix_end = end;
                if !column.counts.is_empty() {
                    weights.push(Span {
                        image: column.image,
                        counts: &column.counts,
                    });
                }
            }
        }
        let vertices = counts.len();
        exterior_weights::add_to(counts, vertices, |v| v, weights);
    }

    /// Each live leaf becomes one part only if its own wire vertex is cut.
    /// Use the original cell ordinal to order signed and overlapping columns.
    pub(super) fn at(&self, vertex: usize) -> Vec<Leaf<'_>> {
        let mut leaves = Vec::new();
        for (&stride, phases) in &self.by_stride {
            let Some(columns) = phases.get(&(vertex % stride)) else {
                continue;
            };
            let end = columns.partition_point(|column| column.image.first <= vertex);
            for column in columns[..end]
                .iter()
                .rev()
                .take_while(|column| column.prefix_end >= vertex)
            {
                if vertex <= column.image.last {
                    leaves.push(Leaf {
                        order: (
                            column.edge_gap,
                            column.run,
                            column.image.offset(vertex),
                            column.class,
                        ),
                        counts: &column.counts,
                    });
                }
            }
        }
        leaves.sort_unstable_by_key(|leaf| leaf.order);
        leaves
    }
}
