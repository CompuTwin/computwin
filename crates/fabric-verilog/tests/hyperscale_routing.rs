//! The authored spine-hall covering must fit the frontend budget and implement the closed form of
//! the 2GW design (RT-ARCH-814 step 4b.3i, replacing the fan-out routing of stage 4b.3c whose
//! subject, the breakout frames and chassis spines, is gone): in `hs_spine_hall` face `f` of the
//! spine `(P * CH + c) * M + k` is the trunk of class `c` of plane `P` of row pair `w`, where
//!
//! * a plane that fits one spine (`PAIRS <= 2 CELL`) has `M = 1`, `k = 0` and `f = w`;
//! * otherwise with `C = PAIRS / CELL` cells (even) and `M = C / 2`, `rnd = c mod (C - 1)`: spine 0
//!   joins cells `rnd` and `C - 1`, spine `k` (1 to `C / 2 - 1`) cells `(rnd - k) mod (C - 1)` and
//!   `(rnd + k) mod (C - 1)`, and the pair at offset `e` of the cell in slot `s` is on face
//!   `CELL s + e`.
//!
//! The expectation is enumerated here independently of the design text (every pair of cells is
//! matched exactly once per round, every face of every spine is used once), and the racks of
//! `SPR = 48 / (2 + ceil(F / 24))` spines take contiguous slices.
use fabric_verilog::{
    elaborate::{Bit, Elaborator},
    project::Project,
};
use std::{collections::BTreeMap, fs, path::PathBuf};

fn fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/hyperscale-2gw")
}

/// The circle method: the pair of cells `(slot 0, slot 1)` of match `k` of round `rnd` over `cells`
/// cells, enumerated by rotation of a table rather than by the design's modular formula.
fn matches(cells: usize, rnd: usize) -> Vec<(usize, usize)> {
    // Cells 0..cells-1 on a circle of cells-1 positions plus the fixed cell; rotate by `rnd`.
    let mm = cells - 1;
    let mut found = vec![(rnd, cells - 1)];
    for k in 1..cells / 2 {
        found.push(((rnd + mm - k) % mm, (rnd + k) % mm));
    }
    found
}

