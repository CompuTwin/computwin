//! Split large prepared panel joins at gaps that no affine match can cross.

use super::PanelEnd;
use fabric_model::affine::{
    prepared_join_bounding_boxes, try_for_each_prepared_join_n_with_singletons, AffineError,
    IntersectionN, PreparedJoinKey,
};
use rayon::prelude::*;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};

const MAX_KEYS: usize = 262_144;
const MAX_PARTITIONS: usize = 256;
const MAX_BUFFERED_HITS: usize = 262_144;
const MAX_TASKS: usize = 4;
const MIN_TASK_WORK: usize = 65_536;
const RESERVATION: usize = 256;

pub(super) struct Batch<'a, 'keys> {
    pub left: &'a [Cow<'keys, PreparedJoinKey>],
    pub sources: &'a [PanelEnd],
    pub right: &'a [Cow<'keys, PreparedJoinKey>],
    pub destinations: &'a [PanelEnd],
}

#[derive(Clone, Copy)]
struct Operand<'a> {
    side: usize,
    index: usize,
    bounds: &'a [(i64, i64)],
}

struct Partition {
    batch: usize,
    left: Vec<usize>,
    right: Vec<usize>,
}

impl Partition {
    fn work(&self) -> usize {
        self.left.len().saturating_mul(self.right.len())
    }

    fn families<'a>(&'a self, batch: &'a Batch<'_, '_>) -> impl Iterator<Item = usize> + 'a {
        self.left
            .iter()
            .map(|&index| batch.sources[index].0)
            .chain(self.right.iter().map(|&index| batch.destinations[index].0))
    }
}

fn partition(batch: &Batch<'_, '_>, batch_index: usize, output: &mut Vec<Partition>) -> Option<()> {
    if output.len() == MAX_PARTITIONS {
        return None;
    }
    let (left, right) = prepared_join_bounding_boxes(batch.left, batch.right).ok()?;
    let mut operands = Vec::with_capacity(left.len() + right.len());
    for (side, boxes) in [left.as_slice(), right.as_slice()].into_iter().enumerate() {
        operands.extend(boxes.iter().enumerate().filter_map(|(index, bounds)| {
            bounds.as_deref().map(|bounds| Operand {
                side,
                index,
                bounds,
            })
        }));
    }
    let columns = operands.first().map_or(0, |first| first.bounds.len());
    // If there are many successive cuts, leave the usual interval index to do
    // the work. Charge each sort by its input length, including failed cuts.
    let mut work = operands.len() * 20;
    let mut pending = vec![(0..operands.len(), 0)];
    'next: while let Some((range, first_column)) = pending.pop() {
        let items = &mut operands[range.clone()];
        if !items.iter().any(|item| item.side == 0) || !items.iter().any(|item| item.side == 1) {
            continue;
        }
        for offset in 0..columns {
            let column = (first_column + offset) % columns;
            work = work.checked_sub(items.len())?;
            items.sort_unstable_by_key(|item| item.bounds[column]);

            let mut high = i64::MIN;
            let mut first = 0;
            for (index, item) in items.iter().enumerate() {
                let (lo, hi) = item.bounds[column];
                if lo > high && index > first {
                    pending.push((range.start + first..range.start + index, column + 1));
                    first = index;
                }
                high = high.max(hi);
            }
            if first != 0 {
                pending.push((range.start + first..range.end, column + 1));
                if pending.len() + output.len() > MAX_PARTITIONS {
                    return None;
                }
                continue 'next;
            }
        }

        let mut indices = [Vec::new(), Vec::new()];
        for item in items {
            indices[item.side].push(item.index);
        }
        let [mut left, mut right] = indices;
        left.sort_unstable();
        right.sort_unstable();
        output.push(Partition {
            batch: batch_index,
            left,
            right,
        });
    }
    Some(())
}

fn representative(parent: &mut [usize], mut value: usize) -> usize {
    while parent[value] != value {
        let next = parent[value];
        parent[value] = parent[next];
        value = next;
    }
    value
}

// Distinct gap buckets can still use the same family, including on opposite
// sides or in the other continuation direction. Schedule those buckets together.
fn components(batches: &[Batch<'_, '_>], partitions: &[Partition]) -> Vec<Vec<usize>> {
    let mut parent: Vec<_> = (0..partitions.len()).collect();
    let mut first_use = HashMap::new();
    for (index, row) in partitions.iter().enumerate() {
        for family in row.families(&batches[row.batch]) {
            if let Some(&previous) = first_use.get(&family) {
                let a = representative(&mut parent, index);
                let b = representative(&mut parent, previous);
                parent[a] = b;
            } else {
                first_use.insert(family, index);
            }
        }
    }
    let mut grouped = BTreeMap::<usize, Vec<usize>>::new();
    for index in 0..parent.len() {
        grouped
            .entry(representative(&mut parent, index))
            .or_default()
            .push(index);
    }
    grouped.into_values().collect()
}

