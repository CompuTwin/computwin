//! Conservative raw cable-hop contact diagnostics for unit refinement.
//!
//! Equal paths must share a fixed tuple and overlap on every varying column. Sweeping one
//! column per tuple can coarsen physical contact, while preserving every real contact. Use
//! every raw hop and all its axes so that a later split or a different point representative
//! cannot expose a contact across the reported components.

use super::{ClosedFamilies, ClosedHop, UnitCuts};
use anyhow::{ensure, Result};
use std::{collections::BTreeMap, time::Instant};

#[cfg(test)]
thread_local! {
    static CONTACT_COLUMN_COMPARISONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Default)]
struct Column {
    min: Option<i64>,
    max: Option<i64>,
    total_width: u128,
    varies: bool,
}

impl Column {
    fn include(&mut self, lo: i64, hi: i64) {
        self.min = Some(self.min.map_or(lo, |v| v.min(lo)));
        self.max = Some(self.max.map_or(hi, |v| v.max(hi)));
        self.total_width += u128::from(lo.abs_diff(hi)) + 1;
        self.varies |= lo != hi;
    }

    fn coverage(&self) -> f64 {
        let span = u128::from(self.min.unwrap().abs_diff(self.max.unwrap())) + 1;
        self.total_width as f64 / span as f64
    }
}

struct Contact<B> {
    family: u32,
    key: u32,
    lo: B,
    hi: B,
}

/// Encode a lexicographic fixed tuple in the contact's existing key word.
/// Wide or sparse integer domains can exceed the word and keep the borrowed comparison.
fn packed_columns(columns: &[Column], fixed: &[usize]) -> Option<Vec<(usize, i64, u32)>> {
    let mut stride = 1u64;
    fixed
        .iter()
        .rev()
        .map(|&index| {
            let (lo, hi) = (columns[index].min?, columns[index].max?);
            let weight = u32::try_from(stride).ok()?;
            let width = hi.abs_diff(lo).checked_add(1)?;
            stride = stride.checked_mul(width)?;
            (stride <= u64::from(u32::MAX) + 1).then_some((index, lo, weight))
        })
        .collect()
}

// Roots hold negative component sizes. Other entries hold their parent's index.
struct Components(Vec<i32>);

impl Components {
    fn root_number(&self, index: usize) -> usize {
        let parent = self.0[index];
        if parent < 0 {
            index
        } else {
            parent as usize
        }
    }

    fn root(&mut self, mut n: usize) -> usize {
        while self.0[n] >= 0 {
            let parent = self.0[n] as usize;
            if self.0[parent] >= 0 {
                self.0[n] = self.0[parent];
            }
            n = parent;
        }
        n
    }

    fn join(&mut self, a: usize, b: usize) {
        let (mut a, mut b) = (self.root(a), self.root(b));
        if a == b {
            return;
        }
        if self.0[a] > self.0[b] {
            std::mem::swap(&mut a, &mut b);
        }
        self.0[a] += self.0[b];
        self.0[b] = a as i32;
    }

    fn compress(&mut self) {
        for index in 0..self.0.len() {
            let root = self.root(index);
            if index != root {
                self.0[index] = root as i32;
            }
        }
    }

    fn largest(&self) -> usize {
        self.0
            .iter()
            .copied()
            .min()
            .map_or(0, |v| v.unsigned_abs() as usize)
    }
}

fn join_contacts<B: Copy + Ord>(
    contacts: &mut [Contact<B>],
    components: &mut Components,
    compare_tuple: impl Fn(&Contact<B>, &Contact<B>) -> std::cmp::Ordering,
) {
    contacts.sort_unstable_by(|a, b| compare_tuple(a, b).then_with(|| a.lo.cmp(&b.lo)));
    let mut representative = None::<(&Contact<B>, B)>;
    for contact in contacts {
        if let Some((first, high)) = representative
            .as_mut()
            .filter(|(first, high)| compare_tuple(first, contact).is_eq() && contact.lo <= *high)
        {
            components.join(first.family as usize, contact.family as usize);
            *high = (*high).max(contact.hi);
        } else {
            representative = Some((contact, contact.hi));
        }
    }
}

struct DepthPlan {
    count: usize,
    fixed: Vec<usize>,
    range: Option<usize>,
    other_varying: Vec<usize>,
    short_origin: Option<i64>,
    packing: Option<Vec<(usize, i64, u32)>>,
}