#[test]
fn authored_spine_hall_covering_matches_independent_enumeration_within_budget() {
    // (CH, PAIRS, CELL, expected frame size): the full hall of the datacenter in each admitted
    // class count (23 and 22 classes, 768 row pairs, 12 cells of 64), a plane that fits one spine
    // at full cell, and reduced cells of 2 and 4 row pairs with 4, 6 and 8 cells, and a plane
    // that fits with an odd number of faces.
    for (ch, pairs, cell) in [
        (23, 768, 64),
        (22, 768, 64),
        (3, 8, 2),
        (2, 12, 2),
        (2, 16, 4),
        (3, 24, 4),
        (2, 4, 64),
        (2, 5, 64),
        (1, 128, 64),
    ] {
        let dir = tempfile::tempdir().unwrap();
        for name in ["design.v", "components.v"] {
            fs::copy(fixture().join(name), dir.path().join(name)).unwrap();
        }
        fs::write(
            dir.path().join("design.json"),
            format!(
                r#"{{"format":"computwin.design.v1","top":"hs_spine_hall","sources":["design.v","components.v"],
                "parameters":{{"CH":{ch},"PAIRS":{pairs},"CELL":{cell}}}}}"#
            ),
        )
        .unwrap();
        let project = Project::load(dir.path().join("design.v")).unwrap();
        let elaborated = Elaborator::default()
            .elaborate(&project, &BTreeMap::new())
            .unwrap_or_else(|e| panic!("spine hall ({ch},{pairs},{cell}): {e:#}"));
        let module = &elaborated.modules["hs_spine_hall"];
        let trunk = &module.ports["trunk"].bits;
        assert_eq!(trunk.len(), 32 * ch * pairs * 4, "({ch},{pairs},{cell})");
        assert!(trunk.iter().all(|bit| matches!(bit, Bit::Wire(_))));

        let multi = pairs > 2 * cell;
        let (m, faces) = if multi {
            (pairs / cell / 2, 2 * cell)
        } else {
            (1, pairs)
        };
        let frame = [2usize, 4, 8, 16, 32, 64, 128]
            .into_iter()
            .find(|f| *f >= faces)
            .unwrap();
        let spr = 48 / (2 + frame.div_ceil(24));
        let spines = 32 * ch * m;
        let racks = spines.div_ceil(spr);
        let rack_cells: BTreeMap<usize, _> = module
            .cells
            .iter()
            .filter(|(_, cell)| {
                cell.module_type
                    .trim_start_matches('\\')
                    .contains("hs_spine_rack")
            })
            .map(|(name, cell)| {
                let x: usize = name
                    .split('[')
                    .nth(1)
                    .and_then(|rest| rest.split(']').next())
                    .and_then(|n| n.parse().ok())
                    .unwrap_or_else(|| panic!("no rack index in {name}"));
                (x, cell)
            })
            .collect();
        assert_eq!(rack_cells.len(), racks, "({ch},{pairs},{cell})");

        // Enumerate the expected spine of every (plane, class, cell) and every face once.
        let mut used = vec![false; spines * faces];
        let mut met: BTreeMap<(usize, usize, usize), usize> = BTreeMap::new();
        for p in 0..32 {
            for c in 0..ch {
                for k in 0..m {
                    let sigma = (p * ch + c) * m + k;
                    let spine_cells: Vec<Vec<usize>> = if multi {
                        let (s0, s1) = matches(pairs / cell, c % (pairs / cell - 1))[k];
                        *met.entry((c, s0.min(s1), s0.max(s1))).or_default() += 1;
                        vec![
                            (0..cell).map(|e| s0 * cell + e).collect(),
                            (0..cell).map(|e| s1 * cell + e).collect(),
                        ]
                    } else {
                        vec![(0..pairs).collect()]
                    };
                    let rack = rack_cells[&(sigma / spr)];
                    let inside = &rack.connections["trunk"];
                    for (slot, pairs_here) in spine_cells.iter().enumerate() {
                        for (e, w) in pairs_here.iter().enumerate() {
                            let face = slot * cell.min(faces) + e;
                            assert!(!used[sigma * faces + face]);
                            used[sigma * faces + face] = true;
                            for lane in 0..4 {
                                let at = (sigma % spr) * faces * 4 + face * 4 + lane;
                                assert_eq!(
                                    inside.get(at).unwrap(),
                                    trunk.get(((p * ch + c) * pairs + w) * 4 + lane).unwrap(),
                                    "plane {p} class {c} spine {k} face {face} ({ch},{pairs},{cell})"
                                );
                            }
                        }
                    }
                }
            }
        }
        assert!(
            used.iter().all(|u| *u),
            "every face of every spine is used once"
        );
        if multi {
            // Every pair of cells meets exactly once in each round: per class `c` and cell pair,
            // the planes' spines number 32 per matching round.
            let cells = pairs / cell;
            for (&(c, a, b), n) in &met {
                assert_eq!(*n, 32, "class {c} cells {a},{b}");
                assert!(a < b && b < cells);
            }
            for c in 0..cells - 1 {
                // The classes of round `c`: each unordered pair of cells exactly once.
                let mut seen = std::collections::BTreeSet::new();
                for (x, y) in matches(cells, c) {
                    assert!(seen.insert((x.min(y), x.max(y))));
                }
                assert_eq!(seen.len(), cells / 2);
            }
            let mut all = std::collections::BTreeSet::new();
            for c in 0..cells - 1 {
                for (x, y) in matches(cells, c) {
                    assert!(
                        all.insert((x.min(y), x.max(y))),
                        "a pair of cells meets twice"
                    );
                }
            }
            assert_eq!(all.len(), cells * (cells - 1) / 2);
        }
    }
}
