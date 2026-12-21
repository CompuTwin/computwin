//! Runs: repeated structure stored as a base row, a count and a delta per numeric column
//! (RT-ARCH-1008, owner: normalized data whenever structure repeats).
//!
//! A term that places a line, ring or array of identical cells and wires them by a pattern has
//! edges `(cell i, pin) -> (cell i+1, pin)`; storing one row per edge would give a term of 10^6
//! cells 10^6 rows. [`pack_edges`] and [`pack_chains`] compress the items of one term, in their
//! emission order, into rows `(base, n, steps)` with an optional second dimension (`outer` and its
//! steps), so a line, a ring and a complete bipartite between two runs are one row each, whatever
//! the count.
//!
//! Item `(i, j)` of a row, `i < n`, `j < outer` (`i` inner), has the numeric columns `base + step
//! * i + outer_step * j`: each component of an end's cell path (a step is the text `"1/0"`, one
//! number per component), the vertex of an end, an integer `link` and a `lane`. Everything else of
//! a row (kind, the text of a `^port` end, the depth of a path, a text link) is constant over it.
//! An edge's id is `idx + i + n * j`.
use super::Val;
use anyhow::{ensure, Context, Result};
use fabric_model::affine::AffN;

/// The columns of `tg_edge`. `lane` is the lane index inside its cable cell for a `cable` edge
/// (0 for every other kind): item `(i, j)` of a row has lane `lane + lane_step * i + lane_outer * j`.
pub const EDGE_COLS: &[&str] = &[
    "term",
    "idx",
    "a_path",
    "a_vertex",
    "b_path",
    "b_vertex",
    "kind",
    "link",
    "n",
    "outer",
    "a_pstep",
    "a_vstep",
    "a_pouter",
    "a_vouter",
    "b_pstep",
    "b_vstep",
    "b_pouter",
    "b_vouter",
    "l_step",
    "l_outer",
    "lane",
    "lane_step",
    "lane_outer",
];

/// The columns of `tg_chain`: one closed link per lane at the term it closes in.
pub const CHAIN_COLS: &[&str] = &[
    "term", "link", "lane", "a_path", "a_pin", "b_path", "b_pin", "n", "outer", "l_step",
    "l_outer", "ln_step", "ln_outer", "a_pstep", "a_vstep", "a_pouter", "a_vouter", "b_pstep",
    "b_vstep", "b_pouter", "b_vouter",
];

/// Axes and coefficients for a closed family that cannot be folded to two axes.
/// The integer form of `tg_chain.n` remains the original two-axis encoding.
/// For higher rank, `n` stores this payload and the remaining 2D metadata is inert.
/// Coefficients are ordered as unit, lane, A path and pin, B path and pin.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ChainAxes {
    pub dim: Vec<u64>,
    pub steps: Vec<Vec<i64>>,
}

impl ChainAxes {
    pub fn read(value: &Val, columns: usize) -> Result<Option<Self>> {
        let Val::Text(payload) = value else {
            return Ok(None);
        };
        let axes: Self = serde_json::from_str(payload).context("invalid tg_chain axis data")?;
        ensure!(
            axes.dim.len() > 2 && axes.dim.iter().all(|&n| n > 1),
            "invalid tg_chain axis extents"
        );
        ensure!(
            axes.steps.len() == columns
                && axes.steps.iter().all(|step| step.len() == axes.dim.len()),
            "invalid tg_chain coefficient dimensions"
        );
        axes.count()?;
        Ok(Some(axes))
    }

    pub fn count(&self) -> Result<u64> {
        self.dim
            .iter()
            .try_fold(1u64, |count, &n| count.checked_mul(n))
            .context("tg_chain extent exceeds u64")
    }

    pub fn address(&self, mut index: u64) -> Vec<u64> {
        self.dim
            .iter()
            .map(|&n| {
                let value = index % n;
                index /= n;
                value
            })
            .collect()
    }

    pub fn columns<'a>(
        &'a self,
        bases: impl IntoIterator<Item = i64> + 'a,
    ) -> impl Iterator<Item = AffN> + 'a {
        bases.into_iter().zip(&self.steps).map(|(base, coef)| AffN {
            base,
            coef: coef.clone(),
        })
    }
}

/// The columns of `tg_name`: a local name to what it names. A `link` row is a run: the cable
/// cells `path + pstep * i + pouter * j` (cell indices below the term, `n` by `outer` of them),
/// named by their cell names joined by `/` (the first is `name`), target the unit key `target +
/// l_step * i + l_outer * j`. Other rows (`cell`, `pin`) are one name: `n = outer = 1`.
pub const NAME_COLS: &[&str] = &[
    "term", "name", "kind", "target", "n", "outer", "path", "pstep", "pouter", "l_step", "l_outer",
];

/// A `tg_name` row of one name.
pub fn name_row(term: i64, name: &str, kind: &str, target: i64) -> Vec<Val> {
    vec![
        Val::Int(term),
        Val::text(name),
        Val::text(kind),
        Val::Int(target),
        Val::Int(1),
        Val::Int(1),
        Val::Null,
        Val::text(""),
        Val::text(""),
        Val::Int(0),
        Val::Int(0),
    ]
}

