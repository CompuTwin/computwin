//! Hierarchical boundary summaries (RT-ARCH-1018, shared by C3d, B4 and B5): connectivity of a
//! hierarchy of terms computed bottom-up from per-term local graphs, with no symmetry assumed.
//!
//! A term is a local graph (own vertices and edges) with boundary `ports` (port `i` is an own
//! vertex) and child placements. A placement wires each child port to a parent vertex per cell
//! (`Wire` = `base + step * (cell - run start)`; runs of identical patterns are one row). The
//! summary of a term is the partition of its ports into classes connected inside it, with the
//! member counts of each class by (kind, domain), and the pair counts of the components that
//! touch no port. A failed element changes only the summaries on its path to the root; every
//! other placement reuses its term's base summary.
//!
//! Status: composition walks the cells of each run of a term (cost is the term's own cells, not
//! the placements of the placements). Compressing alike cells of a run into one multiplied entry
//! (chained first/middle/last), the directed relation (valley-free), block structure for
//! articulation points and bridges, and orbits of a run are the next layers on this core.
use fabric_model::affine::{join_runs_n, AffN, AffineError, FamilyN};
use std::collections::{BTreeMap, BTreeSet, HashMap};

mod bridge_leaves;
mod cut_pendants;
mod exterior_weights;
mod physical_context;
mod repeated_boundary;
mod rotated_context;
use repeated_boundary::{wired_span, Ranks};
#[cfg(test)]
mod repeated_boundary_tests;

pub type TermId = usize;
pub type Kind = u8;
pub type Domain = u32;
/// Member counts by (kind, domain).
pub type Counts = BTreeMap<(Kind, Domain), u128>;
/// Component size histogram: `(kind, domain, members)` -> number of components.
pub type Hist = BTreeMap<(Kind, Domain, u128), u128>;
/// Joint histogram per domain: `(domain, sources, endpoints)` -> number of closed components
/// holding that many kind-`KIND_SOURCE` and kind-`KIND_ENDPOINT` members.
pub type Joint = BTreeMap<(Domain, u128, u128), u128>;
pub const KIND_ENDPOINT: Kind = 0;
pub const KIND_SOURCE: Kind = 1;
pub const KIND_SWITCH: Kind = 2;
/// Count owned physical vertices separately from proxies used to compose placements.
pub const KIND_VERTEX: Kind = 3;
const KIND_PROBE: Kind = Kind::MAX;
/// Transient marks on local vertices used to project a demand group through a cut or boundary.
pub(super) const KIND_LOCAL_VERTEX: Kind = Kind::MAX - 1;

/// Fold the counts of one closed component into the joint histogram, `times` over.
fn joint_of(counts: &Counts, times: u128, into: &mut Joint) {
    let mut domains: BTreeMap<Domain, (u128, u128)> = BTreeMap::new();
    for (&(kind, domain), &m) in counts {
        let e = domains.entry(domain).or_default();
        if kind == KIND_SOURCE {
            e.0 += m;
        } else if kind == KIND_ENDPOINT {
            e.1 += m;
        }
    }
    for (domain, (sources, endpoints)) in domains {
        if sources + endpoints > 0 {
            *into.entry((domain, sources, endpoints)).or_default() += times;
        }
    }
}

/// `vertex(cell) = base + step * (cell - run.start)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Wire {
    pub base: i64,
    pub step: i64,
}

/// A run of consecutive cells whose child ports are wired by the same pattern.
#[derive(Debug, Clone)]
pub struct WireRun {
    pub start: u64,
    pub len: u64,
    /// Per child port, in port order.
    /// `None`: the port is unwired in these cells (a term's ports are the union over its parents).
    pub wires: Vec<Option<Wire>>,
}

#[derive(Debug, Clone)]
pub struct Placement {
    pub term: TermId,
    pub cells: u64,
    pub runs: Vec<WireRun>,
}

/// Edges stated as an arithmetic progression, optionally in two dimensions. Edge `(i, j)` for
/// `i < count`, `j < outer` joins `a_base + a_step * i + a_outer * j` and
/// `b_base + b_step * i + b_outer * j` and has id `id_base + id_step * i + id_outer * j`.
/// A chain `i - (i + 1)` is one run (`a_step = b_step = 1`, `b_base = a_base + 1`); a complete
/// bipartite between two runs (leaf `i`, spine `j`) is one run with `a_step = 1`, `a_outer = 0`,
/// `b_step = 0`, `b_outer = 1`, `count` leaves and `outer` spines. A one-dimensional run has
/// `outer = 1`. Rows that are no progression stay explicit in `LocalGraph::edges`.
/// The unit key of the edges of an [`EdgeRun`] as a progression: edge `(i, j)` has key
/// `base + step * i + outer * j` (wrapping), so a closed link's segments need no entry per edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UnitKey {
    pub base: u64,
    pub step: i64,
    pub outer: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgeRun {
    pub count: u64,
    pub outer: u64,
    pub a_base: i64,
    pub a_step: i64,
    pub a_outer: i64,
    pub b_base: i64,
    pub b_step: i64,
    pub b_outer: i64,
    pub id_base: i64,
    pub id_step: i64,
    pub id_outer: i64,
    /// The unit key of each edge; `None`: every edge is its own unit.
    pub unit: Option<UnitKey>,
}

impl EdgeRun {
    pub(super) fn incidence_weights(
        &self,
        kind: Kind,
        domain: Domain,
        each: u64,
    ) -> [WeightRun; 2] {
        [
            (self.a_base, self.a_step, self.a_outer),
            (self.b_base, self.b_step, self.b_outer),
        ]
        .map(|(base, step, outer)| WeightRun {
            base,
            step,
            count: self.count,
            outer: vec![(self.outer, outer)],
            kind,
            domain,
            each,
        })
    }

    fn row_at(&self, i: u64, j: u64) -> (u32, u32, u32) {
        let (i, j) = (i as i64, j as i64);
        (
            (self.a_base + self.a_step * i + self.a_outer * j) as u32,
            (self.b_base + self.b_step * i + self.b_outer * j) as u32,
            (self.id_base + self.id_step * i + self.id_outer * j) as u32,
        )
    }

    fn matching(
        &self,
        value: u32,
        base: i64,
        step: i64,
        outer: i64,
    ) -> Result<Vec<fabric_model::affine::Match>, fabric_model::affine::AffineError> {
        use fabric_model::affine::{match_keys, Aff};
        let value = i64::from(value);
        let key = Aff { base, step, outer };
        if !key
            .bounds(self.count, self.outer)?
            .is_some_and(|(lo, hi)| (lo..=hi).contains(&value))
        {
            return Ok(Vec::new());
        }
        match_keys(
            key,
            self.count,
            self.outer,
            Aff {
                base: value,
                step: 0,
                outer: 0,
            },
            1,
            1,
        )
    }

    /// Look up a physical edge's endpoints in its stated run.
    pub(super) fn named_row(
        &self,
        id: u32,
    ) -> Result<Option<(u32, u32, u32)>, fabric_model::affine::AffineError> {
        let positions = self.matching(id, self.id_base, self.id_step, self.id_outer)?;
        Ok(positions
            .first()
            .map(|part| self.row_at(part.start[0], part.start[1])))
    }

    /// Enumerate the edges that touch one vertex, without scanning any other lanes.
    pub(super) fn incident_rows(
        &self,
        vertex: u32,
    ) -> Result<Vec<(u32, u32, u32)>, fabric_model::affine::AffineError> {
        let mut found = Vec::new();
        for (base, step, outer) in [
            (self.a_base, self.a_step, self.a_outer),
            (self.b_base, self.b_step, self.b_outer),
        ] {
            for hit in self.matching(vertex, base, step, outer)? {
                for i in 0..hit.count[0] {
                    for j in 0..hit.count[1] {
                        let [a, b, _, _] = hit.tuple([i, j, 0, 0]);
                        found.push((b as u64, a as u64));
                    }
                }
            }
        }
        // Preserve the same (outer, inner) order as the explicit graph rows.
        found.sort_unstable();
        found.dedup();
        Ok(found.into_iter().map(|(j, i)| self.row_at(i, j)).collect())
    }

    /// The explicit rows of the run (the oracle form and the form the walks still use).
    pub fn rows(&self) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        (0..self.outer).flat_map(move |j| (0..self.count).map(move |i| self.row_at(i, j)))
    }
}

/// One locally owned box of physical edges with independent placement coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RankedEdgeRun {
    pub(super) dim: Vec<u64>,
    pub(super) a: AffN,
    pub(super) b: AffN,
    pub(super) id_base: u32,
    pub(super) unit: AffN,
    pub(super) lane: AffN,
}

impl RankedEdgeRun {
    pub fn count(&self) -> u64 {
        self.dim.iter().product()
    }

    fn contains_id(&self, id: u32) -> bool {
        id.checked_sub(self.id_base)
            .is_some_and(|offset| u64::from(offset) < self.count())
    }

    /// Independent axes give a Cartesian product of endpoint images. Prove
    /// each image is a dense integer interval before handing it to the quotient.
    fn bipartite_cover(&self) -> Option<[(i64, i64); 2]> {
        if self.dim.len() != self.a.coef.len()
            || self.dim.len() != self.b.coef.len()
            || self
                .dim
                .iter()
                .zip(self.a.coef.iter().zip(&self.b.coef))
                .any(|(&n, (&a, &b))| n > 1 && a != 0 && b != 0)
        {
            return None;
        }
        let image = |column: &AffN| {
            let (lo, hi) = column.bounds(&self.dim).ok()??;
            let mut axes: Vec<_> = self
                .dim
                .iter()
                .zip(&column.coef)
                .filter(|&(&n, &step)| n > 1 && step != 0)
                .map(|(&n, &step)| (u128::from(step.unsigned_abs()), u128::from(n - 1)))
                .collect();
            axes.sort_unstable();
            let mut width = 1;
            for (step, last) in axes {
                if step > width {
                    return None;
                }
                width += step * last;
            }
            Some((lo, hi.checked_add(1)?))
        };
        Some([image(&self.a)?, image(&self.b)?])
    }

    pub(super) fn address(&self, id: u32) -> Option<Vec<u64>> {
        let mut index = u64::from(id.checked_sub(self.id_base)?);
        if index >= self.count() {
            return None;
        }
        Some(
            self.dim
                .iter()
                .map(|&n| {
                    let at = index % n;
                    index /= n;
                    at
                })
                .collect(),
        )
    }

    fn id(&self, address: &[u64]) -> u32 {
        let offset = address
            .iter()
            .zip(&self.dim)
            .rev()
            .fold(0, |offset, (&at, &n)| offset * n + at);
        self.id_base + offset as u32
    }

    fn at(&self, id: u32, address: &[u64]) -> Result<(u32, u32, u32), AffineError> {
        Ok((self.a.at(address)? as u32, self.b.at(address)? as u32, id))
    }

    pub fn named_row(&self, id: u32) -> Result<Option<(u32, u32, u32)>, AffineError> {
        self.address(id).map(|at| self.at(id, &at)).transpose()
    }

    fn matches(&self, column: &AffN, value: i64) -> Result<Vec<u32>, AffineError> {
        if !column
            .bounds(&self.dim)?
            .is_some_and(|(a, b)| (a..=b).contains(&value))
        {
            return Ok(Vec::new());
        }
        let family = FamilyN::new(self.dim.clone(), vec![column.clone()]);
        let point = FamilyN::new(
            Vec::new(),
            vec![AffN {
                base: value,
                coef: Vec::new(),
            }],
        );
        let mut result = Vec::new();
        for part in join_runs_n(&[family], &[point])? {
            let count = part
                .m
                .count
                .iter()
                .try_fold(1u64, |n, &d| n.checked_mul(d))
                .ok_or(AffineError::Shape)?;
            for mut offset in 0..count {
                let at: Vec<_> = part
                    .m
                    .count
                    .iter()
                    .map(|&n| {
                        let coordinate = offset % n;
                        offset /= n;
                        coordinate
                    })
                    .collect();
                let address: Vec<_> = part.m.slots(&at).into_iter().map(|x| x as u64).collect();
                result.push(self.id(&address));
            }
        }
        Ok(result)
    }

    /// Read only the lanes incident to a single vertex. The solver visits matching coordinates.
    pub fn incident_rows(&self, v: u32) -> Result<Vec<(u32, u32, u32)>, AffineError> {
        let mut ids: BTreeSet<_> = self.matches(&self.a, i64::from(v))?.into_iter().collect();
        ids.extend(self.matches(&self.b, i64::from(v))?);
        ids.into_iter()
            .map(|id| self.named_row(id).map(Option::unwrap))
            .collect()
    }

    pub(super) fn unit_keys(&self) -> impl Iterator<Item = u64> + '_ {
        (0..self.count()).map(|offset| {
            let id = self.id_base + offset as u32;
            self.unit.at(&self.address(id).unwrap()).unwrap() as u64
        })
    }

    pub(super) fn edges_of_unit(&self, unit: i64) -> Result<Vec<u32>, AffineError> {
        let mut edges = self.matches(&self.unit, unit)?;
        edges.sort_unstable();
        Ok(edges)
    }

    pub(super) fn weights(&self, kind: Kind, domain: Domain, each: u64) -> [WeightRun; 2] {
        [&self.a, &self.b].map(|column| WeightRun {
            base: column.base,
            step: column.coef[0],
            count: self.dim[0],
            outer: self.dim[1..]
                .iter()
                .copied()
                .zip(column.coef[1..].iter().copied())
                .collect(),
            kind,
            domain,
            each,
        })
    }

    pub(super) fn rows(&self) -> impl Iterator<Item = (u32, u32, u32)> + '_ {
        (0..self.count()).map(|i| self.named_row(self.id_base + i as u32).unwrap().unwrap())
    }
}

/// Member weights stated as a progression: vertex `base + step * i` for `i < count` holds
/// `each` members of `(kind, domain)`. `outer` adds dimensions (the nested placements of a
/// domain: hall, row, rack, server): the member `(i, j, k, ...)` is at
/// `base + step * i + s1 * j + s2 * k + ...` for `j < n1`, `k < n2`, ... with `outer = [(n1, s1),
/// (n2, s2), ...]`. Empty `outer` is the one-dimensional run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeightRun {
    pub base: i64,
    pub step: i64,
    pub count: u64,
    pub kind: Kind,
    pub domain: Domain,
    pub each: u64,
    pub outer: Vec<(u64, i64)>,
}

impl WeightRun {
    /// Test one vertex against a stated member box without listing its members.
    pub fn contains(&self, vertex: u32) -> Result<bool, fabric_model::affine::AffineError> {
        use fabric_model::affine::{join_runs_n, AffN, FamilyN};
        let vertex = i64::from(vertex);
        if self.outer.is_empty() {
            let delta = vertex - self.base;
            return Ok(self.count != 0
                && if self.step == 0 {
                    delta == 0
                } else {
                    delta % self.step == 0
                        && (0..i128::from(self.count)).contains(&i128::from(delta / self.step))
                });
        }
        let (mut dim, mut coef): (Vec<_>, Vec<_>) = self.outer.iter().copied().unzip();
        dim.push(self.count);
        coef.push(self.step);
        let run = FamilyN::new(
            dim,
            vec![AffN {
                base: self.base,
                coef,
            }],
        );
        let point = FamilyN::new(
            Vec::new(),
            vec![AffN {
                base: vertex,
                coef: Vec::new(),
            }],
        );
        Ok(!join_runs_n(&[run], &[point])?.is_empty())
    }
}

#[derive(Debug, Clone, Default)]
pub struct LocalGraph {
    pub vertices: u32,
    /// `(a, b, id)`: parallel edges are kept (each its own id).
    pub edges: Vec<(u32, u32, u32)>,
    /// Edges stated as progressions (the stated form); `edges` holds the rest.
    pub edge_runs: Vec<EdgeRun>,
    pub ranked_edges: Vec<RankedEdgeRun>,
    /// Weights stated as progressions; `weights` holds the rest.
    pub weight_runs: Vec<WeightRun>,
    /// `(vertex, kind, domain, count)`.
    pub weights: Vec<(u32, Kind, Domain, u64)>,
    /// Boundary: port `i` is this own vertex.
    pub ports: Vec<u32>,
    /// `(edge id, unit key)`: edges with one key fail together (one closed link whose segments
    /// lie in several terms); the key is unique across terms for one link. An edge without an
    /// entry is its own unit.
    pub units: Vec<(u32, u64)>,
    pub children: Vec<Placement>,
}

impl LocalGraph {
    /// Whether the term states runs the run path reads: edge or weight runs, or a child run that
    /// steps with the cell (a cell per vertex).
    pub fn states_runs(&self) -> bool {
        !self.edge_runs.is_empty()
            || !self.ranked_edges.is_empty()
            || !self.weight_runs.is_empty()
            || self.children.iter().any(|p| {
                p.runs
                    .iter()
                    .any(|r| r.len > 1 && r.wires.iter().flatten().any(|w| w.step != 0))
            })
    }

    /// With no local edges and every vertex visible at the boundary, a
    /// lattice piece must carry the whole output boundary for every slice.
    fn fully_exported_edge_free(&self) -> bool {
        if self.ports.is_empty()
            || self.ports.len() != self.vertices as usize
            || !self.edges.is_empty()
            || !self.edge_runs.is_empty()
            || !self.ranked_edges.is_empty()
        {
            return false;
        }
        if self.ports.iter().copied().eq(0..self.vertices) {
            return true;
        }
        let mut seen = vec![0u64; self.vertices.div_ceil(64) as usize];
        self.ports.iter().all(|&vertex| {
            if vertex >= self.vertices {
                return false;
            }
            let word = &mut seen[(vertex / 64) as usize];
            let bit = 1u64 << (vertex % 64);
            let unique = *word & bit == 0;
            *word |= bit;
            unique
        })
    }

    /// Every edge, runs expanded (until the analysis reads runs directly).
    pub fn all_edges(&self) -> Vec<(u32, u32, u32)> {
        let mut out = self.edges.clone();
        for run in &self.edge_runs {
            out.extend(run.rows());
        }
        for run in &self.ranked_edges {
            out.extend(run.rows());
        }
        out
    }

    /// Every `(edge id, unit key)`: the explicit entries and the keys the runs state, expanded
    /// (until the cut analysis reads runs directly).
    pub fn all_units(&self) -> Vec<(u32, u64)> {
        let mut out = self.units.clone();
        for run in &self.edge_runs {
            let Some(key) = run.unit else { continue };
            for j in 0..run.outer as i64 {
                for i in 0..run.count as i64 {
                    let id = (run.id_base + run.id_step * i + run.id_outer * j) as u32;
                    let k = key
                        .base
                        .wrapping_add((key.step.wrapping_mul(i)) as u64)
                        .wrapping_add((key.outer.wrapping_mul(j)) as u64);
                    out.push((id, k));
                }
            }
        }
        for run in &self.ranked_edges {
            out.extend((run.id_base..).zip(run.unit_keys()));
        }
        out
    }

