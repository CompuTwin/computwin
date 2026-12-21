use super::ChainSpan;
use std::collections::HashMap;
use std::fmt;
use std::mem::size_of;
use std::ops::Deref;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct SpanShape {
    pub n: u64,
    pub outer: u64,
    pub l_step: i64,
    pub l_outer: i64,
    pub lane: (i64, i64, i64),
}

impl SpanShape {
    fn of(span: ChainSpan) -> Self {
        Self {
            n: span.n,
            outer: span.outer,
            l_step: span.l_step,
            l_outer: span.l_outer,
            lane: span.lane,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Origin {
    id_base: u32,
    shape: u32,
    link: i64,
}

#[derive(Clone)]
enum Spans {
    Raw(Vec<ChainSpan>),
    Packed {
        origins: Vec<Origin>,
        shapes: Vec<SpanShape>,
    },
}

/// Ordered chain spans. The slice view is available for callers that need to borrow
/// individual rows. Normal unit and edge queries read the shared shapes directly.
#[derive(Clone)]
pub struct ChainSpans {
    spans: Spans,
    raw: OnceLock<Vec<ChainSpan>>,
}

impl Default for ChainSpans {
    fn default() -> Self {
        Self {
            spans: Spans::Raw(Vec::new()),
            raw: OnceLock::new(),
        }
    }
}

impl fmt::Debug for ChainSpans {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.views()).finish()
    }
}

impl ChainSpans {
    pub fn len(&self) -> usize {
        match &self.spans {
            Spans::Raw(rows) => rows.len(),
            Spans::Packed { origins, .. } => origins.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn view(&self, index: usize) -> Option<ChainSpan> {
        match &self.spans {
            Spans::Raw(rows) => rows.get(index).copied(),
            Spans::Packed { origins, shapes } => {
                let origin = origins.get(index)?;
                let shape = shapes[origin.shape as usize];
                Some(ChainSpan {
                    id_base: origin.id_base,
                    n: shape.n,
                    outer: shape.outer,
                    link: origin.link,
                    l_step: shape.l_step,
                    l_outer: shape.l_outer,
                    lane: shape.lane,
                })
            }
        }
    }

    pub fn views(&self) -> impl ExactSizeIterator<Item = ChainSpan> + '_ {
        (0..self.len()).map(|index| self.view(index).expect("span index is in range"))
    }

    pub(super) fn at_edge(&self, edge: u32) -> Option<(ChainSpan, i64, i64)> {
        let next = match &self.spans {
            Spans::Raw(rows) => rows.partition_point(|span| span.id_base <= edge),
            Spans::Packed { origins, .. } => {
                origins.partition_point(|origin| origin.id_base <= edge)
            }
        };
        let span = self.view(next.checked_sub(1)?)?;
        let offset = u64::from(edge - span.id_base);
        if offset >= span.n * span.outer {
            return None;
        }
        Some((span, (offset % span.n) as i64, (offset / span.n) as i64))
    }

    pub fn as_slice(&self) -> &[ChainSpan] {
        match &self.spans {
            Spans::Raw(rows) => rows,
            Spans::Packed { .. } => self.raw.get_or_init(|| self.views().collect()),
        }
    }

    #[cfg(test)]
    pub(super) fn storage_counts(&self) -> (usize, usize, usize) {
        match &self.spans {
            Spans::Raw(rows) => (rows.capacity(), 0, 0),
            Spans::Packed { origins, shapes } => (
                origins.capacity(),
                shapes.len(),
                usize::from(self.raw.get().is_some()),
            ),
        }
    }
}

impl Deref for ChainSpans {
    type Target = [ChainSpan];

    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl<'a> IntoIterator for &'a ChainSpans {
    type Item = &'a ChainSpan;
    type IntoIter = std::slice::Iter<'a, ChainSpan>;

    fn into_iter(self) -> Self::IntoIter {
        self.as_slice().iter()
    }
}

// Bound the per-term census for irregular inputs. The existing raw layout is used when
// there are too many shapes or interning would take more space than the full rows.
const MAX_TRACKED_SHAPES: usize = 4096;

#[derive(Default)]
struct ShapeIds {
    ids: HashMap<SpanShape, u32>,
    shapes: Vec<SpanShape>,
}

pub(super) struct Plan {
    shape_ids: Option<ShapeIds>,
    count: usize,
}

impl Plan {
    pub(super) fn new(packing: bool) -> Self {
        Self {
            shape_ids: packing.then(ShapeIds::default),
            count: 0,
        }
    }

