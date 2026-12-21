//! Member counts of exterior child classes that have a single live wire.

use super::{Class, Counts, Domain, Kind, Wire, WireRun};
use std::collections::BTreeMap;

#[derive(Clone, Copy)]
pub(super) struct WireSpan {
    pub(super) first: usize,
    pub(super) last: usize,
    pub(super) stride: usize,
    reversed: bool,
    multiplicity: u128,
}

impl WireSpan {
    pub(super) fn new(wire: Wire, steps: u64, vertices: usize) -> Option<Self> {
        let first = i128::from(wire.base);
        let last = first + i128::from(wire.step) * i128::from(steps);
        let lo = usize::try_from(first.min(last)).ok()?;
        let hi = usize::try_from(first.max(last)).ok()?;
        if hi >= vertices {
            return None;
        }
        Some(Self {
            first: lo,
            last: hi,
            stride: usize::try_from(wire.step.unsigned_abs()).ok()?,
            reversed: wire.step < 0,
            multiplicity: if wire.step == 0 {
                u128::from(steps) + 1
            } else {
                1
            },
        })
    }

    /// A vertex already proved to be in this nonstationary column.
    pub(super) fn offset(self, vertex: usize) -> usize {
        if self.reversed {
            (self.last - vertex) / self.stride
        } else {
            (vertex - self.first) / self.stride
        }
    }
}

pub(super) struct Span<'a> {
    pub(super) image: WireSpan,
    pub(super) counts: &'a Counts,
}

/// A singly wired class has exactly the same exterior effect as adding its
/// counts to the parent's wire vertex. A class with two wires can also join
/// components and needs the ordinary incidence graph.
pub(super) fn project<'a>(
    classes: &'a [Class],
    run: &WireRun,
    vertices: usize,
) -> Option<Vec<Span<'a>>> {
    let mut spans = Vec::new();
    let Some(steps) = run.len.checked_sub(1) else {
        return Some(spans);
    };
    for class in classes {
        let mut wires = class
            .ports
            .iter()
            .filter_map(|&port| run.wires[port as usize]);
        let Some(wire) = wires.next() else {
            continue;
        };
        if wires.next().is_some() {
            return None;
        }
        if class.counts.is_empty() {
            continue;
        }
        spans.push(Span {
            image: WireSpan::new(wire, steps, vertices)?,
            counts: &class.counts,
        });
    }
    Some(spans)
}

#[derive(Default)]
struct Events<'a> {
    last: usize,
    entries: Vec<Change<'a>>,
}

struct Change<'a> {
    at: usize,
    start: bool,
    counts: &'a Counts,
}

/// Sweep existing vertex ranks by stride. Start/stop events preserve the
/// multiplicity of overlapping positive and negative wire columns without
/// making a list of children or allocating a count map for each placement.
pub(super) fn add_to(
    counts: &mut [Counts],
    vertices: usize,
    rank: impl Fn(usize) -> usize,
    spans: Vec<Span<'_>>,
) {
    visit(vertices, spans, |vertex, key, members| {
        *counts[rank(vertex)].entry(key).or_default() += members;
    });
}

pub(super) fn visit(
    vertices: usize,
    spans: Vec<Span<'_>>,
    mut add: impl FnMut(usize, (Kind, Domain), u128),
) {
    let mut by_stride = BTreeMap::<usize, Events<'_>>::new();
    for span in spans {
        if span.image.first == span.image.last {
            for (&key, &members) in span.counts {
                add(span.image.first, key, members * span.image.multiplicity);
            }
            continue;
        }
        let events = by_stride.entry(span.image.stride).or_default();
        events.last = events.last.max(span.image.last);
        events.entries.push(Change {
            at: span.image.first,
            start: true,
            counts: span.counts,
        });
        if let Some(at) = span
            .image
            .last
            .checked_add(span.image.stride)
            .filter(|&at| at < vertices)
        {
            events.entries.push(Change {
                at,
                start: false,
                counts: span.counts,
            });
        }
    }

    for (stride, mut events) in by_stride {
        // Finish old intervals before starting new ones at the same rank.
        events
            .entries
            .sort_unstable_by_key(|event| (event.at, event.start));
        let first = events.entries[0].at;
        let mut changes = events.entries.into_iter().peekable();
        let mut active = BTreeMap::<usize, BTreeMap<(Kind, Domain), (u128, usize)>>::new();
        for at in first..=events.last {
            let phase = at % stride;
            while changes.peek().is_some_and(|event| event.at == at) {
                let change = changes.next().expect("checked event");
                let current = active.entry(phase).or_default();
                for (&key, &members) in change.counts {
                    if change.start {
                        let (total, sources) = current.entry(key).or_default();
                        *total += members;
                        *sources += 1;
                    } else {
                        let (total, sources) =
                            current.get_mut(&key).expect("active exterior weight");
                        *total -= members;
                        *sources -= 1;
                        if *sources == 0 {
                            current.remove(&key);
                        }
                    }
                }
            }
            if let Some(current) = active.get(&phase) {
                for (&key, &(members, _)) in current {
                    add(at, key, members);
                }
            }
        }
    }
}
