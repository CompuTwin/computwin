#[cfg(test)]
use super::coalesce_parts;
use super::{
    coalesce_into, ClassOrigin, ClassRun, CoalescingPart, Dimension, FinalRun, LocalClass,
    PartView, RunPart,
};
use rayon::iter::Either;
use std::collections::{hash_map::RandomState, HashMap, HashSet};
use std::hash::{BuildHasher, Hash};
use std::ops::Deref;
use std::sync::{Arc, OnceLock};

const GENERAL: u32 = u32::MAX;

#[derive(Clone, Copy, Debug)]
struct Origin {
    at: (u32, u32, u32),
    shape: u32,
}

/// Sorted origins with one source share their two independent sequences. Short rows
/// remain contiguous, including runs of unrelated singleton sources.
#[derive(Debug)]
enum OriginGroup {
    Inline(std::ops::Range<usize>),
    Shared {
        base: (u32, u32, u32),
        destinations: Arc<[u32]>,
        labels: Arc<[(u32, u32)]>,
    },
}

#[derive(Default, Debug)]
struct OriginRows {
    groups: Vec<OriginGroup>,
    inline: Vec<Origin>,
    len: usize,
}

impl OriginRows {
    fn iter(&self) -> impl Iterator<Item = Origin> + '_ {
        self.groups.iter().flat_map(|group| match group {
            OriginGroup::Inline(span) => Either::Left(self.inline[span.clone()].iter().copied()),
            OriginGroup::Shared {
                base,
                destinations,
                labels,
            } => Either::Right(destinations.iter().zip(labels.iter()).map(
                move |(&dst, &(link, shape))| Origin {
                    at: (base.0, base.1.wrapping_add(dst), base.2.wrapping_add(link)),
                    shape,
                },
            )),
        })
    }
}

#[derive(Default)]
struct RowBuilder {
    pending: Vec<Origin>,
    destinations: HashSet<Arc<[u32]>>,
    labels: HashSet<Arc<[(u32, u32)]>>,
    dst: Vec<u32>,
    link: Vec<(u32, u32)>,
}

fn shared<T: Clone + Eq + Hash>(pool: &mut HashSet<Arc<[T]>>, row: &[T]) -> Arc<[T]> {
    if let Some(stored) = pool.get(row) {
        return Arc::clone(stored);
    }
    let stored: Arc<[T]> = Arc::from(row);
    pool.insert(Arc::clone(&stored));
    stored
}

impl RowBuilder {
    fn push(&mut self, rows: &mut OriginRows, origin: Origin) {
        if self.pending.last().is_some_and(|p| p.at.0 != origin.at.0) {
            self.flush(rows);
        }
        self.pending.push(origin);
    }

    fn flush(&mut self, rows: &mut OriginRows) {
        let Some(first) = self.pending.first() else {
            return;
        };
        let base = first.at;
        rows.len += self.pending.len();
        if std::mem::size_of_val(self.pending.as_slice()) <= std::mem::size_of::<OriginGroup>() {
            let start = rows.inline.len();
            rows.inline.append(&mut self.pending);
            let end = rows.inline.len();
            if let Some(OriginGroup::Inline(span)) = rows.groups.last_mut() {
                span.end = end;
            } else {
                rows.groups.push(OriginGroup::Inline(start..end));
            }
            return;
        }
        self.dst.clear();
        self.link.clear();
        for origin in self.pending.drain(..) {
            self.dst.push(origin.at.1.wrapping_sub(base.1));
            self.link
                .push((origin.at.2.wrapping_sub(base.2), origin.shape));
        }
        rows.groups.push(OriginGroup::Shared {
            base,
            destinations: shared(&mut self.destinations, &self.dst),
            labels: shared(&mut self.labels, &self.link),
        });
    }
}

#[derive(Debug)]
struct AffineShape {
    lanes: u64,
    offsets: Vec<u32>,
    dims: Vec<Dimension>,
}