fn hop_bounds(hop: ClosedHop<'_>, dim: &[u64], column: usize) -> Result<(i64, i64)> {
    Ok(hop.column_bounds(column, dim)?.expect("nonempty family"))
}

fn depth_plans(fams: &ClosedFamilies) -> Result<BTreeMap<usize, DepthPlan>> {
    let mut depths = BTreeMap::<usize, (usize, Vec<Column>)>::new();
    for family in fams.iter() {
        ensure!(
            family.hops().count() <= u32::MAX as usize,
            "too many hops to profile"
        );
        for hop in family.hops().filter(|hop| hop.kind().1) {
            let (count, columns) = depths
                .entry(hop.depth())
                .or_insert_with(|| (0, (0..hop.depth()).map(|_| Column::default()).collect()));
            *count += 1;
            for (column, stats) in columns.iter_mut().enumerate() {
                let (lo, hi) = hop_bounds(hop, family.dim(), column)?;
                stats.include(lo, hi);
            }
        }
    }
    let refine_extra = fams.len() <= 262_144;
    Ok(depths
        .into_iter()
        .map(|(depth, (count, columns))| {
            let fixed: Vec<usize> = columns
                .iter()
                .enumerate()
                .filter_map(|(c, stats)| (!stats.varies && stats.min != stats.max).then_some(c))
                .collect();
            let mut varying: Vec<(usize, f64)> = columns
                .iter()
                .enumerate()
                .filter(|(_, stats)| stats.varies)
                .map(|(c, stats)| (c, stats.coverage()))
                .collect();
            varying.sort_by(|a, b| a.1.total_cmp(&b.1));
            let range = varying.first().map(|&(c, _)| c);
            let other_varying: Vec<usize> = if refine_extra {
                varying.into_iter().skip(1).map(|(c, _)| c).collect()
            } else {
                Vec::new()
            };
            let packing = packed_columns(&columns, &fixed);
            let short_origin = range.map_or(Some(0), |column| {
                let lo = columns[column].min?;
                let hi = columns[column].max?;
                (hi.abs_diff(lo) <= u64::from(u16::MAX)).then_some(lo)
            });
            (
                depth,
                DepthPlan {
                    count,
                    fixed,
                    range,
                    other_varying,
                    short_origin,
                    packing,
                },
            )
        })
        .collect())
}

fn refine_multi_varying(
    fams: &ClosedFamilies,
    items: &mut [(u32, u32)],
    cols: &[usize],
    components: &mut Components,
) -> Result<()> {
    if items.len() <= 1 {
        return Ok(());
    }
    if cols.is_empty() {
        let first = items[0].0 as usize;
        for &(fam, _) in &items[1..] {
            components.join(first, fam as usize);
        }
        return Ok(());
    }
    let bounds_of = |&(fam, hop): &(u32, u32), col: usize| -> Result<(i64, i64)> {
        let route = fams.get(fam as usize);
        hop_bounds(route.hop(hop as usize), route.dim(), col)
    };
    let mut point_cols = Vec::new();
    let mut rem_cols = Vec::new();
    for &col in cols {
        let mut all_point = true;
        for item in items.iter() {
            let (lo, hi) = bounds_of(item, col)?;
            if lo != hi {
                all_point = false;
                break;
            }
        }
        if all_point {
            point_cols.push(col);
        } else {
            rem_cols.push(col);
        }
    }
    if !point_cols.is_empty() {
        items.sort_unstable_by(|a, b| {
            let va = point_cols
                .iter()
                .map(|&c| fams.get(a.0 as usize).hop(a.1 as usize).column(c).0);
            let vb = point_cols
                .iter()
                .map(|&c| fams.get(b.0 as usize).hop(b.1 as usize).column(c).0);
            va.cmp(vb)
        });
        let mut start = 0;
        while start < items.len() {
            let mut end = start + 1;
            while end < items.len()
                && point_cols.iter().all(|&c| {
                    fams.get(items[start].0 as usize)
                        .hop(items[start].1 as usize)
                        .column(c)
                        .0
                        == fams
                            .get(items[end].0 as usize)
                            .hop(items[end].1 as usize)
                            .column(c)
                            .0
                })
            {
                end += 1;
            }
            refine_multi_varying(fams, &mut items[start..end], &rem_cols, components)?;
            start = end;
        }
        return Ok(());
    }
    for (idx, &col) in rem_cols.iter().enumerate() {
        let mut decorated: Vec<(i64, i64, (u32, u32))> = Vec::with_capacity(items.len());
        for item in items.iter() {
            let (lo, hi) = bounds_of(item, col)?;
            decorated.push((lo, hi, *item));
        }
        decorated.sort_unstable_by_key(|&(lo, hi, _)| (lo, hi));
        let mut clusters = Vec::new();
        let mut start = 0;
        while start < decorated.len() {
            let mut high = decorated[start].1;
            let mut end = start + 1;
            while end < decorated.len() && decorated[end].0 <= high {
                high = high.max(decorated[end].1);
                end += 1;
            }
            clusters.push(start..end);
            start = end;
        }
        if clusters.len() > 1 {
            for (dst, &(_, _, item)) in items.iter_mut().zip(&decorated) {
                *dst = item;
            }
            drop(decorated);
            let mut next_cols = Vec::with_capacity(rem_cols.len() - 1);
            next_cols.extend_from_slice(&rem_cols[..idx]);
            next_cols.extend_from_slice(&rem_cols[idx + 1..]);
            for range in clusters {
                refine_multi_varying(fams, &mut items[range], &next_cols, components)?;
            }
            return Ok(());
        }
    }
    let first = items[0].0 as usize;
    for &(fam, _) in &items[1..] {
        components.join(first, fam as usize);
    }
    Ok(())
}