/// The `tg_name` rows of the names of cable cells, given as `Edge`s whose `a` is the cell path
/// (vertex 0) and whose `link` is the target, in order; `name_of` spells a path.
pub fn pack_names(
    term: i64,
    kind: &str,
    items: &[Edge],
    name_of: &dyn Fn(&[i64]) -> String,
) -> Vec<Vec<Val>> {
    pack(items)
        .iter()
        .map(|p| {
            let e = &items[p.first];
            let (s, o) = (split(e, &p.step), split(e, &p.ostep));
            let target = match e.link {
                Link::Int(n) => n,
                _ => 0,
            };
            vec![
                Val::Int(term),
                Val::text(name_of(&e.a.comps)),
                Val::text(kind),
                Val::Int(target),
                Val::Int(p.n),
                Val::Int(p.outer),
                e.a.path(),
                Val::Text(s.a.0),
                Val::Text(o.a.0),
                Val::Int(s.link),
                Val::Int(o.link),
            ]
        })
        .collect()
}

/// The names of a stored `link` row: `(name path, target)` per name, in row order. The caller
/// spells a path with the cell names (`name_of`).
pub fn unpack_name_row(row: &[Val]) -> Vec<(Vec<i64>, i64)> {
    unpack_name_fields(|column| &row[column])
}

pub(super) fn unpack_name_fields<'a>(field: impl Fn(usize) -> &'a Val) -> Vec<(Vec<i64>, i64)> {
    let path: Vec<i64> = steps_of(field(6));
    if let Val::Text(_) = field(4) {
        let axes = ChainAxes::read(field(4), path.len() + 1)
            .expect("valid tg_name axis data")
            .expect("text tg_name.n");
        let count = axes.count().expect("tg_name extent fits u64");
        let mut bases = path;
        bases.push(int(field(3)));
        let cols: Vec<AffN> = axes.columns(bases).collect();
        let (link_col, path_cols) = cols.split_last().expect("link column");
        return (0..count)
            .map(|index| {
                let at = axes.address(index);
                let comps = path_cols
                    .iter()
                    .map(|c| c.at(&at).expect("valid affine step"))
                    .collect();
                (comps, link_col.at(&at).expect("valid affine target"))
            })
            .collect();
    }
    let (n, outer) = (int(field(4)), int(field(5)));
    let (si, so) = (steps_of(field(7)), steps_of(field(8)));
    let mut out = Vec::with_capacity((n * outer) as usize);
    for j in 0..outer {
        for i in 0..n {
            let comps = path
                .iter()
                .enumerate()
                .map(|(k, c)| {
                    c + si.get(k).copied().unwrap_or(0) * i + so.get(k).copied().unwrap_or(0) * j
                })
                .collect();
            out.push((
                comps,
                int(field(3)) + int(field(9)) * i + int(field(10)) * j,
            ));
        }
    }
    out
}

pub(super) fn name_row_count(n_val: &Val, outer_val: &Val, path_val: &Val) -> Result<u128> {
    if let Val::Text(_) = n_val {
        let width = match path_val {
            Val::Text(s) if !s.is_empty() => s.split('/').count(),
            _ => 0,
        };
        let axes = ChainAxes::read(n_val, width + 1)?.context("expected tg_name axis payload")?;
        return Ok(u128::from(axes.count()?));
    }
    let Val::Int(n) = n_val else {
        anyhow::bail!("tg_name.n is not an integer or axis payload: {n_val:?}");
    };
    let Val::Int(outer) = outer_val else {
        anyhow::bail!("tg_name.outer is not an integer: {outer_val:?}");
    };
    u128::try_from(*n)?
        .checked_mul(u128::try_from(*outer)?)
        .context("tg_name count overflow")
}

pub(super) fn chain_row_count(
    n_val: &Val,
    outer_val: &Val,
    a_path_val: &Val,
    b_path_val: &Val,
) -> Result<u128> {
    if let Val::Text(_) = n_val {
        let path_len = |val: &Val| match val {
            Val::Text(s) if !s.is_empty() => s.split('/').count(),
            _ => 0,
        };
        let width = path_len(a_path_val) + path_len(b_path_val) + 4;
        let axes = ChainAxes::read(n_val, width)?.context("expected tg_chain axis payload")?;
        return Ok(u128::from(axes.count()?));
    }
    let Val::Int(n) = n_val else {
        anyhow::bail!("tg_chain.n is not an integer or axis payload: {n_val:?}");
    };
    let Val::Int(outer) = outer_val else {
        anyhow::bail!("tg_chain.outer is not an integer: {outer_val:?}");
    };
    if *n <= 0 || *outer <= 0 {
        anyhow::bail!("tg_chain extent must be positive: n={n}, outer={outer}");
    }
    u128::try_from(*n)?
        .checked_mul(u128::try_from(*outer)?)
        .context("tg_chain count overflow")
}

/// One end of an edge: a cell path (cell indices) and a vertex, or `^port` and a bit, or nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct End {
    /// The text of a `^port` end; empty for a cell path (possibly empty: an own vertex).
    pub head: String,
    /// The cell indices of the path.
    pub comps: Vec<i64>,
    pub vertex: Option<i64>,
    /// No end at all (an open cable lane): path and vertex are null.
    pub null: bool,
}

impl End {
    pub fn null() -> Self {
        End {
            head: String::new(),
            comps: Vec::new(),
            vertex: None,
            null: true,
        }
    }

    /// An end by its path text: `""` (an own vertex), `^port` or a cell path `3/0`.
    pub fn new(path: &str, vertex: i64) -> Self {
        let (head, comps) = if path.starts_with('^') {
            (path.to_owned(), Vec::new())
        } else if path.is_empty() {
            (String::new(), Vec::new())
        } else {
            (
                String::new(),
                path.split('/')
                    .map(|c| c.parse().expect("a cell index"))
                    .collect(),
            )
        };
        End {
            head,
            comps,
            vertex: Some(vertex),
            null: false,
        }
    }

