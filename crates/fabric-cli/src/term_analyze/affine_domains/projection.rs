//! Fold a domain member box over the constant boundary labels of each axis.
use super::{MemberAxis, Members};
use anyhow::{Context, Result};
use fabric_engine::{
    build::domains::member_order,
    term_graph::{
        connectivity::{TermId, WireRun},
        local_graph::{LocalGraphs, Path},
        physical_hops::{
            BoundaryDistanceField, Distances, Terminal, ValleyDistanceField, ValleyLabels,
        },
    },
};
use std::{
    cell::{OnceCell, RefCell},
    collections::BTreeMap,
    ops::Range,
    rc::Rc,
};

pub(super) struct SeedSpan<F: ProfileField> {
    cells: Range<u64>,
    seeds: Vec<F::Seed>,
    profile: OnceCell<(usize, Rc<F>)>,
}

pub(super) trait ProfileField: Sized {
    type Seed: Clone + Ord;

    fn distance(&self, vertex: u32) -> Option<u32>;
    fn seeds_at(&self, wires: &WireRun, cell: u64) -> Result<Vec<Self::Seed>>;
    fn seed_spans(&self, wires: &WireRun) -> Result<Vec<SeedSpan<Self>>>;
    fn solve(
        distances: &mut Distances<'_>,
        graph: &LocalGraphs,
        term: TermId,
        seeds: &[Self::Seed],
    ) -> Result<Self>;
}

impl ProfileField for BoundaryDistanceField {
    type Seed = Option<u32>;

    fn distance(&self, vertex: u32) -> Option<u32> {
        self.vertex_distance(vertex)
    }

    fn seeds_at(&self, wires: &WireRun, cell: u64) -> Result<Vec<Self::Seed>> {
        self.wire_seeds(wires, cell)
    }

    fn seed_spans(&self, wires: &WireRun) -> Result<Vec<SeedSpan<Self>>> {
        Ok(self
            .wire_seed_runs(wires)?
            .into_iter()
            .map(|span| SeedSpan {
                cells: span.cells,
                seeds: span.seeds,
                profile: OnceCell::new(),
            })
            .collect())
    }

    fn solve(
        distances: &mut Distances<'_>,
        _graph: &LocalGraphs,
        term: TermId,
        seeds: &[Self::Seed],
    ) -> Result<Self> {
        distances.seeded_distance_field(term, seeds)
    }
}

impl ProfileField for ValleyDistanceField {
    type Seed = ValleyLabels;

    fn distance(&self, vertex: u32) -> Option<u32> {
        self.labels(vertex).into_iter().flatten().min()
    }

    fn seeds_at(&self, wires: &WireRun, cell: u64) -> Result<Vec<Self::Seed>> {
        self.wire_seeds(wires, cell)
    }

    fn seed_spans(&self, wires: &WireRun) -> Result<Vec<SeedSpan<Self>>> {
        Ok(self
            .wire_seed_runs(wires)?
            .into_iter()
            .map(|span| SeedSpan {
                cells: span.cells,
                seeds: span.seeds,
                profile: OnceCell::new(),
            })
            .collect())
    }

    fn solve(
        distances: &mut Distances<'_>,
        graph: &LocalGraphs,
        term: TermId,
        seeds: &[Self::Seed],
    ) -> Result<Self> {
        let bound: Vec<_> = graph.terms[term]
            .ports
            .iter()
            .copied()
            .zip(seeds.iter().copied())
            .collect();
        distances.seeded_valley_field(term, &bound)
    }
}

type ProfileKey<F> = (TermId, Vec<<F as ProfileField>::Seed>);
type ChildSpans<F> = BTreeMap<usize, Vec<SeedSpan<F>>>;
type SpanCache<F> = RefCell<BTreeMap<(usize, usize), Rc<[SeedSpan<F>]>>>;

pub(super) struct Projection<'a, F: ProfileField> {
    graph: &'a LocalGraphs,
    pub(super) distances: Distances<'a>,
    fields: BTreeMap<ProfileKey<F>, (usize, Rc<F>)>,
    boxes: BTreeMap<(usize, Vec<MemberAxis>, u32), Option<Extent>>,
    profile_spans: SpanCache<F>,
}

struct Anchor<'a, F: ProfileField> {
    path: &'a [(usize, u64)],
    fields: &'a [F],
    spans: &'a SpanCache<F>,
}

#[derive(Clone, Default)]
struct Extent {
    farthest: Option<(u32, Path)>,
    unreachable: Option<Path>,
}

impl Extent {
    fn point(distance: Option<u32>) -> Self {
        match distance {
            Some(distance) => Self {
                farthest: Some((distance, Vec::new())),
                unreachable: None,
            },
            None => Self {
                farthest: None,
                unreachable: Some(Vec::new()),
            },
        }
    }