impl AffineShape {
    fn view(&self, origin: (u32, u32, u32)) -> PartView<'_> {
        PartView {
            origin,
            lanes: self.lanes,
            offsets: &self.offsets,
            dims: &self.dims,
        }
    }
}

/// Shapes shared by the sorted bundle origins before the final coalescing pass.
#[derive(Default)]
pub(super) struct PartPool {
    shapes: Vec<Arc<AffineShape>>,
    by_hash: HashMap<u64, Vec<usize>>,
    hash: RandomState,
}

impl PartPool {
    pub(super) fn intern(&mut self, part: PartView<'_>) -> usize {
        let hash = self.hash.hash_one((part.lanes, part.offsets, part.dims));
        let candidates = self.by_hash.entry(hash).or_default();
        for &id in candidates.iter() {
            if self.shapes[id].view(part.origin).same_shape(part) {
                return id;
            }
        }
        let id = self.shapes.len();
        self.shapes.push(Arc::new(AffineShape {
            lanes: part.lanes,
            offsets: part.offsets.to_vec(),
            dims: part.dims.to_vec(),
        }));
        candidates.push(id);
        id
    }
}

impl CoalescingPart for ClassOrigin {
    type Shapes = PartPool;

    fn part<'a>(&'a self, shapes: &'a PartPool) -> PartView<'a> {
        shapes.shapes[self.shape].view(self.origin)
    }

    fn shapes_equal(&self, other: &Self, _: &PartPool) -> bool {
        self.shape == other.shape
    }

    fn push_dimension(&mut self, dimension: Dimension, shapes: &mut PartPool) {
        let shape = Arc::clone(&shapes.shapes[self.shape]);
        let mut dims = shape.dims.clone();
        dims.push(dimension);
        self.shape = shapes.intern(PartView {
            dims: &dims,
            ..shape.view(self.origin)
        });
    }

    fn into_part(self, shapes: &PartPool) -> RunPart {
        let part = self.part(shapes);
        RunPart {
            lo: self.origin.0,
            hi: self.origin.1,
            link: self.origin.2,
            lanes: part.lanes,
            offsets: part.offsets.to_vec(),
            dims: part.dims.to_vec(),
        }
    }
}

/// Finalized class runs in order. Single parts store their affine shape once,
/// and multi-part runs keep their full representation. Raw readers borrow the
/// same logical rows after the first access to the compatibility slice.
#[derive(Debug, Default)]
pub struct ClassRuns {
    pub(super) sorted: bool,
    regions: Option<super::regions::Regions>,
    origins: OriginRows,
    shapes: Vec<Arc<AffineShape>>,
    repeated: Vec<ClassRun>,
    classes: usize,
    raw: OnceLock<Vec<ClassRun>>,
}

impl ClassRuns {
    pub(super) fn regions(&self) -> Option<&super::regions::Regions> {
        self.regions.as_ref()
    }

    pub(super) fn from_regions(regions: super::regions::Regions) -> Self {
        Self {
            sorted: true,
            classes: regions.class_count(),
            regions: Some(regions),
            ..Self::default()
        }
    }
    #[cfg(test)]
    pub(super) fn coalesce(met: Vec<RunPart>) -> Self {
        let mut shapes = PartPool::default();
        let origins = coalesce_parts(met)
            .into_iter()
            .map(|part| ClassOrigin {
                origin: part.view().origin,
                shape: shapes.intern(part.view()),
            })
            .collect();
        Self::from_bundles(origins, &shapes)
    }

