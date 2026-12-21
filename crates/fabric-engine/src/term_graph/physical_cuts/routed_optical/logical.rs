//! A sufficient isolation proof over the retained logical incidences.

use super::forwarding_components;
use crate::term_graph::{
    connectivity::KIND_SWITCH,
    local_graph::{InternalEnd, RunEnd, TermRows},
    network::is_compute_nic,
};
use fabric_model::affine::Aff;
use std::collections::{BTreeMap, BTreeSet};

/// The caller has proved that the declared endpoint weights cover exactly the
/// ordinary NICs. With the optical routes absent, each local component may
/// have at most one significant vertex. Cross-scope and logical edges joining
/// only unmarked components cannot combine significant vertices.
pub(super) fn isolated(rows: &[TermRows]) -> Option<()> {
    let mut terms = BTreeMap::new();
    for row in rows {
        if !row.vertex_aliases.is_empty() || row.domains.iter().any(|d| d.kind == KIND_SWITCH) {
            return None;
        }
        let mut components = forwarding_components(row).ok()?;
        let mut marked = BTreeSet::new();
        let mut pins = BTreeMap::new();
        for (index, vertex) in row.vertices.iter().enumerate() {
            if vertex.idx as usize != index {
                return None;
            }
            if vertex.switching && !marked.insert(components.find(index)) {
                return None;
            }
            if is_compute_nic(vertex.class, vertex.node, vertex.pin)
                && !marked.insert(components.find(index))
            {
                return None;
            }
            if let Some(pin) = vertex.pin {
                if pins.insert(pin, index).is_some() {
                    return None;
                }
            }
        }
        let unmarked = (0..row.vertices.len())
            .map(|index| !marked.contains(&components.find(index)))
            .collect();
        if terms
            .insert(
                row.id,
                Roles {
                    row,
                    pins,
                    unmarked,
                },
            )
            .is_some()
        {
            return None;
        }
    }
    for row in rows {
        let internal = |end: &InternalEnd| -> Option<()> {
            let (roles, index) = match end {
                InternalEnd::Vertex(index) => (terms.get(&row.id)?, *index as usize),
                InternalEnd::Terminal(end) => {
                    let mut roles = terms.get(&row.id)?;
                    for &cell in &end.path {
                        roles = terms.get(roles.row.cells.get(cell as usize)?)?;
                    }
                    (roles, *roles.pins.get(&end.pin)?)
                }
            };
            (*roles.unmarked.get(index)?).then_some(())
        };
        for edge in &row.internal_edges {
            internal(&edge.a)?;
            internal(&edge.b)?;
        }
        for edge in &row.scoped_forwarding {
            let n = u64::try_from(edge.n).ok()?;
            let outer = u64::try_from(edge.outer).ok()?;
            let scoped = |end: &RunEnd| {
                let mut at = row.id;
                for (axis, &base) in end.path.iter().enumerate() {
                    let column = Aff {
                        base,
                        step: end.pstep.get(axis).copied().unwrap_or(0),
                        outer: end.pouter.get(axis).copied().unwrap_or(0),
                    };
                    let (first, last) = column.bounds(n, outer).ok()??;
                    let first = usize::try_from(first).ok()?;
                    let last = usize::try_from(last).ok()?;
                    // The whole envelope must have one term type. This may
                    // decline a sparse mixed interval, but never substitutes
                    // one sibling's forwarding component for another's.
                    let children = terms.get(&at)?.row.cells.get(first..=last)?;
                    at = *children.first()?;
                    if children.iter().any(|&child| child != at) {
                        return None;
                    }
                }
                let roles = terms.get(&at)?;
                roles.unmarked_run(
                    Aff {
                        base: end.pin,
                        step: end.vstep,
                        outer: end.vouter,
                    },
                    n,
                    outer,
                )
            };
            scoped(&edge.a)?;
            scoped(&edge.b)?;
        }
    }
    Some(())
}

struct Roles<'a> {
    row: &'a TermRows,
    pins: BTreeMap<u32, usize>,
    unmarked: Vec<bool>,
}

impl Roles<'_> {
    fn unmarked_run(&self, vertices: Aff, n: u64, outer: u64) -> Option<()> {
        let (first, last) = vertices.bounds(n, outer).ok()??;
        let first = usize::try_from(first).ok()?;
        let last = usize::try_from(last).ok()?;
        for (offset, unmarked) in self.unmarked.get(first..=last)?.iter().enumerate() {
            if !unmarked
                && vertices
                    .contains_key(n, outer, (first + offset) as i64)
                    .ok()?
            {
                return None;
            }
        }
        Some(())
    }
}
