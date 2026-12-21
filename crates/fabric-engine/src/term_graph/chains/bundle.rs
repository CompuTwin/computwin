//! Multi-axis exit and route bundling for physical snapshots.
//!
//! Packing 2-element clean steps (such as 2-way lane shuffles and 2-cell pairs) and multi-level
//! destination/source progressions keeps repeated trunks and faces bundled as single affine boxes
//! from leaf to spine instead of expanding them into per-lane points.

use super::{subtract, AffN, BoxN, ExitRun, FEnd, Fam, Hop, Kind};
use fabric_model::affine::StridedBox;
use std::collections::BTreeMap;

fn kind_tag(kind: Kind) -> (u8, u32) {
    match kind {
        Kind::Dev => (0, 0),
        Kind::Panel(t) => (1, t.0),
        Kind::Port => (2, 0),
    }
}

/// Remove size-1 dummy axes so equivalent geometries share one minimal rank and coefficient list.
pub(super) fn normalize_fam(mut fam: Fam) -> Fam {
    if fam.dim.len() <= 1 {
        if fam.dim.is_empty() {
            fam.dim.push(1);
        }
        return fam;
    }
    let live: Vec<usize> = (0..fam.dim.len()).filter(|&i| fam.dim[i] > 1).collect();
    if live.len() == fam.dim.len() {
        return fam;
    }
    let keep = if live.is_empty() { vec![0] } else { live };
    fam.dim = keep.iter().map(|&i| fam.dim[i]).collect();
    let trim = |col: &mut AffN| {
        col.coef = keep
            .iter()
            .map(|&i| col.coef.get(i).copied().unwrap_or(0))
            .collect();
    };
    for end in &mut fam.e {
        if let Some(cell) = &mut end.cell {
            trim(cell);
        }
        for comp in &mut end.comps {
            trim(comp);
        }
        trim(&mut end.pin);
    }
    for hop in &mut fam.hops {
        for comp in &mut hop.cell_path {
            trim(comp);
        }
        if let Some(pin) = &mut hop.pin_in {
            trim(pin);
        }
        if let Some(pin) = &mut hop.pin_out {
            trim(pin);
        }
    }
    if keep.len() == 1 && fam.dim[0] == 1 {
        // Ensure point families carry zero coefficients on their sole size-1 axis.
        for end in &mut fam.e {
            if let Some(cell) = &mut end.cell {
                cell.coef[0] = 0;
            }
            for comp in &mut end.comps {
                comp.coef[0] = 0;
            }
            end.pin.coef[0] = 0;
        }
        for hop in &mut fam.hops {
            for comp in &mut hop.cell_path {
                comp.coef[0] = 0;
            }
            if let Some(pin) = &mut hop.pin_in {
                pin.coef[0] = 0;
            }
            if let Some(pin) = &mut hop.pin_out {
                pin.coef[0] = 0;
            }
        }
    }
    fam
}