    /// A cell path of indices.
    pub fn at(path: &[u32], vertex: i64) -> Self {
        End {
            head: String::new(),
            comps: path.iter().map(|c| i64::from(*c)).collect(),
            vertex: Some(vertex),
            null: false,
        }
    }

    /// The same end by its path text.
    pub fn path(&self) -> Val {
        if self.null {
            return Val::Null;
        }
        if !self.head.is_empty() {
            return Val::text(self.head.clone());
        }
        Val::text(join(&self.comps))
    }
}

fn join(comps: &[i64]) -> String {
    comps
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join("/")
}

/// The link of an edge: the index of its cable cell, or a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    None,
    Int(i64),
    Text(String),
}

/// One edge (or chain) of a term in emission order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edge {
    pub kind: &'static str,
    pub link: Link,
    pub a: End,
    pub b: End,
    /// The lane inside its link (a chain row; 0 for an edge).
    pub lane: i64,
}

impl Edge {
    pub fn new(kind: &'static str, link: Link, a: End, b: End) -> Self {
        Edge {
            kind,
            link,
            a,
            b,
            lane: 0,
        }
    }
}

type Shape<'a> = (
    &'static str,
    &'a str,
    &'a str,
    [usize; 2],
    [bool; 3],
    Option<&'a str>,
    u8,
);

/// What must be equal over a run.
fn shape(e: &Edge) -> Shape<'_> {
    (
        e.kind,
        &e.a.head,
        &e.b.head,
        [e.a.comps.len(), e.b.comps.len()],
        [
            e.a.vertex.is_some(),
            e.b.vertex.is_some(),
            e.a.null || e.b.null,
        ],
        match &e.link {
            Link::Text(t) => Some(t),
            _ => None,
        },
        match &e.link {
            Link::None => 0,
            Link::Int(_) => 1,
            Link::Text(_) => 2,
        },
    )
}

/// The numeric columns: the components of a, its vertex, the components of b, its vertex, the
/// link, the lane.
fn fields(e: &Edge) -> Vec<i64> {
    let mut f = Vec::with_capacity(e.a.comps.len() + e.b.comps.len() + 4);
    f.extend(&e.a.comps);
    f.push(e.a.vertex.unwrap_or(0));
    f.extend(&e.b.comps);
    f.push(e.b.vertex.unwrap_or(0));
    f.push(match e.link {
        Link::Int(n) => n,
        _ => 0,
    });
    f.push(e.lane);
    f
}

fn sub(a: &[i64], b: &[i64]) -> Vec<i64> {
    a.iter().zip(b).map(|(x, y)| x - y).collect()
}

struct Run1 {
    first: usize,
    n: i64,
    step: Vec<i64>,
}

/// One stored row before its row index is known.
struct Packed {
    first: usize,
    n: i64,
    outer: i64,
    step: Vec<i64>,
    ostep: Vec<i64>,
}

fn same_kind(a: &Run1, b: &Run1, edges: &[Edge]) -> bool {
    a.n == b.n && a.step == b.step && shape(&edges[a.first]) == shape(&edges[b.first])
}

fn pack(edges: &[Edge]) -> Vec<Packed> {
    // One dimension: maximal arithmetic progressions of consecutive edges of one shape.
    let mut runs: Vec<Run1> = Vec::new();
    let mut i = 0;
    while i < edges.len() {
        let mut run = Run1 {
            first: i,
            n: 1,
            step: vec![0; fields(&edges[i]).len()],
        };
        if i + 1 < edges.len() && shape(&edges[i]) == shape(&edges[i + 1]) {
            run.step = sub(&fields(&edges[i + 1]), &fields(&edges[i]));
            run.n = 2;
            while i + (run.n as usize) < edges.len() {
                let (p, q) = (i + run.n as usize - 1, i + run.n as usize);
                if shape(&edges[p]) == shape(&edges[q])
                    && sub(&fields(&edges[q]), &fields(&edges[p])) == run.step
                {
                    run.n += 1;
                } else {
                    break;
                }
            }
        }
        i += run.n as usize;
        runs.push(run);
    }
    // Two dimensions: consecutive runs of the same shape, count and steps whose bases advance by
    // one constant step.
    let mut packed: Vec<Packed> = Vec::new();
    let mut k = 0;
    while k < runs.len() {
        let r = &runs[k];
        let mut p = Packed {
            first: r.first,
            n: r.n,
            outer: 1,
            step: r.step.clone(),
            ostep: vec![0; r.step.len()],
        };
        if k + 1 < runs.len() && same_kind(&runs[k], &runs[k + 1], edges) {
            p.ostep = sub(
                &fields(&edges[runs[k + 1].first]),
                &fields(&edges[runs[k].first]),
            );
            p.outer = 2;
            while k + (p.outer as usize) < runs.len() {
                let (a, b) = (&runs[k + p.outer as usize - 1], &runs[k + p.outer as usize]);
                if same_kind(a, b, edges)
                    && sub(&fields(&edges[b.first]), &fields(&edges[a.first])) == p.ostep
                {
                    p.outer += 1;
                } else {
                    break;
                }
            }
        }
        k += p.outer as usize;
        packed.push(p);
    }
    packed
}

/// One stored run of edges of a term: a template edge over the box `i < n`, `j < outer`, and one
/// affine column per numeric field (`cols`: the components of `a`, its vertex, the components of
/// `b`, its vertex, the link, the lane).
#[derive(Debug, Clone)]
pub struct EdgeRun {
    pub tpl: Edge,
    pub n: u64,
    pub outer: u64,
    pub cols: Vec<fabric_model::affine::Aff>,
}

