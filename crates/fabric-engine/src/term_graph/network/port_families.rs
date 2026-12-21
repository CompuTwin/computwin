//! Prove that every addressed cable end is a usable network port when a
//! bounding box includes unrelated cells, or the end changes class in a run.
use super::{network_class, Ports, RunEnd, TermRows};
use crate::term_graph::cable_modes::{constant_segs, split_constant_column};
use fabric_model::affine::{normalise_segs, split_by_table_n, AffN, FamilyN, Seg};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct PortFamilies {
    children: BTreeMap<i64, Vec<Seg>>,
    pins: BTreeMap<i64, Vec<Seg>>,
}

impl PortFamilies {
    pub(super) fn admits_run(
        &mut self,
        ports: &Ports<'_>,
        term: i64,
        end: &RunEnd,
        count: i64,
        outer: i64,
    ) -> bool {
        let (Ok(n), Ok(m)) = (count.try_into(), outer.try_into()) else {
            return false;
        };
        let mut columns = Vec::with_capacity(end.path.len() + 1);
        for (i, &base) in end.path.iter().enumerate() {
            columns.push(AffN {
                base,
                coef: vec![
                    end.pstep.get(i).copied().unwrap_or(0),
                    end.pouter.get(i).copied().unwrap_or(0),
                ],
            });
        }
        columns.push(AffN {
            base: end.pin,
            coef: vec![end.vstep, end.vouter],
        });
        self.admits(ports, term, &columns, &[n, m])
    }

    pub(super) fn admits(
        &mut self,
        ports: &Ports<'_>,
        term: i64,
        columns: &[AffN],
        dim: &[u64],
    ) -> bool {
        if columns.is_empty() || dim.contains(&0) {
            return false;
        }
        self.admits_at(ports, term, 0, FamilyN::new(dim.to_vec(), columns.to_vec()))
    }

    fn admits_at(&mut self, ports: &Ports<'_>, term: i64, depth: usize, family: FamilyN) -> bool {
        let Some(row) = ports.rows.get(&term) else {
            return false;
        };
        if depth + 1 == family.cols.len() {
            let pins = self.pins.entry(term).or_insert_with(|| network_pins(row));
            return split_by_table_n(&family, depth, pins)
                .is_ok_and(|(pieces, holes)| !pieces.is_empty() && holes.is_empty());
        }
        // An affine image can contain several distinct child identifiers.
        // Rebase the remaining path and pin columns for each actual child.
        let children = self
            .children
            .entry(term)
            .or_insert_with(|| constant_segs(&row.cells));
        split_constant_column(&family, depth, children).is_ok_and(|pieces| {
            !pieces.is_empty()
                && pieces
                    .into_iter()
                    .all(|piece| self.admits_at(ports, piece.cols[depth].base, depth + 1, piece))
        })
    }
}

fn network_pins(row: &TermRows) -> Vec<Seg> {
    let mut usable = BTreeMap::new();
    for vertex in &row.vertices {
        if let Some(pin) = vertex.pin {
            usable
                .entry(pin)
                .and_modify(|valid| *valid = false)
                .or_insert_with(|| network_class(vertex).is_some());
        }
    }
    let pins = usable
        .into_iter()
        .filter(|(_, valid)| *valid)
        .map(|(pin, _)| Seg {
            lo: i64::from(pin),
            n: 1,
            base: 0,
            step: 0,
        })
        .collect();
    normalise_segs(pins).expect("distinct u32 pins have disjoint single-slot segments")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_graph::local_graph::{VClass, VertexRow};

    #[test]
    fn one_run_cannot_borrow_its_first_childs_pin_for_a_different_child() {
        let parent = TermRows {
            cells: vec![3, 8],
            ..Default::default()
        };
        let left = TermRows {
            vertices: vec![VertexRow {
                pin: Some(3),
                class: VClass::Switching,
                ..Default::default()
            }],
            ..Default::default()
        };
        let right = TermRows {
            vertices: vec![VertexRow {
                pin: Some(7),
                class: VClass::Endpoint,
                ..Default::default()
            }],
            ..Default::default()
        };
        let ports = Ports {
            forwarding_faces: BTreeMap::new(),
            rows: BTreeMap::from([(0, &parent), (3, &left), (8, &right)]),
        };
        let mut end = RunEnd {
            path: vec![0],
            pstep: vec![1],
            pin: 3,
            ..Default::default()
        };
        let mut exact = PortFamilies::default();
        assert!(!exact.admits_run(&ports, 0, &end, 2, 1));
        end.vstep = 4;
        assert!(exact.admits_run(&ports, 0, &end, 2, 1));
    }

    #[test]
    fn ranked_mixed_ends_require_a_network_pin_at_each_actual_address() {
        // Three axes select two groups of four cells separated by a gap.
        // Even slots carry NIC pin 0 and odd slots carry switch pin 1.
        let mut root = TermRows {
            cells: vec![1, 2, 1, 2, 3, 1, 2, 1, 2],
            ..Default::default()
        };
        let mut leaves = BTreeMap::new();
        for (id, class, pin) in [(1, VClass::Endpoint, 0), (2, VClass::Switching, 1)] {
            leaves.insert(
                id,
                TermRows {
                    id,
                    vertices: vec![VertexRow {
                        class,
                        pin: Some(pin),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            );
        }
        leaves.insert(
            3,
            TermRows {
                id: 3,
                ..Default::default()
            },
        );
        let admitted = |root: &TermRows| {
            let mut rows: BTreeMap<_, _> = leaves.iter().map(|(&k, v)| (k, v)).collect();
            rows.insert(0, root);
            PortFamilies::default().admits(
                &Ports {
                    forwarding_faces: BTreeMap::new(),
                    rows,
                },
                0,
                &[
                    AffN {
                        base: 0,
                        coef: vec![1, 2, 5],
                    },
                    AffN {
                        base: 0,
                        coef: vec![1, 0, 0],
                    },
                ],
                &[2, 2, 2],
            )
        };
        assert!(admitted(&root));
        root.cells[7] = 2;
        assert!(!admitted(&root));
        root.cells[7] = 3;
        assert!(!admitted(&root));
    }
}