    pub(super) fn from_bundles(parts: Vec<ClassOrigin>, shapes: &PartPool) -> Self {
        let mut packed = Self::default();
        let mut rows = RowBuilder::default();
        let mut ids = vec![None; shapes.shapes.len()];
        coalesce_into(parts, shapes, |run| match run {
            FinalRun::Part(part) => {
                let shape = &shapes.shapes[part.shape];
                let pairs: u64 = shape.dims.iter().map(|d| d.3).product();
                packed.classes += (pairs * shape.offsets.len() as u64) as usize;
                let id = &mut ids[part.shape];
                let rank = if let Some(rank) = *id {
                    rank
                } else if packed.shapes.len() < GENERAL as usize {
                    let rank = packed.shapes.len() as u32;
                    packed.shapes.push(Arc::clone(shape));
                    *id = Some(rank);
                    rank
                } else {
                    packed
                        .push_general(&mut rows, FinalRun::Part(part.into_part(shapes)).into_raw());
                    return;
                };
                rows.push(
                    &mut packed.origins,
                    Origin {
                        at: part.origin,
                        shape: rank,
                    },
                );
            }
            FinalRun::Repeat(run) => {
                packed.classes += run.len() as usize;
                packed.push_general(&mut rows, run);
            }
        });
        rows.flush(&mut packed.origins);
        packed
    }

    #[cfg(test)]
    fn origin_bytes(&self) -> usize {
        use std::mem::size_of;
        fn allocation<T>(seen: &mut HashSet<*const T>, slice: &Arc<[T]>) -> usize {
            if seen.insert(slice.as_ptr()) {
                2 * size_of::<usize>() + std::mem::size_of_val(slice.as_ref())
            } else {
                0
            }
        }
        let mut destinations = HashSet::new();
        let mut labels = HashSet::new();
        let mut bytes = self.origins.groups.capacity() * size_of::<OriginGroup>()
            + self.origins.inline.capacity() * size_of::<Origin>();
        for group in &self.origins.groups {
            if let OriginGroup::Shared {
                destinations: d,
                labels: l,
                ..
            } = group
            {
                bytes += allocation(&mut destinations, d) + allocation(&mut labels, l);
            }
        }
        bytes
    }

    fn push_general(&mut self, rows: &mut RowBuilder, run: ClassRun) {
        let index = self.repeated.len() as u64;
        self.repeated.push(run);
        rows.push(
            &mut self.origins,
            Origin {
                at: (index as u32, (index >> u32::BITS) as u32, 0),
                shape: GENERAL,
            },
        );
    }

    fn read(&self, origin: Origin) -> Either<PartView<'_>, &ClassRun> {
        if origin.shape == GENERAL {
            let index = u64::from(origin.at.0) | (u64::from(origin.at.1) << u32::BITS);
            Either::Right(&self.repeated[index as usize])
        } else {
            Either::Left(self.shapes[origin.shape as usize].view(origin.at))
        }
    }

    /// Number of runs before expanding their affine coordinates.
    pub fn len(&self) -> usize {
        self.regions.as_ref().map_or(self.origins.len, |r| r.len())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(super) fn class_count(&self) -> usize {
        self.classes
    }

    pub(super) fn expand(&self) -> impl Iterator<Item = LocalClass> + '_ {
        if let Some(regions) = &self.regions {
            return Either::Left(regions.classes());
        }
        Either::Right(
            self.origins
                .iter()
                .flat_map(|origin| match self.read(origin) {
                    Either::Left(part) => Either::Left(part.expand((0, 0, 0))),
                    Either::Right(run) => Either::Right(run.expand()),
                }),
        )
    }

    /// The original owning row representation, initialized only for a raw reader.
    pub fn as_slice(&self) -> &[ClassRun] {
        self.raw.get_or_init(|| {
            if let Some(regions) = &self.regions {
                return regions.runs();
            }
            self.origins
                .iter()
                .map(|origin| match self.read(origin) {
                    Either::Left(part) => FinalRun::Part(RunPart {
                        lo: part.origin.0,
                        hi: part.origin.1,
                        link: part.origin.2,
                        lanes: part.lanes,
                        offsets: part.offsets.to_vec(),
                        dims: part.dims.to_vec(),
                    })
                    .into_raw(),
                    Either::Right(run) => run.clone(),
                })
                .collect()
        })
    }
}