impl EdgeRun {
    fn from_pack(tpl: Edge, packed: Packed) -> Self {
        let base = fields(&tpl);
        let cols = base
            .into_iter()
            .zip(packed.step)
            .zip(packed.ostep)
            .map(|((base, step), outer)| fabric_model::affine::Aff { base, step, outer })
            .collect();
        Self {
            tpl,
            n: packed.n as u64,
            outer: packed.outer as u64,
            cols,
        }
    }

    pub(super) fn row(&self, term: i64, id: i64) -> Vec<Val> {
        let packed = Packed {
            first: 0,
            n: self.n as i64,
            outer: self.outer as i64,
            step: self.cols.iter().map(|column| column.step).collect(),
            ostep: self.cols.iter().map(|column| column.outer).collect(),
        };
        edge_row(term, id, &self.tpl, &packed)
    }
}

/// The runs of the edges of one term, in order (the form `pack_edges` stores).
pub fn edge_runs(edges: &[Edge]) -> Vec<EdgeRun> {
    pack(edges)
        .into_iter()
        .map(|p| EdgeRun::from_pack(edges[p.first].clone(), p))
        .collect()
}

/// The steps of a packed row split by column: for each end its path steps (text), vertex step;
/// then link and lane.
struct Steps {
    a: (String, i64),
    b: (String, i64),
    link: i64,
    lane: i64,
}

fn split(e: &Edge, v: &[i64]) -> Steps {
    let (la, lb) = (e.a.comps.len(), e.b.comps.len());
    Steps {
        a: (join(&v[..la]), v[la]),
        b: (join(&v[la + 1..la + 1 + lb]), v[la + 1 + lb]),
        link: v[la + lb + 2],
        lane: v[la + lb + 3],
    }
}

fn edge_row(term: i64, id: i64, e: &Edge, p: &Packed) -> Vec<Val> {
    let (s, o) = (split(e, &p.step), split(e, &p.ostep));
    let vertex = |v: Option<i64>| v.map_or(Val::Null, Val::Int);
    let (link, lstep, louter) = match &e.link {
        Link::None => (Val::Null, 0, 0),
        Link::Int(n) => (Val::Int(*n), s.link, o.link),
        Link::Text(t) => (Val::text(t), 0, 0),
    };
    vec![
        Val::Int(term),
        Val::Int(id),
        e.a.path(),
        vertex(e.a.vertex),
        e.b.path(),
        vertex(e.b.vertex),
        Val::text(e.kind),
        link,
        Val::Int(p.n),
        Val::Int(p.outer),
        Val::Text(s.a.0),
        Val::Int(s.a.1),
        Val::Text(o.a.0),
        Val::Int(o.a.1),
        Val::Text(s.b.0),
        Val::Int(s.b.1),
        Val::Text(o.b.0),
        Val::Int(o.b.1),
        Val::Int(lstep),
        Val::Int(louter),
        Val::Int(e.lane),
        Val::Int(s.lane),
        Val::Int(o.lane),
    ]
}

/// Compress the edges of one term, in order, into rows of `tg_edge` starting at edge id `first_id`.
/// Returns the rows and the next free edge id.
pub fn pack_edges(term: i64, first_id: i64, edges: &[Edge]) -> (Vec<Vec<Val>>, i64) {
    let mut rows = Vec::new();
    let mut id = first_id;
    for p in &pack(edges) {
        rows.push(edge_row(term, id, &edges[p.first], p));
        id += p.n * p.outer;
    }
    (rows, id)
}

/// A run being extended: its first edge, its count, its step and the fields of its last edge.
struct OpenRun {
    first: Edge,
    n: i64,
    step: Vec<i64>,
    last: Vec<i64>,
}

/// Runs of one shape, count and step whose first edges advance by one constant step.
struct Group {
    first: Edge,
    n: i64,
    step: Vec<i64>,
    outer: i64,
    ostep: Vec<i64>,
    last_first: Vec<i64>,
}

/// [`pack_edges`] fed one edge at a time: the same greedy runs, in constant memory (no list of
/// the term's edges is held, however many it has).
pub struct EdgePacker {
    term: i64,
    cur: Option<OpenRun>,
    group: Option<Group>,
    runs: Vec<EdgeRun>,
}

impl EdgePacker {
    pub fn new(term: i64) -> Self {
        EdgePacker {
            term,
            cur: None,
            group: None,
            runs: Vec::new(),
        }
    }

    pub fn push(&mut self, e: Edge) {
        let f = fields(&e);
        if let Some(c) = &mut self.cur {
            if shape(&c.first) == shape(&e) {
                if c.n == 1 {
                    c.step = sub(&f, &c.last);
                    c.n = 2;
                    c.last = f;
                    return;
                }
                if sub(&f, &c.last) == c.step {
                    c.n += 1;
                    c.last = f;
                    return;
                }
            }
            let run = self.cur.take().expect("a run");
            self.close_run(run);
        }
        self.cur = Some(OpenRun {
            step: vec![0; f.len()],
            last: f,
            first: e,
            n: 1,
        });
    }