fn join_contacts_refined<B: Copy + Ord>(
    fams: &ClosedFamilies,
    contacts: &mut [Contact<B>],
    hop_indices: &[u32],
    other_varying: &[usize],
    components: &mut Components,
    compare_tuple: impl Fn(&Contact<B>, &Contact<B>) -> std::cmp::Ordering,
) -> Result<()> {
    if other_varying.is_empty() {
        join_contacts(contacts, components, compare_tuple);
        return Ok(());
    }
    let mut order: Vec<usize> = (0..contacts.len()).collect();
    order.sort_unstable_by(|&ia, &ib| {
        let (a, b) = (&contacts[ia], &contacts[ib]);
        compare_tuple(a, b).then_with(|| a.lo.cmp(&b.lo))
    });
    let mut sub_items = Vec::new();
    let mut start = 0;
    while start < order.len() {
        let first_idx = order[start];
        let mut high = contacts[first_idx].hi;
        let mut end = start + 1;
        while end < order.len() {
            let next_idx = order[end];
            if compare_tuple(&contacts[first_idx], &contacts[next_idx]).is_eq()
                && contacts[next_idx].lo <= high
            {
                high = high.max(contacts[next_idx].hi);
                end += 1;
            } else {
                break;
            }
        }
        if end - start > 1 {
            sub_items.clear();
            sub_items.extend(
                order[start..end]
                    .iter()
                    .map(|&i| (contacts[i].family, hop_indices[i])),
            );
            refine_multi_varying(fams, &mut sub_items, other_varying, components)?;
        }
        start = end;
    }
    Ok(())
}

