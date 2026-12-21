//! The pieces of a closed family on which a cable's mode is constant (RT-ARCH-1046).
//!
//! The mode of a cable hop is fixed by its part type when the type has one mode
//! (`RateKey::Mode`). Only a cable of several modes is chosen by what it meets
//! (`bandwidth::Specs::choose`): the terminals of the two neighbouring hops and the two ends of
//! the link. Those are columns of the family (`AffN` over its axes), so the family is split
//! along them by a table from the pin to the id of what the pin admits (`split_by_table_n`), and
//! the mode is chosen once per piece. The cost is the number of pieces, never the number of
//! links.
use super::chains::ClosedFamily;
use crate::build::bandwidth::LinkModes;
use crate::build::path_classes::Classifier;
use crate::build::paths::{FlatLink, StepSig};
use anyhow::{anyhow, bail, Context, Result};
use fabric_model::affine::{split_by_table_n, AffN, AffineError, FamilyN, Seg, StridedBox};

fn af<T>(r: std::result::Result<T, AffineError>) -> Result<T> {
    r.map_err(|e| anyhow!("{e}"))
}

/// The table as maximal runs of one id each (`step` 0): unlike `compress_table`, ids that
/// happen to form an arithmetic progression stay separate pieces, because the mode of a cable
/// is a name, not a number.
pub(super) fn constant_segs(table: &[i64]) -> Vec<Seg> {
    let mut segs: Vec<Seg> = Vec::new();
    for (x, id) in table.iter().enumerate() {
        match segs.last_mut() {
            Some(last) if last.base == *id => last.n += 1,
            _ => segs.push(Seg {
                lo: x as i64,
                n: 1,
                base: *id,
                step: 0,
            }),
        }
    }
    segs
}

/// `family` cut along every axis its column `col` still varies on, into slices of width 1 there:
/// `split_by_table_n` merges pieces that continue each other, so two ids that differ by the step
/// of the next (3 then 4) come back as one family whose image is not constant, while the cable's
/// mode is a name. A column that is constant is returned whole.
fn slice_constant(family: FamilyN, col: usize) -> Result<Vec<FamilyN>> {
    let coefs = family.cols[col].coef.clone();
    let mut out = vec![family];
    for (axis, c) in coefs.iter().enumerate() {
        if *c == 0 {
            continue;
        }
        let mut next = Vec::new();
        for f in out {
            if f.dim[axis] <= 1 {
                next.push(f);
                continue;
            }
            for v in 0..f.dim[axis] {
                let mut g = f.clone();
                let mut at = vec![0u64; f.dim.len()];
                at[axis] = v;
                g.cols = f
                    .cols
                    .iter()
                    .map(|a| {
                        Ok(AffN {
                            base: af(a.at(&at))?,
                            coef: a.coef.clone(),
                        })
                    })
                    .collect::<Result<_>>()?;
                g.origin[axis] += v;
                g.dim[axis] = 1;
                next.push(g);
            }
        }
        out = next;
    }
    Ok(out)
}

/// One piece of a family: its box and the columns re-based to its first item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub family: FamilyN,
}

impl Piece {
    /// The links of the piece.
    pub fn uses(&self) -> u128 {
        self.family.dim.iter().map(|d| u128::from(*d)).product()
    }

    /// The value of column `col` at the first item of the piece (the whole piece for a column
    /// the family was split on).
    pub fn first(&self, col: usize) -> i64 {
        self.family.cols[col].base
    }
}

/// Split `family` on each of `columns` by its table (`tables[x]` is the id of each pin value for
/// `columns[x]`, index = pin): the pieces over which every one of those columns is constant.
/// A column value outside its table is an error (a pin the part type does not have).
///
/// `splits` counts the calls of `split_by_table_n`, the work of the split.
pub fn split_constant(
    family: FamilyN,
    columns: &[usize],
    tables: &[Vec<i64>],
    splits: &mut usize,
) -> Result<Vec<Piece>> {
    if columns.len() != tables.len() {
        bail!("one table per split column");
    }
    let mut pieces = vec![family];
    for (col, table) in columns.iter().zip(tables) {
        let segs = constant_segs(table);
        let mut next = Vec::new();
        for f in &pieces {
            *splits += 1;
            next.extend(split_constant_column(f, *col, &segs)?);
        }
        pieces = next;
    }
    Ok(pieces.into_iter().map(|family| Piece { family }).collect())
}

/// Project the column through the table, preserving correlations with the
/// other columns. Every returned piece has a single identifier in this column.
pub(super) fn split_constant_column(
    family: &FamilyN,
    col: usize,
    segs: &[Seg],
) -> Result<Vec<FamilyN>> {
    let (parts, holes) = af(split_by_table_n(family, col, segs))?;
    if !holes.is_empty() {
        bail!("a pin of column {col} is outside its table");
    }
    let mut pieces = Vec::new();
    for part in parts {
        pieces.extend(slice_constant(part, col)?);
    }
    Ok(pieces)
}