    /// Push `count` consecutive edges advancing by `step` on [`fields`], preserving the exact
    /// greedy 1D/2D run boundaries of `count` individual [`Self::push`] calls in O(1) time.
    pub fn push_linear(&mut self, first: Edge, count: u64, step: &[i64]) {
        if count == 0 {
            return;
        }
        let edge_at = |offset: u64| -> Edge {
            let delta = offset as i64;
            let mut e = first.clone();
            let la = e.a.comps.len();
            let lb = e.b.comps.len();
            for (i, c) in e.a.comps.iter_mut().enumerate() {
                *c += step[i] * delta;
            }
            if let Some(v) = &mut e.a.vertex {
                *v += step[la] * delta;
            }
            for (i, c) in e.b.comps.iter_mut().enumerate() {
                *c += step[la + 1 + i] * delta;
            }
            if let Some(v) = &mut e.b.vertex {
                *v += step[la + 1 + lb] * delta;
            }
            if let Link::Int(n) = &mut e.link {
                *n += step[la + lb + 2] * delta;
            }
            e.lane += step[la + lb + 3] * delta;
            e
        };
        self.push(first.clone());
        if count == 1 {
            return;
        }
        self.push(edge_at(1));
        if count == 2 {
            return;
        }
        let established = self
            .cur
            .as_ref()
            .is_some_and(|c| c.n >= 2 && c.step.as_slice() == step);
        let consumed = if established {
            2
        } else {
            self.push(edge_at(2));
            3
        };
        let remaining = (count - consumed) as i64;
        if remaining > 0 {
            let c = self.cur.as_mut().expect("active linear run");
            debug_assert_eq!(c.step.as_slice(), step);
            c.n += remaining;
            for (last, &s) in c.last.iter_mut().zip(step) {
                *last += remaining * s;
            }
        }
    }

    fn start_group(&mut self, run: OpenRun) {
        let last_first = fields(&run.first);
        self.group = Some(Group {
            ostep: vec![0; run.step.len()],
            first: run.first,
            n: run.n,
            step: run.step,
            outer: 1,
            last_first,
        });
    }

    fn close_run(&mut self, run: OpenRun) {
        let rf = fields(&run.first);
        if let Some(g) = &mut self.group {
            let same = g.n == run.n && g.step == run.step && shape(&g.first) == shape(&run.first);
            if same && g.outer == 1 {
                g.ostep = sub(&rf, &g.last_first);
                g.outer = 2;
                g.last_first = rf;
                return;
            }
            if same && g.outer > 1 && sub(&rf, &g.last_first) == g.ostep {
                g.outer += 1;
                g.last_first = rf;
                return;
            }
            self.flush_group();
        }
        self.start_group(run);
    }

    fn flush_group(&mut self) {
        if let Some(g) = self.group.take() {
            let p = Packed {
                first: 0,
                n: g.n,
                outer: g.outer,
                step: g.step,
                ostep: g.ostep,
            };
            self.runs.push(EdgeRun::from_pack(g.first, p));
        }
    }

    /// The stored rows of everything pushed.
    pub fn finish(self) -> Vec<Vec<Val>> {
        let term = self.term;
        let mut id = 0;
        self.finish_runs()
            .iter()
            .map(|run| {
                let row = run.row(term, id);
                id += run.n as i64 * run.outer as i64;
                row
            })
            .collect()
    }

    /// Emit finished runs while leaving the current run and group open.
    pub(super) fn emit_completed(&mut self, emit: &mut impl FnMut(EdgeRun)) {
        if !self.runs.is_empty() {
            self.runs.drain(..).for_each(emit);
        }
    }

    /// The same packed edge batches used directly by the chain composer.
    pub(super) fn finish_runs(mut self) -> Vec<EdgeRun> {
        if let Some(run) = self.cur.take() {
            self.close_run(run);
        }
        self.flush_group();
        self.runs
    }
}

/// A run of integer vectors (see [`pack_vectors`]): item `(i, j)` of `n` by `outer`, in row-major
/// order from the item at `first`, is the base vector plus `step * i + ostep * j`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VecRun {
    pub first: usize,
    pub n: i64,
    pub outer: i64,
    pub step: Vec<i64>,
    pub ostep: Vec<i64>,
}

/// Compress a sequence of `(shape, numbers)` into runs: consecutive items of one shape whose
/// numbers advance by one constant step (and runs of those by one more constant step). The shape
/// is everything that must not move over a run.
pub fn pack_vectors(items: &[(String, Vec<i64>)]) -> Vec<VecRun> {
    let edges: Vec<Edge> = items
        .iter()
        .map(|(shape, nums)| {
            Edge::new(
                "vectors",
                Link::Text(shape.clone()),
                End {
                    head: String::new(),
                    comps: nums.clone(),
                    vertex: Some(0),
                    null: false,
                },
                End::new("", 0),
            )
        })
        .collect();
    pack(&edges)
        .into_iter()
        .map(|p| {
            let k = items[p.first].1.len();
            VecRun {
                first: p.first,
                n: p.n,
                outer: p.outer,
                step: p.step[..k].to_vec(),
                ostep: p.ostep[..k].to_vec(),
            }
        })
        .collect()
}

/// The columns of `tg_closed`: a closed-link class per placement of the term, as runs over the
/// class ranks: item `(i, j)` is class `link + l_step * i + l_outer * j` closed `count + c_step *
/// i + c_outer * j` times.
pub const CLOSED_COLS: &[&str] = &[
    "term", "link", "count", "n", "outer", "l_step", "l_outer", "c_step", "c_outer",
];

/// The `tg_closed` rows of one term from its `(class rank, count)` pairs in rank order.
pub fn pack_closed(term: i64, pairs: &[(i64, i64)]) -> Vec<Vec<Val>> {
    let items: Vec<(String, Vec<i64>)> = pairs
        .iter()
        .map(|(rank, count)| ("closed".to_owned(), vec![*rank, *count]))
        .collect();
    pack_vectors(&items)
        .into_iter()
        .map(|r| {
            let (rank, count) = pairs[r.first];
            vec![
                Val::Int(term),
                Val::Int(rank),
                Val::Int(count),
                Val::Int(r.n),
                Val::Int(r.outer),
                Val::Int(r.step[0]),
                Val::Int(r.ostep[0]),
                Val::Int(r.step[1]),
                Val::Int(r.ostep[1]),
            ]
        })
        .collect()
}

