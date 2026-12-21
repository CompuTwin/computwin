//! Prove the degree and declared membership of singly attached compute NICs.
use crate::term_graph::connectivity::{TermId, WeightRun, KIND_ENDPOINT};
use crate::term_graph::local_graph::{LocalGraphs, PhysicalKind, PortNode, VClass};
use std::collections::BTreeMap;

// Each two-bit field saturates at two. Only absence, a single contributor and
// ambiguity matter. A byte per local or exported vertex avoids a count map per pin.

const EDGE: u8 = 1;
const MEMBER: u8 = 4;
const NIC: u8 = 16;
const OWN: u8 = 64;
struct Census {
    members: u128,
    export: Vec<u8>,
}
fn add(a: u8, b: u8) -> u8 {
    let mut result = 0;
    for shift in [0, 2, 4, 6] {
        result |= (((a >> shift) & 3) + ((b >> shift) & 3)).min(2) << shift;
    }
    result
}
fn close(state: u8) -> Option<u128> {
    let member = (state >> 2) & 3;
    let nic = (state >> 4) & 3;
    (nic <= 1 && member <= nic && (nic == 0 || ((state >> 6) == 1 && state & 3 <= 1)))
        .then_some(u128::from(member))
}
fn weights(
    run: &WeightRun,
    base: i64,
    outer: &[(u64, i64)],
    f: &mut impl FnMut(i64) -> Option<()>,
) -> Option<()> {
    if let Some((&(count, step), rest)) = outer.split_first() {
        for j in 0..count {
            weights(run, base + step * j as i64, rest, f)?;
        }
    } else {
        for i in 0..run.count {
            f(base + run.step * i as i64)?;
        }
    }
    Some(())
}
/// Every boundary position carries exactly one vertex of the saved child.
pub(super) fn membership(graphs: &LocalGraphs) -> Option<u128> {
    let mut cache = BTreeMap::new();
    summarize(graphs, graphs.root, &mut cache)?;
    Some(cache.get(&graphs.root)?.members)
}

fn summarize(g: &LocalGraphs, t: TermId, cache: &mut BTreeMap<TermId, Census>) -> Option<()> {
    if cache.contains_key(&t) {
        return Some(());
    }
    let term = &g.terms[t];
    if term.edges.iter().any(|&(_, _, id)| g.is_alias_edge(t, id)) {
        return None;
    }
    let mut states = vec![0u8; term.vertices as usize];
    for i in 0..g.own_vertices[t] as usize {
        let v = &g.info[t][i];
        let nic = v.class == VClass::Endpoint
            && v.node == PortNode::Plain
            && v.pin.is_some()
            && v.physical_kind == PhysicalKind::Port;
        states[i] = OWN + if nic { NIC } else { 0 };
    }
    for &(a, b, _) in &term.edges {
        for v in [a, b] {
            let at = &mut states[v as usize];
            *at = add(*at, EDGE);
        }
    }
    for run in &term.edge_runs {
        for (base, step, outer) in [
            (run.a_base, run.a_step, run.a_outer),
            (run.b_base, run.b_step, run.b_outer),
        ] {
            for j in 0..run.outer {
                let start = base + j as i64 * outer;
                for i in 0..run.count {
                    let at = states.get_mut(usize::try_from(start + i as i64 * step).ok()?)?;
                    *at = add(*at, EDGE);
                }
            }
        }
    }
    for edge in &term.ranked_edges {
        for run in edge.weights(0, 0, 1) {
            weights(&run, run.base, &run.outer, &mut |v| {
                let at = states.get_mut(usize::try_from(v).ok()?)?;
                *at = add(*at, EDGE);
                Some(())
            })?;
        }
    }
    for &(v, kind, _, count) in &term.weights {
        if kind == KIND_ENDPOINT {
            let at = &mut states[v as usize];
            *at = add(*at, MEMBER * count.min(2) as u8);
        }
    }
    for run in term.weight_runs.iter().filter(|r| r.kind == KIND_ENDPOINT) {
        weights(run, run.base, &run.outer, &mut |v| {
            let at = states.get_mut(usize::try_from(v).ok()?)?;
            *at = add(*at, MEMBER * run.each.min(2) as u8);
            Some(())
        })?;
    }
    let mut members = 0u128;
    for place in &term.children {
        summarize(g, place.term, cache)?;
        let child = &cache[&place.term];
        members = members.checked_add(child.members.checked_mul(u128::from(place.cells))?)?;
        for run in &place.runs {
            if run.wires.len() != child.export.len() {
                return None;
            }
            for (wire, &state) in run.wires.iter().zip(&child.export) {
                if state == 0 || run.len == 0 {
                    continue;
                }
                match wire {
                    None => members = members.checked_add(close(state)? * u128::from(run.len))?,
                    Some(w) if w.step == 0 => {
                        let at = &mut states[w.base as usize];
                        *at = add(
                            *at,
                            if run.len == 1 {
                                state
                            } else {
                                add(state, state)
                            },
                        );
                    }
                    Some(w) => {
                        for j in 0..run.len {
                            let at = states
                                .get_mut(usize::try_from(w.base + w.step * j as i64).ok()?)?;
                            *at = add(*at, state);
                        }
                    }
                }
            }
        }
    }
    let mut export = Vec::new();
    if t != g.root {
        for &port in &term.ports {
            let state = std::mem::replace(&mut states[port as usize], 255);
            // Multiple boundary aliases need the general component fold.
            if state == 255 {
                return None;
            }
            export.push(state);
        }
    }
    for state in states {
        if state != 255 {
            members = members.checked_add(close(state)?)?;
        }
    }
    cache.insert(t, Census { export, members });
    Some(())
}