fn sweep_depth<B: Copy + Ord>(
    fams: &ClosedFamilies,
    depth: usize,
    plan: &DepthPlan,
    contacts: &mut Vec<Contact<B>>,
    components: &mut Components,
    encode: impl Fn(i64) -> B,
) -> Result<()> {
    contacts.clear();
    contacts.try_reserve_exact(plan.count)?;
    let mut hop_indices = if plan.other_varying.is_empty() {
        Vec::new()
    } else {
        Vec::with_capacity(plan.count)
    };
    for (family_index, family) in fams.iter().enumerate() {
        for (hop_index, hop) in family.hops().enumerate() {
            if !hop.kind().1 || hop.depth() != depth {
                continue;
            }
            let (lo, hi) = match plan.range {
                Some(column) => hop_bounds(hop, family.dim(), column)?,
                None => (0, 0),
            };
            // The bounds proof guarantees the rank of every observed tuple fits.
            let key = plan.packing.as_ref().map_or(hop_index as u32, |fields| {
                fields
                    .iter()
                    .map(|&(column, base, weight)| {
                        hop.column(column).0.abs_diff(base) as u32 * weight
                    })
                    .sum()
            });
            if !plan.other_varying.is_empty() {
                hop_indices.push(hop_index as u32);
            }
            contacts.push(Contact {
                family: family_index as u32,
                key,
                lo: encode(lo),
                hi: encode(hi),
            });
        }
    }
    if plan.packing.is_some() {
        join_contacts_refined(
            fams,
            contacts,
            &hop_indices,
            &plan.other_varying,
            components,
            |a, b| a.key.cmp(&b.key),
        )?;
    } else {
        join_contacts_refined(
            fams,
            contacts,
            &hop_indices,
            &plan.other_varying,
            components,
            |a, b| {
                #[cfg(test)]
                CONTACT_COLUMN_COMPARISONS.with(|count| count.set(count.get() + 1));
                let values = |item: &Contact<B>| {
                    let hop = fams.get(item.family as usize).hop(item.key as usize);
                    plan.fixed.iter().map(move |&column| hop.column(column).0)
                };
                values(a).cmp(values(b))
            },
        )?;
    }
    Ok(())
}

enum ContactScratch {
    Short(Vec<Contact<u16>>),
    Wide(Vec<Contact<i64>>),
}

impl ContactScratch {
    fn bytes(&self) -> usize {
        match self {
            Self::Short(rows) => rows.capacity() * std::mem::size_of::<Contact<u16>>(),
            Self::Wide(rows) => rows.capacity() * std::mem::size_of::<Contact<i64>>(),
        }
    }
}

fn partitions(fams: &ClosedFamilies, short: bool) -> Result<(Components, usize)> {
    ensure!(
        fams.len() <= i32::MAX as usize,
        "too many route families to profile"
    );
    let plans = depth_plans(fams)?;
    let mut components = Components(vec![-1; fams.len()]);
    let mut contacts = ContactScratch::Wide(Vec::new());
    let mut most_contact_bytes = 0;
    for (&depth, plan) in &plans {
        if let Some(origin) = plan.short_origin.filter(|_| short) {
            if !matches!(contacts, ContactScratch::Short(_)) {
                contacts = ContactScratch::Short(Vec::new());
            }
            let ContactScratch::Short(rows) = &mut contacts else {
                unreachable!()
            };
            sweep_depth(fams, depth, plan, rows, &mut components, |bound| {
                u16::try_from(bound.abs_diff(origin)).expect("the contact bound fits its depth")
            })?;
        } else {
            if !matches!(contacts, ContactScratch::Wide(_)) {
                contacts = ContactScratch::Wide(Vec::new());
            }
            let ContactScratch::Wide(rows) = &mut contacts else {
                unreachable!()
            };
            sweep_depth(fams, depth, plan, rows, &mut components, |bound| bound)?;
        }
        most_contact_bytes = most_contact_bytes.max(contacts.bytes());
    }
    let scratch_bytes = most_contact_bytes + components.0.capacity() * std::mem::size_of::<i32>();
    Ok((components, scratch_bytes))
}

/// A conservative partition of all raw cable contacts. Every
/// exact class intersection lies wholly within one of these groups.
pub(super) struct Partition {
    components: Components,
    scratch_bytes: usize,
    elapsed: std::time::Duration,
}

pub(super) fn prepare(fams: &ClosedFamilies) -> Result<Partition> {
    let started = Instant::now();
    let (mut components, scratch_bytes) = partitions(fams, true)?;
    components.compress();
    let prepared = Partition {
        components,
        scratch_bytes,
        elapsed: started.elapsed(),
    };
    if fabric_model::stage_timing::enabled() {
        eprintln!(
            "A2C_UNIT_CONTACTS partition families={} largest={} scratch_bytes={scratch_bytes} elapsed_s={:.2}",
            fams.len(), prepared.largest(), prepared.elapsed.as_secs_f64(),
        );
    }
    Ok(prepared)
}

impl Partition {
    pub(super) fn root(&self, index: usize) -> usize {
        self.components.root_number(index)
    }

    pub(super) fn largest(&self) -> usize {
        self.components.largest()
    }

    pub(super) fn ordered(&self) -> Vec<u32> {
        // The partition already proved every family ordinal fits in i32.
        let mut order: Vec<_> = (0..self.components.0.len() as u32).collect();
        order.sort_unstable_by_key(|&index| (self.root(index as usize), index));
        order
    }