fn normalize_exit(mut exit: ExitRun) -> ExitRun {
    if exit.dim.len() <= 1 {
        if exit.dim.is_empty() {
            exit.dim.push(1);
        }
        return exit;
    }
    let live: Vec<usize> = (0..exit.dim.len()).filter(|&i| exit.dim[i] > 1).collect();
    if live.len() == exit.dim.len() {
        return exit;
    }
    let keep = if live.is_empty() { vec![0] } else { live };
    exit.dim = keep.iter().map(|&i| exit.dim[i]).collect();
    let trim = |col: &mut AffN, point: bool| {
        col.coef = keep
            .iter()
            .map(|&i| {
                if point {
                    0
                } else {
                    col.coef.get(i).copied().unwrap_or(0)
                }
            })
            .collect();
    };
    let point = exit.dim.len() == 1 && exit.dim[0] == 1;
    trim(&mut exit.cell, point);
    trim(&mut exit.bit, point);
    if let Some(cell) = &mut exit.b.cell {
        trim(cell, point);
    }
    for comp in &mut exit.b.comps {
        trim(comp, point);
    }
    trim(&mut exit.b.pin, point);
    exit
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct EndSig {
    kind: (u8, u32),
    leaf: u32,
    port: String,
    has_cell: bool,
    depth: usize,
}

fn end_sig(e: &FEnd) -> EndSig {
    EndSig {
        kind: kind_tag(e.kind),
        leaf: e.leaf.0,
        port: e.port.clone(),
        has_cell: e.cell.is_some(),
        depth: e.comps.len(),
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct HopSig {
    ty: u32,
    cable: bool,
    depth: usize,
    has_in: bool,
    has_out: bool,
}

fn hop_sig(h: &Hop) -> HopSig {
    HopSig {
        ty: h.ty.0,
        cable: h.cable,
        depth: h.cell_path.len(),
        has_in: h.pin_in.is_some(),
        has_out: h.pin_out.is_some(),
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct FamLayoutKey {
    dim: Vec<u64>,
    ends: [EndSig; 2],
    hops: Vec<HopSig>,
    coefs: Vec<Vec<i64>>,
}

fn fam_columns(f: &Fam) -> Vec<(&AffN, bool)> {
    let mut cols = Vec::new();
    for end in &f.e {
        if let Some(cell) = &end.cell {
            cols.push((cell, true));
        }
        for comp in &end.comps {
            cols.push((comp, true));
        }
        cols.push((&end.pin, false));
    }
    for hop in &f.hops {
        for comp in &hop.cell_path {
            cols.push((comp, true));
        }
        if let Some(pin) = &hop.pin_in {
            cols.push((pin, false));
        }
        if let Some(pin) = &hop.pin_out {
            cols.push((pin, false));
        }
    }
    cols
}

fn fam_columns_mut(f: &mut Fam) -> Vec<&mut AffN> {
    let mut cols = Vec::new();
    for end in &mut f.e {
        if let Some(cell) = &mut end.cell {
            cols.push(cell);
        }
        for comp in &mut end.comps {
            cols.push(comp);
        }
        cols.push(&mut end.pin);
    }
    for hop in &mut f.hops {
        for comp in &mut hop.cell_path {
            cols.push(comp);
        }
        if let Some(pin) = &mut hop.pin_in {
            cols.push(pin);
        }
        if let Some(pin) = &mut hop.pin_out {
            cols.push(pin);
        }
    }
    cols
}

fn fam_layout_key(f: &Fam) -> FamLayoutKey {
    FamLayoutKey {
        dim: f.dim.clone(),
        ends: [end_sig(&f.e[0]), end_sig(&f.e[1])],
        hops: f.hops.iter().map(hop_sig).collect(),
        coefs: fam_columns(f)
            .into_iter()
            .map(|(col, _)| col.coef.clone())
            .collect(),
    }
}

fn fam_sort_key(f: &Fam, primary_side: usize) -> Vec<i64> {
    let other = 1 - primary_side;
    let mut key = Vec::new();
    for side in [primary_side, other] {
        let e = &f.e[side];
        if let Some(cell) = &e.cell {
            key.push(cell.base);
        }
        for comp in &e.comps {
            key.push(comp.base);
        }
        key.push(e.pin.base);
    }
    for hop in &f.hops {
        for comp in &hop.cell_path {
            key.push(comp.base);
        }
        if let Some(pin) = &hop.pin_in {
            key.push(pin.base);
        }
        if let Some(pin) = &hop.pin_out {
            key.push(pin.base);
        }
    }
    key
}

fn step_between_fams(a: &Fam, b: &Fam) -> Option<(Vec<i64>, bool)> {
    let ca = fam_columns(a);
    let cb = fam_columns(b);
    let mut steps = Vec::with_capacity(ca.len());
    let mut any_non_zero = false;
    let mut clean_pair = true;
    for ((xa, is_cell), (xb, _)) in ca.into_iter().zip(cb) {
        let diff = xb.base.checked_sub(xa.base)?;
        any_non_zero |= diff != 0;
        if is_cell && diff.unsigned_abs() > 4 {
            clean_pair = false;
        }
        steps.push(diff);
    }
    any_non_zero.then_some((steps, clean_pair))
}

fn append_axis_fam(first: &mut Fam, count: u64, steps: &[i64]) {
    let reuse = first.dim.len() == 1 && first.dim[0] == 1;
    if reuse {
        first.dim[0] = count;
        for (col, &step) in fam_columns_mut(first).into_iter().zip(steps) {
            col.coef[0] = step;
        }
    } else {
        first.dim.push(count);
        for (col, &step) in fam_columns_mut(first).into_iter().zip(steps) {
            col.coef.push(step);
        }
    }
    super::paths::axes(first.dim.len());
}

fn pack_fam_bucket(mut items: Vec<Fam>, primary_side: usize) -> (Vec<Fam>, bool) {
    if items.len() < 2 {
        return (items, false);
    }
    items.sort_unstable_by_key(|f| fam_sort_key(f, primary_side));
    let mut out = Vec::with_capacity(items.len());
    let mut merged_any = false;
    let mut i = 0;
    while i < items.len() {
        if i + 1 >= items.len() {
            out.push(items[i].clone());
            break;
        }
        let Some((step, clean_pair)) = step_between_fams(&items[i], &items[i + 1]) else {
            out.push(items[i].clone());
            i += 1;
            continue;
        };
        let mut count = 2usize;
        while i + count < items.len() {
            if step_between_fams(&items[i + count - 1], &items[i + count])
                .is_some_and(|(next_step, _)| next_step == step)
            {
                count += 1;
            } else {
                break;
            }
        }
        if count >= 3 || clean_pair {
            let mut base = items[i].clone();
            append_axis_fam(&mut base, count as u64, &step);
            out.push(base);
            merged_any = true;
            i += count;
        } else {
            out.push(items[i].clone());
            i += 1;
        }
    }
    (out, merged_any)
}

/// Multi-level affine packing of open or resolved families across both endpoint orders.
pub(super) fn bundle_families(fams: Vec<Fam>) -> Vec<Fam> {
    if fams.len() < 2 {
        return fams.into_iter().map(normalize_fam).collect();
    }
    let mut current: Vec<Fam> = fams.into_iter().map(normalize_fam).collect();
    for primary_side in [1usize, 0usize] {
        loop {
            if current.len() < 2 {
                break;
            }
            let mut buckets: BTreeMap<FamLayoutKey, Vec<Fam>> = BTreeMap::new();
            for fam in current {
                buckets.entry(fam_layout_key(&fam)).or_default().push(fam);
            }
            let mut next = Vec::new();
            let mut changed = false;
            for (_, bucket) in buckets {
                let (packed, did_merge) = pack_fam_bucket(bucket, primary_side);
                changed |= did_merge;
                next.extend(packed);
            }
            current = next;
            if !changed {
                break;
            }
        }
    }
    current
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct ExitLayoutKey {
    port: String,
    dim: Vec<u64>,
    b_sig: EndSig,
    coefs: Vec<Vec<i64>>,
}

fn exit_columns(e: &ExitRun) -> Vec<(&AffN, bool)> {
    let mut cols = vec![(&e.cell, true), (&e.bit, false)];
    if let Some(cell) = &e.b.cell {
        cols.push((cell, true));
    }
    for comp in &e.b.comps {
        cols.push((comp, true));
    }
    cols.push((&e.b.pin, false));
    cols
}

fn exit_columns_mut(e: &mut ExitRun) -> Vec<&mut AffN> {
    let mut cols = vec![&mut e.cell, &mut e.bit];
    if let Some(cell) = &mut e.b.cell {
        cols.push(cell);
    }
    for comp in &mut e.b.comps {
        cols.push(comp);
    }
    cols.push(&mut e.b.pin);
    cols
}

fn exit_layout_key(e: &ExitRun) -> ExitLayoutKey {
    ExitLayoutKey {
        port: e.port.clone(),
        dim: e.dim.clone(),
        b_sig: end_sig(&e.b),
        coefs: exit_columns(e)
            .into_iter()
            .map(|(c, _)| c.coef.clone())
            .collect(),
    }
}

fn exit_sort_key(e: &ExitRun, by_dest: bool) -> Vec<i64> {
    let mut key = Vec::new();
    if by_dest {
        if let Some(cell) = &e.b.cell {
            key.push(cell.base);
        }
        for comp in &e.b.comps {
            key.push(comp.base);
        }
        key.push(e.b.pin.base);
        key.push(e.cell.base);
        key.push(e.bit.base);
    } else {
        key.push(e.cell.base);
        key.push(e.bit.base);
        if let Some(cell) = &e.b.cell {
            key.push(cell.base);
        }
        for comp in &e.b.comps {
            key.push(comp.base);
        }
        key.push(e.b.pin.base);
    }
    key
}

fn step_between_exits(a: &ExitRun, b: &ExitRun) -> Option<(Vec<i64>, bool)> {
    let ca = exit_columns(a);
    let cb = exit_columns(b);
    let mut steps = Vec::with_capacity(ca.len());
    let mut any_non_zero = false;
    let mut clean_pair = true;
    for ((xa, is_cell), (xb, _)) in ca.into_iter().zip(cb) {
        let diff = xb.base.checked_sub(xa.base)?;
        any_non_zero |= diff != 0;
        if is_cell && diff.unsigned_abs() > 4 {
            clean_pair = false;
        }
        steps.push(diff);
    }
    any_non_zero.then_some((steps, clean_pair))
}

fn append_axis_exit(first: &mut ExitRun, count: u64, steps: &[i64]) {
    let reuse = first.dim.len() == 1 && first.dim[0] == 1;
    if reuse {
        first.dim[0] = count;
        for (col, &step) in exit_columns_mut(first).into_iter().zip(steps) {
            col.coef[0] = step;
        }
    } else {
        first.dim.push(count);
        for (col, &step) in exit_columns_mut(first).into_iter().zip(steps) {
            col.coef.push(step);
        }
    }
}

fn pack_exit_bucket(mut items: Vec<ExitRun>, by_dest: bool) -> (Vec<ExitRun>, bool) {
    if items.len() < 2 {
        return (items, false);
    }
    items.sort_unstable_by_key(|e| exit_sort_key(e, by_dest));
    let mut out = Vec::with_capacity(items.len());
    let mut merged_any = false;
    let mut i = 0;
    while i < items.len() {
        if i + 1 >= items.len() {
            out.push(items[i].clone());
            break;
        }
        let Some((step, clean_pair)) = step_between_exits(&items[i], &items[i + 1]) else {
            out.push(items[i].clone());
            i += 1;
            continue;
        };
        let mut count = 2usize;
        while i + count < items.len() {
            if step_between_exits(&items[i + count - 1], &items[i + count])
                .is_some_and(|(next_step, _)| next_step == step)
            {
                count += 1;
            } else {
                break;
            }
        }
        if count >= 3 || clean_pair {
            let mut base = items[i].clone();
            append_axis_exit(&mut base, count as u64, &step);
            out.push(base);
            merged_any = true;
            i += count;
        } else {
            out.push(items[i].clone());
            i += 1;
        }
    }
    (out, merged_any)
}

/// Pack 1D/2D exit runs into multi-axis exit runs across destination and source progressions.
pub(super) fn bundle_exits(exits: Vec<ExitRun>) -> Vec<ExitRun> {
    if exits.len() < 2 {
        return exits.into_iter().map(normalize_exit).collect();
    }
    let mut current: Vec<ExitRun> = exits.into_iter().map(normalize_exit).collect();
    for by_dest in [true, false] {
        loop {
            if current.len() < 2 {
                break;
            }
            let mut buckets: BTreeMap<ExitLayoutKey, Vec<ExitRun>> = BTreeMap::new();
            for exit in current {
                buckets
                    .entry(exit_layout_key(&exit))
                    .or_default()
                    .push(exit);
            }
            let mut next = Vec::new();
            let mut changed = false;
            for (_, bucket) in buckets {
                let (packed, did_merge) = pack_exit_bucket(bucket, by_dest);
                changed |= did_merge;
                next.extend(packed);
            }
            current = next;
            if !changed {
                break;
            }
        }
    }
    current
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

fn lcm_u64(a: u64, b: u64) -> Option<u64> {
    if a == 0 || b == 0 {
        return Some(0);
    }
    (a / gcd_u64(a, b)).checked_mul(b)
}

/// Exact `O(volume)` occupancy bitset for a shared donor family box `0..dim`.
/// Allocated lazily only when a family receives more than one disjoint panel claim.
pub(crate) struct ClaimBitmap {
    dim: Vec<u64>,
    strides: Vec<usize>,
    words: Vec<u64>,
}

impl ClaimBitmap {
    pub(crate) fn new(dim: &[u64]) -> Option<Self> {
        const MAX_BITS: usize = 67_108_864;
        if dim.is_empty() || dim.contains(&0) {
            return None;
        }
        let mut strides = vec![1usize; dim.len()];
        let mut total = 1usize;
        for axis in (0..dim.len()).rev() {
            strides[axis] = total;
            total = total.checked_mul(usize::try_from(dim[axis]).ok()?)?;
            if total > MAX_BITS {
                return None;
            }
        }
        Some(Self {
            dim: dim.to_vec(),
            strides,
            words: vec![0u64; total.div_ceil(64)],
        })
    }

    fn visit_indices(
        dim: &[u64],
        strides: &[usize],
        b: &StridedBox,
        mut f: impl FnMut(usize) -> bool,
    ) -> Option<bool> {
        const MAX_BOX_VOLUME: usize = 65_536;
        let rank = dim.len();
        if b.origin.len() != rank || b.stride.len() != rank || b.count.len() != rank {
            return None;
        }
        if b.count.contains(&0) {
            return Some(true);
        }
        let mut vol = 1usize;
        let mut base_idx = 0usize;
        let mut step_idx = vec![0usize; rank];
        for a in 0..rank {
            let c = usize::try_from(b.count[a]).ok()?;
            vol = vol.checked_mul(c)?;
            if vol > MAX_BOX_VOLUME {
                return None;
            }
            let st = if b.count[a] <= 1 { 1 } else { b.stride[a] };
            let last = b.origin[a].checked_add(st.checked_mul(b.count[a] - 1)?)?;
            if last >= dim[a] {
                return None;
            }
            base_idx += (b.origin[a] as usize) * strides[a];
            step_idx[a] = (st as usize) * strides[a];
        }
        let mut coords = vec![0u64; rank];
        let mut idx = base_idx;
        for _ in 0..vol {
            if !f(idx) {
                return Some(false);
            }
            for a in (0..rank).rev() {
                coords[a] += 1;
                if coords[a] < b.count[a] {
                    idx += step_idx[a];
                    break;
                }
                idx -= ((b.count[a] - 1) as usize) * step_idx[a];
                coords[a] = 0;
            }
        }
        Some(true)
    }

    pub(super) fn is_disjoint(&self, boxes: &[StridedBox]) -> Option<bool> {
        for b in boxes {
            if !Self::visit_indices(&self.dim, &self.strides, b, |idx| {
                (self.words[idx >> 6] & (1u64 << (idx & 63))) == 0
            })? {
                return Some(false);
            }
        }
        Some(true)
    }

    pub(super) fn insert(&mut self, b: &StridedBox) -> bool {
        let words = &mut self.words;
        Self::visit_indices(&self.dim, &self.strides, b, |idx| {
            words[idx >> 6] |= 1u64 << (idx & 63);
            true
        }) == Some(true)
    }

    /// Mark every grid point in the image of an arbitrary affine projection `proj` (`proj.cols`
    /// mapping `0..proj.dim` into `0..self.dim`), including diagonal or coupled-radix slices.
    pub(crate) fn mark_family(&mut self, proj: &fabric_model::affine::FamilyN) -> bool {
        const MAX_PROJ_POINTS: usize = 67_108_864;
        let rank = self.dim.len();
        if proj.cols.len() != rank {
            return false;
        }
        if proj.dim.contains(&0) {
            return true;
        }
        let mut vol = 1usize;
        for &d in &proj.dim {
            let Some(c) = usize::try_from(d).ok().and_then(|c| vol.checked_mul(c)) else {
                return false;
            };
            if c > MAX_PROJ_POINTS {
                return false;
            }
            vol = c;
        }
        let p_rank = proj.dim.len();
        let mut coord = vec![0u64; p_rank];
        let mut cur: Vec<i64> = proj.cols.iter().map(|c| c.base).collect();
        for _ in 0..vol {
            let mut idx = 0usize;
            for a in 0..rank {
                let Ok(u) = u64::try_from(cur[a]) else {
                    return false;
                };
                if u >= self.dim[a] {
                    return false;
                }
                idx += (u as usize) * self.strides[a];
            }
            self.words[idx >> 6] |= 1u64 << (idx & 63);
            for j in (0..p_rank).rev() {
                coord[j] += 1;
                if coord[j] < proj.dim[j] {
                    for a in 0..rank {
                        let step = proj.cols[a].coef.get(j).copied().unwrap_or(0);
                        let Some(next) = cur[a].checked_add(step) else {
                            return false;
                        };
                        cur[a] = next;
                    }
                    break;
                }
                let span = (proj.dim[j] - 1) as i128;
                for a in 0..rank {
                    let step = proj.cols[a].coef.get(j).copied().unwrap_or(0) as i128;
                    let Ok(next) = i64::try_from(cur[a] as i128 - step * span) else {
                        return false;
                    };
                    cur[a] = next;
                }
                coord[j] = 0;
            }
        }
        true
    }

    pub(crate) fn all_claimed(&self) -> bool {
        let Some(total) = self
            .strides
            .first()
            .and_then(|&s| s.checked_mul(usize::try_from(*self.dim.first()?).ok()?))
        else {
            return false;
        };
        if total == 0 {
            return true;
        }
        let full_words = total >> 6;
        if self.words[..full_words].iter().any(|&w| w != u64::MAX) {
            return false;
        }
        let rem = total & 63;
        if rem == 0 {
            true
        } else {
            let mask = (1u64 << rem) - 1;
            (self.words[full_words] & mask) == mask
        }
    }

    /// Extract all unclaimed (`0`) coordinates in `0..self.dim` as coalesced unit-stride `BoxN`s.
    pub(crate) fn unclaimed_boxes(&self) -> Option<Vec<BoxN>> {
        const MAX_RAW_SEGMENTS: usize = 4_000_000;
        let rank = self.dim.len();
        let inner = usize::try_from(*self.dim.last()?).ok()?;
        let total = self.strides[0].checked_mul(usize::try_from(self.dim[0]).ok()?)?;
        let outer_rows = total / inner;
        let is_claimed = |idx: usize| (self.words[idx >> 6] & (1u64 << (idx & 63))) != 0;
        let row_uniform = |start: usize, len: usize, want_one: bool| -> bool {
            let fill = if want_one { u64::MAX } else { 0 };
            let end = start + len;
            let w0 = start >> 6;
            let w1 = (end - 1) >> 6;
            if w0 == w1 {
                let bits = end - start;
                let mask = if bits == 64 {
                    u64::MAX
                } else {
                    ((1u64 << bits) - 1) << (start & 63)
                };
                return (self.words[w0] & mask) == (fill & mask);
            }
            let first_mask = u64::MAX << (start & 63);
            if (self.words[w0] & first_mask) != (fill & first_mask) {
                return false;
            }
            for w in (w0 + 1)..w1 {
                if self.words[w] != fill {
                    return false;
                }
            }
            let end_rem = end & 63;
            let last_mask = if end_rem == 0 {
                u64::MAX
            } else {
                (1u64 << end_rem) - 1
            };
            (self.words[w1] & last_mask) == (fill & last_mask)
        };

        let mut out: Vec<BoxN> = Vec::new();
        let mut prefix = vec![0u64; rank.saturating_sub(1)];
        for row in 0..outer_rows {
            let row_base = row * inner;
            if row_uniform(row_base, inner, true) {
                continue;
            }
            let mut rem = row;
            for a in (0..rank.saturating_sub(1)).rev() {
                let d = self.dim[a] as usize;
                prefix[a] = (rem % d) as u64;
                rem /= d;
            }
            if row_uniform(row_base, inner, false) {
                if rank >= 2 {
                    if let Some((plo, psz)) = out.last_mut() {
                        if psz[rank - 1] == inner as u64
                            && plo[rank - 1] == 0
                            && (0..rank - 2).all(|k| plo[k] == prefix[k] && psz[k] == 1)
                            && plo[rank - 2] + psz[rank - 2] == prefix[rank - 2]
                        {
                            psz[rank - 2] += 1;
                            continue;
                        }
                    }
                }
                if out.len() >= MAX_RAW_SEGMENTS {
                    return None;
                }
                let mut lo = Vec::with_capacity(rank);
                lo.extend_from_slice(&prefix);
                lo.push(0);
                let mut sz = vec![1u64; rank];
                sz[rank - 1] = inner as u64;
                out.push((lo, sz));
                continue;
            }
            let mut col = 0usize;
            while col < inner {
                if is_claimed(row_base + col) {
                    col += 1;
                    continue;
                }
                let start = col;
                col += 1;
                while col < inner && !is_claimed(row_base + col) {
                    col += 1;
                }
                if out.len() >= MAX_RAW_SEGMENTS {
                    return None;
                }
                let mut lo = Vec::with_capacity(rank);
                lo.extend_from_slice(&prefix);
                lo.push(start as u64);
                let mut sz = vec![1u64; rank];
                sz[rank - 1] = (col - start) as u64;
                out.push((lo, sz));
            }
        }

        for axis in (0..rank).rev() {
            if out.len() < 2 {
                break;
            }
            out.sort_by(|(la, sa), (lb, sb)| {
                for k in 0..rank {
                    if k != axis {
                        match la[k].cmp(&lb[k]).then_with(|| sa[k].cmp(&sb[k])) {
                            std::cmp::Ordering::Equal => {}
                            ord => return ord,
                        }
                    }
                }
                la[axis].cmp(&lb[axis])
            });
            let mut merged: Vec<BoxN> = Vec::with_capacity(out.len());
            for (lo, sz) in out {
                if let Some((plo, psz)) = merged.last_mut() {
                    let same_other =
                        (0..rank).all(|k| k == axis || (plo[k] == lo[k] && psz[k] == sz[k]));
                    if same_other && plo[axis] + psz[axis] == lo[axis] {
                        psz[axis] += sz[axis];
                        continue;
                    }
                }
                merged.push((lo, sz));
            }
            out = merged;
        }
        Some(out)
    }
}

/// Fast, exact sufficient test for disjointness of two strided sub-boxes of the same family box.
pub(super) fn strided_boxes_disjoint(a: &StridedBox, b: &StridedBox) -> bool {
    if a.count.len() != b.count.len() {
        return false;
    }
    for k in 0..a.count.len() {
        if a.count[k] == 0 || b.count[k] == 0 {
            return true;
        }
        let a_hi = a.origin[k].saturating_add(a.stride[k].saturating_mul(a.count[k] - 1));
        let b_hi = b.origin[k].saturating_add(b.stride[k].saturating_mul(b.count[k] - 1));
        if a_hi < b.origin[k] || b_hi < a.origin[k] {
            return true;
        }
        let g = gcd_u64(a.stride[k], b.stride[k]);
        if g > 1 && a.origin[k].abs_diff(b.origin[k]) % g != 0 {
            return true;
        }
    }
    false
}

/// Exact complement of multiple axis-aligned `StridedBox`es in `0..dim` by partitioning into
/// stride-residue classes and running unit-stride rectangle subtraction (`affine::subtract`).
pub(super) fn subtract_strided_many(dim: &[u64], taken: &[StridedBox]) -> Option<Vec<StridedBox>> {
    const MAX_RESIDUE_CLASSES: u64 = 64;
    let rank = dim.len();
    if dim.contains(&0) {
        return Some(Vec::new());
    }
    let mut moduli = vec![1u64; rank];
    for b in taken {
        if b.origin.len() != rank || b.stride.len() != rank || b.count.len() != rank {
            return None;
        }
        if b.count.contains(&0) {
            continue;
        }
        for axis in 0..rank {
            let s = if b.count[axis] <= 1 {
                1
            } else {
                b.stride[axis]
            };
            if s == 0 {
                return None;
            }
            moduli[axis] = lcm_u64(moduli[axis], s)?;
        }
    }
    let total_classes = moduli
        .iter()
        .try_fold(1u64, |acc, &m| acc.checked_mul(m))
        .filter(|&c| c <= MAX_RESIDUE_CLASSES)?;

    let mut out = Vec::new();
    let mut residue = vec![0u64; rank];
    for _ in 0..total_classes {
        let mut q_dim = Vec::with_capacity(rank);
        let mut non_empty = true;
        for axis in 0..rank {
            if residue[axis] >= dim[axis] {
                non_empty = false;
                break;
            }
            q_dim.push((dim[axis] - 1 - residue[axis]) / moduli[axis] + 1);
        }
        if non_empty {
            let mut unit_boxes: Vec<BoxN> = Vec::with_capacity(taken.len());
            for b in taken {
                if b.count.contains(&0) {
                    continue;
                }
                let mut q_lo = Vec::with_capacity(rank);
                let mut q_cnt = Vec::with_capacity(rank);
                let mut hits = true;
                for axis in 0..rank {
                    let x0 = b.origin[axis];
                    let l = moduli[axis];
                    let r = residue[axis];
                    let c = b.count[axis];
                    if c == 1 {
                        if x0 >= dim[axis] {
                            return None;
                        }
                        if x0 % l != r {
                            hits = false;
                            break;
                        }
                        q_lo.push((x0 - r) / l);
                        q_cnt.push(1);
                    } else {
                        let s = b.stride[axis];
                        let rem = (r + l - (x0 % l)) % l;
                        if rem % s != 0 {
                            hits = false;
                            break;
                        }
                        let t0 = rem / s;
                        if t0 >= c {
                            hits = false;
                            break;
                        }
                        let m = l / s;
                        let u_cnt = (c - 1 - t0) / m + 1;
                        let first_x = x0.checked_add(rem)?;
                        let last_x = first_x.checked_add(l.checked_mul(u_cnt - 1)?)?;
                        if last_x >= dim[axis] {
                            return None;
                        }
                        q_lo.push((first_x - r) / l);
                        q_cnt.push(u_cnt);
                    }
                }
                if hits {
                    unit_boxes.push((q_lo, q_cnt));
                }
            }
            for (lo, size) in subtract(&q_dim, &unit_boxes) {
                if size.contains(&0) {
                    continue;
                }
                let origin = (0..rank).map(|a| residue[a] + moduli[a] * lo[a]).collect();
                let stride = (0..rank)
                    .map(|a| if size[a] <= 1 { 1 } else { moduli[a] })
                    .collect();
                out.push(StridedBox {
                    origin,
                    stride,
                    count: size,
                });
            }
        }
        for axis in (0..rank).rev() {
            residue[axis] += 1;
            if residue[axis] < moduli[axis] {
                break;
            }
            residue[axis] = 0;
        }
    }
    Some(out)
}
