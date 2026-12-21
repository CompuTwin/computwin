//! Share one closed-chain row across siblings using the same relative endpoint.
use super::Val;
#[cfg(all(test, feature = "verilog"))]
use crate::term_graph::chain_rows::ChainRowBuilder;
use crate::term_graph::chain_rows::ChainRowRef;
use fabric_model::normalized::{Cell, TermKey};
use std::cmp::Ordering;

const A_PIN: usize = 4;
const B_PATH: usize = 5;
const INNER: usize = 7;
const OUTER: usize = 8;
const A_PIN_OUTER: usize = 16;
const B_PATH_STEP: usize = 17;
const B_PATH_OUTER: usize = 19;

struct Candidate<'a> {
    row: ChainRowRef<'a>,
    index: usize,
    sibling: i64,
    child: TermKey,
    relative: &'a str,
    pin: i64,
}

impl<'a> Candidate<'a> {
    fn new(row: ChainRowRef<'a>, index: usize, children: &[Cell<TermKey>]) -> Option<Self> {
        let (Val::Int(pin), Val::Text(path), Val::Int(n)) =
            (row.field(A_PIN), row.field(B_PATH), row.field(INNER))
        else {
            return None;
        };
        // Local terminal vertices have a fixed pin in a saved chain run.
        if *n <= 0 || *row.field(OUTER) != Val::Int(1) || *row.field(3) == Val::text("") {
            return None;
        }
        // The previous row has no live outer coordinate. Leave unusual
        // encodings with hidden strides unchanged.
        if [10, 12, A_PIN_OUTER, 20].iter().any(|&i| *row.field(i) != Val::Int(0))
            || [15, B_PATH_OUTER].iter().any(|&i| {
                !matches!(row.field(i), Val::Text(path) if path.is_empty() || path.split('/').all(|part| part == "0"))
            })
        {
            return None;
        }
        let (slot, relative) = path.split_once('/').unwrap_or((path, ""));
        let slot = slot.parse::<u32>().ok()?;
        let child = children.get(slot as usize)?.child;
        let Val::Text(step) = row.field(B_PATH_STEP) else {
            return None;
        };
        // The inner axis may move within the child, but it stays in that child.
        if step.split('/').next() != Some("0") {
            return None;
        }
        Some(Self {
            row,
            index,
            sibling: i64::from(slot),
            child,
            relative,
            pin: *pin,
        })
    }

    fn compare_shape(&self, other: &Self) -> Ordering {
        self.row
            .columns(0..A_PIN)
            .cmp(other.row.columns(0..A_PIN))
            .then_with(|| self.child.cmp(&other.child))
            .then_with(|| self.relative.cmp(other.relative))
            .then_with(|| {
                self.row
                    .fields()
                    .skip(B_PATH + 1)
                    .cmp(other.row.fields().skip(B_PATH + 1))
            })
    }
}

/// Two rank-one rows with the same child term, relative path, and all
/// retained columns differ only in the sibling and the corresponding pin.
/// Put those differences on the empty outer axis. The two slices still
/// enumerate exactly their original unit, lane, and endpoint addresses.
pub(super) fn pack(rows: &mut Vec<Vec<Val>>, children: &[Cell<TermKey>]) {
    let packed = plan(rows.iter().map(|row| ChainRowRef::Values(row)), children);
    if packed.is_empty() {
        return;
    }

    let mut removed = vec![false; rows.len()];
    for (first, last, pin_step, path_step) in packed {
        let row = &mut rows[first];
        row[OUTER] = Val::Int(2);
        row[A_PIN_OUTER] = Val::Int(pin_step);
        row[B_PATH_OUTER] = path_step;
        removed[last] = true;
    }
    let mut index = 0;
    rows.retain(|_| {
        let keep = !removed[index];
        index += 1;
        keep
    });
}

#[cfg(all(test, feature = "verilog"))]
pub(super) fn pack_compact(rows: &mut ChainRowBuilder, start: usize, children: &[Cell<TermKey>]) {
    let packed = plan(rows.views_from(start), children);
    if packed.is_empty() {
        return;
    }
    let mut removed = vec![false; rows.len() - start];
    for (first, last, pin_step, path_step) in packed {
        rows.change_shape(
            start + first,
            [
                (OUTER, Val::Int(2)),
                (A_PIN_OUTER, Val::Int(pin_step)),
                (B_PATH_OUTER, path_step),
            ],
        );
        removed[last] = true;
    }
    rows.remove_from(start, &removed);
}

