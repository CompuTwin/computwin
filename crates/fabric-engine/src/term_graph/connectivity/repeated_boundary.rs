//! Contract a fully exported tiled boundary in the parent's own vertex space.
//! The underlying ports and physical edge sequence remain available for paths
//! and addressed failures. Only the ordinary component partition needs the
//! quotient, where each proven class has exactly one representative.

use super::{add_counts, Closed, Counts, Dsu, Engine, LocalGraph, Summary, TermId, WireRun};
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

struct Boundary {
    width: usize,
    counts: Counts,
    closed: Summary,
    repeated: bool,
}

impl Boundary {
    fn from_summary(mut summary: Summary, ports: usize) -> Option<Self> {
        let first = summary.classes.first()?;
        let width = first.ports.len();
        if width < 2 || width.checked_mul(summary.classes.len())? != ports {
            return None;
        }
        for (rank, class) in summary.classes.iter().enumerate() {
            if class.ports.len() != width
                || class.counts != first.counts
                || !class
                    .ports
                    .iter()
                    .map(|&port| port as usize)
                    .eq(rank * width..(rank + 1) * width)
            {
                return None;
            }
        }
        let counts = first.counts.clone();
        summary.classes.clear();
        Some(Self {
            width,
            counts,
            closed: summary,
            repeated: false,
        })
    }
}

/// The exact image of a declared run with every port wired, in port ordinal
/// order in every cell. Verify the stored column coefficients once.
pub(super) fn wired_span(run: &WireRun, ports: usize, vertices: u32) -> Option<Range<usize>> {
    if run.len == 0 || ports == 0 || ports != run.wires.len() {
        return None;
    }
    let start = usize::try_from(run.wires.first().copied().flatten()?.base).ok()?;
    let end = start.checked_add(ports.checked_mul(usize::try_from(run.len).ok()?)?)?;
    if end > vertices as usize {
        return None;
    }
    for (port, wire) in run.wires.iter().enumerate() {
        let wire = (*wire)?;
        // A singleton only evaluates the base. Repeated tiles must have
        // the exact stride as well as the same port order.
        if wire.base != (start + port) as i64 || (run.len > 1 && wire.step != ports as i64) {
            return None;
        }
    }
    Some(start..end)
}

struct ColumnBlock {
    base: usize,
    stride: usize,
    ports: Range<usize>,
}

struct WireBand {
    span: Range<usize>,
    blocks: Range<usize>,
}

/// Each band is a filled interval in every copy. Its column blocks need
/// not have been authored consecutively in the child's exported order.
pub(super) struct WireBands {
    blocks: Vec<ColumnBlock>,
    bands: Vec<WireBand>,
}

impl WireBands {
    /// Recover the relative cell and child-column ordinal from a covered
    /// physical position without visiting the rest of the run.
    pub(super) fn address(&self, vertex: usize) -> Option<(u64, usize)> {
        let index = self.bands.partition_point(|band| band.span.end <= vertex);
        let band = self.bands.get(index)?;
        let offset = vertex.checked_sub(band.span.start)?;
        let blocks = &self.blocks[band.blocks.clone()];
        let stride = blocks[0].stride;
        let column = band.span.start + offset % stride;
        let index = blocks.partition_point(|block| block.base + block.ports.len() <= column);
        let block = &blocks[index];
        Some((
            (offset / stride) as u64,
            block.ports.start + column - block.base,
        ))
    }

    fn ordered(span: Range<usize>, ports: usize) -> Self {
        Self {
            blocks: vec![ColumnBlock {
                base: span.start,
                stride: ports,
                ports: 0..ports,
            }],
            bands: vec![WireBand { span, blocks: 0..1 }],
        }
    }

