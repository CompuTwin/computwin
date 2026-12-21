//! Single- and multi-source distance labels on the local graph of a term.
use super::{BoundaryDistanceField, Distances, INF};
use crate::term_graph::connectivity::{TermId, WireRun};
use anyhow::{ensure, Result};
use std::collections::BTreeMap;
use std::ops::Range;

type Mark<'a> = (&'a [(usize, u64)], u32);

impl Distances<'_> {
    pub(super) fn undirected_field(
        &self,
        term: TermId,
        seeds: &[Option<u32>],
        marks: &[Mark<'_>],
    ) -> Result<BoundaryDistanceField> {
        let local = &self.graphs.terms[term];
        let mut labels = vec![INF; local.vertices as usize];
        for (&vertex, &seed) in local.ports.iter().zip(seeds) {
            if let Some(value) = seed {
                let label = &mut labels[vertex as usize];
                *label = (*label).min(value);
            }
        }
        let mut child_marks = BTreeMap::<(usize, u64), Vec<Mark<'_>>>::new();
        for &(path, vertex) in marks {
            if let Some((&placement, suffix)) = path.split_first() {
                child_marks
                    .entry(placement)
                    .or_default()
                    .push((suffix, vertex));
            } else {
                labels[vertex as usize] = 0;
            }
        }
        let timed = term == self.graphs.root && fabric_model::stage_timing::enabled();
        loop {
            // Relax the stored local edges in place. An alias has zero cost.
            // Streaming the runs keeps memory independent of their edge count.
            loop {
                let mut changed = false;
                let edges = local
                    .edges
                    .iter()
                    .copied()
                    .chain(local.edge_runs.iter().flat_map(|run| run.rows()))
                    .chain(local.ranked_edges.iter().flat_map(|run| run.rows()));
                for (a, b, id) in edges {
                    let (a, b) = (a as usize, b as usize);
                    let (near, far) = if labels[a] < labels[b] {
                        (a, b)
                    } else {
                        (b, a)
                    };
                    let next = labels[near]
                        .saturating_add(u32::from(!self.graphs.is_alias_edge(term, id)));
                    if next < labels[far] {
                        labels[far] = next;
                        changed = true;
                    }
                }
                if !changed {
                    break;
                }
            }
            let field =
                BoundaryDistanceField::from_vertex_distances(labels.iter().copied().map(Some));
            if timed {
                fabric_model::stage_timing::mark("analyze_root_local_distances");
            }
            let mut changed = false;
            for (index, child) in local.children.iter().enumerate() {
                let ports = &self.graphs.terms[child.term].ports;
                if ports.is_empty() {
                    continue;
                }
                if timed {
                    fabric_model::stage_timing::mark(&format!(
                        "analyze_root_child_{}_distances",
                        child.term
                    ));
                }
                for run in &child.runs {
                    ensure!(
                        run.wires.len() == ports.len(),
                        "child boundary and wire ports differ"
                    );
                    for span in field.wire_seed_runs(run)? {
                        let mut start = span.cells.start;
                        for (&(_, cell), marked) in
                            child_marks.range((index, start)..(index, span.cells.end))
                        {
                            changed |= self.return_child_distances(
                                child.term,
                                run,
                                start..cell,
                                &span.seeds,
                                &[],
                                &mut labels,
                            )?;
                            changed |= self.return_child_distances(
                                child.term,
                                run,
                                cell..cell + 1,
                                &span.seeds,
                                marked,
                                &mut labels,
                            )?;
                            start = cell + 1;
                        }
                        changed |= self.return_child_distances(
                            child.term,
                            run,
                            start..span.cells.end,
                            &span.seeds,
                            &[],
                            &mut labels,
                        )?;
                    }
                }
            }
            // Every improvement is a path. With local edges and all child
            // transfers closed, a path leaving and reentering a term is covered.
            if !changed {
                return Ok(field);
            }
        }
    }

    fn return_child_distances(
        &self,
        child: TermId,
        run: &WireRun,
        cells: Range<u64>,
        seeds: &[Option<u32>],
        marks: &[Mark<'_>],
        labels: &mut [u32],
    ) -> Result<bool> {
        if cells.is_empty() {
            return Ok(false);
        }
        if marks.is_empty() {
            // Equal entry labels, including an entirely unreachable boundary,
            // cannot improve any wired exit when every edge cost is nonnegative.
            let mut entries = run
                .wires
                .iter()
                .zip(seeds)
                .filter_map(|(wire, seed)| wire.map(|_| *seed));
            if entries
                .next()
                .is_none_or(|first| entries.all(|entry| entry == first))
            {
                return Ok(false);
            }
        }
        let field = self.undirected_field(child, seeds, marks)?;
        let mut changed = false;
        for ((&port, &wire), &before) in self.graphs.terms[child]
            .ports
            .iter()
            .zip(&run.wires)
            .zip(seeds)
        {
            let Some(wire) = wire else { continue };
            let Some(distance) = field
                .vertex_distance(port)
                .filter(|&d| d < before.unwrap_or(INF))
            else {
                continue;
            };
            let end = if wire.step == 0 {
                cells.start + 1
            } else {
                cells.end
            };
            for cell in cells.start..end {
                // wire_seed_runs has verified all these parent indices.
                let vertex =
                    i128::from(wire.base) + i128::from(wire.step) * i128::from(cell - run.start);
                let slot = &mut labels[vertex as usize];
                if distance < *slot {
                    *slot = distance;
                    changed = true;
                }
            }
        }
        Ok(changed)
    }
}