impl Deref for ClassRuns {
    type Target = [ClassRun];

    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl<'a> IntoIterator for &'a ClassRuns {
    type Item = &'a ClassRun;
    type IntoIter = std::slice::Iter<'a, ClassRun>;

    fn into_iter(self) -> Self::IntoIter {
        self.as_slice().iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_origins_share_shapes_before_repeat_coalescing() {
        let mut closed = super::super::ClosedClasses::default();
        let mut expected = Vec::new();
        // Lane counts prevent dimension merges and the quadratic endpoint prevents repeats.
        for lo in (0..32_768).rev() {
            let hi = lo * lo + 32_768;
            let lanes = u64::from(1 + lo % 2);
            for _ in 0..lanes {
                closed.push((lo, hi, 7), None);
            }
            expected.push(LocalClass {
                lo,
                hi,
                link: 7,
                lanes,
            });
        }
        expected.reverse();
        let (origins, shapes) = closed.sorted_bundles();
        assert_eq!(origins.len(), expected.len());
        assert_eq!(shapes.shapes.len(), 2);
        let runs = ClassRuns::from_bundles(origins, &shapes);
        assert_eq!(runs.expand().collect::<Vec<_>>(), expected);
        assert!(runs.repeated.is_empty());
        assert!(runs.raw.get().is_none());
    }

    #[test]
    fn repeated_endpoint_and_link_patterns_keep_each_physical_class() {
        let mut classes = Vec::new();
        for lo in 0..1024 {
            for slot in 0..32 {
                let hi = 40_000 + slot * 64 + (slot * (lo % 16)) % 31;
                let link = (700 + (slot * 17 + lo / 16) % 43) * (1 + slot % 3);
                classes.push(LocalClass {
                    lo,
                    hi,
                    link,
                    lanes: u64::from(1 + slot % 5 + u32::from(lo == 17 && slot == 12)),
                });
            }
        }
        let runs = ClassRuns::coalesce(classes.iter().copied().map(RunPart::single).collect());
        assert_eq!(runs.expand().collect::<Vec<_>>(), classes);
        assert!(runs.raw.get().is_none());
        assert!(
            runs.origin_bytes() < classes.len() * 4,
            "{} bytes retained for {} classes with independently repeated patterns",
            runs.origin_bytes(),
            classes.len()
        );
    }

    #[test]
    fn finalized_storage_is_bounded_by_origins_and_distinct_shapes() {
        let classes: Vec<_> = (0..32_768)
            .map(|n| LocalClass {
                lo: n,
                hi: n + 32_768,
                link: n * 19,
                lanes: u64::from(n % 19 + 1),
            })
            .collect();
        let runs = ClassRuns::coalesce(classes.iter().copied().map(RunPart::single).collect());
        assert_eq!(runs.len(), classes.len());
        assert_eq!(runs.class_count(), classes.len());
        assert_eq!(runs.shapes.len(), 19);
        assert!(runs.repeated.is_empty());
        assert_eq!(runs.expand().collect::<Vec<_>>(), classes);
        assert!(runs.raw.get().is_none());
        assert_eq!(std::mem::size_of::<Origin>(), 16);
        let live = runs.origin_bytes()
            + runs.shapes.capacity() * std::mem::size_of::<Arc<AffineShape>>()
            + runs
                .shapes
                .iter()
                .map(|shape| {
                    std::mem::size_of::<AffineShape>()
                        + 2 * std::mem::size_of::<usize>()
                        + shape.offsets.capacity() * std::mem::size_of::<u32>()
                        + shape.dims.capacity() * std::mem::size_of::<Dimension>()
                })
                .sum::<usize>();
        assert!(
            live <= runs.len() * 24,
            "retained {live} bytes for {} finalized origins",
            runs.len()
        );
    }
}
