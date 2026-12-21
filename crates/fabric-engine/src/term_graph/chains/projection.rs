//! Affine complements for partial panel joins. A join's projection is a set of positions in its
//! original family. The retained positions are disjoint affine boxes, so later joins can use them
//! directly, even when the consumed positions used fewer parameters than the original family.
use super::{af, comp, konst, narrow, reparam};
use anyhow::{bail, ensure, Result};
use fabric_model::affine::{join_runs_n, subtract_strided, AffN, FamilyN, StridedBox};

/// One independent factor of an affine image, in the axes of the image's bounding lattice.
struct Factor {
    axes: Vec<usize>,
    included: FamilyN,
    gaps: Vec<FamilyN>,
}

/// Subtract several join parts in original coordinates. Match each cut against the current free
/// pieces, so coincident or intersecting projections are only removed once.
pub(super) fn remainder(dim: &[u64], cuts: &[FamilyN]) -> Result<Vec<FamilyN>> {
    let Some((first, remaining)) = cuts.split_first() else {
        return Ok(vec![identity(dim)]);
    };
    let mut free = complement(dim, first)?;
    for cut in remaining {
        let mut next = Vec::new();
        while let Some(piece) = free.pop() {
            let joined = af(join_runs_n(
                std::slice::from_ref(&piece),
                std::slice::from_ref(cut),
            ))?;
            let Some(first) = joined.first() else {
                next.push(piece);
                continue;
            };
            let (dim, columns) = reparam(&first.m)?;
            let part = FamilyN::new(dim, columns[..piece.dim.len()].to_vec());
            for rest in complement(&piece.dim, &part)? {
                let axes = piece
                    .cols
                    .iter()
                    .map(|column| comp(column, &rest.cols))
                    .collect::<Result<_>>()?;
                let rest = FamilyN::new(rest.dim, axes);
                if joined.len() == 1 {
                    next.push(rest);
                } else {
                    free.push(rest);
                }
            }
        }
        free = next;
    }
    Ok(free)
}

fn identity(dim: &[u64]) -> FamilyN {
    let axes = (0..dim.len())
        .map(|axis| {
            let mut c = konst(0, dim.len());
            c.coef[axis] = 1;
            c
        })
        .collect();
    FamilyN::new(dim.to_vec(), axes)
}