/// The `(class rank, count)` pairs of a `tg_closed` row. For tests and oracles.
pub fn unpack_closed_row(row: &[Val]) -> Vec<(i64, i64)> {
    let (n, outer) = (int(&row[3]), int(&row[4]));
    let mut out = Vec::with_capacity((n * outer) as usize);
    for j in 0..outer {
        for i in 0..n {
            out.push((
                int(&row[1]) + int(&row[5]) * i + int(&row[6]) * j,
                int(&row[2]) + int(&row[7]) * i + int(&row[8]) * j,
            ));
        }
    }
    out
}

/// A run of any number of dimensions of integer vectors: the items from `first` on, in row-major
/// order (the first dimension fastest), are the base vector plus the sum over dimensions of
/// `index * step`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelRun {
    pub first: usize,
    /// `(count, step)` per dimension, innermost first.
    pub dims: Vec<(i64, Vec<i64>)>,
}

/// Compress `(shape, numbers)` items into runs of as many dimensions as the data has: consecutive
/// items of one shape with a constant step are a run; consecutive runs of one structure whose
/// bases advance by one constant step are a run of one more dimension; and so on until nothing
/// merges. The number of runs of an arithmetic family does not depend on its size.
pub fn pack_levels(items: &[(String, Vec<i64>)]) -> Vec<LevelRun> {
    let mut runs: Vec<LevelRun> = Vec::new();
    let mut i = 0;
    while i < items.len() {
        let mut n = 1usize;
        let mut step = vec![0; items[i].1.len()];
        if i + 1 < items.len() && items[i].0 == items[i + 1].0 {
            step = sub(&items[i + 1].1, &items[i].1);
            n = 2;
            while i + n < items.len()
                && items[i + n].0 == items[i + n - 1].0
                && sub(&items[i + n].1, &items[i + n - 1].1) == step
            {
                n += 1;
            }
        }
        runs.push(LevelRun {
            first: i,
            dims: vec![(n as i64, step)],
        });
        i += n;
    }
    loop {
        let mut out: Vec<LevelRun> = Vec::with_capacity(runs.len());
        let mut merged = false;
        let mut k = 0;
        while k < runs.len() {
            let r = &runs[k];
            let same = |a: &LevelRun, b: &LevelRun| {
                a.dims == b.dims && items[a.first].0 == items[b.first].0
            };
            if k + 1 < runs.len() && same(r, &runs[k + 1]) {
                let d = sub(&items[runs[k + 1].first].1, &items[r.first].1);
                let mut m = 2usize;
                while k + m < runs.len()
                    && same(&runs[k + m - 1], &runs[k + m])
                    && sub(&items[runs[k + m].first].1, &items[runs[k + m - 1].first].1) == d
                {
                    m += 1;
                }
                let mut dims = r.dims.clone();
                dims.push((m as i64, d));
                out.push(LevelRun {
                    first: r.first,
                    dims,
                });
                k += m;
                merged = true;
            } else {
                out.push(r.clone());
                k += 1;
            }
        }
        runs = out;
        if !merged {
            return runs;
        }
    }
}

/// The columns of `tg_link`: the closed-link classes of the design as runs over their ranks. A
/// row is the class `link` and the classes after it in row-major order over `dims` (a JSON list of
/// `[count, step]`, innermost first), each class having the signature `shape` (end terms and the
/// part types of its steps) with the numbers `nums + sum(index * step)` (the end pins and the pins
/// of each step) and `strands` strands.
pub const LINK_COLS: &[&str] = &["link", "dims", "shape", "nums", "strands"];

/// The class numbers of a `tg_link` row, `(rank, numbers, strands)` per class. For tests.
pub fn unpack_link_row(row: &[Val]) -> Vec<(i64, Vec<i64>, i64)> {
    let dims: Vec<(i64, Vec<i64>)> = match &row[1] {
        Val::Text(t) => serde_json::from_str(t).unwrap_or_default(),
        _ => Vec::new(),
    };
    let nums: Vec<i64> = match &row[3] {
        Val::Text(t) => serde_json::from_str(t).unwrap_or_default(),
        _ => Vec::new(),
    };
    let total: i64 = dims.iter().map(|d| d.0).product();
    let mut out = Vec::with_capacity(total as usize);
    for linear in 0..total {
        let mut rest = linear;
        let mut v = nums.clone();
        for (count, step) in &dims {
            let at = rest % count;
            rest /= count;
            for (x, s) in v.iter_mut().zip(step) {
                *x += s * at;
            }
        }
        out.push((int(&row[0]) + linear, v, int(&row[4])));
    }
    out
}

/// The rows of `tg_chain` of one term, for chains given in order (`link` an `Int`, `lane` set):
/// chain `(i, j)` of a row has link `link + l_step * i + l_outer * j`, lane `lane + ln_step * i +
/// ln_outer * j` and ends stepped like an edge's.
pub fn pack_chains(term: i64, chains: &[Edge]) -> Vec<Vec<Val>> {
    pack(chains)
        .iter()
        .map(|p| {
            let e = &chains[p.first];
            let (s, o) = (split(e, &p.step), split(e, &p.ostep));
            let link = match e.link {
                Link::Int(n) => n,
                _ => 0,
            };
            vec![
                Val::Int(term),
                Val::Int(link),
                Val::Int(e.lane),
                e.a.path(),
                e.a.vertex.map_or(Val::Null, Val::Int),
                e.b.path(),
                e.b.vertex.map_or(Val::Null, Val::Int),
                Val::Int(p.n),
                Val::Int(p.outer),
                Val::Int(s.link),
                Val::Int(o.link),
                Val::Int(s.lane),
                Val::Int(o.lane),
                Val::Text(s.a.0),
                Val::Int(s.a.1),
                Val::Text(o.a.0),
                Val::Int(o.a.1),
                Val::Text(s.b.0),
                Val::Int(s.b.1),
                Val::Text(o.b.0),
                Val::Int(o.b.1),
            ]
        })
        .collect()
}