fn plan<'a>(
    rows: impl Iterator<Item = ChainRowRef<'a>>,
    children: &[Cell<TermKey>],
) -> Vec<(usize, usize, i64, Val)> {
    let mut candidates: Vec<_> = rows
        .enumerate()
        .filter_map(|(index, row)| Candidate::new(row, index, children))
        .collect();
    candidates.sort_unstable_by(|a, b| {
        a.compare_shape(b)
            .then_with(|| a.sibling.cmp(&b.sibling))
            .then_with(|| a.index.cmp(&b.index))
    });

    let mut packed = Vec::new();
    for family in candidates.chunk_by(|a, b| a.compare_shape(b).is_eq()) {
        let [left, right] = family else { continue };
        // Consecutive children give a dense first-cell span to the saved
        // graph adapter, without allocating slots for unrelated children.
        if right.sibling - left.sibling != 1 || left.pin == right.pin {
            continue;
        }
        let (first, last) = if left.index < right.index {
            (left, right)
        } else {
            (right, left)
        };
        let Some(pin_step) = last.pin.checked_sub(first.pin) else {
            continue;
        };
        let sibling_step = last.sibling - first.sibling;
        let step = std::iter::once(sibling_step)
            .chain(
                first
                    .relative
                    .split('/')
                    .filter(|part| !part.is_empty())
                    .map(|_| 0),
            )
            .collect::<Vec<_>>();
        packed.push((first.index, last.index, pin_step, super::path_text(&step)));
    }
    packed
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_graph::{
        local_graph::{ChainRun, LocalGraphs, RunEnd, TermRows, VertexRow},
        runs::unpack_chain_row,
    };

    fn cell(idx: u32, ty: u32) -> Cell<TermKey> {
        Cell {
            name: format!("device[{idx}]"),
            child: TermKey(ty),
            specification: None,
            original_module: String::new(),
            source: String::new(),
        }
    }

    fn stored_graph(rows: &[Vec<Val>], children: &[Cell<TermKey>]) -> LocalGraphs {
        let chain = |row: &[Val]| {
            let int = |i: usize| match row[i] {
                Val::Int(n) => n,
                _ => panic!("expected chain integer"),
            };
            let path = |i: usize| match &row[i] {
                Val::Text(text) => text
                    .split('/')
                    .filter(|part| !part.is_empty())
                    .map(|part| part.parse::<i64>().unwrap())
                    .collect(),
                _ => panic!("expected chain path"),
            };
            let end = |base, pin, step, vstep, outer, vouter| RunEnd {
                path: path(base),
                pin: int(pin),
                pstep: path(step),
                vstep: int(vstep),
                pouter: path(outer),
                vouter: int(vouter),
            };
            ChainRun {
                n: int(INNER),
                outer: int(OUTER),
                link: int(1),
                l_step: int(9),
                l_outer: int(10),
                lane: int(2),
                ln_step: int(11),
                ln_outer: int(12),
                a: end(3, A_PIN, 13, 14, 15, A_PIN_OUTER),
                b: end(B_PATH, 6, B_PATH_STEP, 18, B_PATH_OUTER, 20),
            }
        };
        let terminals = || {
            (0..16)
                .map(|pin| VertexRow {
                    idx: pin,
                    pin: Some(pin),
                    ..VertexRow::default()
                })
                .collect()
        };
        LocalGraphs::from_rows(
            &[
                TermRows {
                    id: 0,
                    vertices: terminals(),
                    cells: children
                        .iter()
                        .map(|cell| i64::from(cell.child.0))
                        .collect(),
                    chain_runs: rows.iter().map(|row| chain(row)).collect(),
                    ..TermRows::default()
                },
                TermRows {
                    id: 1,
                    vertices: terminals(),
                    ..TermRows::default()
                },
                TermRows {
                    id: 2,
                    cells: vec![1],
                    ..TermRows::default()
                },
                TermRows {
                    id: 3,
                    cells: vec![1],
                    ..TermRows::default()
                },
            ],
            0,
        )
        .unwrap()
    }

    #[test]
    fn sibling_closures_share_one_row_and_keep_the_original_lane_keys() {
        let make = |sibling, pin, target| -> Vec<Val> {
            super::super::closed_row(
                TermKey(0),
                [4, 1],
                [(target, 3, 0), (1, 0, 0)],
                [1, 2],
                |at| {
                    [
                        (0, 0, 0),
                        (pin, 2, 0),
                        (sibling, 0, 0),
                        (0, 0, 0),
                        (7, 1, 0),
                    ][at]
                },
            )
            .into()
        };
        let children = [cell(0, 1), cell(1, 3), cell(2, 2), cell(3, 2)];
        let separate = vec![
            make(3, 6, 10),
            make(1, 8, 10),
            make(2, 7, 10),
            make(2, 9, 11),
        ];
        let expand = |rows: &[Vec<Val>]| {
            let mut expanded: Vec<_> = rows.iter().flat_map(|row| unpack_chain_row(row)).collect();
            expanded.sort_unstable();
            expanded
        };
        let mut packed = separate.clone();
        pack(&mut packed, &children);
        assert_eq!(packed.len(), 3);
        assert_eq!(packed[0][OUTER], Val::Int(2));
        assert_eq!(packed[0][B_PATH_OUTER], Val::text("-1/0"));
        assert_eq!(expand(&packed), expand(&separate));
        assert_eq!(
            packed[1], separate[1],
            "a distinct child type must stay separate"
        );
        assert_eq!(
            packed[2], separate[3],
            "a different unit key must stay separate"
        );

        let before = stored_graph(&separate, &children);
        let after = stored_graph(&packed, &children);
        for unit in 0..=21 {
            assert_eq!(
                after.edges_of_unit(after.root, unit).len(),
                before.edges_of_unit(before.root, unit).len(),
                "unit {unit} membership changed"
            );
        }
    }

    #[test]
    fn a_chain_from_an_own_terminal_keeps_its_fixed_pin() {
        let make = |pin, sibling| -> Vec<Val> {
            super::super::closed_row(TermKey(0), [1, 1], [(10, 0, 0), (1, 0, 0)], [0, 1], |at| {
                [(pin, 0, 0), (sibling, 0, 0), (7, 0, 0)][at]
            })
            .into()
        };
        let children = [cell(0, 1), cell(1, 1)];
        let separate = vec![make(0, 0), make(1, 1)];
        let mut packed = separate.clone();
        pack(&mut packed, &children);
        assert_eq!(packed, separate);
        let graph = stored_graph(&packed, &children);
        assert_eq!(graph.edges_of_unit(graph.root, 10).len(), 2);
    }
}