/// One run of cable cells of a hop with the mode its cables take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModePiece {
    /// The items of the box over which the mode is constant: `origin + stride * t`, `t < dim`,
    /// on the family's axes.
    pub origin: Vec<u64>,
    pub stride: Vec<u64>,
    pub dim: Vec<u64>,
    pub mode: String,
    pub rate_bps: Option<u64>,
}

/// The mode of the cable hop `hop` of `family` over each piece of `within` (a strided box of the
/// family), with the number of `split_by_table_n` calls made in `splits`.
///
/// A cable of one mode takes it from its type: one piece. A cable of several modes is chosen by
/// `LinkModes::of` on the link of the piece's first item; the family is split on the columns that
/// choice reads (both ends of the link and the two neighbours of the hop) so that every item of
/// a piece reads the same.
pub fn hop_modes(
    modes: &LinkModes,
    classifier: &Classifier<'_, '_>,
    family: &ClosedFamily,
    hop: usize,
    within: StridedBox,
    splits: &mut usize,
) -> Result<Vec<ModePiece>> {
    let h = &family.hops[hop];
    if !h.cable {
        bail!("hop {hop} is not a cable");
    }
    let StridedBox {
        origin,
        stride,
        count: dim,
    } = within;
    if let Some((mode, rate_bps)) = modes.single_mode(h.ty) {
        return Ok(vec![ModePiece {
            origin,
            stride,
            dim,
            mode,
            rate_bps,
        }]);
    }
    // The columns the choice reads, each with the part type whose pin it is.
    let prev = if hop == 0 {
        (family.a.pin.clone(), family.a.ty)
    } else {
        let p = &family.hops[hop - 1];
        (
            p.pin_out.clone().context("a neighbour hop has no pin")?,
            p.ty,
        )
    };
    let next = if hop + 1 == family.hops.len() {
        (family.b.pin.clone(), family.b.ty)
    } else {
        let n = &family.hops[hop + 1];
        (
            n.pin_in.clone().context("a neighbour hop has no pin")?,
            n.ty,
        )
    };
    let reads = [
        (family.a.pin.clone(), family.a.ty),
        (family.b.pin.clone(), family.b.ty),
        prev,
        next,
    ];
    // The columns over the box's own coordinates `t`: item `origin + stride * t`.
    let cols: Vec<AffN> = reads
        .iter()
        .map(|(c, _)| {
            Ok(AffN {
                base: af(c.at(&origin))?,
                coef: c
                    .coef
                    .iter()
                    .zip(&stride)
                    .map(|(k, s)| k * *s as i64)
                    .collect(),
            })
        })
        .collect::<Result<_>>()?;
    let box_family = FamilyN::new(dim.clone(), cols);
    let tables: Vec<Vec<i64>> = reads
        .iter()
        .map(|(_, ty)| modes.terminal_classes(*ty))
        .collect();
    let pieces = split_constant(box_family, &[0, 1, 2, 3], &tables, splits)?;
    let mut out = Vec::with_capacity(pieces.len());
    for piece in pieces {
        let first: Vec<u64> = origin
            .iter()
            .zip(&stride)
            .zip(&piece.family.origin)
            .map(|((o, s), t)| o + s * t)
            .collect();
        let link = link_at(family, &first)?;
        let chosen = modes.of(classifier, &link)?;
        let cable_index = family.hops[..hop].iter().filter(|x| x.cable).count();
        let (mode, rate_bps) = chosen
            .get(cable_index)
            .cloned()
            .context("a cable step with no chosen mode")?;
        out.push(ModePiece {
            origin: first,
            stride: stride.iter().map(|s| *s).collect(),
            dim: piece.family.dim,
            mode,
            rate_bps,
        });
    }
    Ok(out)
}

