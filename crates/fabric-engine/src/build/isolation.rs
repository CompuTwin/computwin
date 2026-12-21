//! Plane contracts on the term track (RT-ARCH-1018, construct T10): the fold that judges a
//! contract over planes without a flat `FabricDef`.
//!
//! A plane is a layer of the [`JTerm`] hierarchy (its own edges over the shared vertices; an
//! endpoint is a member). The connected-plane count of every endpoint pair, the pairs below the
//! contract's minimum, and what the loss of one element costs (`pairs_by_lost`, `pairs_below_min`,
//! `max_lost`) come from the joint summary: groups keyed by each endpoint's component per layer,
//! with the failure as extra layers (see `term_graph::connectivity_joint`). Nothing here lists
//! placements: the failed element is a set of addresses, and only the terms on its path to the
//! root are recomputed.
//!
//! The per-element enumeration of a caller still lists elements; the production caller groups
//! them by context and segment class (RT-ARCH-1018, layer L3) and calls [`judge`] once per class.
use crate::term_graph::connectivity::Addr;
use crate::term_graph::connectivity_joint::{JTerm, JointEngine};
use std::collections::BTreeMap;

/// What losing one element (a switch, or a cable, assembly or lane) costs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ElementCut {
    /// The addresses that fail together (a switch is all its vertices).
    pub failing: Vec<Addr>,
    /// Pairs that lose at least one plane.
    pub pairs_affected: u128,
    /// Pairs that lose `lost` planes, by `lost`.
    pub pairs_by_lost: BTreeMap<u32, u128>,
    /// Pairs connected in at least `min_planes` planes that fall below it.
    pub pairs_below_min: u128,
    pub max_lost: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Judgement {
    pub pairs: u128,
    pub min_connected: u32,
    pub max_connected: u32,
    /// Pairs connected in fewer than `min_planes` planes, by connected count.
    pub below_min: BTreeMap<u32, u128>,
    /// One entry per element given, in order.
    pub cuts: Vec<ElementCut>,
}

/// Judge the contract over `planes` layers of `terms` (rooted at `root`) for the minimum
/// `min_planes`, and the loss of each element of `failures` (each a set of addresses that fail
/// together).
pub fn judge(
    terms: &[JTerm],
    planes: usize,
    root: usize,
    min_planes: u32,
    failures: &[Vec<Addr>],
) -> Judgement {
    let mut engine = JointEngine::default();
    let base = engine.summarize(terms, planes, root, &[]);
    let by_layers = base.pairs_by_layers();
    let mut out = Judgement {
        pairs: by_layers.values().sum(),
        min_connected: by_layers.keys().next().copied().unwrap_or(0),
        max_connected: by_layers.keys().next_back().copied().unwrap_or(0),
        ..Judgement::default()
    };
    for (&connected, &pairs) in &by_layers {
        if connected < min_planes {
            out.below_min.insert(connected, pairs);
        }
    }
    for failing in failures {
        let summary = engine.summarize_with_failure(terms, planes, root, failing);
        let mut cut = ElementCut {
            failing: failing.clone(),
            pairs_affected: 0,
            pairs_by_lost: BTreeMap::new(),
            pairs_below_min: 0,
            max_lost: 0,
        };
        for (&(before, after), &pairs) in &summary.pairs_by_change(planes) {
            if after >= before {
                continue;
            }
            let lost = before - after;
            cut.pairs_affected += pairs;
            *cut.pairs_by_lost.entry(lost).or_default() += pairs;
            cut.max_lost = cut.max_lost.max(lost);
            if before >= min_planes && after < min_planes {
                cut.pairs_below_min += pairs;
            }
        }
        out.cuts.push(cut);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// A family of alike elements, one per cell of a run

/// The loss of one element of each cell of a run, summed over the cells, without judging every
/// cell: the cells within `margin` of the run's ends are judged one by one, and in between the
/// result is a polynomial in the cell index of degree at most 2 (a lost-pair count is a sum of
/// products of two terms, each affine in the index once the prefix and the suffix are longer than
/// the transient), fitted from four samples inside the stable region, summed in closed form, and
/// refused by name when the fourth sample disagrees.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FamilyTotals {
    pub cells: u128,
    pub pairs_affected: u128,
    pub pairs_by_lost: BTreeMap<u32, u128>,
    pub pairs_below_min: u128,
    pub max_lost: u32,
    /// How many cells were judged (independent of the run length once it is long enough).
    pub judged: u64,
}

impl FamilyTotals {
    fn add_cut(&mut self, cut: &ElementCut) {
        self.cells += 1;
        self.pairs_affected += cut.pairs_affected;
        for (lost, pairs) in &cut.pairs_by_lost {
            *self.pairs_by_lost.entry(*lost).or_default() += pairs;
        }
        self.pairs_below_min += cut.pairs_below_min;
        self.max_lost = self.max_lost.max(cut.max_lost);
    }
}

/// The degree bound failed: the cells in the stable region do not lie on a quadratic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DegreeBoundViolated {
    pub quantity: &'static str,
    pub samples: [i128; 4],
}