    /// Every weight, runs expanded.
    pub fn all_weights(&self) -> Vec<(u32, Kind, Domain, u64)> {
        let mut out = self.weights.clone();
        for run in &self.weight_runs {
            // The offsets of the outer dimensions, expanded (until the lattice build reads them
            // as stated).
            let mut offsets: Vec<i64> = vec![0];
            for &(n, step) in &run.outer {
                offsets = offsets
                    .iter()
                    .flat_map(|o| (0..n as i64).map(move |j| o + step * j))
                    .collect();
            }
            for o in offsets {
                for i in 0..run.count as i64 {
                    out.push((
                        (run.base + run.step * i + o) as u32,
                        run.kind,
                        run.domain,
                        run.each,
                    ));
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Edge(u32),
    Vertex(u32),
    /// Observe a component through an addressed vertex without changing its connectivity.
    Probe(u32, u32),
    /// Copy a member count at every occurrence contained in the addressed subtree.
    MarkSubtree((Kind, Domain), (Kind, Domain)),
}

/// An addressed element: the placements from the root (`(placement index, cell)`), then the target
/// inside the term reached.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Addr {
    pub path: Vec<(usize, u64)>,
    pub target: Target,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Class {
    pub ports: Vec<u32>,
    pub counts: Counts,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub classes: Vec<Class>,
    /// Members in components that touch no port, and their connected pairs (sum of C(m, 2)).
    pub closed_counts: Counts,
    pub closed_pairs: Counts,
    /// The closed components by member count, per (kind, domain).
    pub closed_components: Hist,
    /// The closed components by (sources, endpoints) per domain.
    pub closed_joint: Joint,
    /// The closed components by their whole member counts (every kind and domain, an empty map
    /// for a component with no members): `no_partitions` keys it by (vertices, endpoints,
    /// switches) when the caller weights every vertex with a kind of its own.
    pub closed_by_counts: BTreeMap<Counts, u128>,
}

impl Summary {
    /// Connected pairs of a root summary (a root has no ports, so every component is closed).
    pub fn root_pairs(&self) -> &Counts {
        &self.closed_pairs
    }

    fn mark_members(mut self, from: (Kind, Domain), as_kind: (Kind, Domain)) -> Self {
        let mark = |counts: &mut Counts| {
            if let Some(&n) = counts.get(&from) {
                *counts.entry(as_kind).or_default() += n;
            }
        };
        for class in &mut self.classes {
            mark(&mut class.counts);
        }
        let mut closed = Closed::default();
        for (mut counts, copies) in self.closed_by_counts {
            mark(&mut counts);
            closed.component(&counts, copies);
        }
        self.closed_counts = closed.counts;
        self.closed_pairs = closed.pairs;
        self.closed_components = closed.hist;
        self.closed_joint = closed.joint;
        self.closed_by_counts = closed.sig;
        self
    }
}

/// Join the exposed member components of each declaring placement to one probe.
/// A component with multiple probes exists exactly when some physical component
/// contains members of different placements. Cuts use the original graph.
pub fn domain_placements_are_disjoint(
    terms: &[LocalGraph],
    root: TermId,
    owner: TermId,
    inside: &Summary,
    domain: Domain,
    placements: u128,
) -> bool {
    let probe = (KIND_PROBE, domain);
    let member = (KIND_ENDPOINT, domain);
    let mut projected = Summary::default();
    let mut member_ports = Vec::new();
    for class in &inside.classes {
        if class.counts.get(&member).is_some_and(|&n| n > 0) {
            member_ports.extend_from_slice(&class.ports);
        } else {
            projected.classes.push(Class {
                ports: class.ports.clone(),
                counts: Counts::new(),
            });
        }
    }
    if member_ports.is_empty() {
        return true;
    }
    member_ports.sort_unstable();
    projected.classes.push(Class {
        ports: member_ports,
        counts: Counts::from([(probe, 1)]),
    });
    projected.classes.sort_unstable_by_key(|c| c.ports[0]);
    let mut engine = Engine::default();
    engine.base.insert(owner, projected);
    let composed = engine.summarize(terms, root, &[]);
    let mut distinct = 0;
    for (counts, copies) in composed
        .closed_by_counts
        .iter()
        .map(|(c, &n)| (c, n))
        .chain(composed.classes.iter().map(|c| (&c.counts, 1)))
    {
        match counts.get(&probe) {
            None | Some(0) => {}
            Some(1) => distinct += copies,
            Some(_) => return false,
        }
    }
    distinct == placements
}

fn pairs(m: u128) -> u128 {
    m * m.saturating_sub(1) / 2
}

pub(crate) struct Dsu(Vec<usize>);
impl Dsu {
    pub(crate) fn new(count: usize) -> Self {
        Self((0..count).collect())
    }

    pub(crate) fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            self.0[x] = self.0[self.0[x]];
            x = self.0[x];
        }
        x
    }
    /// The physically ordered switch union keeps the receiving component's
    /// representative. Its identity orders the public isolation witnesses.
    pub(crate) fn union_into(&mut self, from: usize, to: usize) {
        let (a, b) = (self.find(from), self.find(to));
        self.0[a] = b;
    }
    pub(crate) fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b)] = a.min(b);
        }
    }
}

#[derive(Default)]
pub struct Engine {
    base: HashMap<TermId, Summary>,
    fold_exported: bool,
    physical_contexts: bool,
    /// Summaries computed (for tests: bounded by terms plus path depth per failure).
    pub computed: usize,
    /// Plain cells entered one by one (runs whose wires step); runs whose cells share their
    /// vertices are entered once, multiplied.
    pub walked: u64,
    /// Segments of a vertex range entered by the run path (the work of stated runs: it follows
    /// the number of runs and special vertices, never the number of cells).
    pub segments: u64,
    /// Compose every term over its rows (the oracle for the run path).
    pub no_runs: bool,
    /// Terms that state runs but were composed over expanded rows: a flattening, to be zero
    /// before V1 (what the run path does not cover yet).
    pub row_fallbacks: u64,
    #[cfg(test)]
    dense_row_vertices: usize,
}

type ChildAddress = (usize, u64);
type Change<'a> = (&'a [ChildAddress], Target);

/// Group faults and probes by their next placement, retaining order within each cell.
fn child_changes<'a>(changes: &[Change<'a>]) -> BTreeMap<ChildAddress, Vec<Change<'a>>> {
    let mut children = BTreeMap::<_, Vec<_>>::new();
    for &(path, target) in changes {
        if let Some((&child, tail)) = path.split_first() {
            children.entry(child).or_default().push((tail, target));
        }
    }
    children
}

struct Sink<'a> {
    extra: &'a mut Vec<Counts>,
    links: &'a mut Vec<(usize, usize)>,
    closed_counts: &'a mut Counts,
    closed_pairs: &'a mut Counts,
    closed_hist: &'a mut Hist,
    closed_joint: &'a mut Joint,
    closed_sig: &'a mut BTreeMap<Counts, u128>,
    dead: &'a std::collections::BTreeSet<u32>,
}

impl Sink<'_> {
    /// Enter `mult` alike cells of `run` (all landing on the vertices of `cell`) with summary `s`.
    fn place(&mut self, run: &WireRun, cell: u64, s: &Summary, mult: u128) {
        for (k, m) in &s.closed_counts {
            *self.closed_counts.entry(*k).or_default() += m * mult;
        }
        for (k, m) in &s.closed_pairs {
            *self.closed_pairs.entry(*k).or_default() += m * mult;
        }
        for (counts, n) in &s.closed_by_counts {
            *self.closed_sig.entry(counts.clone()).or_default() += n * mult;
        }
        for ((domain, sources, endpoints), n) in &s.closed_joint {
            *self
                .closed_joint
                .entry((*domain, *sources, *endpoints))
                .or_default() += n * mult;
        }
        for ((kind, domain, size), n) in &s.closed_components {
            *self.closed_hist.entry((*kind, *domain, *size)).or_default() += n * mult;
        }
        for class in &s.classes {
            let live: Vec<usize> = class
                .ports
                .iter()
                .filter_map(|&port| {
                    let w = run.wires[port as usize]?;
                    let v = (w.base + w.step * (cell - run.start) as i64) as u32;
                    (!self.dead.contains(&v)).then_some(v as usize)
                })
                .collect();
            if live.is_empty() {
                // Linked to nothing: each of the alike cells is its own closed component.
                for (k, m) in &class.counts {
                    *self.closed_counts.entry(*k).or_default() += m * mult;
                    *self.closed_pairs.entry(*k).or_default() += pairs(*m) * mult;
                    *self.closed_hist.entry((k.0, k.1, *m)).or_default() += mult;
                }
                joint_of(&class.counts, mult, self.closed_joint);
                *self.closed_sig.entry(class.counts.clone()).or_default() += mult;
                continue;
            }
            let node = self.extra.len();
            self.extra
                .push(class.counts.iter().map(|(k, m)| (*k, m * mult)).collect());
            for v in live {
                self.links.push((node, v));
            }
        }
    }
}

impl Engine {
    /// An engine that composes every term over its rows (the oracle for the run path).
    pub fn over_rows() -> Self {
        Self {
            no_runs: true,
            ..Self::default()
        }
    }

    /// Enable contraction of contiguous exported boundary classes in an intact
    /// reachability query. Addressed changes still use the original graph.
    pub fn for_reachability() -> Self {
        Self {
            fold_exported: true,
            ..Self::default()
        }
    }

    /// Articulation only observes whether a surviving class has a physical member.
    pub(super) fn for_articulation() -> Self {
        Self {
            physical_contexts: true,
            ..Self::for_reachability()
        }
    }

    /// The summary of `root` with the `failed` elements removed.
    pub fn summarize(&mut self, terms: &[LocalGraph], root: TermId, failed: &[Addr]) -> Summary {
        let rel: Vec<(&[(usize, u64)], Target)> = failed
            .iter()
            .map(|a| (a.path.as_slice(), a.target))
            .collect();
        self.term(terms, root, &rel)
    }

    /// Count members in each declaring placement's own components. A path
    /// joining two of its members can discard every excursion through a
    /// single boundary vertex, even if that vertex connects several copies.
    pub fn single_port_domain_components(
        &mut self,
        terms: &[LocalGraph],
        domains: &[(TermId, Domain, u128)],
    ) -> Option<Summary> {
        let mut closed = Closed::default();
        for &(term, domain, copies) in domains {
            let local = terms.get(term)?;
            if local.ports.len() > 1 {
                return None;
            }
            let inside = self.summarize(terms, term, &[]);
            let member = (KIND_ENDPOINT, domain);
            for (&(_, _, size), &components) in inside
                .closed_components
                .range((KIND_ENDPOINT, domain, 1)..=(KIND_ENDPOINT, domain, u128::MAX))
            {
                closed.component(&Counts::from([(member, size)]), components * copies);
            }
            for class in &inside.classes {
                if let Some(&size) = class.counts.get(&member) {
                    closed.component(&Counts::from([(member, size)]), copies);
                }
            }
        }
        Some(Summary {
            classes: Vec::new(),
            closed_counts: closed.counts,
            closed_pairs: closed.pairs,
            closed_components: closed.hist,
            closed_joint: closed.joint,
            closed_by_counts: closed.sig,
        })
    }

    /// Mark members of a subtree inside the root's connected components while
    /// preserving the links through its ancestors.
    pub(crate) fn probe_subtree_members(
        &mut self,
        terms: &[LocalGraph],
        root: TermId,
        path: &[(usize, u64)],
        from: (Kind, Domain),
        as_kind: (Kind, Domain),
    ) -> Summary {
        self.term(terms, root, &[(path, Target::MarkSubtree(from, as_kind))])
    }

    /// Query the components containing the named surviving vertices in one composition.
    /// Sibling placements untouched by a fault or a probe use the cached normal summary.
    pub fn probe_components(
        &mut self,
        terms: &[LocalGraph],
        root: TermId,
        failed: &[Addr],
        vertices: &[(&[(usize, u64)], u32)],
    ) -> Vec<Counts> {
        self.project_probe_components(terms, root, failed, vertices, Counts::clone)
    }

    /// List the domains of a member kind in each addressed vertex's component.
    /// Project each component once, so probe markers are never copied into results.
    pub fn probe_component_domains(
        &mut self,
        terms: &[LocalGraph],
        root: TermId,
        failed: &[Addr],
        vertices: &[(&[(usize, u64)], u32)],
        member_kind: Kind,
    ) -> Vec<Vec<Domain>> {
        self.project_probe_components(terms, root, failed, vertices, |counts| {
            counts
                .range((member_kind, Domain::MIN)..=(member_kind, Domain::MAX))
                .map(|(&(_, domain), _)| domain)
                .collect()
        })
    }

    fn project_probe_components<T: Clone + Default>(
        &mut self,
        terms: &[LocalGraph],
        root: TermId,
        failed: &[Addr],
        vertices: &[(&[(usize, u64)], u32)],
        project: impl Fn(&Counts) -> T,
    ) -> Vec<T> {
        let mut changes: Vec<_> = failed
            .iter()
            .map(|a| (a.path.as_slice(), a.target))
            .collect();
        changes.extend(
            vertices
                .iter()
                .enumerate()
                .map(|(i, &(path, vertex))| (path, Target::Probe(vertex, i as u32))),
        );
        let summary = self.term(terms, root, &changes);
        let mut components = vec![T::default(); vertices.len()];
        for counts in summary
            .closed_by_counts
            .keys()
            .chain(summary.classes.iter().map(|class| &class.counts))
        {
            let mut probes = counts
                .range((KIND_PROBE, Domain::MIN)..=(KIND_PROBE, Domain::MAX))
                .map(|(&(_, probe), _)| probe as usize);
            if let Some(first) = probes.next() {
                let value = project(counts);
                for probe in probes {
                    components[probe] = value.clone();
                }
                components[first] = value;
            }
        }
        components
    }

    fn term(
        &mut self,
        terms: &[LocalGraph],
        t: TermId,
        failed: &[(&[(usize, u64)], Target)],
    ) -> Summary {
        if let [(path, Target::MarkSubtree(from, as_kind))] = failed {
            if path.is_empty() {
                return self.term(terms, t, &[]).mark_members(*from, *as_kind);
            }
        }
        if failed.is_empty() {
            if let Some(s) = self.base.get(&t) {
                return s.clone();
            }
        }
        let graph = &terms[t];
        let timed = graph.vertices >= 100_000 && fabric_model::stage_timing::enabled();
        let mark = |path: &str| {
            if timed {
                fabric_model::stage_timing::mark(&format!(
                    "composition_term_{t}_{path}_vertices_{}_ports_{}_edge_runs_{}_ranked_edges_{}",
                    graph.vertices,
                    graph.ports.len(),
                    graph.edge_runs.len(),
                    graph.ranked_edges.len(),
                ));
            }
        };
        if !self.no_runs {
            let own: Vec<Target> = failed
                .iter()
                .filter(|(p, _)| p.is_empty())
                .map(|(_, tg)| *tg)
                .collect();
            let modified = if own.is_empty() {
                Some(None)
            } else {
                terms[t].for_own_changes(&own).map(Some)
            };
            if let Some(modified) = modified {
                let g = modified.as_ref().unwrap_or(&terms[t]);
                mark("ranges");
                let mut found = self.term_runs(terms, g, failed);
                if found.is_none() {
                    // Probes add weights, so the entire boundary still
                    // crosses each lattice slice in a fully exported wrapper.
                    let no_cuts = failed.iter().all(|&(_, target)| {
                        matches!(target, Target::Probe(..) | Target::MarkSubtree(..))
                    });
                    if no_cuts && g.fully_exported_edge_free() {
                        mark("lattice_fully_exported_bypass");
                    } else {
                        mark("lattice");
                        found = self.term_lattice(terms, g, failed);
                    }
                }
                if let Some(summary) = found {
                    self.computed += 1;
                    if failed.is_empty() {
                        self.base.insert(t, summary.clone());
                    }
                    return summary;
                }
            }
            if terms[t].states_runs() {
                self.row_fallbacks += 1;
            }
        }
        self.computed += 1;
        let summary = if failed.is_empty() && !self.no_runs {
            mark("sparse_rows");
            self.sparse_rows(terms, graph, mark)
        } else {
            mark("rows");
            self.rows(terms, graph, failed)
        };
        if failed.is_empty() {
            self.base.insert(t, summary.clone());
        }
        summary
    }

    /// Contract each child boundary class directly on its wired parent vertices.
    /// For an ordinary summary no temporary child node is needed. Retain a
    /// count map only for a root with weights and close the idle roots in bulk.
    fn sparse_rows(
        &mut self,
        terms: &[LocalGraph],
        graph: &LocalGraph,
        mark: impl Fn(&str),
    ) -> Summary {
        let repeated_boundary::Projection { ranks, mut closed } = if self.fold_exported {
            self.project_repeated_boundaries(terms, graph)
        } else {
            repeated_boundary::Projection::default()
        };
        let vertices = graph.vertices as usize - ranks.removed();
        let mut dsu = Dsu::new(vertices);
        let edges = graph
            .edges
            .iter()
            .copied()
            .chain(graph.edge_runs.iter().flat_map(EdgeRun::rows))
            .chain(graph.ranked_edges.iter().flat_map(RankedEdgeRun::rows));
        for (a, b, _) in edges {
            dsu.union(ranks.vertex(a as usize), ranks.vertex(b as usize));
        }

        mark("sparse_edges_done");
        let mut totals = HashMap::<usize, Counts>::new();
        for (index, placement) in graph.children.iter().enumerate() {
            let mut live_runs = placement
                .runs
                .iter()
                .enumerate()
                .filter(|(run_index, run)| run.len != 0 && !ranks.covers((index, *run_index)))
                .peekable();
            if live_runs.peek().is_none() {
                continue;
            }
            let child = self.term(terms, placement.term, &[]);
            let mut unweighted_singletons = None;
            let mut weighted_ports = Vec::new();
            for (_, run) in live_runs {
                let mult = u128::from(run.len);
                closed.summary(&child, mult);
                if run.len > 1
                    && *unweighted_singletons.get_or_insert_with(|| {
                        child
                            .classes
                            .iter()
                            .all(|class| class.counts.is_empty() && class.ports.len() == 1)
                    })
                {
                    // A wired, weightless singleton adds neither a union nor weight.
                    // An unwired one still contributes an empty component in every copy.
                    let unwired = child
                        .classes
                        .iter()
                        .filter(|class| run.wires[class.ports[0] as usize].is_none())
                        .count();
                    if unwired != 0 {
                        closed.component(&Counts::new(), unwired as u128 * mult);
                    }
                    continue;
                }
                let shared = run.wires.iter().flatten().all(|wire| wire.step == 0);
                if self.physical_contexts && !shared {
                    if let Some(spans) =
                        exterior_weights::project(&child.classes, run, graph.vertices as usize)
                    {
                        // One live wire cannot join parent components. Its
                        // weights belong to the actual parent vertex; unwired
                        // classes contribute one closed component per copy.
                        for class in &child.classes {
                            if class.ports.iter().all(|&p| run.wires[p as usize].is_none()) {
                                closed.component(&class.counts, mult);
                            }
                        }
                        weighted_ports.extend(spans);
                        continue;
                    }
                }
                let (copies, mult) = if shared {
                    (1, mult)
                } else {
                    self.walked += run.len;
                    (run.len, 1)
                };
                for cell in 0..copies {
                    for class in &child.classes {
                        let mut attached = class.ports.iter().filter_map(|&port| {
                            let wire = run.wires[port as usize]?;
                            let vertex = (wire.base + wire.step * cell as i64) as usize;
                            Some(ranks.vertex(vertex))
                        });
                        let Some(first) = attached.next() else {
                            closed.component(&class.counts, mult);
                            continue;
                        };
                        let mut root = dsu.find(first);
                        for vertex in attached {
                            let other = dsu.find(vertex);
                            if root == other {
                                continue;
                            }
                            dsu.union(root, other);
                            let (kept, removed) = (root.min(other), root.max(other));
                            if let Some(counts) = totals.remove(&removed) {
                                add_counts(totals.entry(kept).or_default(), &counts, 1);
                            }
                            root = kept;
                        }
                        if !class.counts.is_empty() {
                            add_counts(totals.entry(root).or_default(), &class.counts, mult);
                        }
                    }
                }
            }
            exterior_weights::visit(
                graph.vertices as usize,
                weighted_ports,
                |vertex, key, members| {
                    let root = dsu.find(ranks.vertex(vertex));
                    *totals.entry(root).or_default().entry(key).or_default() += members;
                },
            );
        }
        mark("sparse_children_done");
        for (vertex, kind, domain, count) in graph.all_weights() {
            *totals
                .entry(dsu.find(ranks.vertex(vertex as usize)))
                .or_default()
                .entry((kind, domain))
                .or_default() += u128::from(count);
        }
        // The quotient changes vertex representatives, while each exported
        // ordinal still names the same component in the original port order.
        let mut by_root = BTreeMap::<usize, Vec<u32>>::new();
        for (port, &vertex) in graph.ports.iter().enumerate() {
            by_root
                .entry(dsu.find(ranks.vertex(vertex as usize)))
                .or_default()
                .push(port as u32);
        }
        let remaining = ranks.finish_counts(vertices, &mut dsu, &mut totals);
        let idle = remaining
            - totals.len()
            - by_root
                .keys()
                .filter(|root| !totals.contains_key(root))
                .count();
        if idle != 0 {
            closed.component(&Counts::new(), idle as u128);
        }
        let mut classes: Vec<_> = by_root
            .into_iter()
            .map(|(root, ports)| Class {
                ports,
                counts: totals.remove(&root).unwrap_or_default(),
            })
            .collect();
        classes.sort_by_key(|class| class.ports[0]);
        for counts in totals.into_values() {
            closed.component(&counts, 1);
        }
        closed.finish(classes)
    }