fn int(v: &Val) -> i64 {
    match v {
        Val::Int(n) => *n,
        _ => 0,
    }
}

fn steps_of(v: &Val) -> Vec<i64> {
    match v {
        Val::Text(t) if !t.is_empty() => t.split('/').map(|c| c.parse().unwrap_or(0)).collect(),
        _ => Vec::new(),
    }
}

/// The path text `path` with its components moved by `si * i + so * j`.
fn moved(path: &Val, si: &[i64], so: &[i64], i: i64, j: i64) -> Val {
    match path {
        Val::Text(t) if !t.starts_with('^') && !t.is_empty() => Val::text(join(
            &t.split('/')
                .enumerate()
                .map(|(k, c)| {
                    c.parse::<i64>().expect("a cell index")
                        + si.get(k).copied().unwrap_or(0) * i
                        + so.get(k).copied().unwrap_or(0) * j
                })
                .collect::<Vec<_>>(),
        )),
        other => other.clone(),
    }
}

fn moved_vertex(v: &Val, delta: i64) -> Val {
    match v {
        Val::Int(v) => Val::Int(v + delta),
        other => other.clone(),
    }
}

/// The explicit eight-column edges of a stored `tg_edge` row (`term, idx, a_path, a_vertex,
/// b_path, b_vertex, kind, link`), one per edge of the run. For tests and oracles, which unfold
/// on small designs; a reader works on the runs.
pub fn unpack_edge_row(row: &[Val]) -> Vec<Vec<Val>> {
    let (n, outer) = (int(&row[8]), int(&row[9]));
    let (a_s, a_o) = (steps_of(&row[10]), steps_of(&row[12]));
    let (b_s, b_o) = (steps_of(&row[14]), steps_of(&row[16]));
    let mut out = Vec::with_capacity((n * outer) as usize);
    for j in 0..outer {
        for i in 0..n {
            let link = match &row[7] {
                Val::Int(l) => Val::Int(l + int(&row[18]) * i + int(&row[19]) * j),
                other => other.clone(),
            };
            out.push(vec![
                row[0].clone(),
                Val::Int(int(&row[1]) + i + n * j),
                moved(&row[2], &a_s, &a_o, i, j),
                moved_vertex(&row[3], int(&row[11]) * i + int(&row[13]) * j),
                moved(&row[4], &b_s, &b_o, i, j),
                moved_vertex(&row[5], int(&row[15]) * i + int(&row[17]) * j),
                row[6].clone(),
                link,
            ]);
        }
    }
    out
}

