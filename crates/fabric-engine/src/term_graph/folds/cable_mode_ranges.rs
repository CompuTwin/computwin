//! Configured mode ownership on disjoint runs of physical cable cells.
use super::merge_run_mode;
use crate::build::{bandwidth::LinkModes, path_classes::Classifier};
use crate::term_graph::{
    cable_modes::{hop_modes, ModePiece},
    cable_runs::{over, CableRunRef, HopRef},
    chains::{ClosedFamilies, ClosedFamily},
};
use anyhow::{ensure, Context, Result};
use fabric_model::{
    affine::{join_runs_n, AffN, FamilyN, StridedBox},
    normalized::TermKey,
};

type Mode = (String, Option<u64>);

/// The first hop owns the entire run. Its selected boxes give a disjoint
/// physical cover. Later legs may cover parts of this same run on other axes.
struct Cover {
    geometry: Vec<FamilyN>,
    modes: Vec<Mode>,
    run: (TermKey, usize),
}

impl Cover {
    fn check(&self, piece: ModePiece, path: &[AffN]) -> Result<()> {
        let chosen = (piece.mode.clone(), piece.rate_bps);
        let prior = if self.modes.len() == 1 {
            self.modes.first()
        } else {
            let geometry = project(piece, path)?;
            join_runs_n(&self.geometry, &[geometry])
                .map_err(|error| anyhow::anyhow!("{error}"))?
                .iter()
                .filter(|part| self.modes[part.a] != chosen)
                .map(|part| part.a)
                .min()
                .map(|index| &self.modes[index])
        };
        if let Some(prior) = prior {
            let mut selected = Some(prior.clone());
            merge_run_mode(&mut selected, chosen, self.run.0, self.run.1)?;
        }
        Ok(())
    }
}

fn project(piece: ModePiece, path: &[AffN]) -> Result<FamilyN> {
    let extent = StridedBox {
        origin: piece.origin,
        stride: piece.stride,
        count: piece.dim,
    };
    let columns = path
        .iter()
        .map(|column| over(column, &extent))
        .collect::<Result<Vec<_>>>()?;
    let mut dim = extent.count;
    for (axis, count) in dim.iter_mut().enumerate() {
        if columns.iter().all(|column| column.coef[axis] == 0) {
            *count = 1;
        }
    }
    Ok(FamilyN::new(dim, columns))
}

/// The cell owner can collapse an axis which does not move the cable.
/// For mode checking that axis still contains independent physical legs.
fn with_all_legs(family: &ClosedFamily, hop: &HopRef, coordinates: &mut StridedBox) -> bool {
    let path = &family.hops[hop.hop].cell_path;
    let mut extended = false;
    for (axis, &count) in family.dim.iter().enumerate() {
        if coordinates.count[axis] < count && path.iter().all(|column| column.coef[axis] == 0) {
            coordinates.origin[axis] = 0;
            coordinates.stride[axis] = 1;
            coordinates.count[axis] = count;
            extended = true;
        }
    }
    extended
}

pub(super) fn of(
    run: &CableRunRef<'_, '_>,
    families: &ClosedFamilies,
    modes: &LinkModes,
    classifier: &Classifier<'_, '_>,
    label: (TermKey, usize),
    splits: &mut usize,
) -> Result<impl Iterator<Item = (FamilyN, Mode)>> {
    let mut hops = run.hops();
    let first = hops.next().context("a run of cable cells no hop crosses")?;
    let family = families.get(first.family).family();
    let source = &family.hops[first.hop].cell_path;
    let mut coordinates = first.coordinates();
    let parts = hop_modes(
        modes,
        classifier,
        &family,
        first.hop,
        coordinates.clone(),
        splits,
    )?;
    let first_mode = parts
        .first()
        .context("a run of cable cells no hop crosses")?;
    let uniform = parts
        .iter()
        .all(|part| part.mode == first_mode.mode && part.rate_bps == first_mode.rate_bps);
    let mut cover = Cover {
        geometry: Vec::new(),
        modes: Vec::new(),
        run: label,
    };
    if uniform {
        cover
            .geometry
            .push(FamilyN::new(run.dim().to_vec(), run.path().into_owned()));
        cover
            .modes
            .push((first_mode.mode.clone(), first_mode.rate_bps));
    } else {
        for part in parts {
            cover.modes.push((part.mode.clone(), part.rate_bps));
            cover.geometry.push(project(part, source)?);
        }
        let count = |dim: &[u64]| dim.iter().map(|&n| u128::from(n)).product::<u128>();
        ensure!(
            cover
                .geometry
                .iter()
                .map(|geometry| count(&geometry.dim))
                .sum::<u128>()
                == count(run.dim()),
            "the mode boxes do not cover the cable run"
        );
    }
    if with_all_legs(&family, first, &mut coordinates) {
        for piece in hop_modes(modes, classifier, &family, first.hop, coordinates, splits)? {
            cover.check(piece, source)?;
        }
    }
    for hop in hops {
        let family = families.get(hop.family).family();
        let mut coordinates = hop.coordinates();
        with_all_legs(&family, hop, &mut coordinates);
        for piece in hop_modes(modes, classifier, &family, hop.hop, coordinates, splits)? {
            cover.check(piece, &family.hops[hop.hop].cell_path)?;
        }
    }
    Ok(cover.geometry.into_iter().zip(cover.modes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_leg_modes_conflict_only_on_the_same_cable_cells() {
        let path = [
            AffN {
                base: 8,
                coef: vec![-1, 0],
            },
            AffN {
                base: 4,
                coef: vec![0, 2],
            },
        ];
        let slow = ("slow".to_owned(), Some(100));
        let fast = ("fast".to_owned(), Some(200));
        let piece = |mode: &Mode, x| ModePiece {
            origin: vec![x, 0],
            stride: vec![1, 1],
            dim: vec![2, 3],
            mode: mode.0.clone(),
            rate_bps: mode.1,
        };
        let cover = Cover {
            geometry: vec![
                project(piece(&slow, 0), &path).unwrap(),
                project(piece(&fast, 2), &path).unwrap(),
            ],
            modes: vec![slow.clone(), fast.clone()],
            run: (TermKey(3), 7),
        };
        // This leg is traversed on different axes, with additional lanes
        // which stay on the same physical cells.
        let reversed_leg = [
            AffN {
                base: 7,
                coef: vec![0, 1, 0],
            },
            AffN {
                base: 8,
                coef: vec![-2, 0, 0],
            },
        ];
        let later = |mode: Mode| ModePiece {
            origin: vec![0, 0, 0],
            stride: vec![1, 1, 1],
            dim: vec![3, 2, 4],
            mode: mode.0,
            rate_bps: mode.1,
        };
        cover.check(later(slow), &reversed_leg).unwrap();
        let error = cover.check(later(fast), &reversed_leg).unwrap_err();
        assert_eq!(
            error.to_string(),
            "the cables of term 3 run 7 are given the modes (\"slow\", Some(100)) and (\"fast\", Some(200)) by their legs"
        );
    }
}