    pub(super) fn from_run(run: &WireRun, ports: usize, vertices: u32) -> Option<Self> {
        if run.len <= 1 || ports == 0 || ports != run.wires.len() {
            return None;
        }
        let copies = usize::try_from(run.len).ok()?;
        if ports.checked_mul(copies)? > vertices as usize {
            return None;
        }
        let mut blocks: Vec<ColumnBlock> = Vec::new();
        for (port, wire) in run.wires.iter().enumerate() {
            let wire = (*wire)?;
            let base = usize::try_from(wire.base).ok()?;
            let stride = usize::try_from(wire.step).ok().filter(|&s| s != 0)?;
            if stride > vertices as usize || base >= vertices as usize {
                return None;
            }
            if let Some(last) = blocks.last_mut() {
                if last.stride == stride && last.base + last.ports.len() == base {
                    last.ports.end += 1;
                    continue;
                }
            }
            blocks.push(ColumnBlock {
                base,
                stride,
                ports: port..port + 1,
            });
        }
        blocks.sort_unstable_by_key(|block| block.base);
        let mut bands: Vec<WireBand> = Vec::new();
        let mut next = 0;
        while let Some(first) = blocks.get(next) {
            let start = next;
            let stride = first.stride;
            let mut filled = 0;
            while filled < stride {
                let block = blocks.get(next)?;
                if block.base != first.base + filled || block.stride != stride {
                    return None;
                }
                filled += block.ports.len();
                next += 1;
            }
            let end = first.base.checked_add(stride.checked_mul(copies)?)?;
            if filled != stride
                || end > vertices as usize
                || bands.last().is_some_and(|band| band.span.end > first.base)
            {
                return None;
            }
            bands.push(WireBand {
                span: first.base..end,
                blocks: start..next,
            });
        }
        // The original contiguous boundary, including the checks on its
        // ordering and uniformity, is handled by `wired_span`.
        (bands.len() > 1).then_some(Self { blocks, bands })
    }

    fn into_spans(self, summary: &Summary, ports: usize) -> Option<Vec<(Range<usize>, Slots)>> {
        let mut class_of_port = vec![u32::MAX; ports];
        for (index, class) in summary.classes.iter().enumerate() {
            if class.ports.is_empty() {
                return None;
            }
            for &port in &class.ports {
                let class_of_port = class_of_port.get_mut(port as usize)?;
                if *class_of_port != u32::MAX {
                    return None;
                }
                *class_of_port = u32::try_from(index).ok()?;
            }
        }
        if class_of_port.contains(&u32::MAX) {
            return None;
        }
        Some(
            self.bands
                .into_iter()
                .map(|band| {
                    let stride = self.blocks[band.blocks.start].stride;
                    let mut classes = Vec::with_capacity(stride);
                    for block in &self.blocks[band.blocks] {
                        classes.extend_from_slice(&class_of_port[block.ports.clone()]);
                    }
                    (band.span, Slots::Banded(classes))
                })
                .collect(),
        )
    }
}

impl Engine {
    /// Outside a queried run, no failure cuts the other children's live
    /// boundary classes. Contract each independently addressed, joined
    /// child class before attaching the parent's edges and weights.
    pub(super) fn project_joining_exteriors(
        &mut self,
        terms: &[LocalGraph],
        graph: &LocalGraph,
        omitted: (usize, usize),
    ) -> Ranks {
        let mut ranks = Ranks::default();
        for (pi, placement) in graph.children.iter().enumerate() {
            let ports = terms[placement.term].ports.len();
            for (ri, run) in placement.runs.iter().enumerate() {
                let key = (pi, ri);
                if key == omitted || run.len <= 1 || ports <= 1 {
                    continue;
                }
                let Some(span) = wired_span(run, ports, graph.vertices) else {
                    continue;
                };
                if ranks.overlaps(&span) {
                    continue;
                }
                let summary = self.term(terms, placement.term, &[]);
                let [class] = summary.classes.as_slice() else {
                    continue;
                };
                if class.ports.len() != ports
                    || !class
                        .ports
                        .iter()
                        .enumerate()
                        .all(|(i, &p)| p as usize == i)
                {
                    continue;
                }
                let copies = span.len() / ports;
                ranks.add(
                    key,
                    vec![(span, Slots::Uniform(ports))],
                    vec![class.counts.clone()],
                    copies,
                );
            }
        }
        ranks.finish();
        ranks
    }

