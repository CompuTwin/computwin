//! Physical SQLite layout for exact repeated ranks in the existing resolution fact.
use crate::verilog_resolution::{CandidateOutcome, ResolutionEvidence};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{cmp::Ordering, collections::BTreeMap};

#[cfg(test)]
const FACT: &str = "packed_device_objective_ranks";
const DEVICE: &str = "RT_PREFERRED_DEVICE";
const STOCK: &str = "RT_PREFERRED_CABLE_STOCK";
const ROUTE: &str = "RT_PREFERRED_ROUTE";
const RACK: &str = "RT_PREFERRED_RACK_U";
const FIXED_STOCK_RANKS: &str = "fixed_stock_ranks";

mod stock;
pub(crate) use stock::{Builder as StockRankBuilder, StockRanks};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TileRun {
    ranks: Vec<u64>,
    count: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TileRanks {
    tile_runs: Vec<TileRun>,
}

impl TileRanks {
    fn from_tiles(tiles: &[(Vec<u64>, u128)]) -> Result<Self> {
        ensure!(!tiles.is_empty(), "folded tile ranks must be nonempty");
        let mut total = 0u128;
        let mut tile_runs = Vec::with_capacity(tiles.len());
        for (ranks, count) in tiles {
            ensure!(
                !ranks.is_empty() && *count >= 1,
                "folded rank tile must be nonempty with positive count"
            );
            let span = count
                .checked_mul(ranks.len() as u128)
                .context("folded rank tile length overflow")?;
            total = total
                .checked_add(span)
                .context("folded rank total length overflow")?;
            tile_runs.push(TileRun {
                ranks: ranks.clone(),
                count: count.to_string(),
            });
        }
        Ok(Self { tile_runs })
    }

    fn validate(&self) -> Result<Vec<(Vec<u64>, u128)>> {
        ensure!(
            !self.tile_runs.is_empty(),
            "folded tile ranks must be nonempty"
        );
        let mut total = 0u128;
        let mut out = Vec::with_capacity(self.tile_runs.len());
        for run in &self.tile_runs {
            ensure!(!run.ranks.is_empty(), "folded rank tile must be nonempty");
            ensure!(
                !run.count.is_empty()
                    && run.count.bytes().all(|b| b.is_ascii_digit())
                    && !run.count.starts_with('0'),
                "folded rank tile count must be a positive canonical decimal integer"
            );
            let count = run
                .count
                .parse::<u128>()
                .context("folded rank tile count overflows u128")?;
            let span = count
                .checked_mul(run.ranks.len() as u128)
                .context("folded rank tile length overflow")?;
            total = total
                .checked_add(span)
                .context("folded rank total length overflow")?;
            out.push((run.ranks.clone(), count));
        }
        Ok(out)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RepeatedRanks {
    count: usize,
    ranks: Vec<u64>,
}

impl RepeatedRanks {
    fn validate(&self) -> Result<()> {
        ensure!(
            self.count >= 2
                && !self.ranks.is_empty()
                && self.count.checked_mul(self.ranks.len()).is_some(),
            "invalid repeated device rank count or period"
        );
        Ok(())
    }

    fn len(&self) -> usize {
        self.count * self.ranks.len()
    }
}

fn for_each_axis(
    resolution: &mut Value,
    mut visit: impl FnMut(usize, usize, bool, Option<&str>, &mut Value) -> Result<()>,
) -> Result<()> {
    let objectives: Vec<Option<String>> = resolution
        .get("objectives")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|objective| objective.as_str().map(str::to_owned))
        .collect();
    for (candidate, verdict) in resolution
        .get_mut("candidates")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let feasible = verdict["feasible"].as_bool() == Some(true);
        for (axis, ranks) in verdict
            .get_mut("objective_ranks")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .enumerate()
        {
            visit(
                candidate,
                axis,
                feasible,
                objectives.get(axis).and_then(Option::as_deref),
                ranks,
            )?;
        }
    }
    Ok(())
}

type Repeats = BTreeMap<(usize, usize), RepeatedRanks>;
type TileMap = BTreeMap<(usize, usize), Vec<(Vec<u64>, u128)>>;

struct HeldStock {
    axis: usize,
    shared: bool,
    ranks: stock::Validated,
}

fn shared_stock_axis(resolution: &Value) -> Option<usize> {
    let objectives = resolution["objectives"].as_array()?;
    if objectives.len() < 2
        && !resolution["candidates"]
            .as_array()
            .is_some_and(|rows| rows.len() > 1)
    {
        return None;
    }
    let mut stock_axis = None;
    for (idx, obj) in objectives.iter().enumerate() {
        let s = obj.as_str()?;
        if s == STOCK {
            if stock_axis.is_some() {
                return None;
            }
            stock_axis = Some(idx);
        }
    }
    stock_axis
}

fn verify_shared_axis_shape(resolution: &Value, axis: usize) -> Result<()> {
    let objectives_len = resolution["objectives"]
        .as_array()
        .map(Vec::len)
        .context("missing resolution objectives")?;
    let candidates = resolution["candidates"]
        .as_array()
        .context("missing route candidates")?;
    ensure!(
        candidates.iter().any(|row| row["feasible"] == true)
            && candidates.iter().all(|row| {
                if row["feasible"] == true {
                    row["objective_ranks"].as_array().is_some_and(|ranks| {
                        ranks.len() == objectives_len
                            && ranks[axis].as_array().is_some_and(Vec::is_empty)
                    })
                } else {
                    row["objective_ranks"].is_null()
                }
            }),
        "fixed installed stock ranks require a shared axis on every feasible route candidate"
    );
    Ok(())
}

fn extract(resolution: &mut Value) -> Result<(Repeats, TileMap, Option<HeldStock>)> {
    let mut repeats = Repeats::new();
    let mut tiles = TileMap::new();
    let mut stock_ranks = None;
    if let Some(program) = resolution
        .as_object_mut()
        .and_then(|fields| fields.remove(FIXED_STOCK_RANKS))
    {
        let axis = shared_stock_axis(resolution)
            .context("fixed installed stock ranks require a shared stock objective")?;
        verify_shared_axis_shape(resolution, axis)?;
        let ranks: StockRanks = serde_json::from_value(program)?;
        stock_ranks = Some(HeldStock {
            axis,
            shared: true,
            ranks: ranks.validate()?,
        });
    }
    let fixed_stock = resolution["objectives"] == serde_json::json!([STOCK])
        && resolution["candidates"]
            .as_array()
            .is_some_and(|rows| rows.len() == 1)
        && resolution["candidates"][0]["objective_ranks"]
            .as_array()
            .is_some_and(|axes| axes.len() == 1);
    for_each_axis(resolution, |candidate, axis, feasible, objective, ranks| {
        if ranks.is_object() {
            if ranks.get("stock_sequence").is_some() {
                ensure!(
                    stock_ranks.is_none() && fixed_stock && feasible && candidate == 0 && axis == 0,
                    "scoped installed stock ranks require one feasible fixed candidate"
                );
                let held: StockRanks = serde_json::from_value(ranks.take())?;
                stock_ranks = Some(HeldStock {
                    axis,
                    shared: false,
                    ranks: held.validate()?,
                });
            } else if ranks.get("tile_runs").is_some() {
                ensure!(
                    feasible && matches!(objective, Some(RACK | ROUTE)),
                    "folded tile ranks require a feasible rack or route objective"
                );
                let tile_ranks: TileRanks =
                    serde_json::from_value(ranks.take()).context("invalid folded tile ranks")?;
                tiles.insert((candidate, axis), tile_ranks.validate()?);
            } else {
                ensure!(
                    feasible && objective == Some(DEVICE),
                    "repeated ranks require a feasible device objective"
                );
                let repeated: RepeatedRanks = serde_json::from_value(ranks.take())
                    .context("invalid repeated device ranks")?;
                repeated.validate()?;
                repeats.insert((candidate, axis), repeated);
            }
            *ranks = Value::Array(Vec::new());
        }
        Ok(())
    })?;
    Ok((repeats, tiles, stock_ranks))
}

/// Check and detect the physical layout without expanding rank arrays.
#[cfg(test)]
fn validate_layout(text: &str) -> Result<bool> {
    let mut value: Value = serde_json::from_str(text)?;
    let (repeats, tiles, stock) = extract(&mut value)?;
    let packed = !repeats.is_empty();
    if packed || !tiles.is_empty() || stock.is_some() {
        serde_json::from_value::<ResolutionEvidence>(value)?;
    }
    Ok(packed)
}

/// Preserve the scoped stock sequence and folded tile runs compact in loaded models.
/// The legacy device projection still returns the original JSON arrays.
#[cfg(test)]
fn project(mut value: Value, producer: &mut BTreeMap<String, Value>) -> Result<Value> {
    let (repeats, tiles, stock) = extract(&mut value)?;
    if !repeats.is_empty() {
        producer.insert(FACT.to_owned(), Value::Bool(true));
    }
    for ((candidate, axis), repeated) in repeats {
        let mut ranks = Vec::new();
        ranks
            .try_reserve_exact(repeated.len())
            .context("the public device objective ranks cannot fit in memory")?;
        for _ in 0..repeated.count {
            ranks.extend(repeated.ranks.iter().copied().map(Value::from));
        }
        value["candidates"][candidate]["objective_ranks"][axis] = Value::Array(ranks);
    }
    for ((candidate, axis), tile_list) in tiles {
        value["candidates"][candidate]["objective_ranks"][axis] =
            serde_json::to_value(TileRanks::from_tiles(&tile_list)?)?;
    }
    if let Some(stock) = stock {
        let program = serde_json::to_value(stock.ranks.program)?;
        if stock.shared {
            value[FIXED_STOCK_RANKS] = program;
        } else {
            value["candidates"][0]["objective_ranks"][0] = program;
        }
    }
    Ok(value)
}

pub(crate) fn set_tile_axis(
    resolution: &mut Value,
    candidate: usize,
    axis: usize,
    tiles: &[(Vec<u64>, u128)],
) -> Result<()> {
    let objective = resolution["objectives"]
        .as_array()
        .and_then(|objectives| objectives.get(axis))
        .and_then(Value::as_str);
    ensure!(
        matches!(objective, Some(RACK | ROUTE)),
        "folded tile ranks require a rack or fixed route objective"
    );
    let candidate_obj = resolution["candidates"]
        .as_array_mut()
        .and_then(|rows| rows.get_mut(candidate))
        .context("folded tile candidate index out of range")?;
    ensure!(
        candidate_obj["feasible"] == true,
        "folded tile ranks require a feasible candidate"
    );
    let ranks = candidate_obj["objective_ranks"]
        .as_array_mut()
        .context("folded tile candidate lacks objective ranks")?;
    ensure!(
        axis < ranks.len() && ranks[axis].as_array().is_some_and(Vec::is_empty),
        "folded tile ranks require an empty placeholder axis"
    );
    ranks[axis] = serde_json::to_value(TileRanks::from_tiles(tiles)?)?;
    Ok(())
}

pub(crate) fn has_stock_axis(resolution: &Value) -> bool {
    resolution.get(FIXED_STOCK_RANKS).is_some()
        || resolution["candidates"][0]["objective_ranks"][0]
            .get("stock_sequence")
            .is_some()
}

pub(crate) fn set_stock_axis(resolution: &mut Value, ranks: &StockRanks) -> Result<()> {
    if let Some(axis) = shared_stock_axis(resolution) {
        verify_shared_axis_shape(resolution, axis)?;
        resolution[FIXED_STOCK_RANKS] = serde_json::to_value(ranks)?;
        return Ok(());
    }
    ensure!(
        resolution["objectives"] == serde_json::json!([STOCK])
            && resolution["candidates"]
                .as_array()
                .is_some_and(|rows| rows.len() == 1)
            && resolution["candidates"][0]["feasible"] == true
            && resolution["candidates"][0]["objective_ranks"] == serde_json::json!([[]]),
        "scoped installed stock ranks require one feasible fixed candidate"
    );
    resolution["candidates"][0]["objective_ranks"][0] = serde_json::to_value(ranks)?;
    Ok(())
}

pub(crate) fn public_stock_axis(mut value: Value) -> Result<Value> {
    if has_stock_axis(&value) {
        let (_, _, stock) = extract(&mut value)?;
        let stock = stock.context("missing scoped installed stock rank sequence")?;
        let ranks = serde_json::to_value(stock.ranks.expanded()?)?;
        let candidates = value["candidates"]
            .as_array_mut()
            .context("missing stock candidates")?;
        for candidate in candidates.iter_mut().filter(|row| row["feasible"] == true) {
            candidate["objective_ranks"][stock.axis] = ranks.clone();
        }
    }
    Ok(value)
}

enum RankSequence<'a> {
    List(&'a [u64]),
    Repeat(&'a RepeatedRanks),
    Tiles(&'a [(Vec<u64>, u128)]),
    Stock(&'a stock::Validated),
}

impl RankSequence<'_> {
    fn len(&self) -> usize {
        match self {
            Self::List(ranks) => ranks.len(),
            Self::Repeat(repeated) => repeated.len(),
            Self::Tiles(tiles) => tiles
                .iter()
                .map(|(r, c)| (*c as usize).saturating_mul(r.len()))
                .sum(),
            Self::Stock(stock) => stock.len(),
        }
    }

    fn at(&self, index: usize) -> u64 {
        match self {
            Self::List(ranks) => ranks[index],
            Self::Repeat(repeated) => repeated.ranks[index % repeated.ranks.len()],
            Self::Tiles(tiles) => {
                let mut rem = index as u128;
                for (ranks, count) in *tiles {
                    let span = (*count) * (ranks.len() as u128);
                    if rem < span {
                        return ranks[(rem % (ranks.len() as u128)) as usize];
                    }
                    rem -= span;
                }
                unreachable!("rank index out of range")
            }
            Self::Stock(stock) => stock.at(index),
        }
    }

    fn tile_slices(&self) -> Option<Vec<(&[u64], u128)>> {
        match self {
            Self::List(ranks) => Some(if ranks.is_empty() {
                Vec::new()
            } else {
                vec![(*ranks, 1)]
            }),
            Self::Repeat(repeated) => Some(vec![(&repeated.ranks, repeated.count as u128)]),
            Self::Tiles(tiles) => Some(tiles.iter().map(|(r, c)| (r.as_slice(), *c)).collect()),
            Self::Stock(_) => None,
        }
    }

    fn cmp(&self, other: &Self) -> Ordering {
        if matches!((self, other), (Self::Stock(a), Self::Stock(b)) if std::ptr::eq(*a, *b)) {
            return Ordering::Equal;
        }
        if let (Self::List(a), Self::List(b)) = (self, other) {
            return a.cmp(b);
        }
        if let (Some(a), Some(b)) = (self.tile_slices(), other.tile_slices()) {
            return crate::verilog_route_choice::tile_iter_cmp(a, b);
        }
        let shared = self.len().min(other.len());
        for index in 0..shared {
            let order = self.at(index).cmp(&other.at(index));
            if order != Ordering::Equal {
                return order;
            }
        }
        self.len().cmp(&other.len())
    }
}

/// Structured proof reader. Rank vectors in the metadata are empty placeholders
/// where this value holds a repeated tile. Use its ordered comparisons below.
pub(crate) struct SavedResolution {
    evidence: ResolutionEvidence,
    repeats: Repeats,
    tiles: TileMap,
    stock: Option<HeldStock>,
}

pub(crate) fn read(text: &str) -> Result<SavedResolution> {
    let mut value: Value = serde_json::from_str(text)?;
    let (repeats, tiles, stock) = extract(&mut value)?;
    Ok(SavedResolution {
        evidence: serde_json::from_value(value)?,
        repeats,
        tiles,
        stock,
    })
}

impl SavedResolution {
    pub(crate) fn stock_ranks(&self) -> Option<&StockRanks> {
        self.stock.as_ref().map(|stock| &stock.ranks.program)
    }

    pub(crate) fn shared_stock_axis(&self) -> Option<usize> {
        self.stock
            .as_ref()
            .filter(|stock| stock.shared)
            .map(|stock| stock.axis)
    }

    pub(crate) fn evidence(&self) -> &ResolutionEvidence {
        &self.evidence
    }

    fn sequence<'a>(&'a self, candidate: usize, axis: usize, ranks: &'a [u64]) -> RankSequence<'a> {
        if let Some(stock) = self
            .stock
            .as_ref()
            .filter(|stock| axis == stock.axis && (stock.shared || candidate == 0))
        {
            return RankSequence::Stock(&stock.ranks);
        }
        if let Some(tiles) = self.tiles.get(&(candidate, axis)) {
            return RankSequence::Tiles(tiles);
        }
        match self.repeats.get(&(candidate, axis)) {
            Some(repeated) => RankSequence::Repeat(repeated),
            None => RankSequence::List(ranks),
        }
    }

    fn compare(&self, left: usize, right: usize) -> Ordering {
        let a = &self.evidence.candidates[left];
        let b = &self.evidence.candidates[right];
        let ka = (a.isolation_findings, a.constraint_warnings);
        let kb = (b.isolation_findings, b.constraint_warnings);
        ka.cmp(&kb)
            .then_with(|| match (&a.objective_ranks, &b.objective_ranks) {
                (Some(a), Some(b)) => a
                    .iter()
                    .zip(b)
                    .enumerate()
                    .map(|(axis, (a, b))| {
                        self.sequence(left, axis, a)
                            .cmp(&self.sequence(right, axis, b))
                    })
                    .find(|order| *order != Ordering::Equal)
                    .unwrap_or_else(|| a.len().cmp(&b.len())),
                (a, b) => a.is_some().cmp(&b.is_some()),
            })
    }

    pub(crate) fn canonical_index(&self) -> Option<usize> {
        self.evidence
            .candidates
            .iter()
            .enumerate()
            .filter(|(_, verdict)| verdict.feasible)
            .map(|(index, _)| index)
            .min_by(|left, right| self.compare(*left, *right).then_with(|| left.cmp(right)))
    }

    pub(crate) fn canonical_optimum(&self) -> Option<&CandidateOutcome> {
        self.canonical_index()
            .map(|index| &self.evidence.candidates[index])
    }

    pub(crate) fn objective_axis_equal(
        &self,
        candidate: usize,
        axis: usize,
        expected: &[u64],
    ) -> bool {
        self.evidence
            .candidates
            .get(candidate)
            .and_then(|verdict| verdict.objective_ranks.as_ref())
            .and_then(|ranks| ranks.get(axis))
            .is_some_and(|ranks| {
                self.sequence(candidate, axis, ranks)
                    .cmp(&RankSequence::List(expected))
                    == Ordering::Equal
            })
    }

    pub(crate) fn objective_axis_tiles_equal(
        &self,
        candidate: usize,
        axis: usize,
        expected: &[(Vec<u64>, u128)],
    ) -> bool {
        self.evidence
            .candidates
            .get(candidate)
            .and_then(|verdict| verdict.objective_ranks.as_ref())
            .and_then(|ranks| ranks.get(axis))
            .is_some_and(|ranks| {
                self.sequence(candidate, axis, ranks)
                    .cmp(&RankSequence::Tiles(expected))
                    == Ordering::Equal
            })
    }

    #[cfg(test)]
    pub(crate) fn objective_ranks_equal(
        &self,
        candidate: usize,
        expected: &[impl AsRef<[u64]>],
    ) -> bool {
        self.evidence.candidates[candidate]
            .objective_ranks
            .as_ref()
            .is_some_and(|ranks| {
                ranks.len() == expected.len()
                    && ranks
                        .iter()
                        .zip(expected)
                        .enumerate()
                        .all(|(axis, (ranks, expected))| {
                            self.sequence(candidate, axis, ranks)
                                .cmp(&RankSequence::List(expected.as_ref()))
                                == Ordering::Equal
                        })
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn appended_tile_length_breaks_a_long_common_rank_prefix() {
        let first = json!({
            "parameters": {"RUN": 0},
            "feasible": true,
            "rejection": null,
            "objective_ranks": [{"count": 100_000_001, "ranks": [0, 1]}],
        });
        let second = json!({
            "parameters": {"RUN": 1},
            "feasible": true,
            "rejection": null,
            "objective_ranks": [{"count": 50_000_000, "ranks": [0, 1, 0, 1]}],
        });
        let value = json!({
            "candidates": [first, second.clone(), second],
            "selected": {"RUN": 1},
            "objectives": [DEVICE],
        });
        let decoded = read(&value.to_string()).unwrap();
        assert_eq!(decoded.canonical_index(), Some(1));
        assert!(!decoded.objective_axis_equal(1, 0, &[0, 1]));
    }

    #[test]
    fn compact_device_axes_refuse_invalid_periods_counts_and_objectives() {
        let valid = || {
            json!({
                "candidates": [{
                    "parameters": {},
                    "feasible": true,
                    "rejection": null,
                    "objective_ranks": [{"count": 8, "ranks": [0, 1]}, [2, 1]],
                }],
                "selected": {},
                "objectives": [DEVICE, "RT_PREFERRED_RACK_U"],
            })
        };
        let mut value = valid();
        value["candidates"][0]["objective_ranks"][0]["count"] = json!(usize::MAX);
        assert!(validate_layout(&value.to_string()).is_err());
        let mut value = valid();
        value["candidates"][0]["objective_ranks"][0]["ranks"] = json!([]);
        assert!(validate_layout(&value.to_string()).is_err());
        let mut value = valid();
        value["candidates"][0]["objective_ranks"][1] = json!({"count": 8, "ranks": [3]});
        assert!(validate_layout(&value.to_string()).is_err());
        let mut value = valid();
        value["candidates"][0]["feasible"] = json!(false);
        assert!(validate_layout(&value.to_string()).is_err());
        let expected = [vec![0, 1].repeat(8), vec![2, 1]];
        let value = valid();
        let decoded = read(&value.to_string()).unwrap();
        assert!(decoded.objective_ranks_equal(0, &expected));
        assert!(decoded.objective_axis_equal(0, 0, &expected[0]));
        assert!(!decoded.objective_axis_equal(0, 0, &vec![1, 0].repeat(8)));
        assert_eq!(
            project(value, &mut BTreeMap::new()).unwrap()["candidates"][0]["objective_ranks"],
            json!(expected)
        );
    }

    #[test]
    fn folded_tile_runs_parity_ordering_and_tamper_rejection() {
        let valid = || {
            json!({
                "candidates": [
                    {
                        "parameters": {"RUN": 0},
                        "feasible": true,
                        "rejection": null,
                        "objective_ranks": [{"tile_runs": [{"ranks": [1, 0], "count": "1000000"}]}],
                    },
                    {
                        "parameters": {"RUN": 1},
                        "feasible": true,
                        "rejection": null,
                        "objective_ranks": [{"tile_runs": [{"ranks": [0, 1], "count": "1000000"}]}],
                    },
                ],
                "selected": {"RUN": 1},
                "objectives": [RACK],
            })
        };

        let text = valid().to_string();
        assert!(!validate_layout(&text).unwrap());
        let decoded = read(&text).unwrap();
        assert_eq!(decoded.canonical_index(), Some(1));
        assert!(decoded.objective_axis_tiles_equal(1, 0, &[(vec![0, 1], 1_000_000)]));
        assert!(decoded.objective_axis_tiles_equal(1, 0, &[(vec![0, 1, 0, 1], 500_000)]));
        assert!(!decoded.objective_axis_tiles_equal(1, 0, &[(vec![0, 1], 999_999)]));
        assert!(!decoded.objective_axis_tiles_equal(1, 0, &[(vec![0, 0], 1_000_000)]));
        let projected = project(valid(), &mut BTreeMap::new()).unwrap();
        assert_eq!(
            projected["candidates"][1]["objective_ranks"][0],
            json!({"tile_runs": [{"ranks": [0, 1], "count": "1000000"}]})
        );

        for (tag, mutator) in [
            (
                "zero_count",
                Box::new(|v: &mut Value| {
                    v["candidates"][0]["objective_ranks"][0]["tile_runs"][0]["count"] = json!("0");
                }) as Box<dyn FnOnce(&mut Value)>,
            ),
            (
                "leading_zero_count",
                Box::new(|v: &mut Value| {
                    v["candidates"][0]["objective_ranks"][0]["tile_runs"][0]["count"] = json!("01");
                }),
            ),
            (
                "u128_span_overflow",
                Box::new(|v: &mut Value| {
                    v["candidates"][0]["objective_ranks"][0]["tile_runs"][0]["count"] =
                        json!("170141183460469231731687303715884105728");
                }),
            ),
            (
                "empty_ranks",
                Box::new(|v: &mut Value| {
                    v["candidates"][0]["objective_ranks"][0]["tile_runs"][0]["ranks"] = json!([]);
                }),
            ),
            (
                "empty_tile_runs",
                Box::new(|v: &mut Value| {
                    v["candidates"][0]["objective_ranks"][0]["tile_runs"] = json!([]);
                }),
            ),
            (
                "infeasible_candidate",
                Box::new(|v: &mut Value| {
                    v["candidates"][0]["feasible"] = json!(false);
                }),
            ),
            (
                "wrong_objective",
                Box::new(|v: &mut Value| {
                    v["objectives"] = json!([DEVICE]);
                }),
            ),
        ] {
            let mut tampered = valid();
            mutator(&mut tampered);
            assert!(
                validate_layout(&tampered.to_string()).is_err(),
                "{tag} should be rejected by validate_layout"
            );
        }
    }

    #[test]
    fn saved_resolution_canonical_optimum_respects_tile_runs_alongside_stock_modes() {
        let doc = json!({
            "selected": {},
            "objectives": ["RT_PREFERRED_CABLE_STOCK", "RT_PREFERRED_RACK_U", "RT_PREFERRED_MODE"],
            "candidates": [
                {
                    "parameters": {},
                    "feasible": true,
                    "objective_ranks": [
                        [0],
                        {"tile_runs": [{"ranks": [1], "count": "128"}]},
                        [0]
                    ]
                },
                {
                    "parameters": {},
                    "feasible": true,
                    "objective_ranks": [
                        [0],
                        {"tile_runs": [{"ranks": [0], "count": "128"}]},
                        [1]
                    ]
                }
            ]
        })
        .to_string();
        assert!(!validate_layout(&doc).unwrap());
        let saved = read(&doc).unwrap();
        // Stripped evidence alone would have empty [] on axis 1 and wrongly select candidate 0
        // because [0] < [1] on axis 2; SavedResolution::canonical_optimum selects candidate 1.
        assert_eq!(
            saved
                .evidence()
                .canonical_optimum()
                .unwrap()
                .objective_ranks
                .as_ref()
                .unwrap()[2],
            vec![0]
        );
        assert_eq!(saved.canonical_index(), Some(1));
        assert_eq!(
            saved
                .canonical_optimum()
                .unwrap()
                .objective_ranks
                .as_ref()
                .unwrap()[2],
            vec![1]
        );
    }
}