fn complement(dim: &[u64], part: &FamilyN) -> Result<Vec<FamilyN>> {
    let mut by_parameter = vec![Vec::new(); part.dim.len()];
    let mut by_axis = Vec::with_capacity(dim.len());
    let mut lattice = StridedBox {
        origin: Vec::new(),
        stride: Vec::new(),
        count: Vec::new(),
    };
    for (axis, column) in part.cols.iter().enumerate() {
        let mut live = Vec::new();
        for (parameter, (&step, &extent)) in column.coef.iter().zip(&part.dim).enumerate() {
            if extent > 1 && step != 0 {
                live.push(parameter);
                by_parameter[parameter].push(axis);
            }
        }
        let lo = live.iter().try_fold(column.base as i128, |lo, &p| {
            lo.checked_add((column.coef[p] as i128 * (part.dim[p] - 1) as i128).min(0))
                .ok_or_else(|| anyhow::anyhow!("affine overflow"))
        })?;
        let origin = u64::try_from(lo)?;
        let stride = live
            .iter()
            .fold(0, |d, &p| gcd(d, column.coef[p].unsigned_abs()))
            .max(1);
        let count = live.iter().try_fold(1u64, |count, &p| {
            let step = column.coef[p].unsigned_abs() / stride;
            step.checked_mul(part.dim[p] - 1)
                .and_then(|span| count.checked_add(span))
                .ok_or_else(|| anyhow::anyhow!("affine overflow"))
        })?;
        ensure!(
            u128::from(origin) + u128::from(stride) * u128::from(count - 1) < u128::from(dim[axis]),
            "panel join projection is outside its family"
        );
        lattice.origin.push(origin);
        lattice.stride.push(stride);
        lattice.count.push(count);
        by_axis.push(live);
    }

    let mut factors = Vec::new();
    let mut known = vec![false; dim.len()];
    for (axis, parameters) in by_axis.iter().enumerate() {
        if known[axis] {
            continue;
        }
        let factor = match parameters.as_slice() {
            [] => Factor {
                axes: vec![axis],
                included: identity(&[1]),
                gaps: Vec::new(),
            },
            [parameter] => {
                let axes = &by_parameter[*parameter];
                ensure!(
                    axes.iter().all(|&a| by_axis[a].len() == 1),
                    "a panel join projection couples a shared axis to a radix"
                );
                let signs: Vec<_> = axes
                    .iter()
                    .map(|&a| part.cols[a].coef[*parameter].signum())
                    .collect();
                shared_parameter(axes, &signs, part.dim[*parameter])?
            }
            _ => {
                ensure!(
                    parameters.iter().all(|p| by_parameter[*p].len() == 1),
                    "a panel join projection couples several radices"
                );
                let coefficients = &part.cols[axis].coef;
                let digits = parameters
                    .iter()
                    .map(|&p| {
                        (
                            coefficients[p].unsigned_abs() / lattice.stride[axis],
                            part.dim[p],
                        )
                    })
                    .collect();
                radix(axis, digits)?
            }
        };
        for &axis in &factor.axes {
            known[axis] = true;
        }
        factors.push(factor);
    }
    let mut result = Vec::new();
    for outer in af(subtract_strided(dim, &lattice))? {
        result.push(lift_lattice(&outer, identity(&outer.count))?);
    }
    // Split at the first independent factor that is outside the consumed image.
    for (i, factor) in factors.iter().enumerate() {
        for hole in &factor.gaps {
            let mut all_dim = Vec::new();
            let mut axes = vec![konst(0, 0); dim.len()];
            for (j, other) in factors.iter().enumerate() {
                let whole;
                let subspace = if j < i {
                    &other.included
                } else if j == i {
                    hole
                } else {
                    whole = identity(
                        &other
                            .axes
                            .iter()
                            .map(|a| lattice.count[*a])
                            .collect::<Vec<_>>(),
                    );
                    &whole
                };
                for (&axis, col) in other.axes.iter().zip(&subspace.cols) {
                    let mut coef = vec![0; all_dim.len()];
                    coef.extend(&col.coef);
                    axes[axis] = AffN {
                        base: col.base,
                        coef,
                    };
                }
                all_dim.extend(&subspace.dim);
            }
            for axis in &mut axes {
                axis.coef.resize(all_dim.len(), 0);
            }
            result.push(lift_lattice(&lattice, FamilyN::new(all_dim, axes))?);
        }
    }
    Ok(result)
}