impl std::fmt::Display for DegreeBoundViolated {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the {} of the cells of a run is not a quadratic in the cell index (samples {:?}): \
             the run's structure is not one the closed form covers",
            self.quantity, self.samples
        )
    }
}

impl std::error::Error for DegreeBoundViolated {}

/// `sum_{t < n} v(t)` for `v` through four samples `v(0..4)` that must lie on a quadratic.
fn quadratic_sum(
    samples: [i128; 4],
    n: u128,
    quantity: &'static str,
) -> Result<i128, DegreeBoundViolated> {
    let [v0, v1, v2, v3] = samples;
    let (d1, d2) = (v1 - v0, v2 - 2 * v1 + v0);
    // The fourth sample is the cross-check: the third difference must vanish.
    if v3 - 3 * v2 + 3 * v1 - v0 != 0 {
        return Err(DegreeBoundViolated { quantity, samples });
    }
    let n = n as i128;
    let c2 = n * (n - 1) / 2;
    let c3 = n * (n - 1) * (n - 2) / 6;
    Ok(n * v0 + c2 * d1 + c3 * d2)
}

/// Judge the element of each cell `lo..hi` of a run: `failing(k)` is the set of addresses that
/// fail together in cell `k`. `margin` cells at each end are judged one by one (and every cell of
/// a run too short for a stable region).
pub fn judge_family(
    terms: &[JTerm],
    planes: usize,
    root: usize,
    min_planes: u32,
    cells: (u64, u64),
    margin: u64,
    failing: &dyn Fn(u64) -> Vec<Addr>,
) -> Result<FamilyTotals, DegreeBoundViolated> {
    let (lo, hi) = cells;
    let mut totals = FamilyTotals::default();
    let judge_cell = |k: u64| -> ElementCut {
        judge(terms, planes, root, min_planes, &[failing(k)])
            .cuts
            .remove(0)
    };
    let len = hi.saturating_sub(lo);
    if len < 2 * margin + 4 {
        for k in lo..hi {
            totals.add_cut(&judge_cell(k));
            totals.judged += 1;
        }
        return Ok(totals);
    }
    for k in (lo..lo + margin).chain(hi - margin..hi) {
        totals.add_cut(&judge_cell(k));
        totals.judged += 1;
    }
    let (start, count) = (lo + margin, len - 2 * margin);
    let samples: Vec<ElementCut> = (0..4).map(|t| judge_cell(start + t)).collect();
    totals.judged += 4;
    let series = |f: &dyn Fn(&ElementCut) -> i128| -> [i128; 4] {
        [
            f(&samples[0]),
            f(&samples[1]),
            f(&samples[2]),
            f(&samples[3]),
        ]
    };
    let n = u128::from(count);
    totals.cells += n;
    totals.pairs_affected +=
        quadratic_sum(series(&|c| c.pairs_affected as i128), n, "pairs affected")? as u128;
    totals.pairs_below_min += quadratic_sum(
        series(&|c| c.pairs_below_min as i128),
        n,
        "pairs below the minimum",
    )? as u128;
    let lost_keys: std::collections::BTreeSet<u32> = samples
        .iter()
        .flat_map(|c| c.pairs_by_lost.keys().copied())
        .collect();
    for lost in lost_keys {
        let sum = quadratic_sum(
            series(&|c| c.pairs_by_lost.get(&lost).copied().unwrap_or(0) as i128),
            n,
            "pairs losing planes",
        )?;
        *totals.pairs_by_lost.entry(lost).or_default() += sum as u128;
    }
    totals.max_lost = totals
        .max_lost
        .max(samples.iter().map(|c| c.max_lost).max().unwrap_or(0));
    Ok(totals)
}