    /// `g` composed over its rows (stated runs expanded): the oracle of the run paths, and what
    /// a piece of a lattice is composed with.
    fn rows(
        &mut self,
        terms: &[LocalGraph],
        g: &LocalGraph,
        failed: &[(&[(usize, u64)], Target)],
    ) -> Summary {
        let mut dead_edges = std::collections::BTreeSet::new();
        let mut dead_vertices = std::collections::BTreeSet::new();
        for (path, target) in failed {
            if path.is_empty() {
                match target {
                    Target::Edge(e) => {
                        dead_edges.insert(*e);
                    }
                    Target::Vertex(v) => {
                        dead_vertices.insert(*v);
                    }
                    Target::Probe(..) | Target::MarkSubtree(..) => {}
                }
            }
        }
        #[cfg(test)]
        {
            self.dense_row_vertices += g.vertices as usize;
        }
        // Nodes: own vertices, then one per class of each child cell.
        let mut sizes: Vec<Counts> = vec![Counts::new(); g.vertices as usize];
        let mut dsu = Dsu((0..g.vertices as usize).collect());
        for (a, b, id) in g.all_edges() {
            if dead_edges.contains(&id) || dead_vertices.contains(&a) || dead_vertices.contains(&b)
            {
                continue;
            }
            dsu.union(a as usize, b as usize);
        }
        for (v, kind, domain, count) in g.all_weights() {
            if !dead_vertices.contains(&v) {
                *sizes[v as usize].entry((kind, domain)).or_default() += u128::from(count);
            }
        }
        for &(path, target) in failed {
            if let Target::Probe(vertex, probe) = target {
                if path.is_empty() && !dead_vertices.contains(&vertex) {
                    sizes[vertex as usize].insert((KIND_PROBE, probe), 1);
                }
            }
        }
        let mut closed_counts = Counts::new();
        let mut closed_pairs = Counts::new();
        let mut closed_hist = Hist::new();
        let mut closed_joint = Joint::new();
        let mut closed_sig: BTreeMap<Counts, u128> = BTreeMap::new();
        // Child classes as extra nodes, resolved after all unions.
        let mut extra: Vec<Counts> = Vec::new();
        let mut extra_links: Vec<(usize, usize)> = Vec::new(); // (extra node, parent vertex)
        let changes = child_changes(failed);
        let mut sink = Sink {
            extra: &mut extra,
            links: &mut extra_links,
            closed_counts: &mut closed_counts,
            closed_pairs: &mut closed_pairs,
            closed_hist: &mut closed_hist,
            closed_joint: &mut closed_joint,
            closed_sig: &mut closed_sig,
            dead: &dead_vertices,
        };
        for (pi, placement) in g.children.iter().enumerate() {
            for run in &placement.runs {
                let end = run.start + run.len;
                // Cells a failure reaches are summarized on their own; every other cell of the
                // run shares the term's base summary.
                let mut exceptions = Vec::new();
                for (&(_, cell), sub) in changes.range((pi, run.start)..(pi, end)) {
                    exceptions.push(cell);
                    let s = self.term(terms, placement.term, sub);
                    sink.place(run, cell, &s, 1);
                }
                let plain = run.len - exceptions.len() as u64;
                if plain == 0 {
                    continue;
                }
                let s = self.term(terms, placement.term, &[]);
                if run.wires.iter().flatten().all(|w| w.step == 0) {
                    // Every plain cell lands on the same vertices: one entry, multiplied.
                    let first = (run.start..end)
                        .find(|c| exceptions.binary_search(c).is_err())
                        .expect("a plain cell exists");
                    sink.place(run, first, &s, u128::from(plain));
                } else {
                    // Each plain cell lands on its own vertices of this term: one entry per
                    // vertex the run wires, with the base summary shared (no summary per cell).
                    for cell in run.start..end {
                        if exceptions.binary_search(&cell).is_err() {
                            self.walked += 1;
                            sink.place(run, cell, &s, 1);
                        }
                    }
                }
            }
        }
        // Union extras with their vertices in a second union-find over vertices plus extras.
        let n = g.vertices as usize;
        let mut all = Dsu((0..n + extra.len()).collect());
        for v in 0..n {
            let r = dsu.find(v);
            all.union(v, r);
        }
        for &(node, v) in &extra_links {
            all.union(n + node, v);
        }
        let mut totals: HashMap<usize, Counts> = HashMap::new();
        for v in 0..n {
            let r = all.find(v);
            let e = totals.entry(r).or_default();
            for (k, m) in &sizes[v] {
                *e.entry(*k).or_default() += m;
            }
        }
        for (i, c) in extra.iter().enumerate() {
            let r = all.find(n + i);
            let e = totals.entry(r).or_default();
            for (k, m) in c {
                *e.entry(*k).or_default() += m;
            }
        }
        let mut by_root: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
        for (i, &v) in g.ports.iter().enumerate() {
            if dead_vertices.contains(&v) {
                // A removed port vertex still is a port: a class of its own with no members.
                by_root.entry(usize::MAX - i).or_default().push(i as u32);
                continue;
            }
            by_root
                .entry(all.find(v as usize))
                .or_default()
                .push(i as u32);
        }
        let mut classes = Vec::new();
        for (root, ports) in &by_root {
            let counts = totals.remove(root).unwrap_or_default();
            classes.push(Class {
                ports: ports.clone(),
                counts,
            });
        }
        for (_, counts) in totals {
            joint_of(&counts, 1, &mut closed_joint);
            *closed_sig.entry(counts.clone()).or_default() += 1;
            for (k, m) in counts {
                *closed_counts.entry(k).or_default() += m;
                *closed_pairs.entry(k).or_default() += pairs(m);
                *closed_hist.entry((k.0, k.1, m)).or_default() += 1;
            }
        }
        let mut classes = classes;
        classes.sort_by_key(|c| c.ports[0]);
        let summary = Summary {
            classes,
            closed_counts,
            closed_pairs,
            closed_components: closed_hist,
            closed_joint,
            closed_by_counts: closed_sig,
        };
        summary
    }
}

/// What a cut removes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum CutTarget {
    /// An own vertex of the term.
    Vertex(u32),
    /// A bridge: the edge id (a unit of one edge).
    Edge(u32),
    /// A unit of several edges of this term whose joint removal disconnects. A unit with edges
    /// in other terms is judged by the caller (fail every address, compare the summaries).
    Unit(u64),
}

/// Marks an outside class among the ports of a [`Part`] (`OUTSIDE + class index`).
pub const OUTSIDE: u32 = 1 << 31;

/// One side of a cut: its member counts and the boundary ports it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub counts: Counts,
    pub ports: Vec<u32>,
}

/// A cut vertex or bridge of one term's composed graph (own vertices, one node per class of each
/// child cell), with the parts its removal separates inside the term. A part with ports may be
/// rejoined by the outside; the context decides that (see `Context`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    pub target: CutTarget,
    pub parts: Vec<Part>,
}

struct Composed {
    n: usize,
    edges: Vec<(usize, usize, Option<u32>)>,
    counts: Vec<Counts>,
    ports: Vec<Vec<u32>>,
    pendants: cut_pendants::Projection,
}

impl Composed {
    fn mark_local_vertices(&mut self, vertices: &[u32], rank: impl Fn(usize) -> usize) {
        for &vertex in vertices {
            self.counts[rank(vertex as usize)].insert((KIND_LOCAL_VERTEX, vertex), 1);
        }
    }
}

impl Engine {
    fn composed(&mut self, terms: &[LocalGraph], t: TermId) -> Composed {
        self.composed_skipping(terms, t, None, &Ranks::default(), false)
    }

    /// The composed graph without the run `(placement, run)` (its cells are the queried ones).
    fn composed_skipping(
        &mut self,
        terms: &[LocalGraph],
        t: TermId,
        skip: Option<(usize, usize)>,
        ranks: &Ranks,
        project_pendants: bool,
    ) -> Composed {
        let g = &terms[t];
        let physical_vertices = g.vertices as usize;
        let vertices = physical_vertices - ranks.removed();
        let rank = |v| ranks.vertex(v);
        let mut c = Composed {
            n: vertices,
            edges: g
                .all_edges()
                .into_iter()
                .map(|(a, b, id)| (rank(a as usize), rank(b as usize), Some(id)))
                .collect(),
            counts: vec![Counts::new(); vertices],
            ports: vec![Vec::new(); vertices],
            pendants: cut_pendants::Projection::default(),
        };
        for (v, kind, domain, count) in g.all_weights() {
            *c.counts[rank(v as usize)]
                .entry((kind, domain))
                .or_default() += u128::from(count);
        }
        for (v, counts) in ranks.weighted_vertices() {
            add_counts(&mut c.counts[v], counts, 1);
        }
        for (i, &v) in g.ports.iter().enumerate() {
            c.ports[rank(v as usize)].push(i as u32);
        }
        for (pi, placement) in g.children.iter().enumerate() {
            let s = self.term(terms, placement.term, &[]);
            let mut exterior_weights = Vec::new();
            for (ri, run) in placement.runs.iter().enumerate() {
                if skip == Some((pi, ri)) || ranks.covers((pi, ri)) {
                    continue;
                }
                let shared = run.wires.iter().flatten().all(|w| w.step == 0);
                if !shared
                    && project_pendants
                    && c.pendants.add_run(&s.classes, run, vertices, c.edges.len())
                {
                    continue;
                }
                if skip.is_some() && !shared && !self.no_runs {
                    if let Some(projected) =
                        exterior_weights::project(&s.classes, run, g.vertices as usize)
                    {
                        exterior_weights.extend(projected);
                        continue;
                    }
                }
                let cells: Vec<(u64, u128)> = if shared {
                    vec![(run.start, u128::from(run.len))]
                } else {
                    (run.start..run.start + run.len)
                        .map(|cell| (cell, 1))
                        .collect()
                };
                for (cell, mult) in cells {
                    if !shared {
                        self.walked += 1;
                    }
                    for class in &s.classes {
                        let node = c.n;
                        c.n += 1;
                        c.counts
                            .push(class.counts.iter().map(|(k, m)| (*k, m * mult)).collect());
                        c.ports.push(Vec::new());
                        for &port in &class.ports {
                            if let Some(w) = run.wires[port as usize] {
                                let v = (w.base + w.step * (cell - run.start) as i64) as usize;
                                c.edges.push((node, rank(v), None));
                            }
                        }
                    }
                }
            }
            exterior_weights::add_to(
                &mut c.counts[..vertices],
                physical_vertices,
                rank,
                exterior_weights,
            );
        }
        c
    }

    /// Physical component of each local vertex after composing the children's boundary classes.
    /// These identifiers are local to the term and are joined through wires in its placement.
    pub(crate) fn local_component_roots(&mut self, terms: &[LocalGraph], t: TermId) -> Vec<usize> {
        let composed = self.composed(terms, t);
        let mut components = Dsu::new(composed.n);
        for (a, b, _) in composed.edges {
            components.union(a, b);
        }
        (0..terms[t].vertices as usize)
            .map(|vertex| components.find(vertex))
            .collect()
    }

    /// Prove that no explicit owned edge can be a bridge. The caller has
    /// checked that every local named failure removes a single edge.
    pub(super) fn owned_edges_have_cycles(&mut self, terms: &[LocalGraph], t: TermId) -> bool {
        let graph = &terms[t];
        if self.no_runs
            || !graph.states_runs()
            || !graph.edge_runs.is_empty()
            || !graph.ranked_edges.is_empty()
        {
            return false;
        }
        let ranks = self.project_repeated_boundaries(terms, graph).ranks;
        if ranks.removed() == 0
            || graph.children.iter().enumerate().any(|(placement, child)| {
                child.runs.iter().enumerate().any(|(index, run)| {
                    !ranks.covers((placement, index))
                        && run.wires.iter().flatten().any(|wire| wire.step != 0)
                })
            })
        {
            return false;
        }
        let composed = self.composed_skipping(terms, t, None, &ranks, false);
        let mut support = Dsu::new(composed.n);
        for &(a, b, edge) in &composed.edges {
            if edge.is_none() {
                support.union(a, b);
            }
        }
        let mut vertices = BTreeMap::new();
        let mut vertex = |v| {
            let next = vertices.len() as u32;
            *vertices.entry(support.find(v)).or_insert(next)
        };
        let edges = composed
            .edges
            .into_iter()
            .filter_map(|(a, b, id)| {
                let id = id?;
                let (a, b) = (vertex(a), vertex(b));
                (a != b).then_some((a, b, id))
            })
            .collect();
        let quotient = LocalGraph {
            vertices: vertices.len() as u32,
            edges,
            ..LocalGraph::default()
        };
        // Every contracted class has an actual path entirely inside a child.
        // Cycles in this subset cannot become bridges when adding the rest of
        // the child paths and the outside connections.
        !Engine::default()
            .cuts(&[quotient], 0)
            .iter()
            .any(|cut| matches!(cut.target, CutTarget::Edge(_)))
    }

    /// Cut vertices and bridges of the composed graph of `t` (own vertices and bridge edges only:
    /// cuts inside a child are found in the child). Parts are the pieces of the removed element's
    /// component; wires are never cut targets, parallel edges count as back edges.
    pub fn cuts(&mut self, terms: &[LocalGraph], t: TermId) -> Vec<Cut> {
        self.cuts_in(terms, t, None)
    }

    /// As [`Engine::cuts`], with the outside of the term given by a context signature: one
    /// virtual node per wired class joins the port vertices of that class, so a cut inside the
    /// term separates only what the outside does not rejoin. A part holding outside class `k`
    /// lists `OUTSIDE + k` among its ports.
    /// The cuts of `t` under one cell's outside: `signature` and that cell's outside `counts`
    /// (one per class, as `Contexts::counts`). Each part's counts add the outside counts of the
    /// classes it holds; a part holding one outside class and nothing else is not separated from
    /// the outside, which the caller sees from `ports` (`OUTSIDE + k` markers).
    pub fn cuts_under(
        &mut self,
        terms: &[LocalGraph],
        t: TermId,
        signature: &Signature,
        outside: &[Counts],
    ) -> Vec<Cut> {
        self.cuts_under_observing(terms, t, signature, outside, &[])
    }

    pub(super) fn cuts_under_observing(
        &mut self,
        terms: &[LocalGraph],
        t: TermId,
        signature: &Signature,
        outside: &[Counts],
        vertices: &[u32],
    ) -> Vec<Cut> {
        self.cuts_with_outside(terms, t, signature, outside, true, vertices)
    }

    pub(crate) fn vertex_cuts_under(
        &mut self,
        terms: &[LocalGraph],
        t: TermId,
        signature: &Signature,
        outside: &[Counts],
    ) -> Vec<Cut> {
        self.cuts_with_outside(terms, t, signature, outside, false, &[])
    }

    fn cuts_with_outside(
        &mut self,
        terms: &[LocalGraph],
        t: TermId,
        signature: &Signature,
        outside: &[Counts],
        edge_cuts: bool,
        vertices: &[u32],
    ) -> Vec<Cut> {
        let mut cuts = self.local_cuts(terms, t, Some(signature), edge_cuts, vertices);
        for cut in &mut cuts {
            for part in &mut cut.parts {
                for &p in &part.ports {
                    if p >= OUTSIDE {
                        if let Some(c) = outside.get((p - OUTSIDE) as usize) {
                            for (k, m) in c {
                                *part.counts.entry(*k).or_default() += m;
                            }
                        }
                    }
                }
            }
        }
        cuts
    }

    pub fn cuts_in(
        &mut self,
        terms: &[LocalGraph],
        t: TermId,
        signature: Option<&Signature>,
    ) -> Vec<Cut> {
        self.local_cuts(terms, t, signature, true, &[])
    }

    fn local_cuts(
        &mut self,
        terms: &[LocalGraph],
        t: TermId,
        signature: Option<&Signature>,
        edge_cuts: bool,
        vertices: &[u32],
    ) -> Vec<Cut> {
        let mut c = self.composed_skipping(terms, t, None, &Ranks::default(), !self.no_runs);
        c.mark_local_vertices(vertices, |v| v);
        c.pendants
            .finish(&mut c.counts[..terms[t].vertices as usize]);
        if let Some(sig) = signature {
            for (k, class) in sig.classes.iter().enumerate() {
                if !class.wired {
                    continue;
                }
                let node = c.n;
                c.n += 1;
                c.counts.push(Counts::new());
                c.ports.push(vec![OUTSIDE + k as u32]);
                for &p in &class.ports {
                    c.edges
                        .push((node, terms[t].ports[p as usize] as usize, None));
                }
            }
        }
        let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); c.n]; // (to, edge index)
        for (i, &(a, b, _)) in c.edges.iter().enumerate() {
            adj[a].push((b, i));
            if a != b {
                adj[b].push((a, i));
            }
        }
        let own = terms[t].vertices as usize;
        let mut disc = vec![usize::MAX; c.n];
        let mut low = vec![0usize; c.n];
        let mut sub_counts: Vec<Counts> = c.counts.clone();
        let mut sub_ports: Vec<Vec<u32>> = c.ports.clone();
        let mut parent_edge = vec![usize::MAX; c.n];
        let mut order: Vec<usize> = Vec::new();
        let mut cuts: Vec<Cut> = Vec::new();
        let mut time = 0usize;
        for start in 0..c.n {
            if disc[start] != usize::MAX {
                continue;
            }
            // Iterative DFS over one component.
            let mut stack: Vec<(usize, usize)> = vec![(start, 0)];
            disc[start] = time;
            low[start] = time;
            time += 1;
            let first = order.len();
            order.push(start);
            let mut children_of: HashMap<usize, Vec<usize>> = HashMap::new();
            let mut tree_parent: HashMap<usize, usize> = HashMap::new();
            while let Some(&(v, next)) = stack.last() {
                if next < adj[v].len() {
                    let (w, e) = adj[v][next];
                    stack.last_mut().expect("a frame").1 += 1;
                    if e == parent_edge[v] {
                        continue;
                    }
                    if disc[w] == usize::MAX {
                        disc[w] = time;
                        low[w] = time;
                        time += 1;
                        parent_edge[w] = e;
                        tree_parent.insert(w, v);
                        children_of.entry(v).or_default().push(w);
                        order.push(w);
                        stack.push((w, 0));
                    } else {
                        low[v] = low[v].min(disc[w]);
                    }
                } else {
                    stack.pop();
                    if let Some(&p) = tree_parent.get(&v) {
                        low[p] = low[p].min(low[v]);
                        let (cv, pv) = (
                            std::mem::take(&mut sub_counts[v]),
                            std::mem::take(&mut sub_ports[v]),
                        );
                        for (k, m) in &cv {
                            *sub_counts[p].entry(*k).or_default() += m;
                        }
                        sub_ports[p].extend(pv.iter().copied());
                        sub_counts[v] = cv;
                        sub_ports[v] = pv;
                    }
                }
            }
            // Component totals and the cuts of this component.
            let mut total = Counts::new();
            let mut total_ports: Vec<u32> = Vec::new();
            for &v in &order[first..] {
                for (k, m) in &c.counts[v] {
                    *total.entry(*k).or_default() += m;
                }
                total_ports.extend(c.ports[v].iter().copied());
            }
            let minus = |a: &Counts, b: &Counts| -> Counts {
                a.iter()
                    .map(|(k, m)| (*k, m - b.get(k).copied().unwrap_or(0)))
                    .filter(|(_, m)| *m > 0)
                    .collect()
            };
            for &v in &order[first..] {
                let kids = children_of.get(&v).cloned().unwrap_or_default();
                // Bridge: the tree edge to the parent is a bridge when low[v] > disc[parent].
                if let Some(&p) = tree_parent.get(&v).filter(|_| edge_cuts) {
                    if low[v] > disc[p] {
                        if let Some(id) = c.edges[parent_edge[v]].2 {
                            let inside = Part {
                                counts: sub_counts[v].clone(),
                                ports: sub_ports[v].clone(),
                            };
                            let rest = Part {
                                counts: minus(&total, &sub_counts[v]),
                                ports: total_ports
                                    .iter()
                                    .copied()
                                    .filter(|x| !sub_ports[v].contains(x))
                                    .collect(),
                            };
                            cuts.push(Cut {
                                target: CutTarget::Edge(id),
                                parts: vec![inside, rest],
                            });
                        }
                    }
                }
                // Cut vertex: children with low >= disc[v] are separate parts.
                if (v) < own {
                    let separated: Vec<usize> = kids
                        .iter()
                        .copied()
                        .filter(|&w| low[w] >= disc[v])
                        .collect();
                    let is_root = !tree_parent.contains_key(&v);
                    let leaves = c.pendants.at(v);
                    let is_cut = if is_root {
                        kids.len() + leaves.len() >= 2
                    } else {
                        !separated.is_empty() || !leaves.is_empty()
                    };
                    if is_cut {
                        let mut parts: Vec<Part> = Vec::new();
                        let mut used_counts = c.counts[v].clone();
                        let mut used_ports = c.ports[v].clone();
                        let take: Vec<usize> = if is_root {
                            kids.clone()
                        } else {
                            separated.clone()
                        };
                        let mut leaves = leaves.into_iter().peekable();
                        for w in &take {
                            while let Some(leaf) =
                                leaves.next_if(|leaf| leaf.before(parent_edge[*w]))
                            {
                                parts.push(leaf.part());
                            }
                            parts.push(Part {
                                counts: sub_counts[*w].clone(),
                                ports: sub_ports[*w].clone(),
                            });
                            for (k, m) in &sub_counts[*w] {
                                *used_counts.entry(*k).or_default() += m;
                            }
                            used_ports.extend(sub_ports[*w].iter().copied());
                        }
                        // Their weights were already included in this vertex's total.
                        parts.extend(leaves.map(|leaf| leaf.part()));
                        if !is_root {
                            let rest_ports: Vec<u32> = total_ports
                                .iter()
                                .copied()
                                .filter(|x| !used_ports.contains(x))
                                .collect();
                            parts.push(Part {
                                counts: minus(&total, &used_counts),
                                ports: rest_ports,
                            });
                        }
                        cuts.push(Cut {
                            target: CutTarget::Vertex(v as u32),
                            parts,
                        });
                    }
                }
            }
        }
        if !edge_cuts {
            cuts.sort_by_key(|cut| cut.target);
            return cuts;
        }
        // Units of several edges in this term: the Tarjan bridge test is for single edges only.
        let mut by_key: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
        for (id, key) in terms[t].all_units() {
            by_key.entry(key).or_default().push(id);
        }
        by_key.retain(|_, ids| ids.len() > 1);
        let multi: std::collections::BTreeSet<u32> = by_key.values().flatten().copied().collect();
        cuts.retain(|cut| !matches!(cut.target, CutTarget::Edge(id) if multi.contains(&id)));
        for (key, ids) in &by_key {
            let mut d = Dsu((0..c.n).collect());
            for &(a, b, id) in &c.edges {
                if id.is_none_or(|id| !ids.contains(&id)) {
                    d.union(a, b);
                }
            }
            let mut roots: Vec<usize> = Vec::new();
            for &(a, b, id) in &c.edges {
                if id.is_some_and(|id| ids.contains(&id)) {
                    for end in [a, b] {
                        let r = d.find(end);
                        if !roots.contains(&r) {
                            roots.push(r);
                        }
                    }
                }
            }
            if roots.len() < 2 {
                continue;
            }
            let mut parts: Vec<Part> = Vec::new();
            for &root in &roots {
                let mut part = Part {
                    counts: Counts::new(),
                    ports: Vec::new(),
                };
                for v in 0..c.n {
                    if d.find(v) == root {
                        for (k, m) in &c.counts[v] {
                            *part.counts.entry(*k).or_default() += m;
                        }
                        part.ports.extend(c.ports[v].iter().copied());
                    }
                }
                parts.push(part);
            }
            cuts.push(Cut {
                target: CutTarget::Unit(*key),
                parts,
            });
        }
        cuts.sort_by_key(|c| c.target);
        cuts
    }
}

