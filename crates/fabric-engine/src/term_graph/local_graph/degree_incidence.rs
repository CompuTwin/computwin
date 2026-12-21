//! Physical-degree fold where every open alias class has one boundary slot.

use super::{Domain, Kind, LocalGraph, PhysicalDegrees, TermId, KIND_VERTEX};
use crate::term_graph::connectivity::{Dsu, WeightRun};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const DEGREE: (Kind, Domain) = (6, 0);
pub(super) const TERMINAL: (Kind, Domain) = (7, 0);
pub(super) const MEMBER: (Kind, Domain) = (8, 0);
pub(super) const SWITCH_PORT: (Kind, Domain) = (9, 0);
pub(super) const CABLED: (Kind, Domain) = (10, 0);

const OWNED: u8 = 1 << 0;
const IS_TERMINAL: u8 = 1 << 1;
const IS_MEMBER: u8 = 1 << 2;
const IS_SWITCH_PORT: u8 = 1 << 3;
const IS_CABLED: u8 = 1 << 4;
const OPEN: u8 = 1 << 5;

#[derive(Clone, Copy, Default)]
struct Slot {
    degree: u64,
    flags: u8,
}

impl Slot {
    fn add(&mut self, other: Self) -> Option<()> {
        if self.flags & other.flags & OWNED != 0 {
            return None;
        }
        self.degree = self.degree.checked_add(other.degree)?;
        self.flags |= other.flags;
        Some(())
    }

    fn from_weight(kind: Kind, domain: Domain, each: u64) -> Option<Self> {
        let flags = match (kind, domain) {
            DEGREE => {
                return Some(Self {
                    degree: each,
                    flags: 0,
                })
            }
            (KIND_VERTEX, 0) if each == 1 => OWNED,
            TERMINAL => IS_TERMINAL,
            MEMBER => IS_MEMBER,
            SWITCH_PORT => IS_SWITCH_PORT,
            CABLED => IS_CABLED,
            _ => return None,
        };
        Some(Self { degree: 0, flags })
    }

    fn close_repeated(self, closed: &mut PhysicalDegrees, copies: u128) -> Option<()> {
        if copies == 0 {
            return Some(());
        }
        if self.flags & OWNED == 0 {
            return (self.degree == 0 && self.flags & IS_MEMBER == 0).then_some(());
        }
        *closed.histogram.entry(self.degree).or_default() += copies;
        if self.flags & (IS_TERMINAL | IS_MEMBER) == IS_TERMINAL | IS_MEMBER {
            closed.endpoint_terminals += copies;
        }
        if self.flags & (IS_SWITCH_PORT | IS_CABLED) == IS_SWITCH_PORT | IS_CABLED {
            closed.cabled_switch_degrees.insert(self.degree);
        }
        Some(())
    }
}

struct Fold {
    open: Vec<Slot>,
    closed: PhysicalDegrees,
}

fn apply_run(
    run: &WeightRun,
    outer: &[(u64, i64)],
    base: i64,
    apply: &mut impl FnMut(i64) -> Option<()>,
) -> Option<()> {
    if let Some((&(count, step), rest)) = outer.split_last() {
        for i in 0..i64::try_from(count).ok()? {
            apply_run(run, rest, base.checked_add(step.checked_mul(i)?)?, apply)?;
        }
    } else {
        for i in 0..i64::try_from(run.count).ok()? {
            apply(base.checked_add(run.step.checked_mul(i)?)?)?;
        }
    }
    Some(())
}

fn fold_term(terms: &[LocalGraph], term: TermId, memo: &mut [Option<Fold>]) -> Option<()> {
    if memo[term].is_some() {
        return Some(());
    }
    let graph = &terms[term];
    if !graph.edge_runs.is_empty() || !graph.ranked_edges.is_empty() {
        return None;
    }
    for placement in &graph.children {
        fold_term(terms, placement.term, memo)?;
    }

    // The caller has already folded physical edges into incidence weights.
    // Edges that remain only identify two addresses of the same vertex.
    let vertices = graph.vertices as usize;
    let mut slots = vec![Slot::default(); vertices];
    let mut aliases = (!graph.edges.is_empty()).then(|| Dsu::new(vertices));
    if let Some(aliases) = &mut aliases {
        for &(a, b, _) in &graph.edges {
            if a >= graph.vertices || b >= graph.vertices {
                return None;
            }
            aliases.union(a as usize, b as usize);
        }
    }
    let mut representative =
        |vertex: usize| aliases.as_mut().map_or(vertex, |set| set.find(vertex));
    let mut add = |vertex: i64, weight: Slot| {
        let vertex = usize::try_from(vertex).ok()?;
        if vertex >= vertices {
            return None;
        }
        slots[representative(vertex)].add(weight)
    };
    for &(vertex, kind, domain, each) in &graph.weights {
        add(i64::from(vertex), Slot::from_weight(kind, domain, each)?)?;
    }
    for run in &graph.weight_runs {
        let weight = Slot::from_weight(run.kind, run.domain, run.each)?;
        apply_run(run, &run.outer, run.base, &mut |vertex| add(vertex, weight))?;
    }

    let mut closed = PhysicalDegrees {
        histogram: BTreeMap::new(),
        endpoint_terminals: 0,
        cabled_switch_degrees: BTreeSet::new(),
    };
    for placement in &graph.children {
        let child = memo[placement.term].as_ref()?;
        for run in &placement.runs {
            if run.len == 0 {
                continue;
            }
            if run.wires.len() != child.open.len() {
                return None;
            }
            let copies = u128::from(run.len);
            for (&degree, &count) in &child.closed.histogram {
                *closed.histogram.entry(degree).or_default() += count * copies;
            }
            closed.endpoint_terminals += child.closed.endpoint_terminals * copies;
            closed
                .cabled_switch_degrees
                .extend(&child.closed.cabled_switch_degrees);
            for (wire, &weight) in run.wires.iter().zip(&child.open) {
                match wire {
                    Some(wire) => {
                        for i in 0..i64::try_from(run.len).ok()? {
                            add(wire.base.checked_add(wire.step.checked_mul(i)?)?, weight)?;
                        }
                    }
                    None => weight.close_repeated(&mut closed, copies)?,
                }
            }
        }
    }

    let mut open = Vec::with_capacity(graph.ports.len());
    for &port in &graph.ports {
        if port >= graph.vertices {
            return None;
        }
        let slot = &mut slots[representative(port as usize)];
        if slot.flags & OPEN != 0 {
            // One class would attach to several parent slots. The general
            // connectivity fold must keep the joins between those slots.
            return None;
        }
        open.push(*slot);
        *slot = Slot {
            flags: OPEN,
            degree: 0,
        };
    }
    for slot in slots {
        slot.close_repeated(&mut closed, 1)?;
    }
    memo[term] = Some(Fold { open, closed });
    Some(())
}

pub(super) fn fold(terms: &[LocalGraph], root: TermId) -> Option<PhysicalDegrees> {
    if !terms[root].ports.is_empty() {
        return None;
    }
    let mut memo: Vec<Option<Fold>> = (0..terms.len()).map(|_| None).collect();
    fold_term(terms, root, &mut memo)?;
    Some(memo[root].take()?.closed)
}