    fn uniform_exported_boundary(
        &mut self,
        terms: &[LocalGraph],
        term: TermId,
    ) -> Option<Boundary> {
        let graph = &terms[term];
        if graph.children.is_empty() {
            return Boundary::from_summary(self.term(terms, term, &[]), graph.ports.len());
        }
        if !graph.edges.is_empty()
            || !graph.edge_runs.is_empty()
            || !graph.ranked_edges.is_empty()
            || !graph.weights.is_empty()
            || !graph.weight_runs.is_empty()
            || graph.ports.len() != graph.vertices as usize
        {
            return None;
        }
        let mut attached = graph
            .children
            .iter()
            .flat_map(|placement| placement.runs.iter().map(move |run| (placement, run)))
            .filter(|(_, run)| run.len != 0 && run.wires.iter().any(Option::is_some));
        let (placement, run) = attached.next()?;
        if attached.next().is_some()
            || run.start != 0
            || run.len != placement.cells
            || wired_span(run, terms[placement.term].ports.len(), graph.vertices)?
                != (0..graph.vertices as usize)
            || !graph.ports.iter().copied().eq(0..graph.vertices)
        {
            return None;
        }
        let mut shape = self.uniform_exported_boundary(terms, placement.term)?;
        let mut closed = Closed::default();
        closed.summary(&shape.closed, u128::from(run.len));
        // An unwired sibling cannot modify the exposed partition. Its own
        // closed components and exposed classes all stay closed in this term.
        for sibling in &graph.children {
            let copies = sibling
                .runs
                .iter()
                .filter(|run| run.wires.iter().all(Option::is_none))
                .map(|run| u128::from(run.len))
                .sum();
            if copies == 0 {
                continue;
            }
            let summary = self.term(terms, sibling.term, &[]);
            closed.summary(&summary, copies);
            for class in &summary.classes {
                closed.component(&class.counts, copies);
            }
        }
        shape.closed = closed.finish(Vec::new());
        shape.repeated |= run.len > 1;
        Some(shape)
    }

    pub(super) fn project_repeated_boundaries(
        &mut self,
        terms: &[LocalGraph],
        graph: &LocalGraph,
    ) -> Projection {
        let mut projection = Projection::default();
        for (index, placement) in graph.children.iter().enumerate() {
            let child = &terms[placement.term];
            let mut boundary = None;
            for (run_index, run) in placement.runs.iter().enumerate() {
                if run.len <= 1 && child.children.is_empty() {
                    continue;
                }
                let key = (index, run_index);
                let ordered = wired_span(run, child.ports.len(), graph.vertices);
                if let Some(span) = &ordered {
                    if projection.ranks.overlaps(span) {
                        continue;
                    }
                    let regular = boundary.get_or_insert_with(|| {
                        self.uniform_exported_boundary(terms, placement.term)
                    });
                    if let Some(shape) = regular {
                        if run.len > 1 || shape.repeated {
                            projection
                                .closed
                                .summary(&shape.closed, u128::from(run.len));
                            projection.ranks.add(
                                key,
                                vec![(span.clone(), Slots::Uniform(shape.width))],
                                vec![shape.counts.clone()],
                                span.len() / shape.width,
                            );
                        }
                        continue;
                    }
                }
                let wires = match &ordered {
                    Some(span) if run.len > 1 => {
                        WireBands::ordered(span.clone(), child.ports.len())
                    }
                    Some(_) => continue,
                    None => {
                        let Some(wires) =
                            WireBands::from_run(run, child.ports.len(), graph.vertices)
                        else {
                            continue;
                        };
                        if wires
                            .bands
                            .iter()
                            .any(|band| projection.ranks.overlaps(&band.span))
                        {
                            continue;
                        }
                        wires
                    }
                };
                let mut summary = self.term(terms, placement.term, &[]);
                if summary.classes.len() == child.ports.len()
                    || (ordered.is_some()
                        && summary.classes.iter().any(|class| !class.counts.is_empty()))
                {
                    continue;
                }
                let Some(spans) = wires.into_spans(&summary, child.ports.len()) else {
                    continue;
                };
                projection.closed.summary(&summary, u128::from(run.len));
                let counts: Vec<_> = summary
                    .classes
                    .drain(..)
                    .map(|class| class.counts)
                    .collect();
                let representatives = counts.len() * run.len as usize;
                projection.ranks.add(key, spans, counts, representatives);
            }
        }
        projection.ranks.finish();
        projection
    }
}

struct Tile {
    counts: Vec<Counts>,
    representatives: usize,
    projected: Range<usize>,
}

enum Slots {
    Uniform(usize),
    Banded(Vec<u32>),
}

struct Span {
    physical: Range<usize>,
    slots: Slots,
    tile: usize,
    rank_after: usize,
}