/// What the outside of a child cell connects, per group of its ports.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct OutsideClass {
    /// Child port indices that the outside connects together.
    pub ports: Vec<u32>,
    /// False for a port left unwired in this cell.
    pub wired: bool,
    /// Which (kind, domain) members the outside of the class holds (booleans, not counts).
    pub has_members: Vec<(Kind, Domain)>,
}

/// The partition of a child's ports by the outside, with per-class booleans: what decides every
/// cut inside the child. It never carries counts, so a line of identical cells has a handful of
/// signatures, not one per cell.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Signature {
    pub classes: Vec<OutsideClass>,
}

#[derive(Debug, Clone)]
pub struct ContextGroup {
    pub signature: Signature,
    /// The cells of the run with this signature, ascending.
    pub cells: Vec<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct Contexts {
    pub groups: Vec<ContextGroup>,
    /// Per cell, the outside counts of each class of its signature (same order): what the
    /// part sizes of a cut add to the inside counts.
    pub counts: BTreeMap<u64, Vec<Counts>>,
}

pub(super) enum RunContexts {
    Shared {
        cells: std::ops::Range<u64>,
        signature: Signature,
        counts: Vec<Counts>,
    },
    Listed(Contexts),
}

thread_local! {
    static LISTED_CONTEXT_CELLS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Number of placed outside-context rows explicitly materialized on this thread.
/// Shared ranges and bounded rendering of returned names do not enter this count.
pub fn materialized_context_cells() -> u64 {
    LISTED_CONTEXT_CELLS.get()
}

impl RunContexts {
    fn into_listed(self) -> Contexts {
        match self {
            Self::Listed(contexts) => contexts,
            Self::Shared {
                cells,
                signature,
                counts,
            } => {
                LISTED_CONTEXT_CELLS.set(LISTED_CONTEXT_CELLS.get() + cells.end - cells.start);
                Contexts {
                    counts: cells.clone().map(|cell| (cell, counts.clone())).collect(),
                    groups: vec![ContextGroup {
                        signature,
                        cells: cells.collect(),
                    }],
                }
            }
        }
    }
}

/// A union-find with rollback and member counts.
struct Rollback {
    parent: Vec<usize>,
    size: Vec<usize>,
    counts: Vec<Counts>,
    log: Vec<(usize, usize, Counts)>,
}

impl Rollback {
    fn find(&self, mut x: usize) -> usize {
        while self.parent[x] != x {
            x = self.parent[x];
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) {
        let (mut a, mut b) = (self.find(a), self.find(b));
        if a == b {
            return;
        }
        if self.size[a] < self.size[b] {
            std::mem::swap(&mut a, &mut b);
        }
        // Attach b under a.
        let prev = self.counts[a].clone();
        let moved = self.counts[b].clone();
        for (k, m) in moved {
            *self.counts[a].entry(k).or_default() += m;
        }
        self.parent[b] = a;
        self.size[a] += self.size[b];
        self.log.push((b, a, prev));
    }
    fn mark(&self) -> usize {
        self.log.len()
    }
    fn rollback(&mut self, mark: usize) {
        while self.log.len() > mark {
            let (b, a, prev) = self.log.pop().expect("a log entry");
            self.size[a] -= self.size[b];
            self.parent[b] = b;
            self.counts[a] = prev;
        }
    }
}

/// Each port of a contiguous bank lands in its own exterior component.
/// Other copies can only connect their own components, so removing the
/// queried copy leaves its exterior exactly as it was. Match the complete
/// weight map by port, including any markers supplied by the caller.
fn disjoint_wire_components(
    dsu: &Rollback,
    vertices: u32,
    run: &WireRun,
    ports: usize,
    rank: impl Fn(usize) -> usize,
) -> bool {
    let Some(span) = wired_span(run, ports, vertices) else {
        return false;
    };
    let reference: Vec<_> = span
        .clone()
        .take(ports)
        .map(|v| &dsu.counts[dsu.find(rank(v))])
        .collect();
    let mut seen = vec![0u64; dsu.parent.len().div_ceil(64)];
    span.zip(reference.iter().copied().cycle())
        .all(|(v, expected)| {
            let root = dsu.find(rank(v));
            let word = &mut seen[root / 64];
            let bit = 1 << (root % 64);
            let unvisited = *word & bit == 0;
            *word |= bit;
            unvisited && &dsu.counts[root] == expected
        })
}

/// Prove every wire column reaches one fixed exterior component before the
/// queried siblings are connected. Index consecutive addresses of the same
/// component at the wire stride, over the parent's existing local vertices.
fn uniform_wire_components(
    dsu: &Rollback,
    vertices: usize,
    run: &WireRun,
    rank: impl Fn(usize) -> usize,
) -> bool {
    let mut moving = run.wires.iter().flatten().filter(|wire| wire.step != 0);
    let Some(first) = moving.next() else {
        return true;
    };
    let Ok(stride) = usize::try_from(first.step.unsigned_abs()) else {
        return false;
    };
    if moving.any(|wire| wire.step.unsigned_abs() != first.step.unsigned_abs()) {
        return false;
    }
    let mut range = vertices..0;
    let mut columns = Vec::new();
    for wire in run.wires.iter().flatten() {
        let start = i128::from(wire.base);
        let end = start + i128::from(wire.step) * i128::from(run.len - 1);
        let Ok(lo) = usize::try_from(start.min(end)) else {
            return false;
        };
        let Ok(hi) = usize::try_from(start.max(end)) else {
            return false;
        };
        if hi >= vertices {
            return false;
        }
        if wire.step != 0 {
            range.start = range.start.min(lo);
            range.end = range.end.max(hi + 1);
            columns.push((lo, hi));
        }
    }
    let mut through = vec![0; range.len()];
    for at in range.clone().rev() {
        through[at - range.start] = at
            .checked_add(stride)
            .filter(|&next| next < range.end && dsu.find(rank(at)) == dsu.find(rank(next)))
            .map_or(at, |next| through[next - range.start]);
    }
    columns
        .into_iter()
        .all(|(lo, hi)| through[lo - range.start] >= hi)
}

impl Engine {
    /// The outside of every cell of run `run` of placement `placement` in `parent`, relative to
    /// `parent` alone (a parent with ports adds its own context classes through `parent_ctx`:
    /// each `(ports, counts)` is one virtual node joined to those port vertices).
    pub fn contexts(
        &mut self,
        terms: &[LocalGraph],
        parent: TermId,
        placement: usize,
        run: usize,
        parent_ctx: &[(Vec<u32>, Counts)],
    ) -> Contexts {
        self.contexts_observing(terms, parent, placement, run, parent_ctx, &[])
    }

    pub(super) fn contexts_observing(
        &mut self,
        terms: &[LocalGraph],
        parent: TermId,
        placement: usize,
        run: usize,
        parent_ctx: &[(Vec<u32>, Counts)],
        vertices: &[u32],
    ) -> Contexts {
        self.run_contexts(terms, parent, placement, run, parent_ctx, vertices)
            .into_listed()
    }

    pub(super) fn run_contexts(
        &mut self,
        terms: &[LocalGraph],
        parent: TermId,
        placement: usize,
        run: usize,
        parent_ctx: &[(Vec<u32>, Counts)],
        vertices: &[u32],
    ) -> RunContexts {
        let g = &terms[parent];
        let pl = &g.children[placement];
        let r = &pl.runs[run];
        if r.len == 0 {
            return RunContexts::Listed(Contexts::default());
        }
        let child = self.term(terms, pl.term, &[]);
        let omitted = (placement, run);
        let ranks = if self.no_runs {
            Ranks::default()
        } else {
            self.project_joining_exteriors(terms, g, omitted)
        };
        let rank = |v| ranks.vertex(v);
        let mut base = self.composed_skipping(terms, parent, Some(omitted), &ranks, false);
        base.mark_local_vertices(vertices, rank);
        // Nodes: the base plus one virtual node per parent context class.
        let mut counts = base.counts;
        let mut edges: Vec<(usize, usize)> = base.edges.iter().map(|&(a, b, _)| (a, b)).collect();
        for (ports, cs) in parent_ctx {
            let node = counts.len();
            counts.push(cs.clone());
            for &p in ports {
                edges.push((node, rank(g.ports[p as usize] as usize)));
            }
        }
        let mut dsu = Rollback {
            parent: (0..counts.len()).collect(),
            size: vec![1; counts.len()],
            counts,
            log: Vec::new(),
        };
        for (a, b) in edges {
            dsu.union(a, b);
        }
        let ports = child
            .classes
            .iter()
            .flat_map(|c| c.ports.iter().copied())
            .max()
            .map_or(0, |m| m + 1);
        let nports = ports.max(r.wires.len() as u32) as usize;
        let query = |dsu: &Rollback, cell: u64| -> (Signature, Vec<Counts>) {
            let mut groups: BTreeMap<usize, (Vec<u32>, Counts)> = BTreeMap::new();
            let mut classes: Vec<(OutsideClass, Counts)> = Vec::new();
            for port in 0..nports {
                match r.wires.get(port).copied().flatten() {
                    Some(w) => {
                        let v = (w.base + w.step * (cell - r.start) as i64) as usize;
                        let root = dsu.find(rank(v));
                        let e = groups
                            .entry(root)
                            .or_insert_with(|| (Vec::new(), dsu.counts[root].clone()));
                        e.0.push(port as u32);
                    }
                    None => classes.push((
                        OutsideClass {
                            ports: vec![port as u32],
                            wired: false,
                            has_members: Vec::new(),
                        },
                        Counts::new(),
                    )),
                }
            }
            for (_, (ps, cs)) in groups {
                let has: Vec<(Kind, Domain)> = cs
                    .iter()
                    .filter(|(_, m)| **m > 0)
                    .map(|(k, _)| *k)
                    .collect();
                classes.push((
                    OutsideClass {
                        ports: ps,
                        wired: true,
                        has_members: has,
                    },
                    cs,
                ));
            }
            classes.sort_by(|a, b| a.0.cmp(&b.0));
            let counts = classes.iter().map(|(_, c)| c.clone()).collect();
            (
                Signature {
                    classes: classes.into_iter().map(|(c, _)| c).collect(),
                },
                counts,
            )
        };
        let fixed_wires = r.wires.iter().flatten().all(|wire| wire.step == 0);
        let moving_run = !fixed_wires && !self.no_runs && r.len > 1;
        let disjoint = moving_run && disjoint_wire_components(&dsu, g.vertices, r, nports, rank);
        let uniform_components = moving_run
            && !disjoint
            && vertices.is_empty()
            && uniform_wire_components(&dsu, g.vertices as usize, r, rank);

        if self.physical_contexts
            && moving_run
            && !disjoint
            && !uniform_components
            && vertices.is_empty()
        {
            if let Some((signature, counts)) = physical_context::physical_outside(
                &dsu,
                g.vertices,
                r,
                &child.classes,
                nports,
                &ranks,
            ) {
                self.walked += 1;

                return RunContexts::Shared {
                    cells: r.start..r.start + r.len,
                    signature,
                    counts,
                };
            }
        }
        if moving_run
            && !disjoint
            && !uniform_components
            && ranks.removed() == 0
            && vertices.is_empty()
            && rotated_context::add_rotated_children(
                &mut dsu,
                g.vertices,
                r,
                &child.classes,
                nports,
            )
            .is_some()
        {
            let (signature, counts) = query(&dsu, r.start);
            self.walked += 1;
            return RunContexts::Shared {
                cells: r.start..r.start + r.len,
                signature,
                counts,
            };
        }
        if fixed_wires || disjoint || uniform_components {
            let copies = u128::from(r.len - 1);
            if !disjoint && copies != 0 {
                // All other copies join and weight the same classes. Add
                // precisely len - 1 children before querying the representative.
                for class in &child.classes {
                    let mut wired = class
                        .ports
                        .iter()
                        .filter_map(|&p| r.wires[p as usize].map(|wire| rank(wire.base as usize)));
                    if let Some(first) = wired.next() {
                        for vertex in wired {
                            dsu.union(first, vertex);
                        }
                        let root = dsu.find(first);
                        for (&kind, &members) in &class.counts {
                            *dsu.counts[root].entry(kind).or_default() += members * copies;
                        }
                    }
                }
            }
            let (signature, counts) = query(&dsu, r.start);
            self.walked += 1;
            RunContexts::Shared {
                cells: r.start..r.start + r.len,
                signature,
                counts,
            }
        } else {
            LISTED_CONTEXT_CELLS.set(LISTED_CONTEXT_CELLS.get() + r.len);
            let mut cell_edges: Vec<Vec<(usize, usize)>> = Vec::new();
            for cell in 0..r.len {
                let mut edges = Vec::new();
                for class in &child.classes {
                    let node = dsu.counts.len();
                    dsu.parent.push(node);
                    dsu.size.push(1);
                    dsu.counts.push(class.counts.clone());
                    for &port in &class.ports {
                        if let Some(wire) = r.wires[port as usize] {
                            edges
                                .push((node, rank((wire.base + wire.step * cell as i64) as usize)));
                        }
                    }
                }
                cell_edges.push(edges);
            }
            let mut stack_walked = 0u64;
            fn solve(
                lo: usize,
                hi: usize,
                dsu: &mut Rollback,
                cell_edges: &[Vec<(usize, usize)>],
                start: u64,
                walked: &mut u64,
                visit: &mut dyn FnMut(&Rollback, u64),
            ) {
                if hi - lo == 1 {
                    visit(dsu, start + lo as u64);
                    return;
                }
                let mid = (lo + hi) / 2;
                let mark = dsu.mark();
                for es in &cell_edges[mid..hi] {
                    *walked += 1;
                    for (a, b) in es {
                        dsu.union(*a, *b);
                    }
                }
                solve(lo, mid, dsu, cell_edges, start, walked, visit);
                dsu.rollback(mark);
                for es in &cell_edges[lo..mid] {
                    *walked += 1;
                    for (a, b) in es {
                        dsu.union(*a, *b);
                    }
                }
                solve(mid, hi, dsu, cell_edges, start, walked, visit);
                dsu.rollback(mark);
            }
            let mut results: Vec<(u64, Signature, Vec<Counts>)> = Vec::new();
            solve(
                0,
                cell_edges.len(),
                &mut dsu,
                &cell_edges,
                r.start,
                &mut stack_walked,
                &mut |d, cell| {
                    let (sig, cs) = query(d, cell);
                    results.push((cell, sig, cs));
                },
            );
            self.walked += stack_walked;
            let mut out = Contexts::default();
            let mut by_sig: BTreeMap<Signature, Vec<u64>> = BTreeMap::new();
            for (cell, sig, cs) in results {
                by_sig.entry(sig).or_default().push(cell);
                out.counts.insert(cell, cs);
            }
            for (signature, mut cells) in by_sig {
                cells.sort_unstable();
                out.groups.push(ContextGroup { signature, cells });
            }
            RunContexts::Listed(out)
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Stated runs read as stated (layer L1)

/// Closed-component accumulators of one summary.
#[derive(Default)]
struct Closed {
    counts: Counts,
    pairs: Counts,
    hist: Hist,
    joint: Joint,
    sig: BTreeMap<Counts, u128>,
}

impl Closed {
    fn finish(self, classes: Vec<Class>) -> Summary {
        Summary {
            classes,
            closed_counts: self.counts,
            closed_pairs: self.pairs,
            closed_components: self.hist,
            closed_joint: self.joint,
            closed_by_counts: self.sig,
        }
    }

    /// `times` closed components holding `c` each.
    fn component(&mut self, c: &Counts, times: u128) {
        for (k, m) in c {
            *self.counts.entry(*k).or_default() += m * times;
            *self.pairs.entry(*k).or_default() += pairs(*m) * times;
            *self.hist.entry((k.0, k.1, *m)).or_default() += times;
        }
        joint_of(c, times, &mut self.joint);
        *self.sig.entry(c.clone()).or_default() += times;
    }

    /// `times` copies of a child summary's closed components.
    fn summary(&mut self, s: &Summary, times: u128) {
        for (k, m) in &s.closed_counts {
            *self.counts.entry(*k).or_default() += m * times;
        }
        for (k, m) in &s.closed_pairs {
            *self.pairs.entry(*k).or_default() += m * times;
        }
        for (k, n) in &s.closed_components {
            *self.hist.entry(*k).or_default() += n * times;
        }
        for (k, n) in &s.closed_joint {
            *self.joint.entry(*k).or_default() += n * times;
        }
        for (c, n) in &s.closed_by_counts {
            *self.sig.entry(c.clone()).or_default() += n * times;
        }
    }
}

fn add_counts(into: &mut Counts, from: &Counts, times: u128) {
    for (k, m) in from {
        *into.entry(*k).or_default() += m * times;
    }
}

/// One class of a child as the run path links it: the vertex it lands on in the cell (a stepping
/// port: `base + (cell - start)`) and the fixed vertices it lands on (shared ports).
struct RunClass {
    counts: Counts,
    step_base: Option<i64>,
    fixed: Vec<i64>,
}

impl Engine {
    /// A term whose own rows are stated as runs, composed per segment of its vertex range: the
    /// work follows the number of runs and special vertices, not the number of cells. Supported:
    /// chain runs (`i - i + 1`), stepping weight runs, explicit rows, and child runs whose ports
    /// either step with the cell (one vertex per cell) or sit on one shared vertex. Anything else
    /// (or a failure on the term's own rows) returns `None`: the caller composes it over rows.
    fn term_runs(
        &mut self,
        terms: &[LocalGraph],
        g: &LocalGraph,
        failed: &[(&[(usize, u64)], Target)],
    ) -> Option<Summary> {
        if !g.states_runs() {
            return None;
        }
        let n = i64::from(g.vertices);
        // Groups: the vertex ranges an edge run joins into one component (a chain: one range; a
        // complete bipartite between two runs: both ranges), merged while they share a vertex.
        let mut groups: Vec<Vec<(i64, i64)>> = Vec::new();
        for r in &g.edge_runs {
            let chain = r.outer == 1
                && r.a_step == 1
                && r.b_step == 1
                && r.b_base == r.a_base + 1
                && r.a_outer == 0
                && r.b_outer == 0
                && r.count >= 1;
            let bipartite = r.a_step == 1
                && r.a_outer == 0
                && r.b_step == 0
                && r.b_outer == 1
                && r.count >= 1
                && r.outer >= 1;
            if chain {
                groups.push(vec![(r.a_base, r.a_base + r.count as i64 + 1)]);
            } else if bipartite {
                groups.push(vec![
                    (r.a_base, r.a_base + r.count as i64),
                    (r.b_base, r.b_base + r.outer as i64),
                ]);
            } else {
                return None;
            }
        }
        for run in &g.ranked_edges {
            let ranges = run.bipartite_cover()?;
            if ranges.iter().any(|&(lo, hi)| lo < 0 || hi > n) {
                return None;
            }
            groups.push(ranges.to_vec());
        }
        let overlaps = |x: &Vec<(i64, i64)>, y: &Vec<(i64, i64)>| {
            x.iter()
                .any(|&(a, b)| y.iter().any(|&(c, d)| a < d && c < b))
        };
        'merge: loop {
            for i in 0..groups.len() {
                for j in i + 1..groups.len() {
                    if overlaps(&groups[i], &groups[j]) {
                        let other = groups.remove(j);
                        groups[i].extend(other);
                        continue 'merge;
                    }
                }
            }
            break;
        }
        let covers: Vec<(i64, i64, usize)> = groups
            .iter()
            .enumerate()
            .flat_map(|(gi, rs)| rs.iter().map(move |&(lo, hi)| (lo, hi, gi)))
            .collect();
        if g.weight_runs
            .iter()
            .any(|w| (w.step != 1 && w.count != 1) || !w.outer.is_empty())
        {
            return None;
        }
        let weight_runs: Vec<(i64, i64, Counts)> = g
            .weight_runs
            .iter()
            .map(|w| {
                let c: Counts = [((w.kind, w.domain), u128::from(w.each))]
                    .into_iter()
                    .collect();
                (w.base, w.base + w.count as i64, c)
            })
            .collect();
        // Child runs: classes, exceptions.
        struct ChildRun {
            len: u64,
            start: u64,
            summary: Summary,
            classes: Vec<RunClass>,
            exceptions: Vec<(u64, Summary, Vec<RunClass>)>,
        }
        let class_of = |summary: &Summary, run: &WireRun| -> Option<Vec<RunClass>> {
            let mut out = Vec::new();
            for class in &summary.classes {
                let mut step_base: Option<i64> = None;
                let mut fixed: Vec<i64> = Vec::new();
                for &port in &class.ports {
                    let Some(w) = run.wires[port as usize] else {
                        continue;
                    };
                    match w.step {
                        0 => fixed.push(w.base),
                        1 => {
                            let b = w.base;
                            match step_base {
                                None => step_base = Some(b),
                                Some(x) if x == b => {}
                                _ => return None,
                            }
                        }
                        _ => return None,
                    }
                }
                fixed.sort_unstable();
                fixed.dedup();
                out.push(RunClass {
                    counts: class.counts.clone(),
                    step_base,
                    fixed,
                });
            }
            Some(out)
        };
        let changes = child_changes(failed);
        let mut child_runs: Vec<ChildRun> = Vec::new();
        for (pi, placement) in g.children.iter().enumerate() {
            let base_summary = self.term(terms, placement.term, &[]);
            for run in &placement.runs {
                let end = run.start + run.len;
                let classes = class_of(&base_summary, run)?;
                let mut exceptions = Vec::new();
                for (&(_, cell), sub) in changes.range((pi, run.start)..(pi, end)) {
                    let s = self.term(terms, placement.term, sub);
                    let cl = class_of(&s, run)?;
                    exceptions.push((cell, s, cl));
                }
                child_runs.push(ChildRun {
                    len: run.len,
                    start: run.start,
                    summary: base_summary.clone(),
                    classes,
                    exceptions,
                });
            }
        }
        // The vertex a stepping port lands on in `cell`.
        let vertex_of = |run: &ChildRun, cell: u64, base: i64| base + (cell - run.start) as i64;
        // Special vertices (their own nodes) and breakpoints.
        let mut special: std::collections::BTreeSet<i64> = std::collections::BTreeSet::new();
        let mut cuts: std::collections::BTreeSet<i64> = std::collections::BTreeSet::from([0, n]);
        for &(lo, hi, _) in &covers {
            cuts.insert(lo.clamp(0, n));
            cuts.insert(hi.clamp(0, n));
        }
        for (lo, hi, _) in &weight_runs {
            cuts.insert((*lo).clamp(0, n));
            cuts.insert((*hi).clamp(0, n));
        }
        for &(a, b, _) in &g.edges {
            special.insert(i64::from(a));
            special.insert(i64::from(b));
        }
        for &(v, ..) in &g.all_weights_explicit() {
            special.insert(i64::from(v));
        }
        for &p in &g.ports {
            special.insert(i64::from(p));
        }
        for cr in &child_runs {
            for c in &cr.classes {
                if let Some(b) = c.step_base {
                    cuts.insert(b.clamp(0, n));
                    cuts.insert((b + cr.len as i64).clamp(0, n));
                }
                special.extend(c.fixed.iter().copied());
            }
            for (cell, _, cl) in &cr.exceptions {
                for c in cl {
                    if let Some(b) = c.step_base {
                        special.insert(vertex_of(cr, *cell, b));
                    }
                    special.extend(c.fixed.iter().copied());
                }
            }
        }
        for &s in &special {
            cuts.insert(s.clamp(0, n));
            cuts.insert((s + 1).clamp(0, n));
        }
        // Nodes: covers, then special vertices outside any cover.
        let cover_of = |v: i64| {
            covers
                .iter()
                .find(|&&(lo, hi, _)| lo <= v && v < hi)
                .map(|c| c.2)
        };
        let mut counts: Vec<Counts> = vec![Counts::new(); groups.len()];
        let mut single: HashMap<i64, usize> = HashMap::new();
        for &s in &special {
            if cover_of(s).is_none() {
                single.insert(s, counts.len());
                counts.push(Counts::new());
            }
        }
        let node_of = |v: i64, single: &HashMap<i64, usize>| -> usize {
            match cover_of(v) {
                Some(c) => c,
                None => single[&v],
            }
        };
        let mut links: Vec<(usize, usize)> = Vec::new();
        let mut closed = Closed::default();
        // Explicit rows.
        for (v, kind, domain, count) in g.all_weights_explicit() {
            let nd = node_of(i64::from(v), &single);
            *counts[nd].entry((kind, domain)).or_default() += u128::from(count);
        }
        for &(a, b, _) in &g.edges {
            links.push((
                node_of(i64::from(a), &single),
                node_of(i64::from(b), &single),
            ));
        }
        // Exceptions: their own summaries on their own vertices.
        for cr in &child_runs {
            for (cell, s, cl) in &cr.exceptions {
                closed.summary(s, 1);
                for c in cl {
                    let mut vs: Vec<i64> = c.fixed.clone();
                    if let Some(b) = c.step_base {
                        vs.push(vertex_of(cr, *cell, b));
                    }
                    if vs.is_empty() {
                        closed.component(&c.counts, 1);
                        continue;
                    }
                    let nd = node_of(vs[0], &single);
                    add_counts(&mut counts[nd], &c.counts, 1);
                    for v in &vs[1..] {
                        links.push((nd, node_of(*v, &single)));
                    }
                }
            }
            // The bulk of the run: the child's closed components once per plain cell.
            let plain = cr.len - cr.exceptions.len() as u64;
            closed.summary(&cr.summary, u128::from(plain));
            for c in &cr.classes {
                match (c.step_base, c.fixed.is_empty()) {
                    (None, true) => closed.component(&c.counts, u128::from(plain)),
                    (None, false) => {
                        let nd = node_of(c.fixed[0], &single);
                        add_counts(&mut counts[nd], &c.counts, u128::from(plain));
                        for v in &c.fixed[1..] {
                            links.push((nd, node_of(*v, &single)));
                        }
                    }
                    _ => {}
                }
            }
        }
        // Segments of the vertex range.
        let points: Vec<i64> = cuts.into_iter().collect();
        for w in points.windows(2) {
            let (x, y) = (w[0], w[1]);
            if x >= y {
                continue;
            }
            self.segments += 1;
            let len = (y - x) as u128;
            let mut per_vertex = Counts::new();
            for (lo, hi, c) in &weight_runs {
                if *lo <= x && y <= *hi {
                    add_counts(&mut per_vertex, c, 1);
                }
            }
            let mut joins: Vec<i64> = Vec::new();
            for cr in &child_runs {
                for c in &cr.classes {
                    let Some(b) = c.step_base else { continue };
                    if !(b <= x && y <= b + cr.len as i64) {
                        continue;
                    }
                    // An exception cell's vertex is its own segment, entered above.
                    if cr
                        .exceptions
                        .iter()
                        .any(|(cell, _, _)| vertex_of(cr, *cell, b) == x)
                    {
                        continue;
                    }
                    add_counts(&mut per_vertex, &c.counts, 1);
                    joins.extend(c.fixed.iter().copied());
                }
            }
            joins.sort_unstable();
            joins.dedup();
            let node = if let Some(c) = cover_of(x) {
                Some(c)
            } else {
                single.get(&x).copied()
            };
            match node {
                Some(nd) => {
                    add_counts(&mut counts[nd], &per_vertex, len);
                    for v in &joins {
                        links.push((nd, node_of(*v, &single)));
                    }
                }
                None if joins.is_empty() => closed.component(&per_vertex, len),
                None => {
                    let nd = node_of(joins[0], &single);
                    add_counts(&mut counts[nd], &per_vertex, len);
                    for v in &joins[1..] {
                        links.push((nd, node_of(*v, &single)));
                    }
                }
            }
        }
        // Components.
        let mut dsu = Dsu((0..counts.len()).collect());
        for (a, b) in &links {
            dsu.union(*a, *b);
        }
        let mut totals: BTreeMap<usize, Counts> = BTreeMap::new();
        for (i, c) in counts.iter().enumerate() {
            let r = dsu.find(i);
            add_counts(totals.entry(r).or_default(), c, 1);
        }
        let mut by_root: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
        for (i, &v) in g.ports.iter().enumerate() {
            let r = dsu.find(node_of(i64::from(v), &single));
            by_root.entry(r).or_default().push(i as u32);
        }
        let mut classes: Vec<Class> = Vec::new();
        for (root, ports) in by_root {
            let c = totals.remove(&root).unwrap_or_default();
            classes.push(Class { ports, counts: c });
        }
        classes.sort_by_key(|c| c.ports[0]);
        for (_, c) in totals {
            closed.component(&c, 1);
        }
        Some(Summary {
            classes,
            closed_counts: closed.counts,
            closed_pairs: closed.pairs,
            closed_components: closed.hist,
            closed_joint: closed.joint,
            closed_by_counts: closed.sig,
        })
    }
}

impl LocalGraph {
    /// The explicit weight rows (not the runs).
    fn all_weights_explicit(&self) -> Vec<(u32, Kind, Domain, u64)> {
        self.weights.clone()
    }
}

// ---------------------------------------------------------------------------------------------
// Failures on a term's own rows, applied to the stated runs

impl EdgeRun {
    /// The sub-rectangle `[i0, i1) x [j0, j1)` of the run as a run of its own.
    fn sub(&self, i0: u64, i1: u64, j0: u64, j1: u64) -> Option<EdgeRun> {
        if i0 >= i1 || j0 >= j1 {
            return None;
        }
        let (di, dj) = (i0 as i64, j0 as i64);
        Some(EdgeRun {
            count: i1 - i0,
            outer: j1 - j0,
            a_base: self.a_base + self.a_step * di + self.a_outer * dj,
            b_base: self.b_base + self.b_step * di + self.b_outer * dj,
            id_base: self.id_base + self.id_step * di + self.id_outer * dj,
            unit: self.unit.map(|k| UnitKey {
                base: k
                    .base
                    .wrapping_add(k.step.wrapping_mul(di) as u64)
                    .wrapping_add(k.outer.wrapping_mul(dj) as u64),
                ..k
            }),
            ..*self
        })
    }
}

/// `[0, n)` minus the given points, as intervals.
fn intervals_without(n: u64, removed: &[u64]) -> Vec<(u64, u64)> {
    let mut points: Vec<u64> = removed.iter().copied().filter(|p| *p < n).collect();
    points.sort_unstable();
    points.dedup();
    let mut out = Vec::new();
    let mut from = 0;
    for p in points {
        if p > from {
            out.push((from, p));
        }
        from = p + 1;
    }
    if from < n {
        out.push((from, n));
    }
    out
}

impl WireRun {
    /// The run with the ports wired to vertex `v` left unwired in the cells that reach it.
    fn unwired_at(&self, v: i64) -> Vec<WireRun> {
        for (port, wire) in self.wires.iter().enumerate() {
            let Some(w) = wire else { continue };
            let hit = match w.step {
                0 if w.base == v => Some((self.start, self.start + self.len)),
                step if step > 0 => {
                    let d = v - w.base;
                    let c = self.start as i64 + d / step;
                    (d >= 0
                        && d % step == 0
                        && c >= self.start as i64
                        && c < (self.start + self.len) as i64)
                        .then(|| (c as u64, c as u64 + 1))
                }
                _ => None,
            };
            let Some((lo, hi)) = hit else { continue };
            let piece = |from: u64, to: u64, cut: bool| -> Option<WireRun> {
                if from >= to {
                    return None;
                }
                let mut wires: Vec<Option<Wire>> = self
                    .wires
                    .iter()
                    .map(|w| {
                        w.map(|w| Wire {
                            base: w.base + w.step * (from as i64 - self.start as i64),
                            ..w
                        })
                    })
                    .collect();
                if cut {
                    wires[port] = None;
                }
                Some(WireRun {
                    start: from,
                    len: to - from,
                    wires,
                })
            };
            let mut out = Vec::new();
            for p in [
                piece(self.start, lo, false),
                piece(lo, hi, true),
                piece(hi, self.start + self.len, false),
            ]
            .into_iter()
            .flatten()
            {
                out.extend(p.unwired_at(v));
            }
            return out;
        }
        vec![self.clone()]
    }
}

impl LocalGraph {
    /// A view with the same component partition and weights as the changed term.
    /// Ranked edges proved redundant for that partition may still be present.
    /// Unsupported shapes use the ordinary row composition.
    fn for_own_changes(&self, targets: &[Target]) -> Option<LocalGraph> {
        let mut ranked_failed = BTreeMap::<usize, BTreeSet<u32>>::new();
        let mut g = self.clone();
        for target in targets {
            match *target {
                Target::Edge(id) => {
                    if let Some(index) =
                        self.ranked_edges.iter().position(|run| run.contains_id(id))
                    {
                        ranked_failed.entry(index).or_default().insert(id);
                    } else {
                        g.remove_edge(id)?;
                    }
                }
                Target::Vertex(v) => {
                    if !self.ranked_edges.is_empty() {
                        return None;
                    }
                    g.remove_vertex(v)?;
                }
                Target::Probe(vertex, probe) => g.weights.push((vertex, KIND_PROBE, probe, 1)),
                Target::MarkSubtree(..) => return None,
            }
        }
        // Deleting fewer edges than the smaller side of a complete bipartite
        // graph cannot disconnect it. Its two sides may then identify vertices
        // at the same physical address, which also preserves connectivity.
        for (index, failed) in ranked_failed {
            let cover = self.ranked_edges[index].bipartite_cover()?;
            let cut_size = cover
                .into_iter()
                .map(|(lo, hi)| i128::from(hi) - i128::from(lo))
                .min()?;
            if (failed.len() as i128) >= cut_size {
                return None;
            }
        }
        Some(g)
    }

    fn remove_edge(&mut self, id: u32) -> Option<()> {
        let before = self.edges.len();
        self.edges.retain(|e| e.2 != id);
        if self.edges.len() != before {
            return Some(());
        }
        for ri in 0..self.edge_runs.len() {
            let run = self.edge_runs[ri];
            let positions = run
                .matching(id, run.id_base, run.id_step, run.id_outer)
                .ok()?;
            let Some(position) = positions.first() else {
                continue;
            };
            let (i, j) = (position.start[0], position.start[1]);
            let pieces: Vec<EdgeRun> = [
                run.sub(0, i, 0, run.outer),
                run.sub(i + 1, run.count, 0, run.outer),
                run.sub(i, i + 1, 0, j),
                run.sub(i, i + 1, j + 1, run.outer),
            ]
            .into_iter()
            .flatten()
            .collect();
            self.edge_runs.splice(ri..=ri, pieces);
            return Some(());
        }
        Some(())
    }

    fn remove_vertex(&mut self, v: u32) -> Option<()> {
        let vi = i64::from(v);
        self.edges.retain(|e| e.0 != v && e.1 != v);
        self.weights.retain(|w| w.0 != v);
        // Stated weights: the vertex leaves the progression.
        let mut runs: Vec<WeightRun> = Vec::new();
        for w in &self.weight_runs {
            if !w.outer.is_empty() {
                // A multi-dimensional run minus one vertex: not split here (the caller composes
                // the term over rows).
                return None;
            }
            let d = vi - w.base;
            if w.step > 0 && d >= 0 && d % w.step == 0 && ((d / w.step) as u64) < w.count {
                let at = (d / w.step) as u64;
                if at > 0 {
                    runs.push(WeightRun {
                        count: at,
                        ..w.clone()
                    });
                }
                if at + 1 < w.count {
                    runs.push(WeightRun {
                        base: w.base + w.step * (at as i64 + 1),
                        count: w.count - at - 1,
                        ..w.clone()
                    });
                }
            } else if w.step <= 0 && w.count != 1 {
                return None;
            } else if w.count == 1 && w.base == vi {
                // one vertex, removed
            } else {
                runs.push(w.clone());
            }
        }
        self.weight_runs = runs;
        // Stated edges: the edges that touch the vertex leave their runs.
        let mut edge_runs: Vec<EdgeRun> = Vec::new();
        for run in &self.edge_runs {
            // The index `i` with `base + step * i == v`, when there is one.
            let index_at = |base: i64, step: i64| -> Option<u64> {
                let d = vi - base;
                (step > 0 && d >= 0 && d % step == 0).then(|| (d / step) as u64)
            };
            let chain = run.outer == 1
                && run.a_step > 0
                && run.a_step == run.b_step
                && run.a_outer == 0
                && run.b_outer == 0;
            let bipartite =
                run.a_step > 0 && run.a_outer == 0 && run.b_step == 0 && run.b_outer == 1;
            if chain {
                let removed: Vec<u64> = [
                    index_at(run.a_base, run.a_step),
                    index_at(run.b_base, run.b_step),
                ]
                .into_iter()
                .flatten()
                .filter(|x| *x < run.count)
                .collect();
                for (lo, hi) in intervals_without(run.count, &removed) {
                    edge_runs.extend(run.sub(lo, hi, 0, 1));
                }
            } else if bipartite {
                let ia = index_at(run.a_base, run.a_step);
                let jb = vi - run.b_base;
                let ri: Vec<u64> = ia.into_iter().collect();
                let rj: Vec<u64> = (jb >= 0).then_some(jb as u64).into_iter().collect();
                for (i0, i1) in intervals_without(run.count, &ri) {
                    for (j0, j1) in intervals_without(run.outer, &rj) {
                        edge_runs.extend(run.sub(i0, i1, j0, j1));
                    }
                }
            } else {
                return None;
            }
        }
        self.edge_runs = edge_runs;
        // The wires of the child cells that reached the vertex are cut.
        for placement in &mut self.children {
            let runs = std::mem::take(&mut placement.runs);
            placement.runs = runs.iter().flat_map(|r| r.unwired_at(vi)).collect();
        }
        Some(())
    }
}

// ---------------------------------------------------------------------------------------------
// The shape of a placement run

/// What a run of identical cells of a term looks like from its parent's rows. A stepping port
/// lands on `base + stride * (cell - start)`: one vertex per cell on a lattice of stride
/// `stride` (the reader gives each link end its own vertex, so a chain of cells has stride 2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunShape {
    /// Cell `i` port `p` - edge - cell `i + 1` port `q`: the chain run `run` has
    /// `a_step == b_step == stride`, `wire(p).base == run.a_base` and
    /// `wire(q).base + stride == run.b_base`.
    Chain {
        run: EdgeRun,
        stride: i64,
        p: usize,
        q: usize,
        wires: Vec<Option<Wire>>,
    },
    /// Cells on the leaf side of a complete bipartite run (leaf lattice of stride `stride`).
    Bipartite {
        run: EdgeRun,
        stride: i64,
        wires: Vec<Option<Wire>>,
    },
    /// Cells that meet only through shared vertices (every wire step 0).
    Star { wires: Vec<Option<Wire>> },
    /// A vertex per cell on a lattice of stride `stride`, no edge run of the term joining them.
    Stepping {
        stride: i64,
        wires: Vec<Option<Wire>>,
    },
    /// The stepping ports do not share one stride.
    Other { wires: Vec<Option<Wire>> },
}

/// The shape of run `run` of placement `placement` in `g`: the edge run that joins the cells (a
/// chain between neighbouring cells, or the leaf side of a bipartite), else star, stepping or
/// other.
pub fn classify_run(g: &LocalGraph, placement: usize, run: usize) -> RunShape {
    let r = &g.children[placement].runs[run];
    let wires = r.wires.clone();
    let mut strides: Vec<i64> = wires
        .iter()
        .flatten()
        .map(|w| w.step)
        .filter(|s| *s != 0)
        .collect();
    strides.sort_unstable();
    strides.dedup();
    if strides.len() > 1 || strides.first().is_some_and(|s| *s < 0) {
        return RunShape::Other { wires };
    }
    let Some(&s) = strides.first() else {
        return RunShape::Star { wires };
    };
    let on_lattice = |w: &Wire| w.step == s;
    for e in &g.edge_runs {
        let chain =
            e.outer == 1 && e.a_step == s && e.b_step == s && e.a_outer == 0 && e.b_outer == 0;
        if chain {
            let port = |base: i64| {
                wires
                    .iter()
                    .position(|w| w.as_ref().is_some_and(|w| on_lattice(w) && w.base == base))
            };
            if let (Some(p), Some(q)) = (port(e.a_base), port(e.b_base - s)) {
                return RunShape::Chain {
                    run: *e,
                    stride: s,
                    p,
                    q,
                    wires,
                };
            }
        }
        let bipartite = e.a_step == s && e.a_outer == 0 && e.b_step == 0 && e.b_outer == 1;
        if bipartite {
            let leaf = |w: &Wire| {
                on_lattice(w)
                    && w.base >= e.a_base
                    && (w.base - e.a_base) % s == 0
                    && w.base < e.a_base + s * e.count as i64
            };
            if wires.iter().flatten().any(leaf) {
                return RunShape::Bipartite {
                    run: *e,
                    stride: s,
                    wires,
                };
            }
        }
    }
    RunShape::Stepping { stride: s, wires }
}

// ---------------------------------------------------------------------------------------------
// The periodic lattice (layer L1 on a stride `s`)

/// A stretch of slices of a lattice is a summary over the ports `[L (s), R (s), P (np)]`: the
/// vertices of the slice before it, the vertices of its last slice, and the persistent vertices
/// (fixed wires, term ports, explicit rows) that every slice may touch. Stretches compose by
/// gluing `R` of the left one to `L` of the right one and identifying `P`, so `k` alike slices
/// are one piece squared `log2 k` times: exact for every length, no cycle to detect.
fn glue(a: &Summary, b: &Summary, s: usize, np: usize) -> Summary {
    let ports = 2 * s + np;
    let class_of = |x: &Summary| -> Vec<usize> {
        let mut out = vec![usize::MAX; ports];
        for (k, c) in x.classes.iter().enumerate() {
            for &p in &c.ports {
                out[p as usize] = k;
            }
        }
        out
    };
    let (ca, cb) = (class_of(a), class_of(b));
    let na = a.classes.len();
    let mut dsu = Dsu((0..na + b.classes.len()).collect());
    for i in 0..s {
        dsu.union(ca[s + i], na + cb[i]);
    }
    for j in 0..np {
        dsu.union(ca[2 * s + j], na + cb[2 * s + j]);
    }
    let mut counts: BTreeMap<usize, Counts> = BTreeMap::new();
    let mut ports_of: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
    for (k, c) in a.classes.iter().enumerate() {
        let root = dsu.find(k);
        add_counts(counts.entry(root).or_default(), &c.counts, 1);
        let e = ports_of.entry(root).or_default();
        for &p in &c.ports {
            let p = p as usize;
            if p < s || p >= 2 * s {
                e.push(p as u32);
            }
        }
    }
    for (k, c) in b.classes.iter().enumerate() {
        let root = dsu.find(na + k);
        add_counts(counts.entry(root).or_default(), &c.counts, 1);
        let e = ports_of.entry(root).or_default();
        for &p in &c.ports {
            let p = p as usize;
            if (s..2 * s).contains(&p) {
                e.push(p as u32);
            }
        }
    }
    let mut closed = Closed::default();
    closed.summary(a, 1);
    closed.summary(b, 1);
    let mut classes: Vec<Class> = Vec::new();
    for (root, c) in counts {
        let mut ps = ports_of.remove(&root).unwrap_or_default();
        ps.sort_unstable();
        if ps.is_empty() {
            closed.component(&c, 1);
        } else {
            classes.push(Class {
                ports: ps,
                counts: c,
            });
        }
    }
    classes.sort_by_key(|c| c.ports[0]);
    Summary {
        classes,
        closed_counts: closed.counts,
        closed_pairs: closed.pairs,
        closed_components: closed.hist,
        closed_joint: closed.joint,
        closed_by_counts: closed.sig,
    }
}

/// The empty stretch: each `L` vertex is its `R` vertex, nothing else.
fn lattice_identity(s: usize, np: usize) -> Summary {
    let mut classes: Vec<Class> = (0..s)
        .map(|i| Class {
            ports: vec![i as u32, (s + i) as u32],
            counts: Counts::new(),
        })
        .collect();
    classes.extend((0..np).map(|j| Class {
        ports: vec![(2 * s + j) as u32],
        counts: Counts::new(),
    }));
    Summary {
        classes,
        ..Summary::default()
    }
}

/// `piece` repeated `k` times.
fn lattice_power(piece: &Summary, mut k: u64, s: usize, np: usize) -> Summary {
    let mut acc = lattice_identity(s, np);
    let mut base = piece.clone();
    while k > 0 {
        if k & 1 == 1 {
            acc = glue(&acc, &base, s, np);
        }
        k >>= 1;
        if k > 0 {
            base = glue(&base, &base, s, np);
        }
    }
    acc
}

struct StepRun {
    pi: usize,
    /// The run's first cell and length.
    start: u64,
    len: u64,
    /// The slice of cell `start`.
    q0: i64,
    term: TermId,
    wires: Vec<Option<Wire>>,
}

impl Engine {
    /// A term whose stated runs share one stride `s` (the reader gives each link end its own
    /// vertex), composed as a periodic lattice of slices of `s` vertices. See [`glue`].
    /// Supported: chain edge runs `(qa, ra) - (qa + d, rb)` with `d` 0 or 1, stepping weight runs,
    /// child runs whose stepping ports all land in one slice per cell, fixed wires, explicit
    /// rows. Anything else returns `None`.
    fn term_lattice(
        &mut self,
        terms: &[LocalGraph],
        g: &LocalGraph,
        failed: &[(&[(usize, u64)], Target)],
    ) -> Option<Summary> {
        if !g.ranked_edges.is_empty() {
            return None;
        }
        // The common stride.
        let mut strides: Vec<i64> = Vec::new();
        for p in &g.children {
            for r in &p.runs {
                strides.extend(r.wires.iter().flatten().map(|w| w.step));
            }
        }
        for e in &g.edge_runs {
            strides.extend([e.a_step, e.b_step]);
        }
        for w in &g.weight_runs {
            if w.count > 1 {
                strides.push(w.step);
            }
        }
        strides.retain(|s| *s != 0);
        strides.sort_unstable();
        strides.dedup();
        if strides.len() != 1 || strides[0] < 1 {
            return None;
        }
        let stride = strides[0];
        let s = stride as usize;
        if g.vertices as usize % s != 0 || !g.weight_runs.iter().all(|w| w.outer.is_empty()) {
            return None;
        }
        let q_total = i64::from(g.vertices) / stride;
        let lattice = |v: i64| (v.div_euclid(stride), v.rem_euclid(stride));
        // Chain edge runs.
        struct Chain {
            qa: i64,
            ra: usize,
            rb: usize,
            d: i64,
            count: i64,
        }
        let mut chains: Vec<Chain> = Vec::new();
        for e in &g.edge_runs {
            if e.outer != 1
                || e.a_outer != 0
                || e.b_outer != 0
                || e.a_step != stride
                || e.b_step != stride
                || e.count < 1
            {
                return None;
            }
            let ((qa, ra), (qb, rb)) = (lattice(e.a_base), lattice(e.b_base));
            let d = qb - qa;
            if !(0..=1).contains(&d) {
                return None;
            }
            chains.push(Chain {
                qa,
                ra: ra as usize,
                rb: rb as usize,
                d,
                count: e.count as i64,
            });
        }
        // Weight runs: (first slice, count, track, counts).
        let weights: Vec<(i64, i64, usize, Counts)> = g
            .weight_runs
            .iter()
            .map(|w| {
                let (q, r) = lattice(w.base);
                let c: Counts = [((w.kind, w.domain), u128::from(w.each))]
                    .into_iter()
                    .collect();
                (q, w.count as i64, r as usize, c)
            })
            .collect();
        // Child runs: stepping runs go into slices, the others into the final piece.
        let mut steps: Vec<StepRun> = Vec::new();
        let mut stars: Vec<(usize, WireRun)> = Vec::new();
        for (pi, placement) in g.children.iter().enumerate() {
            for run in &placement.runs {
                let slices: Vec<i64> = run
                    .wires
                    .iter()
                    .flatten()
                    .filter(|w| w.step != 0)
                    .map(|w| lattice(w.base).0)
                    .collect();
                if slices.is_empty() {
                    stars.push((pi, run.clone()));
                    continue;
                }
                if slices.iter().any(|q| *q != slices[0]) {
                    return None;
                }
                steps.push(StepRun {
                    pi,
                    start: run.start,
                    len: run.len,
                    q0: slices[0],
                    term: placement.term,
                    wires: run.wires.clone(),
                });
            }
        }
        // Persistent vertices.
        let mut persistent: std::collections::BTreeSet<i64> = std::collections::BTreeSet::new();
        persistent.extend(g.ports.iter().map(|p| i64::from(*p)));
        for &(a, b, _) in &g.edges {
            persistent.extend([i64::from(a), i64::from(b)]);
        }
        persistent.extend(g.weights.iter().map(|w| i64::from(w.0)));
        for r in &steps {
            persistent.extend(
                r.wires
                    .iter()
                    .flatten()
                    .filter(|w| w.step == 0)
                    .map(|w| w.base),
            );
        }
        for (_, r) in &stars {
            persistent.extend(r.wires.iter().flatten().map(|w| w.base));
        }
        let persistent: Vec<i64> = persistent.into_iter().collect();
        let np = persistent.len();
        let index_of = |v: i64| persistent.iter().position(|u| *u == v);
        // Exception cells of the stepping runs.
        let mut exceptions: Vec<(usize, u64)> = Vec::new();
        for (path, _) in failed {
            if let Some(&(pi, c)) = path.first() {
                if steps
                    .iter()
                    .any(|r| r.pi == pi && c >= r.start && c < r.start + r.len)
                {
                    exceptions.push((pi, c));
                }
            }
        }
        exceptions.sort_unstable();
        exceptions.dedup();
        // Breakpoints.
        let mut cuts: std::collections::BTreeSet<i64> =
            std::collections::BTreeSet::from([0, q_total]);
        let cut = |q: i64, cuts: &mut std::collections::BTreeSet<i64>| {
            cuts.insert(q.clamp(0, q_total));
        };
        for c in &chains {
            for q in [c.qa, c.qa + c.count, c.qa + 1, c.qa + c.count + 1] {
                cut(q, &mut cuts);
            }
        }
        for (q, n, _, _) in &weights {
            cut(*q, &mut cuts);
            cut(q + n, &mut cuts);
        }
        for r in &steps {
            cut(r.q0, &mut cuts);
            cut(r.q0 + r.len as i64, &mut cuts);
        }
        for &(pi, c) in &exceptions {
            if let Some(r) = steps
                .iter()
                .find(|r| r.pi == pi && c >= r.start && c < r.start + r.len)
            {
                let q = r.q0 + (c - r.start) as i64;
                cut(q, &mut cuts);
                cut(q + 1, &mut cuts);
            }
        }
        for &u in &persistent {
            let q = lattice(u).0;
            cut(q, &mut cuts);
            cut(q + 1, &mut cuts);
        }
        let points: Vec<i64> = cuts.into_iter().collect();
        // With a breakpoint at every slice there is no repeated stretch to
        // compose. If the term already stores at least one explicit edge per
        // slice on average, join those rows and their boundaries in one pass.
        if failed.is_empty()
            && g.edges.len() >= q_total as usize
            && points.len() - 1 == q_total as usize
        {
            return None;
        }
        // The stretch M of slices, left to right.
        let mut total = lattice_identity(s, np);
        for w in points.windows(2) {
            let (x, y) = (w[0], w[1]);
            if x >= y {
                continue;
            }
            self.segments += 1;
            let mut piece = LocalGraph {
                vertices: (2 * s + np) as u32,
                ports: (0..(2 * s + np) as u32).collect(),
                ..LocalGraph::default()
            };
            for (q, n, r, c) in &weights {
                if *q <= x && x < q + n {
                    for ((kind, domain), m) in c {
                        piece
                            .weights
                            .push(((s + r) as u32, *kind, *domain, *m as u64));
                    }
                }
            }
            let mut next_id = 0u32;
            for c in &chains {
                if c.d == 0 && c.qa <= x && x < c.qa + c.count {
                    piece
                        .edges
                        .push(((s + c.ra) as u32, (s + c.rb) as u32, next_id));
                    next_id += 1;
                }
                if c.d == 1 && c.qa <= x - 1 && x - 1 < c.qa + c.count {
                    piece.edges.push((c.ra as u32, (s + c.rb) as u32, next_id));
                    next_id += 1;
                }
            }
            for (j, &u) in persistent.iter().enumerate() {
                let (q, r) = lattice(u);
                if q == x {
                    piece
                        .edges
                        .push(((s + r as usize) as u32, (2 * s + j) as u32, next_id));
                    next_id += 1;
                }
            }
            let mut piece_failed: Vec<(Vec<(usize, u64)>, Target)> = Vec::new();
            for r in &steps {
                if !(r.q0 <= x && x < r.q0 + r.len as i64) {
                    continue;
                }
                let cell = r.start + (x - r.q0) as u64;
                let wires: Vec<Option<Wire>> = r
                    .wires
                    .iter()
                    .map(|w| {
                        w.and_then(|w| {
                            if w.step == 0 {
                                index_of(w.base).map(|j| Wire {
                                    base: (2 * s + j) as i64,
                                    step: 0,
                                })
                            } else {
                                Some(Wire {
                                    base: (s as i64) + lattice(w.base).1,
                                    step: 0,
                                })
                            }
                        })
                    })
                    .collect();
                let child_index = piece.children.len();
                piece.children.push(Placement {
                    term: r.term,
                    cells: 1,
                    runs: vec![WireRun {
                        start: 0,
                        len: 1,
                        wires,
                    }],
                });
                for (path, target) in failed {
                    if path.first() == Some(&(r.pi, cell)) {
                        let mut p = vec![(child_index, 0u64)];
                        p.extend_from_slice(&path[1..]);
                        piece_failed.push((p, *target));
                    }
                }
            }
            let refs: Vec<(&[(usize, u64)], Target)> = piece_failed
                .iter()
                .map(|(p, t)| (p.as_slice(), *t))
                .collect();
            let summary = self.rows(terms, &piece, &refs);
            total = glue(
                &total,
                &lattice_power(&summary, (y - x) as u64, s, np),
                s,
                np,
            );
        }
        // The explicit rows and the fixed-wire runs over the persistent vertices.
        let mut fin = LocalGraph {
            vertices: np as u32,
            ports: (0..np as u32).collect(),
            ..LocalGraph::default()
        };
        for &(a, b, id) in &g.edges {
            fin.edges.push((
                index_of(i64::from(a))? as u32,
                index_of(i64::from(b))? as u32,
                id,
            ));
        }
        for &(v, kind, domain, count) in &g.weights {
            fin.weights
                .push((index_of(i64::from(v))? as u32, kind, domain, count));
        }
        let mut fin_failed: Vec<(Vec<(usize, u64)>, Target)> = Vec::new();
        for (pi, run) in &stars {
            let wires: Vec<Option<Wire>> = run
                .wires
                .iter()
                .map(|w| {
                    w.and_then(|w| {
                        index_of(w.base).map(|j| Wire {
                            base: j as i64,
                            step: 0,
                        })
                    })
                })
                .collect();
            let child_index = fin.children.len();
            fin.children.push(Placement {
                term: g.children[*pi].term,
                cells: run.len,
                runs: vec![WireRun {
                    start: run.start,
                    len: run.len,
                    wires,
                }],
            });
            for (path, target) in failed {
                if let Some(&(fpi, c)) = path.first() {
                    if fpi == *pi && c >= run.start && c < run.start + run.len {
                        let mut p = vec![(child_index, c)];
                        p.extend_from_slice(&path[1..]);
                        fin_failed.push((p, *target));
                    }
                }
            }
        }
        let refs: Vec<(&[(usize, u64)], Target)> =
            fin_failed.iter().map(|(p, t)| (p.as_slice(), *t)).collect();
        let fin_summary = self.rows(terms, &fin, &refs);
        // Join the stretch and the explicit pieces on the persistent vertices.
        let ports = 2 * s + np;
        let mut class_of_m = vec![usize::MAX; ports];
        for (k, c) in total.classes.iter().enumerate() {
            for &p in &c.ports {
                class_of_m[p as usize] = k;
            }
        }
        let mut class_of_f = vec![usize::MAX; np];
        for (k, c) in fin_summary.classes.iter().enumerate() {
            for &p in &c.ports {
                class_of_f[p as usize] = k;
            }
        }
        let nm = total.classes.len();
        let mut dsu = Dsu((0..nm + fin_summary.classes.len()).collect());
        for j in 0..np {
            dsu.union(class_of_m[2 * s + j], nm + class_of_f[j]);
        }
        let mut counts: BTreeMap<usize, Counts> = BTreeMap::new();
        let mut real_ports: BTreeMap<usize, bool> = BTreeMap::new();
        for (k, c) in total.classes.iter().enumerate() {
            let root = dsu.find(k);
            add_counts(counts.entry(root).or_default(), &c.counts, 1);
            // The last slice's vertices are real; the first slice's `L` are not.
            let real = c.ports.iter().any(|&p| (p as usize) >= s);
            *real_ports.entry(root).or_default() |= real;
        }
        for (k, c) in fin_summary.classes.iter().enumerate() {
            let root = dsu.find(nm + k);
            add_counts(counts.entry(root).or_default(), &c.counts, 1);
        }
        let mut closed = Closed::default();
        closed.summary(&total, 1);
        closed.summary(&fin_summary, 1);
        let mut term_ports: BTreeMap<usize, Vec<u32>> = BTreeMap::new();
        for (i, &v) in g.ports.iter().enumerate() {
            let j = index_of(i64::from(v))?;
            let root = dsu.find(class_of_m[2 * s + j]);
            term_ports.entry(root).or_default().push(i as u32);
        }
        let mut classes: Vec<Class> = Vec::new();
        for (root, c) in counts {
            if let Some(ports) = term_ports.remove(&root) {
                classes.push(Class { ports, counts: c });
            } else if c.is_empty() && !real_ports.get(&root).copied().unwrap_or(false) {
                // Only the first slice's phantom `L` vertices: no component.
            } else {
                closed.component(&c, 1);
            }
        }
        classes.sort_by_key(|c| c.ports[0]);
        Some(Summary {
            classes,
            closed_counts: closed.counts,
            closed_pairs: closed.pairs,
            closed_components: closed.hist,
            closed_joint: closed.joint,
            closed_by_counts: closed.sig,
        })
    }
}

#[cfg(test)]
mod addressed_edge_tests {
    use super::EdgeRun;

    #[test]
    fn a_shared_run_holds_one_exact_outside_context() {
        use super::*;

        let copies = 128;
        let terms = [
            LocalGraph {
                vertices: 2,
                weights: vec![(0, KIND_VERTEX, 0, 1), (1, KIND_VERTEX, 0, 1)],
                children: vec![Placement {
                    term: 1,
                    cells: copies,
                    runs: vec![WireRun {
                        start: 0,
                        len: copies,
                        wires: vec![
                            Some(Wire { base: 0, step: 0 }),
                            Some(Wire { base: 1, step: 0 }),
                        ],
                    }],
                }],
                ..LocalGraph::default()
            },
            LocalGraph {
                vertices: 3,
                ports: vec![0, 1],
                weights: vec![(2, KIND_VERTEX, 0, 1)],
                edges: vec![(0, 2, 0), (2, 1, 1)],
                ..LocalGraph::default()
            },
        ];
        let mut engine = Engine::default();
        let RunContexts::Shared {
            cells,
            signature,
            counts,
        } = engine.run_contexts(&terms, 0, 0, 0, &[], &[])
        else {
            panic!("shared wires should hold one outside context");
        };
        assert_eq!(cells, 0..copies);
        assert_eq!(signature.classes.len(), 1);
        assert!(signature.classes[0].wired);
        assert_eq!(signature.classes[0].ports, [0, 1]);
        assert_eq!(
            counts,
            [Counts::from([((KIND_VERTEX, 0), u128::from(copies) + 1)])]
        );
    }

    #[test]
    fn a_distinct_boundary_in_every_slice_is_joined_once() {
        use super::*;

        for slices in [8u32, 32] {
            let vertices = 3 * slices;
            let mut graph = LocalGraph {
                vertices,
                ports: vec![0, vertices - 1],
                weights: vec![
                    (0, KIND_ENDPOINT, 0, 1),
                    (vertices - 1, KIND_ENDPOINT, 0, 1),
                ],
                edges: (0..slices)
                    .map(|i| (3 * i + 1, 3 * i + 2, slices + i))
                    .collect(),
                edge_runs: vec![EdgeRun {
                    count: u64::from(slices),
                    outer: 1,
                    a_base: 0,
                    a_step: 3,
                    a_outer: 0,
                    b_base: 1,
                    b_step: 3,
                    b_outer: 0,
                    id_base: 0,
                    id_step: 1,
                    id_outer: 0,
                    unit: None,
                }],
                ..LocalGraph::default()
            };
            for repeated in [false, true] {
                if repeated {
                    graph.edges.clear();
                }
                let terms = std::slice::from_ref(&graph);
                let expected = Engine::over_rows().summarize(terms, 0, &[]);
                let mut engine = Engine::default();
                assert_eq!(engine.summarize(terms, 0, &[]), expected);
                if repeated {
                    assert!(engine.segments > 0 && engine.segments < u64::from(slices));
                } else {
                    assert_eq!(engine.segments, 0, "no slice repeats");
                }
            }
        }
    }

    #[test]
    fn a_single_port_keeps_the_obligations_of_each_placement() {
        use super::*;

        let member = (KIND_ENDPOINT, 3);
        let pod = LocalGraph {
            vertices: 2,
            ports: vec![0],
            edges: vec![(0, 1, 0)],
            weights: vec![(0, member.0, member.1, 2), (1, member.0, member.1, 1)],
            ..LocalGraph::default()
        };
        let parent = LocalGraph {
            vertices: 1,
            children: vec![Placement {
                term: 0,
                cells: 2,
                runs: vec![WireRun {
                    start: 0,
                    len: 2,
                    wires: vec![Some(Wire { base: 0, step: 0 })],
                }],
            }],
            ..LocalGraph::default()
        };
        let mut terms = [pod, parent];
        let mut engine = Engine::default();
        assert_eq!(engine.summarize(&terms, 1, &[]).root_pairs()[&member], 15);
        let scoped = engine
            .single_port_domain_components(&terms, &[(0, 3, 2)])
            .unwrap();
        assert_eq!(scoped.root_pairs()[&member], 6);
        assert_eq!(scoped.closed_components[&(member.0, member.1, 3)], 2);
        terms[0].ports.push(1);
        assert!(
            Engine::default()
                .single_port_domain_components(&terms, &[(0, 3, 2)])
                .is_none(),
            "two distinct boundary vertices can admit an external shortcut"
        );
    }

    #[test]
    fn probes_distinguish_a_local_reconnection_from_a_cross_placement_cable() {
        use super::*;

        let pod = LocalGraph {
            vertices: 5,
            ports: vec![0, 1, 2, 3],
            // One closed member and two pairs of ports in separate member components.
            edges: vec![(0, 1, 0), (2, 3, 1)],
            weights: vec![
                (0, KIND_ENDPOINT, 7, 2),
                (2, KIND_ENDPOINT, 7, 3),
                (4, KIND_ENDPOINT, 7, 1),
            ],
            ..LocalGraph::default()
        };
        let parent = LocalGraph {
            vertices: 8,
            edges: vec![(1, 2, 0), (5, 6, 1)],
            children: vec![Placement {
                term: 0,
                cells: 2,
                runs: vec![WireRun {
                    start: 0,
                    len: 2,
                    wires: (0..4).map(|base| Some(Wire { base, step: 4 })).collect(),
                }],
            }],
            ..LocalGraph::default()
        };
        let mut terms = [pod, parent];
        let inside = Engine::default().summarize(&terms, 0, &[]);
        for ports in [vec![], vec![0, 4]] {
            terms[1].ports = ports;
            assert!(domain_placements_are_disjoint(&terms, 1, 0, &inside, 7, 2));
            assert!(!domain_placements_are_disjoint(&terms, 1, 0, &inside, 7, 3));
            terms[1].edges.push((3, 7, 2));
            assert!(!domain_placements_are_disjoint(&terms, 1, 0, &inside, 7, 2));
            terms[1].edges.pop();
        }
    }

    #[test]
    fn subtree_members_include_ancestor_wires_and_exclude_sibling_members() {
        use super::*;

        let leaf = LocalGraph {
            vertices: 1,
            ports: vec![0],
            weights: vec![(0, KIND_ENDPOINT, 0, 1)],
            ..LocalGraph::default()
        };
        let root = LocalGraph {
            vertices: 2,
            weights: vec![(0, KIND_SOURCE, 0, 1)],
            children: vec![Placement {
                term: 0,
                cells: 2,
                runs: vec![WireRun {
                    start: 0,
                    len: 2,
                    wires: vec![Some(Wire { base: 0, step: 1 })],
                }],
            }],
            ..LocalGraph::default()
        };
        let terms = [leaf, root];
        let mut engine = Engine::default();
        let before = engine.summarize(&terms, 1, &[]);
        let marker = (4, 0);
        for cell in 0..2 {
            let path = [(0, cell)];
            let result = engine.probe_subtree_members(&terms, 1, &path, (KIND_ENDPOINT, 0), marker);
            let oracle = Engine::over_rows().probe_subtree_members(
                &terms,
                1,
                &path,
                (KIND_ENDPOINT, 0),
                marker,
            );
            assert_eq!(result, oracle);
            let selected: Vec<_> = result
                .closed_by_counts
                .iter()
                .filter(|(counts, _)| counts.contains_key(&marker))
                .collect();
            assert_eq!(selected.len(), 1);
            let (counts, copies) = selected[0];
            assert_eq!((counts[&marker], *copies), (1, 1));
            assert_eq!(counts.contains_key(&(KIND_SOURCE, 0)), cell == 0);
        }
        assert_eq!(engine.summarize(&terms, 1, &[]), before);
    }

    #[test]
    fn projected_probes_keep_every_domain_in_one_composition() {
        use super::*;

        let terms = [LocalGraph {
            vertices: 4,
            ports: vec![3],
            edges: vec![(0, 1, 0)],
            weights: vec![
                (0, KIND_ENDPOINT, 2, 1),
                (1, KIND_ENDPOINT, 4, 1),
                (2, KIND_SOURCE, 2, 1),
                (3, KIND_ENDPOINT, 0, 1),
            ],
            ..LocalGraph::default()
        }];
        let probes = (0..129).map(|i| ([].as_slice(), i % 4)).collect::<Vec<_>>();
        let failed = [Addr {
            path: Vec::new(),
            target: Target::Edge(0),
        }];
        for faults in [&[][..], failed.as_slice()] {
            let expected: Vec<Vec<_>> = Engine::over_rows()
                .probe_components(&terms, 0, faults, &probes)
                .iter()
                .map(|counts| {
                    counts
                        .keys()
                        .filter_map(|&(kind, domain)| (kind == KIND_ENDPOINT).then_some(domain))
                        .collect()
                })
                .collect();
            let mut engine = Engine::default();
            let actual = engine.probe_component_domains(&terms, 0, faults, &probes, KIND_ENDPOINT);
            assert_eq!(actual, expected);
            let domains = if faults.is_empty() {
                [vec![2, 4], vec![2, 4], vec![], vec![0]]
            } else {
                [vec![2], vec![4], vec![], vec![0]]
            };
            assert!(actual.iter().eq(domains.iter().cycle().take(probes.len())));
            assert_eq!(engine.computed, 1);
        }
    }

    #[test]
    fn an_edge_free_fully_exported_wrapper_does_not_copy_its_boundary_per_slice() {
        use super::*;

        let mut terms = [
            LocalGraph {
                vertices: 8,
                ports: vec![7, 1, 2, 3, 4, 5, 6, 0],
                children: vec![Placement {
                    term: 1,
                    cells: 4,
                    runs: vec![WireRun {
                        start: 0,
                        len: 4,
                        wires: vec![
                            Some(Wire { base: 0, step: 2 }),
                            Some(Wire { base: 1, step: 2 }),
                        ],
                    }],
                }],
                ..LocalGraph::default()
            },
            LocalGraph {
                vertices: 2,
                ports: vec![0, 1],
                edges: vec![(0, 1, 0)],
                weights: vec![(0, KIND_ENDPOINT, 0, 1), (1, KIND_SWITCH, 0, 1)],
                ..LocalGraph::default()
            },
        ];

        let mut wrapper = Engine::default();
        let actual = wrapper.summarize(&terms, 0, &[]);
        assert_eq!(actual, Engine::over_rows().summarize(&terms, 0, &[]));
        assert_eq!(wrapper.segments, 0);
        assert_eq!(actual.classes.len(), 4);

        let child = [(0, 1)];
        let mut probes = Engine::default();
        let memberships =
            probes.probe_component_domains(&terms, 0, &[], &[(&child, 0)], KIND_ENDPOINT);
        assert_eq!(memberships, vec![vec![0]]);
        assert_eq!(probes.segments, 0);

        let failed = [Addr {
            path: vec![(0, 1)],
            target: Target::Edge(0),
        }];
        let mut fault = Engine::default();
        let actual = fault.summarize(&terms, 0, &failed);
        assert_eq!(actual, Engine::over_rows().summarize(&terms, 0, &failed));
        assert!(fault.segments > 0);

        terms[0].ports[0] = 0;
        let mut duplicate = Engine::default();
        assert_eq!(
            duplicate.summarize(&terms, 0, &[]),
            Engine::over_rows().summarize(&terms, 0, &[])
        );
        assert!(duplicate.segments > 0);

        terms[0].ports.pop();
        let mut partial = Engine::default();
        assert_eq!(
            partial.summarize(&terms, 0, &[]),
            Engine::over_rows().summarize(&terms, 0, &[])
        );
        assert!(partial.segments > 0);
    }

    #[test]
    fn arithmetic_wire_fallback_contracts_child_classes_without_dense_count_maps() {
        use super::*;

        let terms = [
            LocalGraph {
                vertices: 18,
                ports: vec![0, 12, 17],
                weights: vec![(4, KIND_VERTEX, 0, 1), (13, KIND_ENDPOINT, 2, 3)],
                edge_runs: vec![EdgeRun {
                    a_base: 3,
                    b_base: 10,
                    a_step: 2,
                    b_step: -2,
                    count: 3,
                    outer: 1,
                    a_outer: 0,
                    b_outer: 0,
                    id_base: 0,
                    id_step: 1,
                    id_outer: 0,
                    unit: None,
                }],
                children: vec![Placement {
                    term: 1,
                    cells: 7,
                    runs: vec![
                        WireRun {
                            start: 0,
                            len: 3,
                            wires: vec![
                                Some(Wire { base: 0, step: 2 }),
                                Some(Wire { base: 5, step: 2 }),
                                None,
                            ],
                        },
                        WireRun {
                            start: 3,
                            len: 4,
                            wires: vec![
                                Some(Wire { base: 5, step: 0 }),
                                Some(Wire { base: 6, step: 0 }),
                                Some(Wire { base: 13, step: 0 }),
                            ],
                        },
                    ],
                }],
                ..LocalGraph::default()
            },
            LocalGraph {
                vertices: 5,
                edges: vec![(0, 1, 0)],
                ports: vec![0, 1, 2],
                weights: vec![
                    (0, KIND_ENDPOINT, 0, 1),
                    (1, KIND_SWITCH, 0, 1),
                    (2, KIND_ENDPOINT, 2, 2),
                    (3, KIND_SOURCE, 2, 1),
                ],
                ..LocalGraph::default()
            },
        ];

        let mut reference = Engine::over_rows();
        let expected = reference.summarize(&terms, 0, &[]);
        assert_eq!(reference.dense_row_vertices, 23);
        let mut sparse = Engine::default();
        assert_eq!(sparse.summarize(&terms, 0, &[]), expected);
        assert_eq!(sparse.row_fallbacks, 1);
        assert_eq!(sparse.dense_row_vertices, 0);
    }

    #[test]
    fn ranked_bipartite_components_fold_as_coordinate_counts_grow() {
        use super::*;

        fn graph(width: u64) -> Vec<LocalGraph> {
            let left = 2 * width;
            let end = |base, coef: [i64; 3]| AffN {
                base,
                coef: coef.to_vec(),
            };
            vec![
                LocalGraph {
                    vertices: (left + 3) as u32,
                    ranked_edges: vec![RankedEdgeRun {
                        dim: vec![2, width, 3],
                        a: end(1, [-1, 2, 0]),
                        b: end(left as i64 + 2, [0, 0, -1]),
                        id_base: 20,
                        unit: end(100, [1, 2, left as i64]),
                        lane: end(0, [0, 0, 0]),
                    }],
                    children: vec![Placement {
                        term: 1,
                        cells: left,
                        runs: vec![WireRun {
                            start: 0,
                            len: left,
                            wires: vec![Some(Wire { base: 0, step: 1 })],
                        }],
                    }],
                    weight_runs: vec![WeightRun {
                        base: left as i64,
                        step: 1,
                        count: 3,
                        kind: 1,
                        domain: 1,
                        each: 2,
                        outer: Vec::new(),
                    }],
                    ports: vec![0, left as u32 + 2],
                    ..Default::default()
                },
                LocalGraph {
                    vertices: 1,
                    weights: vec![(0, 0, 1, 1)],
                    ports: vec![0],
                    ..Default::default()
                },
            ]
        }

        for width in [2, 17, 128] {
            let ranked = graph(width);
            let left = 2 * width as u32;
            let mut explicit = graph(width);
            explicit[0].ranked_edges.clear();
            for right in 0..3 {
                for i in 0..left {
                    explicit[0]
                        .edges
                        .push((i ^ 1, left + 2 - right, 20 + right * left + i));
                }
            }
            assert_eq!(ranked[0].ranked_edges[0].edges_of_unit(101).unwrap(), [21]);
            let lost = |id| Addr {
                path: Vec::new(),
                target: Target::Edge(id),
            };
            for failed in [
                vec![],
                vec![lost(21)],
                vec![lost(21), lost(21 + left), lost(21 + 2 * left)],
            ] {
                let want = Engine::over_rows().summarize(&explicit, 0, &failed);
                let mut folded = Engine::default();
                assert_eq!(folded.summarize(&ranked, 0, &failed), want);
                if failed.len() < 3 {
                    assert_eq!(folded.walked, 0, "width {width}, failed {failed:?}");
                    assert_eq!(folded.row_fallbacks, 0, "width {width}, failed {failed:?}");
                }
            }
        }
    }

    #[test]
    fn ranked_holes_and_shared_axes_keep_exact_components() {
        use super::*;
        let end = |base, coef: [i64; 3]| AffN {
            base,
            coef: coef.to_vec(),
        };
        for sparse in [false, true] {
            let mut explicit = LocalGraph {
                vertices: 16,
                ports: vec![0, 2, 8, 10],
                weight_runs: vec![WeightRun {
                    base: 0,
                    step: 1,
                    count: 16,
                    kind: KIND_ENDPOINT,
                    domain: 1,
                    each: 1,
                    outer: Vec::new(),
                }],
                ..Default::default()
            };
            for i in 0..8 {
                let (a, b) = if sparse {
                    (i % 2 + 4 * (i / 2 % 2), 8 + i / 4)
                } else {
                    (i, i + 8)
                };
                explicit.edges.push((a, b, i));
            }
            let ranked = LocalGraph {
                edges: Vec::new(),
                ranked_edges: vec![RankedEdgeRun {
                    dim: vec![2, 2, 2],
                    a: if sparse {
                        end(0, [1, 4, 0])
                    } else {
                        end(0, [1, 2, 4])
                    },
                    b: if sparse {
                        end(8, [0, 0, 1])
                    } else {
                        end(8, [1, 2, 4])
                    },
                    id_base: 0,
                    unit: end(0, [1, 2, 4]),
                    lane: end(0, [0, 0, 0]),
                }],
                ..explicit.clone()
            };
            let expected = Engine::over_rows().summarize(&[explicit], 0, &[]);
            assert_eq!(expected.classes.len(), if sparse { 3 } else { 2 });
            let mut engine = Engine::default();
            assert_eq!(engine.summarize(&[ranked], 0, &[]), expected);
            assert_eq!(engine.row_fallbacks, 1);
        }
    }

    #[test]
    fn one_ranked_incidence_does_not_walk_other_coordinates() {
        use super::{AffN, RankedEdgeRun};
        let column = |base, coef: [i64; 3]| AffN {
            base,
            coef: coef.to_vec(),
        };
        let run = RankedEdgeRun {
            dim: vec![2, 4, 1_000_000],
            a: column(0, [0, 1, 4]),
            b: column(4_000_000, [1, 2, 8]),
            id_base: 16,
            unit: column(0, [1, 2, 8]),
            lane: column(0, [1, 0, 0]),
        };
        let one = 3 + 4 * 999_999;
        let id = 16 + 2 * one;
        assert_eq!(
            run.incident_rows(one).unwrap(),
            vec![
                (one, 4_000_000 + 2 * one, id),
                (one, 4_000_001 + 2 * one, id + 1)
            ],
        );
        assert_eq!(run.edges_of_unit(i64::from(2 * one + 1)).unwrap(), [id + 1]);
        assert_eq!(run.named_row(id + 2).unwrap(), None);
    }

    #[test]
    fn named_and_incident_affine_edges_keep_explicit_order() {
        let run = EdgeRun {
            count: 5,
            outer: 4,
            a_base: 1,
            a_step: 2,
            a_outer: 3,
            b_base: 4,
            b_step: -1,
            b_outer: 3,
            id_base: 32,
            id_step: 1,
            id_outer: 5,
            unit: None,
        };
        for row in run.rows() {
            assert_eq!(run.named_row(row.2).unwrap(), Some(row));
        }
        assert_eq!(run.named_row(52).unwrap(), None);
        for vertex in 0..22 {
            let expected = run
                .rows()
                .filter(|&(a, b, _)| a == vertex || b == vertex)
                .collect::<Vec<_>>();
            assert_eq!(
                run.incident_rows(vertex).unwrap(),
                expected,
                "vertex {vertex}"
            );
        }
    }
}

#[cfg(test)]
mod outside_run_tests {
    use super::*;

    fn outside(rack_edges: Vec<(u32, u32, u32)>) -> [LocalGraph; 2] {
        [
            LocalGraph {
                vertices: 6,
                edges: rack_edges,
                weights: vec![(0, KIND_ENDPOINT, 10, 3), (3, KIND_ENDPOINT, 20, 5)],
                children: vec![Placement {
                    term: 1,
                    cells: 3,
                    runs: vec![WireRun {
                        start: 0,
                        len: 3,
                        wires: vec![
                            Some(Wire { base: 0, step: 1 }),
                            Some(Wire { base: 5, step: -1 }),
                            None,
                        ],
                    }],
                }],
                ..Default::default()
            },
            LocalGraph {
                vertices: 4,
                ports: vec![0, 1, 2],
                edges: vec![(0, 3, 0), (3, 1, 1)],
                weights: vec![(3, KIND_ENDPOINT, 10, 7), (2, KIND_ENDPOINT, 20, 11)],
                ..Default::default()
            },
        ]
    }

    #[test]
    fn stepped_outside_counts_are_shared_only_with_a_surviving_support() {
        let terms = outside(vec![(0, 1, 0), (1, 2, 1), (3, 4, 2), (4, 5, 3)]);
        let listed = |terms: &[LocalGraph]| {
            let mut oracle = Engine {
                no_runs: true,
                ..Default::default()
            };
            oracle.contexts(terms, 0, 0, 0, &[])
        };
        let before = materialized_context_cells();
        let (expected, groups) = (
            [
                Counts::from([((KIND_ENDPOINT, 10), 17), ((KIND_ENDPOINT, 20), 5)]),
                Counts::default(),
            ],
            listed(&terms),
        );
        assert_eq!(
            materialized_context_cells() - before,
            3,
            "oracle lists all three stepping cells"
        );
        assert_eq!(
            groups.counts.values().cloned().collect::<Vec<_>>(),
            [expected.clone(), expected.clone(), expected.clone()]
        );
        let mut engine = Engine::default();
        let before = materialized_context_cells();
        let RunContexts::Shared {
            cells,
            signature,
            counts,
        } = engine.run_contexts(&terms, 0, 0, 0, &[], &[])
        else {
            panic!("three stepped placements have one independently verified outside context");
        };
        assert_eq!(cells, 0..3);
        assert_eq!(signature, groups.groups[0].signature);
        assert_eq!(counts, expected);
        assert_eq!(materialized_context_cells(), before);

        // Only the first cell joins the second domain's remaining exterior
        // vertex. Removing that cell is different from removing any other.
        let fragile = outside(vec![(0, 1, 0), (1, 2, 1), (2, 3, 2), (3, 4, 3)]);
        let evidence = listed(&fragile);
        assert_eq!(evidence.groups.len(), 2);
        let before = materialized_context_cells();
        let RunContexts::Listed(actual) =
            Engine::default().run_contexts(&fragile, 0, 0, 0, &[], &[])
        else {
            panic!("one supporting placement cannot certify its own removal");
        };
        assert_eq!(actual.counts, evidence.counts);
        assert_eq!(
            materialized_context_cells() - before,
            3,
            "the unequal run materializes exact rows even with folding enabled"
        );
        assert_eq!(
            actual
                .groups
                .iter()
                .map(|g| (&g.signature, &g.cells))
                .collect::<Vec<_>>(),
            evidence
                .groups
                .iter()
                .map(|g| (&g.signature, &g.cells))
                .collect::<Vec<_>>(),
        );
    }

    #[test]
    fn exterior_skips_weightless_leaves_but_keeps_weights_and_joining_wires() {
        let place = |term, cells, wires| Placement {
            term,
            cells,
            runs: vec![WireRun {
                start: 0,
                len: cells,
                wires,
            }],
        };
        let wire = |base, step| Some(Wire { base, step });
        for joined_weight in [0, 11] {
            let parent = LocalGraph {
                vertices: 4,
                weights: vec![(0, KIND_ENDPOINT, 10, 3), (3, KIND_ENDPOINT, 20, 5)],
                children: vec![
                    place(1, 1, (0..4).map(|base| wire(base, 0)).collect()),
                    place(2, 2, vec![wire(1, 2), None]),
                    place(3, 2, vec![wire(0, 2)]),
                    place(4, 2, vec![wire(0, 2), wire(1, 2)]),
                ],
                ..Default::default()
            };
            let queried = LocalGraph {
                vertices: 4,
                ports: vec![0, 1, 2, 3],
                ..Default::default()
            };
            let inactive = LocalGraph {
                vertices: 2,
                ports: vec![0, 1],
                // The weight belongs to a different, entirely unwired class.
                weights: vec![(1, KIND_ENDPOINT, 50, 13)],
                ..Default::default()
            };
            let weighted_leaf = LocalGraph {
                vertices: 1,
                ports: vec![0],
                weights: vec![(0, KIND_ENDPOINT, 30, 7)],
                ..Default::default()
            };
            let joining = LocalGraph {
                vertices: 2,
                ports: vec![0, 1],
                edges: vec![(0, 1, 0)],
                weights: (joined_weight > 0)
                    .then_some((0, KIND_ENDPOINT, 40, joined_weight))
                    .into_iter()
                    .collect(),
                ..Default::default()
            };
            let terms = [parent, queried, inactive, weighted_leaf, joining];
            let mut expected = [
                Counts::from([((KIND_ENDPOINT, 10), 3), ((KIND_ENDPOINT, 30), 7)]),
                Counts::from([((KIND_ENDPOINT, 20), 5), ((KIND_ENDPOINT, 30), 7)]),
            ];
            if joined_weight != 0 {
                for group in &mut expected {
                    group.insert((KIND_ENDPOINT, 40), u128::from(joined_weight));
                }
            }
            let mut engine = Engine::default();
            let held = engine.contexts(&terms, 0, 0, 0, &[]);
            assert_eq!(held.groups.len(), 1);
            let ports: Vec<_> = held.groups[0]
                .signature
                .classes
                .iter()
                .map(|class| class.ports.as_slice())
                .collect();
            assert_eq!(ports, [&[0, 1][..], &[2, 3][..]]);
            assert_eq!(held.counts[&0], expected);
            assert_eq!(
                engine.walked, 1,
                "only the queried cell enters the outside graph"
            );
        }
    }

    #[test]
    fn detached_exterior_banks_keep_exact_member_counts_and_markers() {
        for (crossed, uneven, marked) in [
            (false, false, false),
            (true, false, false),
            (false, true, false),
            (false, false, true),
        ] {
            let terms = [
                LocalGraph {
                    vertices: 8,
                    edges: if crossed {
                        vec![(0, 2, 0), (2, 4, 1), (4, 6, 2)]
                    } else {
                        Vec::new()
                    },
                    weights: (0..8)
                        .map(|v| {
                            if v % 2 == 0 {
                                (v, KIND_ENDPOINT, 10, 3)
                            } else {
                                (v, KIND_ENDPOINT, 20, 5 + u64::from(uneven && v == 7))
                            }
                        })
                        .collect(),
                    children: vec![Placement {
                        term: 1,
                        cells: 4,
                        runs: vec![WireRun {
                            start: 0,
                            len: 4,
                            wires: vec![
                                Some(Wire { base: 0, step: 2 }),
                                Some(Wire { base: 1, step: 2 }),
                            ],
                        }],
                    }],
                    ..Default::default()
                },
                LocalGraph {
                    vertices: 2,
                    edges: vec![(0, 1, 0)],
                    ports: vec![0, 1],
                    weights: vec![(0, KIND_VERTEX, 0, 7)],
                    ..Default::default()
                },
            ];
            let markers: &[_] = if marked { &[7] } else { &[] };
            let mut engine = Engine::default();
            let result = engine.run_contexts(&terms, 0, 0, 0, &[], markers);
            let shared = matches!(&result, RunContexts::Shared { .. });
            let contexts = result.into_listed();
            let mut old = Engine {
                no_runs: true,
                ..Default::default()
            };
            let listed = old.contexts_observing(&terms, 0, 0, 0, &[], markers);
            assert_eq!(contexts.counts, listed.counts);
            assert!(contexts
                .groups
                .iter()
                .map(|g| (&g.signature, &g.cells))
                .eq(listed.groups.iter().map(|g| (&g.signature, &g.cells))));
            for cell in 0..4 {
                // The left ports share a component only in the crossing control.
                // Then every other child adds seven vertices and joins a right port.
                let left = if crossed {
                    Counts::from([
                        ((KIND_ENDPOINT, 10), 12),
                        ((KIND_ENDPOINT, 20), 15),
                        ((KIND_VERTEX, 0), 21),
                    ])
                } else {
                    Counts::from([((KIND_ENDPOINT, 10), 3)])
                };
                let mut right =
                    Counts::from([((KIND_ENDPOINT, 20), 5 + u128::from(uneven && cell == 3))]);
                if marked && cell == 3 {
                    right.insert((KIND_LOCAL_VERTEX, 7), 1);
                }
                assert_eq!(contexts.counts[&cell], [left, right]);
            }
            assert_eq!(
                engine.walked,
                if crossed || uneven || marked { 8 } else { 1 }
            );
            assert_eq!(shared, !crossed && !uneven && !marked);
        }
    }

    #[test]
    fn local_cut_pendants_keep_each_weight_and_named_side() {
        let model = |join, bypass| {
            let placed = |term, len, columns: &[(i64, i64)]| Placement {
                term,
                cells: len,
                runs: vec![WireRun {
                    start: 0,
                    len,
                    wires: columns
                        .iter()
                        .map(|&(base, step)| Some(Wire { base, step }))
                        .collect(),
                }],
            };
            let chain = (0..5).map(|v| (v, v + 1, v)).collect();
            let mut children = vec![placed(1, 6, &[(0, 1), (5, -1), (0, 1)])];
            if bypass {
                children.push(placed(2, 1, &[(0, 0), (5, 0)]));
            }
            children.push(placed(3, 3, &[(0, 2)]));
            let joining = if join { vec![(0, 1, 0)] } else { Vec::new() };
            [
                LocalGraph {
                    vertices: 6,
                    edges: chain,
                    ports: vec![0, 5],
                    weights: (0..6).map(|v| (v, KIND_VERTEX, 0, 1)).collect(),
                    children,
                    ..Default::default()
                },
                LocalGraph {
                    vertices: 3,
                    ports: vec![0, 1, 2],
                    edges: joining,
                    weights: vec![(0, KIND_ENDPOINT, 10, 2), (1, KIND_ENDPOINT, 20, 3)],
                    ..Default::default()
                },
                LocalGraph {
                    vertices: 2,
                    ports: vec![0, 1],
                    edges: vec![(0, 1, 0)],
                    weights: vec![(0, KIND_VERTEX, 0, 17)],
                    ..Default::default()
                },
                LocalGraph {
                    vertices: 1,
                    ports: vec![0],
                    weights: vec![(0, KIND_ENDPOINT, 30, 7)],
                    ..Default::default()
                },
            ]
        };
        let marks = [0, 3, 5];
        let oracle = |join, bypass, outside| {
            let mut edges: Vec<_> = (0..5).map(|v| (v, v + 1, Some(v as u32))).collect();
            let mut weights = vec![Counts::new(); 29];
            let mut ports = vec![Vec::new(); weights.len()];
            for weight in &mut weights[..6] {
                weight.insert((KIND_VERTEX, 0), 1);
            }
            ports[0].push(0);
            ports[5].push(1);
            for mark in marks {
                weights[mark as usize].insert((KIND_LOCAL_VERTEX, mark), 1);
            }
            for copy in 0..6 {
                let leaf = 6 + 3 * copy;
                edges.extend([
                    (copy, leaf, None),
                    (5 - copy, leaf + 1, None),
                    (copy, leaf + 2, None),
                ]);
                if join {
                    edges.push((leaf, leaf + 1, None));
                }
                weights[leaf].insert((KIND_ENDPOINT, 10), 2);
                weights[leaf + 1].insert((KIND_ENDPOINT, 20), 3);
            }
            for copy in 0..3 {
                edges.push((2 * copy, 24 + copy, None));
                weights[24 + copy].insert((KIND_ENDPOINT, 30), 7);
            }
            let used = 27 + usize::from(bypass) + usize::from(outside);
            if bypass {
                edges.extend([(0, 27, None), (27, 5, None)]);
                weights[27].insert((KIND_VERTEX, 0), 17);
            }
            if outside {
                edges.extend([(0, used - 1, None), (used - 1, 5, None)]);
                weights[used - 1].insert((KIND_ENDPOINT, 40), 19);
                ports[used - 1].push(OUTSIDE);
            }
            let mut cuts = Vec::new();
            for target in (0..6)
                .map(CutTarget::Vertex)
                .chain((0..5).map(CutTarget::Edge))
            {
                let mut seen = BTreeSet::new();
                if let CutTarget::Vertex(vertex) = target {
                    seen.insert(vertex as usize);
                }
                let mut parts = Vec::new();
                for start in 0..used {
                    if !seen.insert(start) {
                        continue;
                    }
                    let mut pending = vec![start];
                    let mut counts = Counts::new();
                    let mut boundary = Vec::<u32>::new();
                    while let Some(vertex) = pending.pop() {
                        add_counts(&mut counts, &weights[vertex], 1);
                        boundary.extend_from_slice(&ports[vertex]);
                        for &(a, b, id) in &edges {
                            if id.map(CutTarget::Edge) == Some(target) {
                                continue;
                            }
                            for (from, to) in [(a, b), (b, a)] {
                                if from == vertex && seen.insert(to) {
                                    pending.push(to);
                                }
                            }
                        }
                    }
                    boundary.sort_unstable();
                    parts.push((counts, boundary));
                }
                if parts.len() >= 2 {
                    parts.sort();
                    cuts.push((target, parts));
                }
            }
            cuts
        };
        for (join, bypass, outside) in [
            (false, false, false),
            (false, true, false),
            (false, false, true),
            (true, false, false),
        ] {
            let terms = model(join, bypass);
            let signature = Signature {
                classes: if outside {
                    vec![OutsideClass {
                        ports: vec![0, 1],
                        wired: true,
                        has_members: vec![(KIND_ENDPOINT, 40)],
                    }]
                } else {
                    Vec::new()
                },
            };
            let outside_counts = if outside {
                vec![Counts::from([((KIND_ENDPOINT, 40), 19)])]
            } else {
                Vec::new()
            };
            let mut engine = Engine::default();
            let actual =
                engine.cuts_under_observing(&terms, 0, &signature, &outside_counts, &marks);
            let mut expanded = Engine {
                no_runs: true,
                ..Default::default()
            };
            assert_eq!(
                actual,
                expanded.cuts_under_observing(&terms, 0, &signature, &outside_counts, &marks),
                "preserve every cut and its original part order"
            );
            let mut actual: Vec<_> = actual
                .into_iter()
                .map(|cut| {
                    let mut parts: Vec<_> = cut
                        .parts
                        .into_iter()
                        .map(|mut part| {
                            part.ports.sort_unstable();
                            (part.counts, part.ports)
                        })
                        .collect();
                    parts.sort();
                    (cut.target, parts)
                })
                .collect();
            actual.sort();
            assert_eq!(actual, oracle(join, bypass, outside));
            assert_eq!(engine.walked, if join { 6 } else { 0 });
        }
    }

    #[test]
    fn joining_exterior_bands_preserve_cut_markers_and_component_weights() {
        let terms = |crossed| {
            let placement = |term, len, wires| Placement {
                term,
                cells: len,
                runs: vec![WireRun {
                    start: 0,
                    len,
                    wires,
                }],
            };
            let wire = |base, step| Some(Wire { base, step });
            vec![
                LocalGraph {
                    vertices: 16,
                    edges: (0..8).map(|v| (v, v + 8, v)).collect(),
                    ports: vec![1, 5],
                    weights: vec![
                        (0, KIND_ENDPOINT, 7, 3),
                        (1, KIND_ENDPOINT, 7, 5),
                        (4, KIND_ENDPOINT, 7, 7),
                        (5, KIND_ENDPOINT, 9, 11),
                        (9, KIND_ENDPOINT, 19, 17),
                    ],
                    children: vec![
                        placement(1, 1, vec![wire(0, 0), wire(4, 0)]),
                        placement(
                            2,
                            4,
                            vec![wire(8, 2), if crossed { wire(15, -2) } else { wire(9, 2) }],
                        ),
                        placement(3, 2, vec![wire(8, 4)]),
                    ],
                    ..Default::default()
                },
                LocalGraph {
                    vertices: 2,
                    ports: vec![0, 1],
                    ..Default::default()
                },
                LocalGraph {
                    vertices: 3,
                    ports: vec![0, 1],
                    edges: vec![(0, 2, 0), (2, 1, 1)],
                    weights: (0..3).map(|v| (v, KIND_VERTEX, 0, 1)).collect(),
                    ..Default::default()
                },
                LocalGraph {
                    vertices: 1,
                    ports: vec![0],
                    weights: vec![(0, KIND_ENDPOINT, 13, 13)],
                    ..Default::default()
                },
            ]
        };
        let marks = [1, 5, 8, 9, 13];
        let oracle = |terms: &[LocalGraph], crossed, include_parent| {
            let mut edges: Vec<_> = (0..8).map(|v| (v, v + 8)).collect();
            let mut weights = vec![Counts::new(); 23];
            for &(v, kind, domain, count) in &terms[0].weights {
                weights[v as usize].insert((kind, domain), u128::from(count));
            }
            for &mark in &marks {
                weights[mark as usize].insert((KIND_LOCAL_VERTEX, mark), 1);
            }
            for copy in 0..4 {
                let center = 16 + copy;
                edges.push((8 + 2 * copy, center));
                edges.push((if crossed { 15 - 2 * copy } else { 9 + 2 * copy }, center));
                weights[center].insert((KIND_VERTEX, 0), 3);
            }
            for (center, anchor) in [(20, 8), (21, 12)] {
                edges.push((center, anchor));
                weights[center].insert((KIND_ENDPOINT, 13), 13);
            }
            if include_parent {
                edges.extend([(22, 1), (22, 5)]);
                weights[22].insert((KIND_VERTEX, 0), 23);
            }
            let mut visited = BTreeSet::new();
            let mut counts = Vec::new();
            let mut classes = Vec::new();
            for anchor in [0, 4] {
                if !visited.insert(anchor) {
                    continue;
                }
                let mut queue = vec![anchor];
                let mut component = BTreeSet::new();
                let mut members = Counts::new();
                while let Some(vertex) = queue.pop() {
                    component.insert(vertex);
                    add_counts(&mut members, &weights[vertex], 1);
                    for (a, b) in edges.iter().flat_map(|&(a, b)| [(a, b), (b, a)]) {
                        if a == vertex && visited.insert(b) {
                            queue.push(b);
                        }
                    }
                }
                classes.push(OutsideClass {
                    ports: [0, 4]
                        .into_iter()
                        .enumerate()
                        .filter(|(_, vertex)| component.contains(vertex))
                        .map(|(port, _)| port as u32)
                        .collect(),
                    wired: true,
                    has_members: members.keys().copied().collect(),
                });
                counts.push(members);
            }
            (Signature { classes }, counts)
        };
        for crossed in [false, true] {
            let graph = terms(crossed);
            for include_parent in [false, true] {
                let outside = if include_parent {
                    vec![(vec![0, 1], Counts::from([((KIND_VERTEX, 0), 23)]))]
                } else {
                    Vec::new()
                };
                let (signature, counts) = oracle(&graph, crossed, include_parent);
                let mut engine = Engine::default();
                let RunContexts::Shared {
                    cells,
                    signature: actual,
                    counts: actual_counts,
                } = engine.run_contexts(&graph, 0, 0, 0, &outside, &marks)
                else {
                    panic!("one queried cell has one outside signature");
                };
                assert_eq!(cells, 0..1);
                assert_eq!(actual, signature);
                assert_eq!(actual_counts, counts);
                assert_eq!(engine.walked, if crossed { 5 } else { 1 });
            }
        }
    }

    #[test]
    fn overlapping_signed_exterior_spans_preserve_counts_and_named_cuts() {
        let run = |start, len, base, step| WireRun {
            start,
            len,
            wires: vec![Some(Wire { base, step })],
        };
        let parent = LocalGraph {
            vertices: 9,
            edges: vec![(2, 3, 0)],
            weights: (0..9).map(|vertex| (vertex, KIND_VERTEX, 0, 1)).collect(),
            children: vec![
                Placement {
                    term: 1,
                    cells: 1,
                    runs: vec![WireRun {
                        start: 0,
                        len: 1,
                        wires: (0..9).map(|base| Some(Wire { base, step: 0 })).collect(),
                    }],
                },
                Placement {
                    term: 2,
                    cells: 11,
                    runs: vec![
                        run(0, 4, 1, 2),
                        run(4, 2, 5, -2),
                        run(6, 2, 4, 0),
                        run(8, 3, 2, 2),
                    ],
                },
            ],
            ..Default::default()
        };
        let target = LocalGraph {
            vertices: 10,
            ports: (0..9).collect(),
            edges: vec![(1, 9, 0), (4, 9, 1), (7, 9, 2)],
            weights: (0..10).map(|vertex| (vertex, KIND_VERTEX, 0, 1)).collect(),
            ..Default::default()
        };
        let leaf = LocalGraph {
            vertices: 1,
            ports: vec![0],
            weights: vec![(0, KIND_VERTEX, 0, 1), (0, KIND_ENDPOINT, 7, 3)],
            ..Default::default()
        };
        let terms = [parent, target, leaf];

        // The sibling leaves of this independent explicit graph, including
        // the overlapping addresses and the stationary two-copy branch.
        let siblings = [1, 3, 5, 7, 5, 3, 4, 4, 2, 4, 6];
        let mut dense = vec![Vec::new(); 19 + siblings.len()];
        let mut edge = |a: usize, b: usize| {
            dense[a].push(b as u32);
            dense[b].push(a as u32);
        };
        edge(2, 3);
        for vertex in 0..9 {
            edge(vertex, 9 + vertex);
        }
        for terminal in [1, 4, 7] {
            edge(9 + terminal, 18);
        }
        for (leaf, vertex) in siblings.into_iter().enumerate() {
            edge(19 + leaf, vertex);
        }
        let witness = |vertex| format!("query/pin[{vertex}]");
        let mut expected: Vec<_> =
            fabric_analysis::connectivity::articulation_points_by(dense.len(), |vertex| {
                &dense[vertex as usize]
            })
            .into_iter()
            .filter(|&vertex| (9..19).contains(&vertex))
            .map(|vertex| witness(vertex - 9))
            .collect();
        expected.sort_unstable();
        assert_eq!(
            expected,
            [
                "query/pin[1]",
                "query/pin[4]",
                "query/pin[7]",
                "query/pin[9]"
            ]
        );

        let mut engine = Engine::default();
        let actual = engine.contexts(&terms, 0, 0, 0, &[]);
        let signature = &actual.groups[0].signature;
        let counts = &actual.counts[&0];
        assert_eq!(
            signature
                .classes
                .iter()
                .map(|class| class.ports.clone())
                .collect::<Vec<_>>(),
            [
                vec![0],
                vec![1],
                vec![2, 3],
                vec![4],
                vec![5],
                vec![6],
                vec![7],
                vec![8]
            ]
        );
        assert_eq!(
            counts
                .iter()
                .map(|class| class[&(KIND_VERTEX, 0)])
                .collect::<Vec<_>>(),
            [1, 2, 5, 4, 3, 2, 2, 1]
        );
        assert_eq!(
            counts
                .iter()
                .map(|class| class.get(&(KIND_ENDPOINT, 7)).copied().unwrap_or(0))
                .collect::<Vec<_>>(),
            [0, 3, 9, 9, 6, 3, 3, 0]
        );
        let cuts = engine.cuts_under(&terms, 1, signature, counts);
        let pivot = cuts
            .iter()
            .find(|cut| cut.target == CutTarget::Vertex(9))
            .unwrap();
        let mut actual_parts: Vec<_> = pivot
            .parts
            .iter()
            .map(|part| part.counts[&(KIND_ENDPOINT, 7)])
            .collect();
        actual_parts.sort_unstable();

        let mut expected_parts = Vec::new();
        let mut seen = std::collections::BTreeSet::from([18]);
        for &terminal in &dense[18] {
            let mut pending = vec![terminal];
            let mut members = 0;
            while let Some(vertex) = pending.pop() {
                if seen.insert(vertex) {
                    members += u128::from(vertex >= 19) * 3;
                    pending.extend_from_slice(&dense[vertex as usize]);
                }
            }
            expected_parts.push(members);
        }
        expected_parts.sort_unstable();
        assert_eq!(expected_parts, [3, 3, 9]);
        assert_eq!(actual_parts, expected_parts);
        let mut named: Vec<_> = cuts
            .into_iter()
            .filter_map(|cut| match cut.target {
                CutTarget::Vertex(vertex)
                    if cut
                        .parts
                        .iter()
                        .filter(|part| part.counts.contains_key(&(KIND_VERTEX, 0)))
                        .count()
                        > 1 =>
                {
                    Some(witness(vertex))
                }
                _ => None,
            })
            .collect();
        named.sort_unstable();
        assert_eq!(named, expected);
        assert_eq!(
            engine.walked, 1,
            "only the queried cell should enter the exterior graph"
        );
    }
}

#[cfg(test)]
mod physical_context_tests;
#[cfg(test)]
mod rotated_context_tests;