    pub(super) fn observe(&mut self, shape: SpanShape) {
        self.count += 1;
        let Some(table) = &mut self.shape_ids else {
            return;
        };
        if table.ids.contains_key(&shape) {
            return;
        }
        if table.shapes.len() == MAX_TRACKED_SHAPES {
            self.shape_ids = None;
            return;
        }
        table.ids.insert(shape, table.shapes.len() as u32);
        table.shapes.push(shape);
    }

    pub(super) fn build(self) -> Builder {
        let count = self.count;
        let shape_ids = self.shape_ids.filter(|table| {
            !table.shapes.is_empty()
                && (size_of::<ChainSpan>() - size_of::<Origin>()) * count
                    > size_of::<SpanShape>() * table.shapes.len()
        });
        if let Some(table) = shape_ids {
            Builder {
                spans: Spans::Packed {
                    origins: Vec::with_capacity(count),
                    shapes: table.shapes,
                },
                ids: table.ids,
            }
        } else {
            Builder {
                spans: Spans::Raw(Vec::with_capacity(count)),
                ids: HashMap::new(),
            }
        }
    }
}

pub(super) struct Builder {
    spans: Spans,
    ids: HashMap<SpanShape, u32>,
}

impl Builder {
    pub(super) fn push(&mut self, span: ChainSpan) {
        match &mut self.spans {
            Spans::Raw(rows) => rows.push(span),
            Spans::Packed { origins, .. } => origins.push(Origin {
                id_base: span.id_base,
                shape: self.ids[&SpanShape::of(span)],
                link: span.link,
            }),
        }
    }

    pub(super) fn finish(self) -> ChainSpans {
        ChainSpans {
            spans: self.spans,
            raw: OnceLock::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build(spans: &[ChainSpan], pack: bool) -> ChainSpans {
        let mut plan = Plan::new(pack);
        for &span in spans {
            plan.observe(SpanShape::of(span));
        }
        let mut build = plan.build();
        for &span in spans {
            build.push(span);
        }
        build.finish()
    }

    #[test]
    fn compact_spans_preserve_signed_shapes_and_sparse_numbering() {
        let spans: Vec<_> = (0..72)
            .map(|index| ChainSpan {
                id_base: 2 + index * 10,
                n: 3,
                outer: 2,
                link: 400 - i64::from(index),
                l_step: -20,
                l_outer: 7,
                lane: (3, -1, -2),
            })
            .collect();
        let dense = build(&spans, false);
        let packed = build(&spans, true);
        assert_eq!(packed.storage_counts(), (72, 1, 0));
        assert_eq!(packed.views().collect::<Vec<_>>(), spans);
        for id in 0..725 {
            assert_eq!(packed.at_edge(id), dense.at_edge(id), "edge {id}");
        }
        assert_eq!(packed.at_edge(8), None);
        assert!(packed.raw.get().is_none());
        assert_eq!(packed.as_slice(), spans);
        assert!(packed.raw.get().is_some());

        let mut changed = spans.clone();
        changed[5].l_step = 20;
        let changed = build(&changed, true);
        assert_ne!(
            packed.views().collect::<Vec<_>>(),
            changed.views().collect::<Vec<_>>()
        );
    }

    #[test]
    fn irregular_shapes_keep_the_exact_raw_rows() {
        let spans: Vec<_> = (0..=MAX_TRACKED_SHAPES as u32)
            .map(|index| ChainSpan {
                id_base: index,
                n: 1,
                outer: 1,
                link: i64::from(index),
                l_step: -i64::from(index),
                l_outer: 0,
                lane: (0, 0, 0),
            })
            .collect();
        let held = build(&spans, true);
        assert_eq!(held.storage_counts(), (spans.len(), 0, 0));
        assert_eq!(held.views().collect::<Vec<_>>(), spans);
    }
}