#[derive(Default)]
pub(super) struct Projection {
    pub(super) closed: Closed,
    pub(super) ranks: Ranks,
}

#[derive(Default)]
pub(super) struct Ranks {
    tiles: Vec<Tile>,
    spans: Vec<Span>,
    tile_order: Vec<usize>,
    covered: BTreeSet<(usize, usize)>,
    removed: usize,
}

impl Ranks {
    pub(super) fn overlaps(&self, range: &Range<usize>) -> bool {
        self.spans
            .iter()
            .any(|span| span.physical.start < range.end && range.start < span.physical.end)
    }

    fn add(
        &mut self,
        key: (usize, usize),
        spans: Vec<(Range<usize>, Slots)>,
        counts: Vec<Counts>,
        representatives: usize,
    ) {
        self.covered.insert(key);
        let tile = self.tiles.len();
        self.tiles.push(Tile {
            counts,
            representatives,
            projected: 0..0,
        });
        self.spans
            .extend(spans.into_iter().map(|(physical, slots)| Span {
                physical,
                slots,
                tile,
                rank_after: 0,
            }));
    }

    fn finish(&mut self) {
        self.spans.sort_unstable_by_key(|span| span.physical.start);
        let (mut physical_end, mut rank) = (0, 0);
        for span in &mut self.spans {
            rank += span.physical.start - physical_end;
            let tile = &mut self.tiles[span.tile];
            // Every band of the same tile shares its copies' representatives.
            // Allocate them once, at its lowest physical span.
            if tile.projected.is_empty() {
                tile.projected = rank..rank + tile.representatives;
                self.tile_order.push(span.tile);
                rank = tile.projected.end;
            }
            span.rank_after = rank;
            physical_end = span.physical.end;
        }
        // Over the whole range, each representative replaces at least one
        // physical vertex, even when its tile has several disjoint bands.
        self.removed = physical_end - rank;
    }

    pub(super) fn removed(&self) -> usize {
        self.removed
    }

    pub(super) fn covers(&self, key: (usize, usize)) -> bool {
        self.covered.contains(&key)
    }

    pub(super) fn vertex(&self, vertex: usize) -> usize {
        let index = self
            .spans
            .partition_point(|span| span.physical.end <= vertex);
        if let Some(span) = self
            .spans
            .get(index)
            .filter(|span| span.physical.start <= vertex)
        {
            let tile = &self.tiles[span.tile];
            let offset = vertex - span.physical.start;
            let representative = match &span.slots {
                Slots::Uniform(width) => offset / width,
                Slots::Banded(classes) => {
                    let stride = classes.len();
                    offset / stride * tile.counts.len() + classes[offset % stride] as usize
                }
            };
            return tile.projected.start + representative;
        }
        match index.checked_sub(1) {
            Some(previous) => {
                let span = &self.spans[previous];
                span.rank_after + (vertex - span.physical.end)
            }
            None => vertex,
        }
    }

    pub(super) fn weighted_vertices(&self) -> impl Iterator<Item = (usize, &Counts)> {
        self.tile_order.iter().flat_map(|&index| {
            let tile = &self.tiles[index];
            tile.projected.clone().zip(tile.counts.iter().cycle())
        })
    }

    /// Combine the implicit weight of each contracted vertex in the existing
    /// sweep over the parent's component roots.
    pub(super) fn finish_counts(
        &self,
        vertices: usize,
        dsu: &mut Dsu,
        totals: &mut HashMap<usize, Counts>,
    ) -> usize {
        let mut roots = 0;
        let mut weights = self
            .tile_order
            .iter()
            .map(|&index| &self.tiles[index])
            .filter(|tile| tile.counts.iter().any(|counts| !counts.is_empty()))
            .peekable();
        for vertex in 0..vertices {
            let root = dsu.find(vertex);
            roots += usize::from(root == vertex);
            if weights
                .peek()
                .is_some_and(|tile| tile.projected.end == vertex)
            {
                weights.next();
            }
            if let Some(tile) = weights.peek().filter(|tile| tile.projected.start <= vertex) {
                let counts = &tile.counts[(vertex - tile.projected.start) % tile.counts.len()];
                if !counts.is_empty() {
                    add_counts(totals.entry(root).or_default(), counts, 1);
                }
            }
        }
        roots
    }
}