    // A family's axis ranges are in natural member order. Equal-distance
    // paths in this same family therefore compare by their cell indices.
    fn include_child(&mut self, step: (usize, u64), other: Self) {
        if let Some((distance, mut path)) = other.farthest {
            path.insert(0, step);
            if self.farthest.as_ref().is_none_or(|(prior, known)| {
                distance > *prior || (distance == *prior && path < *known)
            }) {
                self.farthest = Some((distance, path));
            }
        }
        if let Some(mut path) = other.unreachable {
            path.insert(0, step);
            if self.unreachable.as_ref().is_none_or(|known| &path < known) {
                self.unreachable = Some(path);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Extrema {
    pub(super) farthest: Option<(u32, String, Terminal)>,
    pub(super) first_unreachable: Option<String>,
}

impl Extrema {
    pub(super) fn connected_farthest(self) -> Option<(u32, String, Terminal)> {
        self.first_unreachable
            .is_none()
            .then_some(self.farthest)
            .flatten()
    }

    fn include(
        &mut self,
        extent: Extent,
        scope: &[(usize, u64)],
        vertex: u32,
        distances: &Distances<'_>,
    ) -> Result<()> {
        let terminal = |tail: Path| Terminal {
            path: scope.iter().copied().chain(tail).collect(),
            vertex,
        };
        if let Some((distance, path)) = extent.farthest {
            let target = terminal(path);
            let name = distances
                .name(&target)
                .context("saved affine terminal lacks a name")?;
            if self.farthest.as_ref().is_none_or(|(prior, known, _)| {
                distance > *prior || (distance == *prior && member_order(&name, known).is_lt())
            }) {
                self.farthest = Some((distance, name, target));
            }
        }
        if let Some(path) = extent.unreachable {
            let name = distances
                .name(&terminal(path))
                .context("saved affine terminal lacks a name")?;
            if self
                .first_unreachable
                .as_ref()
                .is_none_or(|known| member_order(&name, known).is_lt())
            {
                self.first_unreachable = Some(name);
            }
        }
        Ok(())
    }
}

impl<'a, F: ProfileField> Projection<'a, F> {
    pub(super) fn new(graph: &'a LocalGraphs) -> Self {
        Self {
            graph,
            distances: Distances::new(graph),
            fields: BTreeMap::new(),
            boxes: BTreeMap::new(),
            profile_spans: SpanCache::default(),
        }
    }

    fn profile(&mut self, term: TermId, seeds: Vec<F::Seed>) -> Result<(usize, Rc<F>)> {
        use std::collections::btree_map::Entry;
        let next = self.fields.len();
        match self.fields.entry((term, seeds)) {
            Entry::Occupied(entry) => Ok(entry.get().clone()),
            Entry::Vacant(entry) => {
                let field = F::solve(&mut self.distances, self.graph, term, &entry.key().1)?;
                Ok(entry.insert((next, Rc::new(field))).clone())
            }
        }
    }

    pub(super) fn sample(
        &mut self,
        root: TermId,
        target: &Terminal,
        anchor: &Terminal,
        fields: &[F],
    ) -> Result<Option<u32>> {
        let depth = target
            .path
            .iter()
            .zip(&anchor.path)
            .take_while(|(a, b)| a == b)
            .count();
        let mut term = target.path[..depth]
            .iter()
            .fold(root, |term, &(placement, _)| {
                self.graph.terms[term].children[placement].term
            });
        let mut field = None;
        for (depth, &(placement, cell)) in target.path.iter().enumerate().skip(depth) {
            let owner = field.as_deref().unwrap_or_else(|| &fields[depth]);
            let child = &self.graph.terms[term].children[placement];
            let wire = child
                .runs
                .iter()
                .find(|run| cell >= run.start && cell - run.start < run.len)
                .context("the terminal's wire run is missing")?;
            let seeds = owner.seeds_at(wire, cell)?;
            field = Some(self.profile(child.term, seeds)?.1);
            term = child.term;
        }
        Ok(field
            .as_deref()
            .unwrap_or_else(|| &fields[depth])
            .distance(target.vertex))
    }

    fn spans(&self, term: TermId, placement: usize, field: &F) -> Result<Vec<SeedSpan<F>>> {
        let mut spans = Vec::new();
        for wires in &self.graph.terms[term].children[placement].runs {
            spans.extend(field.seed_spans(wires)?);
        }
        Ok(spans)
    }

    // All member boxes asking about this field and placement have the
    // same child boundary vectors, even when their pins or ranges differ.
    fn cached_spans(
        &self,
        term: TermId,
        placement: usize,
        field: &F,
        id: usize,
        cache: &SpanCache<F>,
    ) -> Result<Rc<[SeedSpan<F>]>> {
        let key = (id, placement);
        if let Some(spans) = cache.borrow().get(&key) {
            return Ok(Rc::clone(spans));
        }
        let spans = Rc::from(self.spans(term, placement, field)?);
        cache.borrow_mut().insert(key, Rc::clone(&spans));
        Ok(spans)
    }

    pub(super) fn child_spans<'m>(
        &self,
        term: TermId,
        field: &F,
        members: impl Iterator<Item = &'m Members>,
    ) -> Result<ChildSpans<F>> {
        use std::collections::btree_map::Entry;
        let mut labeled = BTreeMap::new();
        for family in members {
            if let Entry::Vacant(entry) = labeled.entry(family.placement) {
                entry.insert(self.spans(term, family.placement, field)?);
            }
        }
        Ok(labeled)
    }

    fn seeded_extent(
        &mut self,
        term: TermId,
        span: &SeedSpan<F>,
        axes: &[MemberAxis],
        vertex: u32,
    ) -> Result<Option<Extent>> {
        if span.profile.get().is_none() {
            let entry = self.profile(term, span.seeds.clone())?;
            let _ = span.profile.set(entry);
        }
        let (profile, field) = span.profile.get().expect("the child field is available");
        let key = (*profile, axes.to_vec(), vertex);
        if let Some(extent) = self.boxes.get(&key) {
            return Ok(extent.clone());
        }
        let extent = if let Some((axis, tail)) = axes.split_first() {
            let spans =
                self.cached_spans(term, axis.placement, field, *profile, &self.profile_spans)?;
            self.axis_extent(term, *axis, tail, vertex, &spans, None)?
        } else {
            Some(Extent::point(field.distance(vertex)))
        };
        self.boxes.insert(key, extent.clone());
        Ok(extent)
    }

    fn extent(
        &mut self,
        term: TermId,
        axes: &[MemberAxis],
        vertex: u32,
        field: &F,
        anchor: Anchor<'_, F>,
    ) -> Result<Option<Extent>> {
        let Some((axis, tail)) = axes.split_first() else {
            return Ok(Some(Extent::point(field.distance(vertex))));
        };
        // Each depth of one marked path has one field. This cache is local
        // to the extrema query so different marks cannot share its entries.
        let spans = self.cached_spans(
            term,
            axis.placement,
            field,
            anchor.fields.len(),
            anchor.spans,
        )?;
        self.axis_extent(term, *axis, tail, vertex, &spans, Some(anchor))
    }

    // Visit one representative of each constant span and separately visit
    // the placement containing the mark, which can have an interior seed.
    fn axis_extent(
        &mut self,
        term: TermId,
        axis: MemberAxis,
        tail: &[MemberAxis],
        vertex: u32,
        spans: &[SeedSpan<F>],
        anchor: Option<Anchor<'_, F>>,
    ) -> Result<Option<Extent>> {
        let child = self.graph.terms[term].children[axis.placement].term;
        let mut covered = 0;
        let mut result = Extent::default();
        for span in spans {
            let lo = span.cells.start.max(axis.start);
            let hi = span.cells.end.min(axis.end);
            if lo >= hi {
                continue;
            }
            covered += hi - lo;
            let exceptional = anchor.as_ref().and_then(|anchor| {
                let (&(placement, cell), rest) = anchor.path.split_first()?;
                (placement == axis.placement && (lo..hi).contains(&cell)).then_some((
                    cell,
                    rest,
                    &anchor.fields[1..],
                    anchor.spans,
                ))
            });
            if let Some((cell, path, fields, spans)) = exceptional {
                let Some(field) = fields.first() else {
                    return Ok(None);
                };
                let Some(extent) = self.extent(
                    child,
                    tail,
                    vertex,
                    field,
                    Anchor {
                        path,
                        fields,
                        spans,
                    },
                )?
                else {
                    return Ok(None);
                };
                result.include_child((axis.placement, cell), extent);
            }
            let first = lo + u64::from(exceptional.is_some_and(|(cell, _, _, _)| cell == lo));
            if first < hi {
                let Some(extent) = self.seeded_extent(child, span, tail, vertex)? else {
                    return Ok(None);
                };
                result.include_child((axis.placement, first), extent);
            }
        }
        Ok((covered == axis.end - axis.start).then_some(result))
    }

    pub(super) fn extrema(
        &mut self,
        source: &Terminal,
        scope: &[(usize, u64)],
        parent: TermId,
        members: &[Members],
        fields: &[F],
        children: &ChildSpans<F>,
    ) -> Result<Option<Extrema>> {
        let mut result = Extrema::default();
        let marked_spans = SpanCache::default();
        for family in members {
            let anchor = source.path.strip_prefix(scope).map(|path| Anchor {
                path,
                fields: &fields[scope.len()..],
                spans: &marked_spans,
            });
            let vertex = family.target.vertex;
            let Some(extent) = self.axis_extent(
                parent,
                family.first_axis(),
                &family.nested,
                vertex,
                &children[&family.placement],
                anchor,
            )?
            else {
                return Ok(None);
            };
            result.include(extent, scope, vertex, &self.distances)?;
        }
        Ok(Some(result))
    }
}