#[derive(Debug)]
struct Decline;

impl From<AffineError> for Decline {
    fn from(_: AffineError) -> Self {
        Self
    }
}

type OrderedHit<T> = ([u32; 4], T);

fn solve<T>(
    batch: &Batch<'_, '_>,
    partition: &Partition,
    record: &(impl Fn(PanelEnd, PanelEnd, IntersectionN<'_>) -> T + Sync),
    reserved: &AtomicUsize,
    hits: &mut Vec<OrderedHit<T>>,
) -> Result<(), Decline> {
    let left: Vec<_> = partition
        .left
        .iter()
        .map(|&i| Cow::Borrowed(batch.left[i].as_ref()))
        .collect();
    let right: Vec<_> = partition
        .right
        .iter()
        .map(|&i| Cow::Borrowed(batch.right[i].as_ref()))
        .collect();
    let suffix = |x: usize| {
        let source = batch.sources[partition.left[x]];
        partition
            .right
            .partition_point(|&i| batch.destinations[i] < source)
    };
    let mut previous = None;
    let mut piece = 0u32;
    try_for_each_prepared_join_n_with_singletons(
        &left,
        &right,
        Some(&suffix),
        |_, _| true,
        |x, y, hit| {
            if hits.len() % RESERVATION == 0
                && reserved.fetch_add(RESERVATION, Ordering::Relaxed) >= MAX_BUFFERED_HITS
            {
                return Err(Decline);
            }

            let a = partition.left[x];
            let b = partition.right[y];
            piece = if previous == Some((a, b)) {
                piece + 1
            } else {
                0
            };
            previous = Some((a, b));
            hits.push((
                [partition.batch as u32, a as u32, b as u32, piece],
                record(batch.sources[a], batch.destinations[b], hit),
            ));
            Ok(())
        },
    )
}

/// Solve independent components in the existing Rayon pool. A speculative
/// failure leaves the original caller to report its first error in input order.
pub(super) fn try_join<T: Send>(
    batches: &[Batch<'_, '_>],
    record: impl Fn(PanelEnd, PanelEnd, IntersectionN<'_>) -> T + Sync,
) -> Option<Vec<T>> {
    let workers = rayon::current_num_threads().min(MAX_TASKS);
    let keys = batches
        .iter()
        .map(|b| b.left.len() + b.right.len())
        .sum::<usize>();
    if workers < 2 || keys > MAX_KEYS {
        return None;
    }
    let mut partitions = Vec::new();
    for (index, batch) in batches.iter().enumerate() {
        if !batch.destinations.is_sorted() {
            return None;
        }
        if !batch.left.is_empty() && !batch.right.is_empty() {
            partition(batch, index, &mut partitions)?;
        }
    }
    let mut components = components(batches, &partitions)
        .into_iter()
        .map(|rows| {
            let work = rows
                .iter()
                .map(|&index| partitions[index].work())
                .sum::<usize>();
            (work, rows)
        })
        .collect::<Vec<_>>();
    components.sort_unstable_by_key(|(work, _)| std::cmp::Reverse(*work));
    if components.get(1)?.0 < MIN_TASK_WORK {
        return None;
    }

    let mut tasks = vec![(0usize, Vec::new()); workers];
    for (work, rows) in components {
        let (load, task) = tasks.iter_mut().min_by_key(|(load, _)| *load).unwrap();
        *load += work;
        task.extend(rows);
    }

    let reserved = AtomicUsize::new(0);
    let groups: Vec<_> = tasks
        .into_par_iter()
        .with_max_len(1)
        .map(|(_, rows)| {
            let mut hits = Vec::new();
            for index in rows {
                let partition = &partitions[index];
                solve(
                    &batches[partition.batch],
                    partition,
                    &record,
                    &reserved,
                    &mut hits,
                )?;
            }
            Ok(hits)
        })
        .collect::<Result<_, Decline>>()
        .ok()?;
    let mut ordered: Vec<_> = groups.into_iter().flatten().collect();
    ordered.sort_unstable_by_key(|(order, _)| *order);
    Some(ordered.into_iter().map(|(_, hit)| hit).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::affine::{AffN, FamilyN, MatchD};

    #[derive(Debug, PartialEq, Eq)]
    enum Hit {
        Point(Vec<u64>, Vec<u64>),
        Range(MatchD),
    }

    fn record(a: PanelEnd, b: PanelEnd, hit: IntersectionN<'_>) -> (PanelEnd, PanelEnd, Hit) {
        let shape = match hit {
            IntersectionN::Singleton { left, right } => Hit::Point(left.to_vec(), right.to_vec()),
            IntersectionN::Affine(part) => Hit::Range(part),
            IntersectionN::SharedAffine(part) => Hit::Range((*part).clone()),
        };
        (a, b, shape)
    }

    fn serial(batches: &[Batch<'_, '_>]) -> Result<Vec<(PanelEnd, PanelEnd, Hit)>, AffineError> {
        let mut rows = Vec::new();
        for batch in batches {
            let suffix = |x: usize| {
                batch
                    .destinations
                    .partition_point(|&end| end < batch.sources[x])
            };
            try_for_each_prepared_join_n_with_singletons(
                batch.left,
                batch.right,
                Some(&suffix),
                |_, _| true,
                |x, y, hit| {
                    rows.push(record(batch.sources[x], batch.destinations[y], hit));
                    Ok(())
                },
            )?;
        }
        Ok(rows)
    }

    fn line(base: i64) -> FamilyN {
        FamilyN::new(
            vec![2],
            vec![AffN {
                base,
                coef: vec![1],
            }],
        )
    }

    fn pool() -> rayon::ThreadPool {
        rayon::ThreadPoolBuilder::new()
            .num_threads(4)
            .build()
            .unwrap()
    }

    const WIDTH: usize = 264;
    const GAPS: usize = 4;

    fn lanes() -> Vec<Cow<'static, PreparedJoinKey>> {
        (0..GAPS)
            .flat_map(|group| {
                (0..WIDTH).map(move |n| Cow::Owned(line(group as i64 * 4096 + n as i64).into()))
            })
            .collect()
    }

    #[test]
    fn gap_components_keep_both_directions_and_original_part_order() {
        let left = lanes();
        let right = lanes();
        let mut first: Vec<_> = (0..left.len()).map(|ordinal| (ordinal, 0)).collect();
        let mut second: Vec<_> = (10_000..10_000 + left.len())
            .map(|ordinal| (ordinal, 0))
            .collect();
        let destinations: Vec<_> = (20_000..20_000 + right.len())
            .map(|ordinal| (ordinal, 0))
            .collect();
        // One family has an endpoint in each batch, on opposite sides and at
        // different placements. The first batch also has a second key for it.
        first[WIDTH] = (0, 0);
        second[2 * WIDTH] = (0, 1);
        let batches = [
            Batch {
                left: &left,
                sources: &first,
                right: &right,
                destinations: &destinations,
            },
            Batch {
                left: &left,
                sources: &second,
                right: &right,
                destinations: &destinations,
            },
        ];
        let mut partitions = Vec::new();
        for (index, batch) in batches.iter().enumerate() {
            partition(batch, index, &mut partitions).unwrap();
        }
        assert_eq!(partitions.len(), 2 * GAPS);
        let roots = components(&batches, &partitions);
        assert_eq!(roots.len(), 2);
        assert!(roots.iter().any(|group| group.len() == 6));
        let expected = serial(&batches).unwrap();
        assert!(!expected.is_empty());
        let actual = pool().install(|| try_join(&batches, record)).unwrap();
        assert_eq!(actual, expected);
    }

    #[test]
    fn parallel_fault_falls_back_to_the_original_preflight_and_pair_order() {
        let mut bad = line(0);
        bad.origin[0] = u64::MAX;
        let mut left = lanes();
        left[0] = Cow::Owned(bad.into());
        let right = lanes();
        let invalid_shape = [Cow::Owned(FamilyN::new(vec![1], vec![]).into())];
        let sources: Vec<_> = (0..left.len()).map(|ordinal| (ordinal, 0)).collect();
        let destinations: Vec<_> = (20_000..20_000 + right.len())
            .map(|ordinal| (ordinal, 0))
            .collect();
        let batches = [
            Batch {
                left: &left,
                sources: &sources,
                right: &right,
                destinations: &destinations,
            },
            Batch {
                left: &left[..1],
                sources: &sources[..1],
                right: &invalid_shape,
                destinations: &destinations[..1],
            },
        ];
        // The earlier pair fails while offsetting its original coordinate.
        assert!(matches!(serial(&batches[..1]), Err(AffineError::Overflow)));
        assert!(pool().install(|| try_join(&batches[..1], record)).is_none());

        // The later batch has an invalid column count, but the first error
        // from the normal join remains the earlier pair's overflow.
        assert!(matches!(
            serial(&batches[1..]),
            Err(AffineError::ColumnCount)
        ));
        assert!(pool().install(|| try_join(&batches, record)).is_none());
        assert!(matches!(serial(&batches), Err(AffineError::Overflow)));
    }
}