/// The link of the item `at` (one index per axis of the family): its ends and its steps.
pub fn link_at(family: &ClosedFamily, at: &[u64]) -> Result<FlatLink> {
    let pin = |c: &AffN| -> Result<u32> { Ok(u32::try_from(af(c.at(at))?)?) };
    let opt = |c: &Option<AffN>| -> Result<u32> { c.as_ref().map_or(Ok(0), pin) };
    let mut steps = Vec::with_capacity(family.hops.len());
    for h in &family.hops {
        steps.push(StepSig {
            cable: h.cable,
            ty: h.ty,
            pin_in: opt(&h.pin_in)?,
            pin_out: opt(&h.pin_out)?,
        });
    }
    Ok(FlatLink {
        a: (family.a.ty, pin(&family.a.pin)?),
        steps,
        b: (family.b.ty, pin(&family.b.pin)?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aff(base: i64, coef: &[i64]) -> AffN {
        AffN {
            base,
            coef: coef.to_vec(),
        }
    }

    /// The items of a family with the value of every column, one by one (test only).
    fn items(f: &FamilyN) -> Vec<Vec<i64>> {
        let mut out = Vec::new();
        let total: u64 = f.dim.iter().product();
        for n in 0..total {
            let mut t = vec![0u64; f.dim.len()];
            let mut rest = n;
            for (x, d) in f.dim.iter().enumerate().rev() {
                t[x] = rest % d;
                rest /= d;
            }
            out.push(f.cols.iter().map(|c| c.at(&t).unwrap()).collect());
        }
        out
    }

    #[test]
    fn a_constant_column_is_one_piece() {
        let f = FamilyN::new(vec![4, 3], vec![aff(2, &[0, 0]), aff(0, &[1, 4])]);
        let mut splits = 0;
        let pieces = split_constant(f, &[0], &[vec![0, 0, 7]], &mut splits).unwrap();
        assert_eq!(pieces.len(), 1);
        assert_eq!(pieces[0].uses(), 12);
        assert_eq!(pieces[0].first(0), 7);
    }

    #[test]
    fn a_column_that_crosses_a_table_boundary_splits_where_the_id_changes() {
        // pin = i, ids 5 5 5 9 9: items 0..3 have id 5, 3..5 have id 9, for every j.
        let f = FamilyN::new(vec![5, 2], vec![aff(0, &[1, 0]), aff(0, &[10, 1])]);
        let want = items(&f);
        let mut splits = 0;
        let pieces = split_constant(f, &[0], &[vec![5, 5, 5, 9, 9]], &mut splits).unwrap();
        assert_eq!(splits, 1);
        let mut ids: Vec<i64> = pieces.iter().map(|p| p.first(0)).collect();
        ids.sort();
        assert_eq!(ids, vec![5, 9]);
        assert_eq!(pieces.iter().map(Piece::uses).sum::<u128>(), 10);
        let mut seen = 0;
        for p in &pieces {
            for row in items(&p.family) {
                assert_eq!(row[0], p.first(0));
                seen += 1;
            }
        }
        assert_eq!(seen, want.len());
    }

    #[test]
    fn two_columns_give_the_product_of_the_ids_that_meet() {
        // a = i (ids 1 1 2 2), b = j (ids 3 4): four pieces of 2 x 1 items.
        let f = FamilyN::new(vec![4, 2], vec![aff(0, &[1, 0]), aff(0, &[0, 1])]);
        let mut splits = 0;
        let pieces =
            split_constant(f, &[0, 1], &[vec![1, 1, 2, 2], vec![3, 4]], &mut splits).unwrap();
        let mut pairs: Vec<(i64, i64, u128)> = pieces
            .iter()
            .map(|p| (p.first(0), p.first(1), p.uses()))
            .collect();
        pairs.sort();
        assert_eq!(pairs, vec![(1, 3, 2), (1, 4, 2), (2, 3, 2), (2, 4, 2)]);
    }

    #[test]
    fn three_axes_split_on_a_column_that_varies_on_two() {
        // pin = 2*i + j over i < 3, j < 2 (pins 0..6), ids 0 0 1 1 2 2: three pieces of 2 items.
        let f = FamilyN::new(vec![3, 2, 2], vec![aff(0, &[2, 1, 0])]);
        let mut splits = 0;
        let pieces = split_constant(f, &[0], &[vec![0, 0, 1, 1, 2, 2]], &mut splits).unwrap();
        let mut sizes: Vec<(i64, u128)> = pieces.iter().map(|p| (p.first(0), p.uses())).collect();
        sizes.sort();
        assert_eq!(sizes, vec![(0, 4), (1, 4), (2, 4)]);
    }

    #[test]
    fn the_work_follows_the_pieces_not_the_links() {
        // The same structure at two sizes: the ids repeat every 4 pins, so the pieces of the
        // box are the runs of the table, however many links the box holds.
        let table: Vec<i64> = (0..4096).map(|x| i64::from(x % 4 >= 2)).collect();
        let small = FamilyN::new(vec![8], vec![aff(0, &[1])]);
        let large = FamilyN::new(vec![4096], vec![aff(0, &[1])]);
        let (mut a, mut b) = (0, 0);
        let ps = split_constant(small, &[0], &[table.clone()], &mut a).unwrap();
        let pl = split_constant(large, &[0], &[table], &mut b).unwrap();
        assert_eq!((a, b), (1, 1));
        assert_eq!(ps.iter().map(Piece::uses).sum::<u128>(), 8);
        assert_eq!(pl.iter().map(Piece::uses).sum::<u128>(), 4096);
    }

    #[test]
    fn a_pin_outside_the_table_is_named() {
        let f = FamilyN::new(vec![3], vec![aff(0, &[1])]);
        let mut splits = 0;
        let error = split_constant(f, &[0], &[vec![1, 1]], &mut splits).unwrap_err();
        assert!(format!("{error}").contains("outside its table"), "{error}");
    }
}