    pub(super) fn affected(&self, cuts: &UnitCuts) -> Vec<bool> {
        let mut affected = vec![false; self.components.0.len()];
        for &family in cuts.keys() {
            affected[self.root(family)] = true;
        }
        if std::env::var_os("COMPUTWIN_PROFILE_UNIT_CONTACTS").is_some()
            || fabric_model::stage_timing::enabled()
        {
            let mut affected_families = 0;
            let mut histogram = BTreeMap::<usize, (usize, usize)>::new();
            for (family, &size) in self.components.0.iter().enumerate() {
                if size < 0 {
                    let size = (-size) as usize;
                    let (total, touched) = histogram.entry(size).or_default();
                    *total += 1;
                    if affected[family] {
                        *touched += 1;
                        affected_families += size;
                    }
                }
            }
            eprintln!(
            "A2C_UNIT_CONTACTS families={} split_families={} affected_families={affected_families}             component_sizes(total,affected)={histogram:?} partition_scratch_bytes={} elapsed_s={:.2}",
            self.components.0.len(),
            cuts.len(),
            self.scratch_bytes,
            self.elapsed.as_secs_f64(),
        );
        }
        (0..self.components.0.len())
            .map(|index| affected[self.root(index)])
            .collect()
    }
}

pub(super) fn affected(fams: &ClosedFamilies, cuts: &UnitCuts) -> Result<Vec<bool>> {
    Ok(prepare(fams)?.affected(cuts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::term_graph::chains::{AffN, ClosedFamily, FEnd, Fam, Hop, Kind, TermKey};
    use std::collections::BTreeSet;

    fn family(dim: u64, paths: &[&[(i64, i64)]]) -> Fam {
        let column = |base, step| AffN {
            base,
            coef: vec![step],
        };
        let end = FEnd {
            kind: Kind::Dev,
            leaf: TermKey(1),
            port: String::new(),
            cell: None,
            comps: Vec::new(),
            pin: column(0, 0),
        };
        Fam {
            dim: vec![dim],
            e: [end.clone(), end],
            hops: paths
                .iter()
                .map(|path| Hop {
                    cell_path: path
                        .iter()
                        .map(|&(base, step)| column(base, step))
                        .collect(),
                    ty: TermKey(2),
                    cable: true,
                    pin_in: None,
                    pin_out: None,
                })
                .collect(),
        }
    }

    #[test]
    fn short_contact_bounds_keep_the_exact_signed_interval_components() {
        let mut closed = ClosedFamilies::default();
        for group in 0..128 {
            for row in 0..8 {
                let offset = -80 + (row / 2) * 7 + row % 2;
                closed.push(
                    ClosedFamily::unassigned(family(
                        2,
                        &[
                            &[(group, 0), (offset, 1)],
                            &[(group, 0), (77, 0), (offset, 1)],
                        ],
                    )),
                    false,
                );
            }
        }
        let (mut complete, ordinary_scratch) = partitions(&closed, false).unwrap();
        let (mut compact, compact_scratch) = partitions(&closed, true).unwrap();
        complete.compress();
        compact.compress();
        let membership = |map: Components| {
            let mut groups = BTreeMap::<usize, Vec<usize>>::new();
            for ordinal in 0..closed.len() {
                groups
                    .entry(map.root_number(ordinal))
                    .or_default()
                    .push(ordinal);
            }
            let mut groups: Vec<_> = groups.into_values().collect();
            groups.sort_unstable();
            groups
        };
        let expected = (0..closed.len())
            .step_by(2)
            .map(|first| vec![first, first + 1])
            .collect::<Vec<_>>();
        assert_eq!(membership(complete), expected);
        assert_eq!(membership(compact), expected);
        assert!(compact_scratch * 3 < ordinary_scratch * 2);
    }

    #[test]
    fn large_contact_bounds_use_the_exact_wide_sweep() {
        let mut closed = ClosedFamilies::default();
        for (start, step) in [(-40_000, 80_000), (-40_000, 0), (40_001, 0)] {
            closed.push(
                ClosedFamily::unassigned(family(2, &[&[(7, 0), (start, step)]])),
                false,
            );
        }
        let (mut wide, wide_bytes) = partitions(&closed, false).unwrap();
        let (mut selected, selected_bytes) = partitions(&closed, true).unwrap();
        assert_eq!(selected_bytes, wide_bytes);
        assert_eq!(selected.root(0), selected.root(1));
        assert_ne!(selected.root(0), selected.root(2));
        assert_eq!(selected.0, wide.0);
        wide.compress();
        assert_eq!(wide.root_number(0), wide.root_number(1));
    }

    #[test]
    fn split_contact_components_cover_all_exact_raw_contacts() {
        let families = [
            family(2, &[&[(0, 0), (0, 2)]]),
            family(2, &[&[(0, 0), (2, 0)], &[(18, 1)]]),
            family(1, &[&[(0, 0), (1, 0)]]),
            family(1, &[&[(1, 0), (2, 0)], &[(19, 0)]]),
            family(1, &[&[(1, 0), (9, 0)]]),
        ];
        let _tied = vec![
            vec![false],
            vec![true],
            vec![false],
            vec![false],
            vec![false],
        ];
        let exact: Vec<BTreeSet<Vec<i64>>> = families
            .iter()
            .map(|f| {
                (0..f.dim[0])
                    .flat_map(|slot| {
                        f.hops.iter().map(move |h| {
                            h.cell_path.iter().map(|c| c.at(&[slot]).unwrap()).collect()
                        })
                    })
                    .collect()
            })
            .collect();
        let mut packed = ClosedFamilies::default();
        for family in families.iter().cloned() {
            packed.push(ClosedFamily::unassigned(family), true);
        }
        let (mut components, _) = partitions(&packed, false).unwrap();
        for a in 0..families.len() {
            for b in a + 1..families.len() {
                if !exact[a].is_disjoint(&exact[b]) {
                    assert_eq!(components.root(a), components.root(b));
                }
            }
        }
        assert!(
            exact[0].is_disjoint(&exact[2]),
            "the affine range skips cell 1"
        );
        let split_root = components.root(0);
        let affected: Vec<_> = (0..families.len())
            .filter(|&i| components.root(i) == split_root)
            .collect();
        assert_eq!(affected, [0, 1, 2, 3]);
    }

    #[test]
    fn compact_contact_sort_reads_columns_once_before_the_sweep() {
        let mut packed = ClosedFamilies::default();
        for (prefix, row) in [(-9, 3), (8, 2), (8, 3), (-9, 2), (-9, 1), (8, 1)] {
            let family = family(2, &[&[(prefix, 0), (row * 3, 0), (0, -1)]]);
            packed.push(ClosedFamily::unassigned(family), true);
        }
        for (prefix, row) in [(-9, 2), (8, 3), (-9, 1), (8, 1), (8, 2), (-9, 3)] {
            let family = family(1, &[&[(prefix, 0), (row * 3, 0), (-1, 0)]]);
            packed.push(ClosedFamily::unassigned(family), true);
        }
        CONTACT_COLUMN_COMPARISONS.with(|count| count.set(0));
        let (mut components, _) = partitions(&packed, true).unwrap();
        let membership = [0, 1, 2, 3, 4, 5, 3, 2, 4, 5, 1, 0];
        for i in 0..membership.len() {
            for j in 0..membership.len() {
                assert_eq!(
                    components.root(i) == components.root(j),
                    membership[i] == membership[j]
                );
            }
        }
        assert_eq!(CONTACT_COLUMN_COMPARISONS.with(|count| count.get()), 0);
    }

    #[test]
    fn contact_tuple_wider_than_the_key_word_preserves_separate_paths() {
        let mut packed = ClosedFamilies::default();
        for (column, size, low, step) in [(0, 2, 0, 1), (1_i64 << 32, 2, 0, 1), (0, 1, 1, 0)] {
            let family = family(size, &[&[(column, 0), (low, step)]]);
            packed.push(ClosedFamily::unassigned(family), true);
        }
        CONTACT_COLUMN_COMPARISONS.with(|count| count.set(0));
        let (mut components, _) = partitions(&packed, true).unwrap();
        assert_eq!(components.root(0), components.root(2));
        assert_ne!(components.root(0), components.root(1));
        assert!(CONTACT_COLUMN_COMPARISONS.with(|count| count.get()) > 0);
    }
}