/// The explicit chains of a stored `tg_chain` row as `(link, lane, a_path, a_pin, b_path,
/// b_pin)`, one per chain of the run. For tests and oracles.
pub fn unpack_chain_row(row: &[Val]) -> Vec<[Val; 6]> {
    if matches!(&row[7], Val::Text(_)) {
        let parse_path = |value: &Val| {
            let Val::Text(path) = value else {
                panic!("expected cell path")
            };
            if path.is_empty() {
                Vec::new()
            } else {
                path.split('/')
                    .map(|part| part.parse::<i64>().unwrap())
                    .collect()
            }
        };
        let (a, b) = (parse_path(&row[3]), parse_path(&row[5]));
        let (a_pin, b_pin) = (a.len() + 2, a.len() + b.len() + 3);
        let axes = ChainAxes::read(&row[7], b_pin + 1).unwrap().unwrap();
        let bases = [int(&row[1]), int(&row[2])]
            .into_iter()
            .chain(a)
            .chain([int(&row[4])])
            .chain(b)
            .chain([int(&row[6])]);
        let columns: Vec<_> = axes.columns(bases).collect();
        return (0..axes.count().unwrap())
            .map(|index| {
                let address = axes.address(index);
                let values: Vec<_> = columns.iter().map(|c| c.at(&address).unwrap()).collect();
                [
                    Val::Int(values[0]),
                    Val::Int(values[1]),
                    Val::text(join(&values[2..a_pin])),
                    Val::Int(values[a_pin]),
                    Val::text(join(&values[a_pin + 1..b_pin])),
                    Val::Int(values[b_pin]),
                ]
            })
            .collect();
    }
    let (n, outer) = (int(&row[7]), int(&row[8]));
    let (a_s, a_o) = (steps_of(&row[13]), steps_of(&row[15]));
    let (b_s, b_o) = (steps_of(&row[17]), steps_of(&row[19]));
    let mut out = Vec::with_capacity((n * outer) as usize);
    for j in 0..outer {
        for i in 0..n {
            out.push([
                Val::Int(int(&row[1]) + int(&row[9]) * i + int(&row[10]) * j),
                Val::Int(int(&row[2]) + int(&row[11]) * i + int(&row[12]) * j),
                moved(&row[3], &a_s, &a_o, i, j),
                moved_vertex(&row[4], int(&row[14]) * i + int(&row[16]) * j),
                moved(&row[5], &b_s, &b_o, i, j),
                moved_vertex(&row[6], int(&row[18]) * i + int(&row[20]) * j),
            ]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chain(n: i64, ring: bool) -> Vec<Edge> {
        (0..n)
            .map(|i| {
                Edge::new(
                    "cable",
                    Link::Int(i),
                    End::at(&[i as u32], 1),
                    End::at(&[((i + 1) % n) as u32], 0),
                )
            })
            .take(if ring { n as usize } else { n as usize - 1 })
            .collect()
    }

    #[test]
    fn the_online_packer_gives_the_rows_of_the_batch_packer() {
        let mut cases: Vec<Vec<Edge>> = vec![chain(7, false), chain(1000, true)];
        let mut bip = Vec::new();
        for j in 0..5i64 {
            for i in 0..4i64 {
                bip.push(Edge::new(
                    "cable",
                    Link::None,
                    End::new("", i),
                    End::new("", 4 + j),
                ));
            }
        }
        bip.push(Edge::new(
            "exit",
            Link::Text("p".into()),
            End::new("3", 5),
            End::new("^q", 9),
        ));
        bip.push(Edge::new("cable", Link::None, End::null(), End::null()));
        cases.push(bip);
        for edges in cases {
            let (batch, _) = pack_edges(3, 0, &edges);
            let mut p = EdgePacker::new(3);
            for e in &edges {
                p.push(e.clone());
            }
            assert_eq!(p.finish(), batch);
        }
    }

    #[test]
    fn long_exit_stream_holds_one_typed_run() {
        let count = 262_144;
        let mut packer = EdgePacker::new(0);
        for child in 0..count {
            packer.push(Edge::new(
                "exit",
                Link::Text("in".to_owned()),
                End::at(&[child], 0),
                End::new("^out", i64::from(child)),
            ));
            assert!(
                packer.runs.is_empty(),
                "the growing run stays in the frontier"
            );
        }
        let runs = packer.finish_runs();
        assert_eq!(runs.len(), 1);
        let run = &runs[0];
        assert_eq!((run.n, run.outer), (u64::from(count), 1));
        let last = i64::from(count) - 1;
        assert_eq!(run.cols[0].at(last as u64, 0).unwrap(), last);
        assert_eq!(run.cols[2].at(last as u64, 0).unwrap(), last);
    }

    #[test]
    fn a_line_and_a_ring_store_the_same_rows_at_any_count() {
        let mut rows = std::collections::BTreeSet::new();
        for n in [10, 1000, 1_000_000] {
            let (line, _) = pack_edges(0, 0, &chain(n, false));
            assert_eq!(line.len(), 1, "line of {n}");
            let (ring, _) = pack_edges(0, 0, &chain(n, true));
            // The ring's last edge wraps: at most one more row.
            assert!(ring.len() <= 2, "ring of {n}: {}", ring.len());
            rows.insert((line.len(), ring.len()));
        }
        assert_eq!(rows.len(), 1);
    }

    #[test]
    fn a_complete_bipartite_between_two_runs_is_one_row() {
        for (l, s) in [(4i64, 3i64), (1000, 1000)] {
            let mut edges = Vec::new();
            for j in 0..s {
                for i in 0..l {
                    edges.push(Edge::new(
                        "cable",
                        Link::None,
                        End::new("", i),
                        End::new("", l + j),
                    ));
                }
            }
            let (rows, next) = pack_edges(0, 0, &edges);
            assert_eq!(rows.len(), 1);
            assert_eq!(next, l * s);
            let back: Vec<Vec<Val>> = rows.iter().flat_map(|r| unpack_edge_row(r)).collect();
            assert_eq!(back.len(), edges.len());
            assert_eq!(back[(l + 2) as usize][3], Val::Int(2));
            assert_eq!(back[(l + 2) as usize][5], Val::Int(l + 1));
        }
    }

    #[test]
    fn unpacking_returns_the_packed_edges() {
        let mut edges = chain(7, false);
        edges.push(Edge::new(
            "exit",
            Link::Text("p".into()),
            End::new("3", 5),
            End::new("^q", 9),
        ));
        edges.push(Edge::new("cable", Link::None, End::null(), End::null()));
        let (rows, next) = pack_edges(4, 10, &edges);
        assert_eq!(next, 10 + edges.len() as i64);
        let back: Vec<Vec<Val>> = rows.iter().flat_map(|r| unpack_edge_row(r)).collect();
        assert_eq!(back.len(), edges.len());
        for (k, e) in edges.iter().enumerate() {
            assert_eq!(back[k][1], Val::Int(10 + k as i64));
            assert_eq!(back[k][2], e.a.path());
            assert_eq!(back[k][5], e.b.vertex.map_or(Val::Null, Val::Int));
        }
    }

    #[test]
    fn units_of_lanes_are_one_chain_row_and_unpack_exactly() {
        // 1000 units of 8 lanes: unit u, lane k joins (cell u/3, pin k) to (cell 1000+u/3, pin k).
        let mut chains = Vec::new();
        for u in 0..1000i64 {
            for k in 0..8i64 {
                let mut e = Edge::new(
                    "chain",
                    Link::Int(u),
                    End::at(&[u as u32, 3], k),
                    End::at(&[1000 + u as u32, 3], k),
                );
                e.lane = k;
                chains.push(e);
            }
        }
        let rows = pack_chains(7, &chains);
        assert_eq!(rows.len(), 1);
        let back: Vec<[Val; 6]> = rows.iter().flat_map(|r| unpack_chain_row(r)).collect();
        assert_eq!(back.len(), chains.len());
        for (k, e) in chains.iter().enumerate() {
            assert_eq!(back[k][2], e.a.path());
            assert_eq!(back[k][5], e.b.vertex.map_or(Val::Null, Val::Int));
            assert_eq!(back[k][1], Val::Int(e.lane));
        }
    }
}