pub(super) fn gcd(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn lift_lattice(lattice: &StridedBox, mut piece: FamilyN) -> Result<FamilyN> {
    for (i, col) in piece.cols.iter_mut().enumerate() {
        let step = lattice.stride[i] as i128;
        col.base = narrow(lattice.origin[i] as i128 + step * col.base as i128)?;
        for (c, extent) in col.coef.iter_mut().zip(&piece.dim) {
            *c = if *extent == 1 {
                0
            } else {
                narrow(step * *c as i128)?
            };
        }
    }
    Ok(piece)
}

/// Gaps in a mixed-radix image are runs between adjacent blocks of each digit. Split a gap at
/// the first digit that goes past the entire lower-digit span. Higher digits stay parameters.
fn radix(axis: usize, mut digits: Vec<(u64, u64)>) -> Result<Factor> {
    digits.sort_unstable();
    let mut span = 1;
    let mut gaps = Vec::new();
    for (i, &(step, count)) in digits.iter().enumerate() {
        if step < span {
            bail!("a panel join projection has overlapping radix blocks");
        }
        if step > span {
            let mut dim = vec![step - span, count - 1];
            let mut coef = vec![1, narrow(step.into())?];
            for &(step, count) in &digits[i + 1..] {
                dim.push(count);
                coef.push(narrow(step.into())?);
            }
            gaps.push(FamilyN::new(
                dim,
                vec![AffN {
                    base: narrow(span.into())?,
                    coef,
                }],
            ));
        }
        span += step * (count - 1);
    }
    let mut dim = Vec::new();
    let mut coef = Vec::new();
    for (step, count) in digits {
        dim.push(count);
        coef.push(narrow(step.into())?);
    }
    Ok(Factor {
        axes: vec![axis],
        included: FamilyN::new(dim, vec![AffN { base: 0, coef }]),
        gaps,
    })
}

/// First differing binary digit of any axis and the first axis. The high digits, low digits
/// and any unconstrained axes remain parameters. A truncated last block is a separate run.
fn shared_parameter(axes: &[usize], signs: &[i64], width: u64) -> Result<Factor> {
    let orient = |axis: usize, mut col: AffN| -> Result<AffN> {
        if signs[axis] < 0 {
            col.base = narrow((width - 1) as i128 - col.base as i128)?;
            for step in &mut col.coef {
                *step = -*step;
            }
        }
        Ok(col)
    };
    let mut gaps = Vec::new();
    for differs in 1..axes.len() {
        let mut half = 1u128;
        while half < width.into() {
            let block = 2 * half;
            let full = (width as u128) / block;
            let tail = (width as u128) % block;
            for (start, blocks, low_zero, low_one) in [
                (0, full, half, half),
                (full * block, 1, half, tail.saturating_sub(half)),
            ] {
                if blocks == 0 || low_one == 0 {
                    continue;
                }
                for first_high in [false, true] {
                    let (first, second) = if first_high {
                        (low_one, low_zero)
                    } else {
                        (low_zero, low_one)
                    };
                    let mut dim = vec![
                        u64::try_from(blocks)?,
                        u64::try_from(first)?,
                        u64::try_from(second)?,
                    ];
                    dim.resize(3 + axes.len() - differs - 1, width);
                    let mut coords = Vec::with_capacity(axes.len());
                    for axis in 0..axes.len() {
                        let mut col = konst(0, dim.len());
                        if axis <= differs {
                            let high = if axis == differs {
                                !first_high
                            } else {
                                first_high
                            };
                            col.base = narrow(i128::try_from(start + u128::from(high) * half)?)?;
                            if blocks > 1 {
                                col.coef[0] = narrow(i128::try_from(block)?)?;
                            }
                            col.coef[1 + usize::from(axis == differs)] = 1;
                        } else {
                            col.coef[3 + axis - differs - 1] = 1;
                        }
                        coords.push(orient(axis, col)?);
                    }
                    gaps.push(FamilyN::new(dim, coords));
                }
            }
            half = block;
        }
    }
    let matched = (0..axes.len())
        .map(|axis| {
            orient(
                axis,
                AffN {
                    base: 0,
                    coef: vec![1],
                },
            )
        })
        .collect::<Result<_>>()?;
    Ok(Factor {
        axes: axes.to_vec(),
        included: FamilyN::new(vec![width], matched),
        gaps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::affine::enumerated_values;
    use std::collections::BTreeSet;

    #[test]
    fn gapped_radix_leaves_every_unjoined_position_once() {
        let row = AffN {
            base: 0,
            coef: vec![1, 4],
        };
        let cut = FamilyN::new(vec![3, 2], vec![row, konst(0, 2)]);
        let before = enumerated_values();
        let rest = remainder(&[8, 3], &[cut]).unwrap();
        assert_eq!(enumerated_values(), before);
        let mut actual = BTreeSet::new();
        for piece in rest {
            let total = piece.dim.iter().product();
            for mut i in 0..total {
                let at: Vec<_> = piece
                    .dim
                    .iter()
                    .map(|n| {
                        let index = i % n;
                        i /= n;
                        index
                    })
                    .collect();
                assert!(actual.insert((
                    piece.cols[0].at(&at).unwrap(),
                    piece.cols[1].at(&at).unwrap()
                )));
            }
        }
        let expected = (0..8)
            .flat_map(|x| (0..3).map(move |y| (x, y)))
            .filter(|(x, y)| *y != 0 || *x % 4 == 3)
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    fn reversed_diagonal_uses_logarithmically_many_affine_pieces() {
        let width = 1_000_003u64;
        let cut = FamilyN::new(
            vec![width],
            vec![
                AffN {
                    base: 0,
                    coef: vec![1],
                },
                AffN {
                    base: width as i64 - 1,
                    coef: vec![-1],
                },
            ],
        );
        let before = enumerated_values();
        let rest = remainder(&[width, width], &[cut.clone(), cut]).unwrap();
        assert_eq!(enumerated_values(), before);
        assert!(rest.len() <= 4 * width.ilog2() as usize);
        let kept: u64 = rest
            .iter()
            .map(|piece| piece.dim.iter().product::<u64>())
            .sum();
        assert_eq!(kept, width * (width - 1));
    }
}
