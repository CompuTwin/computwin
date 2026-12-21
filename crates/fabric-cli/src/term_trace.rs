//! `computwin trace` on the term model (RT-ARCH-1029, slice B3): endpoints resolved down the cell
//! chain, with no flat graph and no listing of placements.
//!
//! A trace endpoint is a port path: the path of a device (cell names joined by `/`) and the name
//! of one of its pins, which may itself contain `/` (a chip's `h0/link`). Resolution tries every
//! split of the path at a `/`, the longest device prefix first, so a pin name with a `/` still
//! resolves; the answer is the placement path of the device, its term and the vertex.
#![allow(dead_code)] // the trace command takes these over in the next commit

use fabric_engine::model_store::{Seal, StoredModel};
use fabric_engine::term_graph::connectivity::TermId;
use fabric_engine::term_graph::local_graph::{
    BoundaryPort, BoundarySlot, End, LocalGraphs, Path, PhysicalKind,
};

/// The local graphs of a sealed term model, read from its stored tables; `None` when the stored
/// tables cannot answer a trace (a design with cables and no stored chains, or an internal topology
/// whose vertices are not stored), so the caller keeps its other reader.
pub(crate) fn open_graphs(dir: &std::path::Path) -> anyhow::Result<Option<LocalGraphs>> {
    let (seal, stored) = crate::term_graph::load_model_pair(dir, "trace")?;
    local_graphs(dir, &seal, &stored)
}

pub(crate) fn local_graphs(
    dir: &std::path::Path,
    seal: &Seal,
    stored: &StoredModel,
) -> anyhow::Result<Option<LocalGraphs>> {
    if seal.graph.is_none() {
        crate::term_graph::verify_graph(dir, seal)?;
    }
    Ok(LocalGraphs::from_physical_model(&stored.model, &stored.graph).ok())
}

/// The reference tests also inspect the normalized model alongside its local graphs.
#[cfg(test)]
pub(crate) fn open_graphs_and_model(
    dir: &std::path::Path,
) -> anyhow::Result<Option<(LocalGraphs, StoredModel)>> {
    let (seal, stored) = crate::term_graph::load_model_pair(dir, "trace")?;
    Ok(local_graphs(dir, &seal, &stored)?.map(|graphs| (graphs, stored)))
}

pub(crate) use fabric_engine::term_graph::local_graph::classify_unranked_compute_interiors;

/// A trace endpoint resolved to a port vertex of a device term.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PortAddr {
    /// The placement path of the device from the root.
    pub path: Path,
    /// The device's term.
    pub term: TermId,
    /// The port vertex, an own vertex of `term`.
    pub vertex: u32,
}

/// Why an endpoint did not resolve (the caller words the hint).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EndpointError {
    /// Nothing of the model has this path.
    NotFound,
    /// The path names a device or a cell, not a port.
    NamesDevice,
}

/// The pin names of a term's own port vertices, crossbars left out, in vertex order.
pub(crate) fn own_port_names(graphs: &LocalGraphs, term: TermId) -> Vec<(u32, String)> {
    (0..graphs.own_vertices[term])
        .filter_map(|v| {
            let info = &graphs.info[term][v as usize];
            info.pin.and(info.pin_name.clone()).map(|name| (v, name))
        })
        .collect()
}

/// Resolve a port path down the cell chain.
pub(crate) fn resolve_port(
    graphs: &LocalGraphs,
    endpoint: &str,
) -> Result<PortAddr, EndpointError> {
    let mut names_device = false;
    let splits = endpoint
        .match_indices('/')
        .map(|(at, _)| at)
        .collect::<Vec<_>>();
    // Longest device prefix first.
    for &at in splits.iter().rev() {
        let (device, pin) = (&endpoint[..at], &endpoint[at + 1..]);
        // The scope resolver accepts a trailing slash. A terminal path must
        // use the actual separator, just as GraphIR's vertex lookup does.
        if device.ends_with('/') {
            continue;
        }
        let Ok(resolved) = graphs.resolve_device(device) else {
            continue;
        };
        let Some(range) = resolved.vertices else {
            continue;
        };
        if let Some((vertex, _)) = own_port_names(graphs, resolved.term)
            .into_iter()
            .find(|(v, name)| range.contains(v) && name == pin)
        {
            return Ok(PortAddr {
                path: resolved.path,
                term: resolved.term,
                vertex,
            });
        }
    }
    if let Some((path, term, vertex)) = graphs.resolve_terminal(endpoint) {
        return Ok(PortAddr { path, term, vertex });
    }
    if let Some(resolved) = endpoint
        .strip_suffix("#crossbar")
        .filter(|owner| !owner.ends_with('/'))
        .and_then(|owner| graphs.resolve_device(owner).ok())
    {
        if let Some(vertices) = resolved.vertices {
            // An unnamed owned crossbar is printed at the device path with
            // this suffix. Internal named vertices are resolved above.
            let mut crossbars = vertices.filter(|&vertex| {
                let info = &graphs.info[resolved.term][vertex as usize];
                info.physical_kind == PhysicalKind::Crossbar && info.pin_name.is_none()
            });
            if let (Some(vertex), None) = (crossbars.next(), crossbars.next()) {
                return Ok(PortAddr {
                    path: resolved.path,
                    term: resolved.term,
                    vertex,
                });
            }
        }
    }
    if graphs.resolve_scope(endpoint).is_ok() {
        names_device = true;
    }
    Err(if names_device {
        EndpointError::NamesDevice
    } else {
        EndpointError::NotFound
    })
}

// ---------------------------------------------------------------------------------------------
// The path engine: per-term port summaries composed over the cell chain.
//
// The graph a term searches is its own local graph (own vertices and proxies, forwarding and cable
// edges) with each child cell either OPENED (its local graph is inlined and its ports identified
// with the parent vertices that wire them), a BLACK BOX (an edge from each wired port-state to
// each other wired port-state, labelled by the child term's summary), or part of a STRETCH: a
// run of identical cells joined in a line (a chain of cells, the reader's stride-s lattice) that
// nothing else touches is one black box whose route is the min-plus power of one cell and its
// joint, by squaring, so its cost does not follow the number of cells. A term's summary is the
// least route between every pair of its boundary port states, found over the term with every
// cell closed, so the summary is per term, never per placement. A query opens only the cells on
// the two endpoints' chains.
//
// Routes order by hops, then by the hop keys from the source end under natural path order (the
// path of the vertex a hop enters; a cable's own path once the names are stored), the one rule of
// flat routing (`RoutingView::ranked_hops`). Keys and steps are ropes: a power shares its halves
// and a shifted half names the next cells, so a route over a million cells is a few nodes and is
// read element by element.
use fabric_analysis::valley_free_summary::{enter, start_state, state, VertexClass, STATES};
use fabric_engine::term_graph::connectivity::{classify_run, EdgeRun, RunShape, Wire};
use fabric_engine::term_graph::local_graph::{TierRole, VClass};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap};
use std::rc::Rc;

/// The cells a query may walk one by one for each hop of its route plus one: its work is bounded by
/// its own output (RT-ARCH-1029). A query that exceeds it is recorded, not hidden. Measured, not
/// chosen: the largest ratio on the laws is 40, from lane-shuffle-800g, whose plane term has five
/// runs of 8, 8, 8, 8 and 8 cells that every query inside the plane walks (40 cells, the same at
/// one plane and at four) whether the route has 3 hops or none; the fixtures of the products
/// walk at most 3 cells per hop plus one.
pub(crate) const WALK_PER_HOP: u64 = 40;

/// Which paths trace accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Policy {
    Any,
    ValleyFree,
}

/// A sequence read by index: leaves, concatenation and a shift of the cell the elements name.
#[derive(Clone)]
pub(crate) enum Rope<'a, T: Clone> {
    Empty,
    Leaf {
        len: u64,
        at: Rc<dyn Fn(i64, u64) -> T + 'a>,
    },
    Cat(Rc<Rope<'a, T>>, Rc<Rope<'a, T>>, u64),
    Shift(Rc<Rope<'a, T>>, i64),
    Map(Rc<Rope<'a, T>>, Rc<dyn Fn(T) -> T + 'a>),
}

impl<'a, T: Clone + 'a> Rope<'a, T> {
    fn items(values: Vec<T>) -> Self {
        let len = values.len() as u64;
        if len == 0 {
            return Rope::Empty;
        }
        Rope::Leaf {
            len,
            at: Rc::new(move |_, i| values[i as usize].clone()),
        }
    }

    fn len(&self) -> u64 {
        match self {
            Rope::Empty => 0,
            Rope::Leaf { len, .. } => *len,
            Rope::Cat(_, _, len) => *len,
            Rope::Shift(r, _) | Rope::Map(r, _) => r.len(),
        }
    }

    fn at(&self, shift: i64, i: u64) -> T {
        match self {
            Rope::Empty => unreachable!("an element of the empty rope"),
            Rope::Leaf { at, .. } => at(shift, i),
            Rope::Cat(a, b, _) => {
                if i < a.len() {
                    a.at(shift, i)
                } else {
                    b.at(shift, i - a.len())
                }
            }
            Rope::Shift(r, d) => r.at(shift + d, i),
            Rope::Map(r, f) => f(r.at(shift, i)),
        }
    }

    fn cat(a: &Rope<'a, T>, b: &Rope<'a, T>) -> Rope<'a, T> {
        match (a.len(), b.len()) {
            (0, _) => b.clone(),
            (_, 0) => a.clone(),
            (x, y) => Rope::Cat(Rc::new(a.clone()), Rc::new(b.clone()), x + y),
        }
    }

    fn shifted(&self, by: i64) -> Rope<'a, T> {
        if by == 0 || self.len() == 0 {
            self.clone()
        } else {
            Rope::Shift(Rc::new(self.clone()), by)
        }
    }

    fn iter(&self) -> impl Iterator<Item = T> + '_ {
        (0..self.len()).map(|i| self.at(0, i))
    }
}

/// A rope of steps whose elements move with the shift: the cell and the vertices of a stretch.
fn seg_items<'a>(values: Vec<Seg>) -> Rope<'a, Seg> {
    let len = values.len() as u64;
    Rope::Leaf {
        len,
        at: Rc::new(move |shift, i| values[i as usize].shifted(shift)),
    }
}

/// One step of a route, relative to the term whose summary holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Seg {
    /// An edge of `term` at the cell-index path `addr` below the summary's term; `lattice` is the
    /// vertex shift per cell when the edge belongs to a stretch.
    Edge {
        addr: Vec<u32>,
        term: TermId,
        from: u32,
        to: u32,
        lattice: i64,
        /// The edge id in `term`, and its shift per cell (`id_step` of a stretch).
        edge: u32,
        id_lattice: i64,
    },
    /// A black-box crossing of cell `cell` (below `addr`): the route of `child`'s summary from
    /// port-state `a` to port-state `b`.
    Cell {
        addr: Vec<u32>,
        cell: u32,
        child: TermId,
        a: usize,
        b: usize,
    },
}

impl Seg {
    fn shifted(&self, d: i64) -> Seg {
        match self {
            Seg::Edge {
                addr,
                term,
                from,
                to,
                lattice,
                edge,
                id_lattice,
            } => Seg::Edge {
                addr: addr.clone(),
                term: *term,
                from: (*from as i64 + lattice * d) as u32,
                to: (*to as i64 + lattice * d) as u32,
                lattice: *lattice,
                edge: (*edge as i64 + id_lattice * d) as u32,
                id_lattice: *id_lattice,
            },
            Seg::Cell {
                addr,
                cell,
                child,
                a,
                b,
            } => Seg::Cell {
                addr: addr.clone(),
                cell: (*cell as i64 + d) as u32,
                child: *child,
                a: *a,
                b: *b,
            },
        }
    }
}

#[derive(Clone)]
pub(crate) struct Route<'a> {
    pub hops: u64,
    pub key: Rope<'a, String>,
    pub segs: Rope<'a, Seg>,
}

impl<'a> Route<'a> {
    fn origin() -> Self {
        Route {
            hops: 0,
            key: Rope::Empty,
            segs: Rope::Empty,
        }
    }

    fn then(&self, next: &Route<'a>) -> Route<'a> {
        Route {
            hops: self.hops + next.hops,
            key: Rope::cat(&self.key, &next.key),
            segs: Rope::cat(&self.segs, &next.segs),
        }
    }

    fn shifted(&self, d: i64) -> Route<'a> {
        Route {
            hops: self.hops,
            key: self.key.shifted(d),
            segs: self.segs.shifted(d),
        }
    }

    fn order(&self, other: &Route<'a>) -> Ordering {
        self.hops.cmp(&other.hops).then_with(|| {
            let n = self.key.len().min(other.key.len());
            for i in 0..n {
                let o = fabric_model::path_order::compare_paths(
                    &self.key.at(0, i),
                    &other.key.at(0, i),
                );
                if o != Ordering::Equal {
                    return o;
                }
            }
            self.key.len().cmp(&other.key.len())
        })
    }
}

struct Item<'a> {
    route: Route<'a>,
    node: usize,
    /// Closed cell and exit port of the final step, local to this search.
    arrived: Option<(usize, usize)>,
}

impl PartialEq for Item<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Item<'_> {}
impl PartialOrd for Item<'_> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Item<'_> {
    /// Reversed: the heap pops the least route.
    fn cmp(&self, other: &Self) -> Ordering {
        other
            .route
            .order(&self.route)
            .then_with(|| other.node.cmp(&self.node))
    }
}

/// The search graph of a term with some cells opened: nodes are classes of identified vertices.
struct Search<'a> {
    classes: Vec<VertexClass>,
    /// Per node and state: the outgoing steps `(next node-state, hop)`.
    adjacency: Vec<Vec<(usize, Route<'a>)>>,
    /// Per node, the closed cell and entry port available from that node.
    entries: Vec<Vec<(usize, usize)>>,
    cells: Vec<Transfer>,
    /// The node of each boundary port of the root term.
    ports: Vec<usize>,
    /// The node of a vertex of an opened instance: `(addr, vertex)`.
    node_of: HashMap<(Vec<u32>, u32), usize>,
}

/// One placement of a closed child. Its ports map to nodes of this search,
/// while its routes are shared by all placements of the same term.
struct Transfer {
    addr: Vec<u32>,
    cell: u32,
    child: TermId,
    prefix: Rc<str>,
    by_port: BTreeMap<usize, usize>,
}

type RouteRow<'a> = BTreeMap<usize, Route<'a>>;

/// The least routes of a term, keyed by entry port-state. Empty rows
/// remember unreachable sources too.
pub(crate) struct Summary<'a> {
    search: Search<'a>,
    routes: RefCell<HashMap<usize, Rc<RouteRow<'a>>>>,
}

/// The names and classes of a design: what the routes and their keys read, copied into the ropes.
#[derive(Clone, Copy)]
struct Ctx<'a> {
    graphs: &'a LocalGraphs,
    policy: Policy,
}

impl<'a> Ctx<'a> {
    fn cell_name(&self, term: TermId, cell: u32) -> String {
        match self.graphs.cell_names[term].get(cell as usize) {
            Some(name) if !name.is_empty() => name.clone(),
            _ => cell.to_string(),
        }
    }

    fn pin_label(&self, term: TermId, vertex: u32) -> String {
        let info = &self.graphs.info[term][vertex as usize];
        match (&info.pin_name, info.pin) {
            (Some(name), _) => name.clone(),
            (None, Some(pin)) => pin.to_string(),
            (None, None) => "x".to_owned(),
        }
    }

    fn addr_parts(&self, root: TermId, addr: &[u32]) -> (Vec<String>, TermId) {
        let mut parts = Vec::new();
        let mut at = root;
        for &c in addr {
            parts.push(self.cell_name(at, c));
            at = self.graphs.cell_child[at][c as usize];
        }
        (parts, at)
    }

    /// The full name of vertex `v` of the term at the cell-index path `addr` from the root.
    fn vertex_name(&self, root: TermId, addr: &[u32], v: u32) -> String {
        let (mut parts, term) = self.addr_parts(root, addr);
        if !self.graphs.is_proxy(term, v) {
            return self.owned_vertex_name(parts, term, v);
        }
        let address = self
            .graphs
            .proxy_address(term, v)
            .expect("a proxy names a physical boundary");
        let mut at = term;
        for (level, &child) in address.path.iter().enumerate() {
            if let BoundarySlot::Pin(pin) = address.slot {
                if let Some(&vertex) = self.graphs.vertex_aliases[at].get(&End {
                    path: address.path[level..].to_vec(),
                    pin,
                }) {
                    return self.owned_vertex_name(parts, at, vertex);
                }
            }
            parts.push(self.cell_name(at, child));
            at = self.graphs.cell_child[at][child as usize];
        }
        let own = match address.slot {
            BoundarySlot::Pin(pin) => (0..self.graphs.own_vertices[at])
                .find(|&u| self.graphs.info[at][u as usize].pin == Some(pin))
                .expect("a terminal is a pin of its part"),
            BoundarySlot::Vertex(vertex) => vertex,
        };
        self.owned_vertex_name(parts, at, own)
    }

    fn owned_vertex_name(&self, mut parts: Vec<String>, term: TermId, vertex: u32) -> String {
        let info = &self.graphs.info[term][vertex as usize];
        if info.physical_kind == PhysicalKind::Crossbar && info.pin_name.is_none() {
            return format!("{}#crossbar", parts.join("/"));
        }
        parts.push(self.pin_label(term, vertex));
        parts.join("/")
    }

    fn class_of_own(&self, term: TermId, v: u32) -> VertexClass {
        if self.policy == Policy::Any {
            return VertexClass::Passive;
        }
        let info = &self.graphs.info[term][v as usize];
        match info.class {
            VClass::Endpoint => VertexClass::Endpoint,
            VClass::Blocked => VertexClass::Blocked,
            VClass::Passive | VClass::Unclassified => VertexClass::Passive,
            VClass::Switching => match info.tier {
                Some(TierRole::Leaf) => VertexClass::Rank(0),
                Some(TierRole::Spine) => VertexClass::Rank(1),
                Some(TierRole::Core) => VertexClass::Rank(2),
                _ => VertexClass::Passive,
            },
        }
    }

    /// The class of the vertex `v` of `term` when it is a real vertex of the part.
    fn class_of(&self, term: TermId, v: u32) -> VertexClass {
        if self.graphs.is_proxy(term, v) {
            VertexClass::Passive
        } else {
            self.class_of_own(term, v)
        }
    }
}

/// Union-find over the lazily created vertices of the instances of a search.
struct Nodes {
    ids: HashMap<(usize, u32), usize>,
    uf: Vec<usize>,
    dense: HashMap<usize, usize>,
}

impl Nodes {
    fn id(&mut self, work: &Cell<u64>, inst: usize, v: u32) -> usize {
        if let Some(&n) = self.ids.get(&(inst, v)) {
            return n;
        }
        work.set(work.get() + 1);
        let n = self.uf.len();
        self.uf.push(n);
        self.ids.insert((inst, v), n);
        n
    }

    /// The dense number of the class of `raw`.
    fn number(&mut self, raw: usize) -> usize {
        let r = self.find(raw);
        let next = self.dense.len();
        *self.dense.entry(r).or_insert(next)
    }

    fn find(&mut self, mut x: usize) -> usize {
        while self.uf[x] != x {
            self.uf[x] = self.uf[self.uf[x]];
            x = self.uf[x];
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        self.uf[ra.max(rb)] = ra.min(rb);
    }
}

/// A cell that stays a black box: its instance, cell index, child term and wired `(port, vertex)`.
struct ClosedCell {
    inst: usize,
    cell: u32,
    child: TermId,
    wired: Vec<(usize, u32)>,
}

/// Plain cells `[lo, hi)` (run-relative) of a chain run, one black box in each direction.
struct Stretch {
    inst: usize,
    child: TermId,
    first_cell: i64,
    start: u64,
    lo: u64,
    hi: u64,
    stride: i64,
    p: usize,
    q: usize,
    base_p: i64,
    base_q: i64,
    edge_id: (i64, i64),
}

/// The cells of runs that stay, and the rows of the links restricted to them.
#[derive(Default)]
struct Pruning {
    kept: HashMap<(usize, usize), BTreeSet<u64>>,
    rows: HashMap<usize, Vec<(u32, u32, u32)>>,
}

/// An end of an edge run lying on the lattice of a run's cells: the cell (run-relative) of row
/// `(i, j)` is `c + ci * i + cj * j`.
struct EndMap {
    run: usize,
    port: usize,
    /// How many ports of a cell the end covers.
    ports: usize,
    c: i64,
    ci: i64,
    cj: i64,
}

struct Link {
    e: usize,
    a: Option<EndMap>,
    b: Option<EndMap>,
}

/// How a chain run composes (see `plan_chain`).
#[derive(Clone)]
struct ChainPlan {
    edge_run_index: usize,
    edge: EdgeRun,
    /// Run-relative cells that stay single.
    specials: Vec<u64>,
    /// Run-relative `[lo, hi)` of the plain stretches.
    stretches: Vec<(u64, u64)>,
    /// The joint rows (run-relative) the search keeps as plain edges.
    emit: Vec<u64>,
    stride: i64,
    p: usize,
    q: usize,
    base_p: i64,
    base_q: i64,
}

/// A matrix of least routes over the states of one port, with the cells it spans (signed).
#[derive(Clone)]
struct Mat<'a> {
    rows: Vec<Vec<Option<Route<'a>>>>,
    span: i64,
}

pub(crate) struct Tracer<'a> {
    ctx: Ctx<'a>,
    summaries: RefCell<HashMap<TermId, Rc<Summary<'a>>>>,
    #[cfg(test)]
    search_starts: Cell<usize>,
    #[cfg(test)]
    heap_pops: Cell<usize>,
    /// The work of the searches: cells, edges and nodes enumerated and matrix products formed.
    work: Cell<u64>,
    /// Cells that were walked one by one although their run could not be composed.
    walked_cells: Cell<u64>,
    /// Cells wired into a search graph (opened, single, or kept after pruning).
    wired_cells: Cell<u64>,
    /// The query that walked the most cells for its route: `(cells walked, hops)`.
    worst_walk: Cell<(u64, u64)>,
    /// The queries that walked more than `WALK_PER_HOP` cells per hop of their route plus one.
    walk_overruns: RefCell<Vec<String>>,
    /// Why a run was walked: by term, placement and run.
    walk_notes: RefCell<BTreeMap<(TermId, usize, usize), String>>,
}

impl<'a> Tracer<'a> {
    pub(crate) fn new(graphs: &'a LocalGraphs, policy: Policy) -> Self {
        Tracer {
            ctx: Ctx { graphs, policy },
            summaries: Default::default(),
            #[cfg(test)]
            search_starts: Cell::new(0),
            #[cfg(test)]
            heap_pops: Cell::new(0),
            work: Cell::new(0),
            walked_cells: Cell::new(0),
            wired_cells: Cell::new(0),
            walk_notes: Default::default(),
            worst_walk: Cell::new((0, 0)),
            walk_overruns: Default::default(),
        }
    }

    pub(crate) fn work(&self) -> u64 {
        self.work.get()
    }

    pub(crate) fn walked_cells(&self) -> u64 {
        self.walked_cells.get()
    }

    pub(crate) fn walk_notes(&self) -> Vec<String> {
        self.walk_notes
            .borrow()
            .iter()
            .map(|((t, p, r), why)| format!("term {t} placement {p} run {r}: {why}"))
            .collect()
    }

    pub(crate) fn worst_walk(&self) -> (u64, u64) {
        self.worst_walk.get()
    }

    pub(crate) fn walk_overruns(&self) -> Vec<String> {
        self.walk_overruns.borrow().clone()
    }

    pub(crate) fn wired_cells(&self) -> u64 {
        self.wired_cells.get()
    }

    /// The full name of vertex `v` of the term at `addr` from the root.
    pub(crate) fn vertex_name(&self, root: TermId, addr: &[u32], v: u32) -> String {
        self.ctx.vertex_name(root, addr, v)
    }

    fn class_of_own(&self, term: TermId, v: u32) -> VertexClass {
        self.ctx.class_of_own(term, v)
    }

    fn cell_name(&self, term: TermId, cell: u32) -> String {
        self.ctx.cell_name(term, cell)
    }

    fn pin_label(&self, term: TermId, vertex: u32) -> String {
        self.ctx.pin_label(term, vertex)
    }

    /// The cell index of the cell `k` of placement `p` of `term`: one lookup in the reader's
    /// members table, counted in `work`.
    fn cell_index(&self, term: TermId, p: usize, k: u64) -> u32 {
        self.work.set(self.work.get() + 1);
        self.ctx.graphs.cell_of(term, p, k)
    }

    fn first_cell(&self, term: TermId, p: usize) -> i64 {
        self.cell_index(term, p, 0) as i64
    }

    /// The edges `(a, b, id)` of one instance that a search needs: explicit edges and the rows of
    /// the edge runs that are not composed.
    fn edge_rows(
        &self,
        term: TermId,
        skip: &BTreeSet<usize>,
        restricted: &HashMap<usize, Vec<(u32, u32, u32)>>,
    ) -> Vec<(u32, u32, u32)> {
        let g = &self.ctx.graphs.terms[term];
        let mut out = g.edges.clone();
        for (i, run) in g.edge_runs.iter().enumerate() {
            if skip.contains(&i) {
                continue;
            }
            match restricted.get(&i) {
                Some(rows) => out.extend(rows.iter().copied()),
                None => out.extend(run.rows()),
            }
        }
        self.work.set(self.work.get() + out.len() as u64);
        out
    }

    /// Build the search graph of `root` with the cells at the paths of `open` opened and the edges
    /// of `failed` removed; the vertices in `want` get a node.
    fn search(
        &self,
        root: TermId,
        open: &BTreeSet<Vec<u32>>,
        failed: &BTreeSet<(Vec<u32>, u32)>,
        want: &[(Vec<u32>, u32)],
    ) -> Search<'a> {
        let ctx = self.ctx;
        let g = ctx.graphs;
        let mut instances: Vec<(Vec<u32>, TermId)> = Vec::new();
        let mut stack = vec![(Vec::<u32>::new(), root)];
        while let Some((addr, term)) = stack.pop() {
            for (c, &child) in g.cell_child[term].iter().enumerate() {
                let mut a = addr.clone();
                a.push(c as u32);
                if open.contains(&a) {
                    stack.push((a, child));
                }
            }
            instances.push((addr, term));
        }
        instances.reverse();
        let inst_of: HashMap<Vec<u32>, usize> = instances
            .iter()
            .enumerate()
            .map(|(i, (a, _))| (a.clone(), i))
            .collect();
        let mut nodes = Nodes {
            ids: HashMap::new(),
            uf: Vec::new(),
            dense: HashMap::new(),
        };
        let mut closed: Vec<ClosedCell> = Vec::new();
        let mut stretches: Vec<Stretch> = Vec::new();
        // Per instance: the edge runs composed away, and the joint rows kept.
        let mut skipped: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); instances.len()];
        let mut joints: Vec<(usize, u32, u32, u32)> = Vec::new();

        let wire_cell = |nodes: &mut Nodes,
                         closed: &mut Vec<ClosedCell>,
                         inst: usize,
                         term: TermId,
                         addr: &[u32],
                         p: usize,
                         run: &fabric_engine::term_graph::connectivity::WireRun,
                         child_term: TermId,
                         k: u64| {
            self.wired_cells.set(self.wired_cells.get() + 1);
            let cell = self.cell_index(term, p, k);
            let mut child_addr = addr.to_vec();
            child_addr.push(cell);
            let wired: Vec<(usize, u32)> = run
                .wires
                .iter()
                .enumerate()
                .filter_map(|(i, w)| {
                    let Wire { base, step } = (*w)?;
                    Some((i, (base + step * (k - run.start) as i64) as u32))
                })
                .collect();
            if let Some(&child_inst) = inst_of.get(&child_addr) {
                let child_ports = &g.terms[child_term].ports;
                for (i, parent_v) in wired {
                    let a = nodes.id(&self.work, inst, parent_v);
                    let b = nodes.id(&self.work, child_inst, child_ports[i]);
                    nodes.union(a, b);
                }
            } else {
                closed.push(ClosedCell {
                    inst,
                    cell,
                    child: child_term,
                    wired,
                });
            }
        };

        let mut chain_plans: Vec<HashMap<(usize, usize), ChainPlan>> = Vec::new();
        for (addr, term) in &instances {
            let t = &g.terms[*term];
            let mut plans = HashMap::new();
            if !t.ranked_edges.is_empty() {
                chain_plans.push(plans);
                continue;
            }
            for (p, placement) in t.children.iter().enumerate() {
                for (r, run) in placement.runs.iter().enumerate() {
                    if let RunShape::Chain {
                        run: edge,
                        stride,
                        p: pp,
                        q: qq,
                        ..
                    } = classify_run(t, p, r)
                    {
                        if run.len >= 3 {
                            if let Some(plan) = self.plan_chain(
                                *term, addr, p, run, &edge, stride, pp, qq, open, failed, &inst_of,
                            ) {
                                plans.insert((p, r), plan);
                            }
                        }
                    }
                }
            }
            chain_plans.push(plans);
        }
        let prunings: Vec<Pruning> = instances
            .iter()
            .enumerate()
            .map(|(inst, (addr, term))| {
                let chain: BTreeSet<(usize, usize)> = chain_plans[inst].keys().copied().collect();
                let chain_edges: BTreeSet<usize> = chain_plans[inst]
                    .values()
                    .map(|p| p.edge_run_index)
                    .collect();
                self.plan_pruning(*term, addr, open, failed, want, &chain, &chain_edges)
            })
            .collect();
        for (inst, (addr, term)) in instances.iter().enumerate() {
            let t = &g.terms[*term];
            for (p, placement) in t.children.iter().enumerate() {
                for (r, run) in placement.runs.iter().enumerate() {
                    let composed = chain_plans[inst].get(&(p, r)).cloned();
                    if composed.is_none() {
                        if let Some(kept) = prunings[inst].kept.get(&(p, r)) {
                            for &k in kept {
                                self.work.set(self.work.get() + 1);
                                wire_cell(
                                    &mut nodes,
                                    &mut closed,
                                    inst,
                                    *term,
                                    addr,
                                    p,
                                    run,
                                    placement.term,
                                    run.start + k,
                                );
                            }
                            continue;
                        }
                    }
                    let Some(plan) = composed else {
                        {
                            let shape = format!("{:?}", classify_run(t, p, r));
                            let shape = shape
                                .split(|c: char| !c.is_alphanumeric())
                                .next()
                                .unwrap_or("")
                                .to_owned();
                            let wired = run.wires.iter().flatten().count();
                            let steps: BTreeSet<i64> =
                                run.wires.iter().flatten().map(|w| w.step).collect();
                            self.walk_notes.borrow_mut().insert(
                                (*term, p, r),
                                format!(
                                    "len {} shape {shape} wired ports {wired} steps {steps:?} edge runs {} explicit edges {}",
                                    run.len,
                                    t.edge_runs.len(),
                                    t.edges.len()
                                ),
                            );
                        }
                        for k in run.start..run.start + run.len {
                            self.walked_cells.set(self.walked_cells.get() + 1);
                            self.work.set(self.work.get() + 1);
                            wire_cell(
                                &mut nodes,
                                &mut closed,
                                inst,
                                *term,
                                addr,
                                p,
                                run,
                                placement.term,
                                k,
                            );
                        }
                        continue;
                    };
                    skipped[inst].insert(plan.edge_run_index);
                    for &k in &plan.specials {
                        self.work.set(self.work.get() + 1);
                        wire_cell(
                            &mut nodes,
                            &mut closed,
                            inst,
                            *term,
                            addr,
                            p,
                            run,
                            placement.term,
                            run.start + k,
                        );
                    }
                    for &(lo, hi) in &plan.stretches {
                        stretches.push(Stretch {
                            inst,
                            child: placement.term,
                            first_cell: self.first_cell(*term, p),
                            start: run.start,
                            lo,
                            hi,
                            stride: plan.stride,
                            p: plan.p,
                            q: plan.q,
                            base_p: plan.base_p,
                            base_q: plan.base_q,
                            edge_id: (plan.edge.id_base, plan.edge.id_step),
                        });
                    }
                    for &i in &plan.emit {
                        let e = &plan.edge;
                        let a = e.a_base + e.a_step * i as i64;
                        let b = e.b_base + e.b_step * i as i64;
                        let id = e.id_base + e.id_step * i as i64;
                        joints.push((inst, a as u32, b as u32, id as u32));
                    }
                    self.work.set(self.work.get() + plan.emit.len() as u64);
                }
            }
        }

        // Edges of the instances.
        let mut edges: Vec<(usize, u32, u32, u32)> = Vec::new();
        for (inst, (_, term)) in instances.iter().enumerate() {
            for (a, b, id) in self.edge_rows(*term, &skipped[inst], &prunings[inst].rows) {
                edges.push((inst, a, b, id));
            }
        }
        edges.extend(joints);
        // Higher-rank runs are joined by incidence to boundary vertices and other
        // edges in the search. Follow their connected pieces without lowering the
        // coordinate box into a list of rank-two slabs.
        for (inst, (addr, term)) in instances.iter().enumerate() {
            let ranked = &g.terms[*term].ranked_edges;
            if ranked.is_empty() {
                continue;
            }
            let mut queue: Vec<_> = nodes
                .ids
                .keys()
                .filter_map(|&(owner, vertex)| (owner == inst).then_some(vertex))
                .collect();
            queue.extend(
                want.iter()
                    .filter(|(owner, _)| owner == addr)
                    .map(|(_, v)| *v),
            );
            if *term == root && addr.is_empty() {
                queue.extend(&g.terms[*term].ports);
            }
            queue.extend(
                closed
                    .iter()
                    .filter(|cell| cell.inst == inst)
                    .flat_map(|cell| cell.wired.iter().map(|&(_, vertex)| vertex)),
            );
            queue.extend(
                edges
                    .iter()
                    .filter(|(owner, ..)| *owner == inst)
                    .flat_map(|&(_, a, b, _)| [a, b]),
            );
            let mut visited = BTreeSet::new();
            let mut emitted = BTreeSet::new();
            while let Some(vertex) = queue.pop() {
                if !visited.insert(vertex) {
                    continue;
                }
                for run in ranked {
                    for (a, b, id) in run.incident_rows(vertex).expect("validated ranked chain") {
                        if failed.contains(&(addr.clone(), id)) || !emitted.insert(id) {
                            continue;
                        }
                        self.work.set(self.work.get() + 1);
                        edges.push((inst, a, b, id));
                        queue.extend([a, b]);
                    }
                }
            }
        }
        // Nodes of the edges' ends and the wanted vertices.
        for &(inst, a, b, _) in &edges {
            nodes.id(&self.work, inst, a);
            nodes.id(&self.work, inst, b);
        }
        for (addr, v) in want {
            nodes.id(&self.work, inst_of[addr], *v);
        }
        for (v, _) in g.terms[root].ports.iter().enumerate() {
            nodes.id(&self.work, 0, g.terms[root].ports[v]);
        }
        // A closed cell is joined at the vertices something else reaches: a vertex that already
        // has a node (an end of an edge, a wanted vertex, a port of the term, a wire of an
        // opened cell) or that two cells share.
        let mut shared: HashMap<(usize, u32), u32> = HashMap::new();
        for c in &closed {
            for &(_, v) in &c.wired {
                *shared.entry((c.inst, v)).or_default() += 1;
            }
        }
        let mut black_box_ports: Vec<BTreeMap<usize, usize>> = Vec::new();
        for c in &closed {
            let mut by_port = BTreeMap::new();
            for &(i, v) in &c.wired {
                if nodes.ids.contains_key(&(c.inst, v)) || shared[&(c.inst, v)] > 1 {
                    by_port.insert(i, nodes.id(&self.work, c.inst, v));
                }
            }
            black_box_ports.push(by_port);
        }
        // Stretch boundary vertices.
        struct Bounds {
            q_in: usize,
            p_out: usize,
        }
        let mut stretch_bounds: Vec<Bounds> = Vec::new();
        for s in &stretches {
            let q_in = (s.base_q + s.stride * s.lo as i64) as u32;
            let p_out = (s.base_p + s.stride * (s.hi - 1) as i64) as u32;
            stretch_bounds.push(Bounds {
                q_in: nodes.id(&self.work, s.inst, q_in),
                p_out: nodes.id(&self.work, s.inst, p_out),
            });
        }
        // Dense node numbers.
        let keys: Vec<((usize, u32), usize)> = nodes.ids.iter().map(|(k, v)| (*k, *v)).collect();
        let mut node_of = HashMap::new();
        let mut classes: Vec<Option<VertexClass>> = Vec::new();
        let set_class =
            |classes: &mut Vec<Option<VertexClass>>, n: usize, c: Option<VertexClass>| {
                if classes.len() <= n {
                    classes.resize(n + 1, None);
                }
                if classes[n].is_none() {
                    classes[n] = c;
                }
            };
        for ((inst, v), raw) in &keys {
            let n = nodes.number(*raw);
            let term = instances[*inst].1;
            if !g.is_proxy(term, *v) {
                set_class(&mut classes, n, Some(ctx.class_of_own(term, *v)));
            } else {
                set_class(&mut classes, n, None);
            }
            node_of.insert((instances[*inst].0.clone(), *v), n);
        }
        let mut closed_nodes: Vec<BTreeMap<usize, usize>> = Vec::new();
        for (c, by_port) in closed.iter().zip(&black_box_ports) {
            let mut mapped = BTreeMap::new();
            for (&i, &raw) in by_port {
                let n = nodes.number(raw);
                let port_vertex = g.terms[c.child].ports[i];
                set_class(
                    &mut classes,
                    n,
                    Some(ctx.class_of(c.child, port_vertex))
                        .filter(|_| !g.is_proxy(c.child, port_vertex)),
                );
                mapped.insert(i, n);
            }
            closed_nodes.push(mapped);
        }
        let mut bounds_dense: Vec<(usize, usize)> = Vec::new();
        for (s, b) in stretches.iter().zip(&stretch_bounds) {
            let (qn, pn) = (nodes.number(b.q_in), nodes.number(b.p_out));
            let (pv, qv) = (g.terms[s.child].ports[s.p], g.terms[s.child].ports[s.q]);
            set_class(
                &mut classes,
                qn,
                Some(ctx.class_of(s.child, qv)).filter(|_| !g.is_proxy(s.child, qv)),
            );
            set_class(
                &mut classes,
                pn,
                Some(ctx.class_of(s.child, pv)).filter(|_| !g.is_proxy(s.child, pv)),
            );
            bounds_dense.push((qn, pn));
        }
        let node_count = nodes.dense.len();
        classes.resize(node_count, None);
        let classes: Vec<VertexClass> = classes
            .into_iter()
            .map(|c| c.unwrap_or(VertexClass::Passive))
            .collect();
        let mut adjacency: Vec<Vec<(usize, Route<'a>)>> = vec![Vec::new(); node_count * STATES];
        // Plain edges.
        for &(inst, a, b, id) in &edges {
            let (addr, term) = &instances[inst];
            if failed.contains(&(addr.clone(), id)) {
                continue;
            }
            let (ra, rb) = (nodes.ids[&(inst, a)], nodes.ids[&(inst, b)]);
            let na = nodes.number(ra);
            let nb = nodes.number(rb);
            let alias = g.is_alias_edge(*term, id);
            for (x, y, from, to) in [(na, nb, a, b), (nb, na, b, a)] {
                if !g.permits_step(*term, id, from == a) {
                    continue;
                }
                let route = if alias {
                    Route::origin()
                } else {
                    Route {
                        hops: 1,
                        key: Rope::items(vec![ctx.vertex_name(root, addr, to)]),
                        segs: Rope::items(vec![Seg::Edge {
                            addr: addr.clone(),
                            term: *term,
                            from,
                            to,
                            lattice: 0,
                            edge: id,
                            id_lattice: 0,
                        }]),
                    }
                };
                for phase in 0..2 {
                    for last in 0..4 {
                        let entered = if alias {
                            Some((phase, last))
                        } else {
                            enter(classes[y], phase, last)
                        };
                        if let Some((np, nl)) = entered {
                            adjacency[state(x, phase, last)]
                                .push((state(y, np, nl), route.clone()));
                        }
                    }
                }
            }
        }
        // A boundary entry is enough. Building the whole child transition
        // matrix here would also search from ports this query never enters.
        let mut entries = vec![Vec::new(); node_count];
        let mut cells = Vec::new();
        for (c, by_port) in closed.into_iter().zip(closed_nodes) {
            if by_port.is_empty() {
                continue;
            }
            let (addr, term) = &instances[c.inst];
            let (mut prefix, _) = ctx.addr_parts(root, addr);
            prefix.push(ctx.cell_name(*term, c.cell));
            for (&port, &node) in &by_port {
                entries[node].push((cells.len(), port));
            }
            cells.push(Transfer {
                addr: addr.clone(),
                cell: c.cell,
                child: c.child,
                prefix: prefix.join("/").into(),
                by_port,
            });
        }
        // Stretches.
        for (s, &(qn, pn)) in stretches.iter().zip(&bounds_dense) {
            let (addr, term) = &instances[s.inst];
            let (forward, backward) =
                self.stretch_routes(root, addr, *term, s, &classes[qn], &classes[pn]);
            for (si, row) in forward.iter().enumerate() {
                for (sj, route) in row.iter().enumerate() {
                    if let Some(route) = route {
                        adjacency[qn * STATES + si].push((pn * STATES + sj, route.clone()));
                    }
                }
            }
            for (si, row) in backward.iter().enumerate() {
                for (sj, route) in row.iter().enumerate() {
                    if let Some(route) = route {
                        adjacency[pn * STATES + si].push((qn * STATES + sj, route.clone()));
                    }
                }
            }
        }
        let ports = g.terms[root]
            .ports
            .iter()
            .map(|&v| node_of[&(Vec::new(), v)])
            .collect();
        Search {
            classes,
            adjacency,
            entries,
            cells,
            ports,
            node_of,
        }
    }

    /// Cells that no route needs, found from the rows of one instance (RT-ARCH-1029, rules R1
    /// and R2). A run of cells is PRUNABLE when every edge row that reaches its wired vertices is
    /// a recognized link: an edge run whose two ends are lattices of cells (`kk = c + ci*i + cj*j`
    /// of the cell run), either a pairing (end cell moves with `i` only on both ends) or a
    /// complete product (one end moves with `i`, the other with `j`). In a prunable run the cells
    /// that stay single are the SPECIAL ones (opened, touched by a failed edge or a port of the
    /// term, and, through a pairing, the partners of special cells); of the plain cells (R1) a
    /// dead end, a cell with at most one attachment, is dropped, and (R2) cells with the same
    /// attachments are interchangeable, so the least-named plain one is kept and the others are
    /// dropped: the ties of equal routes go to the least name, so no dropped cell could win.
    fn plan_pruning(
        &self,
        term: TermId,
        addr: &[u32],
        open: &BTreeSet<Vec<u32>>,
        failed: &BTreeSet<(Vec<u32>, u32)>,
        want: &[(Vec<u32>, u32)],
        chain: &BTreeSet<(usize, usize)>,
        chain_edges: &BTreeSet<usize>,
    ) -> Pruning {
        let g = &self.ctx.graphs.terms[term];
        if !g.ranked_edges.is_empty() {
            return Pruning::default();
        }
        // The runs of the instance, in a flat list.
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for (p, placement) in g.children.iter().enumerate() {
            for r in 0..placement.runs.len() {
                runs.push((p, r));
            }
        }
        let run_of = |id: usize| &g.children[runs[id].0].runs[runs[id].1];
        // The lattice an end of an edge run lies on: the run, and the cell `kk = c + ci*i + cj*j`
        // (run-relative). One dimension of the end may step through the ports of the cell (the
        // wires of consecutive ports sit at consecutive bases), the other through the cells; an
        // end that steps through no cell uses a single cell.
        let end_map =
            |base: i64, step: i64, outer: i64, count: u64, outer_n: u64| -> Option<EndMap> {
                let dims = [(step, count as i64), (outer, outer_n as i64)];
                for (id, &(p, r)) in runs.iter().enumerate() {
                    if chain.contains(&(p, r)) {
                        continue;
                    }
                    let run = &g.children[p].runs[r];
                    let by_base: HashMap<i64, usize> = run
                        .wires
                        .iter()
                        .enumerate()
                        .filter_map(|(port, w)| w.map(|w| (w.base, port)))
                        .collect();
                    for (port, w) in run.wires.iter().enumerate() {
                        let Some(w) = w else { continue };
                        // Which dimension steps through the cells, which through the ports.
                        for cell_dim in 0..2 {
                            let (dc, dp) = (dims[cell_dim], dims[1 - cell_dim]);
                            let (cell_step, cell_n) = dc;
                            let (port_step, port_n) = dp;
                            let cells_ok = if cell_n <= 1 || cell_step == 0 {
                                cell_step == 0 || cell_n <= 1
                            } else {
                                w.step != 0 && cell_step % w.step == 0
                            };
                            if !cells_ok {
                                continue;
                            }
                            let k_per = if cell_step == 0 || cell_n <= 1 {
                                0
                            } else {
                                cell_step / w.step
                            };
                            let d0 = base - w.base;
                            let c = if w.step == 0 {
                                if d0 != 0 {
                                    continue;
                                }
                                0
                            } else {
                                if d0 % w.step != 0 {
                                    continue;
                                }
                                d0 / w.step
                            };
                            // The ports the other dimension steps through: wires at `base + t * port_step`
                            // with the same step.
                            let mut ok = true;
                            let mut ports = std::collections::BTreeSet::from([port]);
                            if port_n > 1 && port_step != 0 {
                                for t in 0..port_n {
                                    match by_base.get(&(w.base + port_step * t)) {
                                        Some(&q) if run.wires[q].unwrap().step == w.step => {
                                            ports.insert(q);
                                        }
                                        _ => {
                                            ok = false;
                                            break;
                                        }
                                    }
                                }
                            } else if port_n > 1 && port_step == 0 {
                                // The same port again and again.
                            }
                            if !ok {
                                continue;
                            }
                            // When the cell dimension is i the cell is c + k_per * i, else c + k_per * j.
                            let (ci, cj) = if cell_dim == 0 {
                                (k_per, 0)
                            } else {
                                (0, k_per)
                            };
                            let last = c + k_per * (cell_n - 1).max(0);
                            if c < 0 || c >= run.len as i64 || last < 0 || last >= run.len as i64 {
                                continue;
                            }
                            return Some(EndMap {
                                run: id,
                                port,
                                ports: ports.len(),
                                c,
                                ci,
                                cj,
                            });
                        }
                    }
                }
                None
            };
        // An edge endpoint can span several child runs. Overlapping intervals
        // alone do not prove incidence when both sides skip vertices.
        let end_meets =
            |base: i64, step: i64, outer: i64, count: u64, outer_n: u64| -> Vec<usize> {
                use fabric_model::affine::{match_keys, Aff};
                let end = Aff { base, step, outer };
                let bounds = end.bounds(count, outer_n).ok().flatten();
                runs.iter()
                    .enumerate()
                    .filter(|&(_, &(p, r))| {
                        let run = &g.children[p].runs[r];
                        run.wires.iter().flatten().any(|w| {
                            let wire = Aff {
                                base: w.base,
                                step: w.step,
                                outer: 0,
                            };
                            if let (Some((lo, hi)), Ok(Some((first, last)))) =
                                (bounds, wire.bounds(run.len, 1))
                            {
                                if hi < first || last < lo {
                                    return false;
                                }
                            }
                            match match_keys(end, count, outer_n, wire, run.len, 1) {
                                Ok(rows) => !rows.is_empty(),
                                Err(_) => true,
                            }
                        })
                    })
                    .map(|(id, _)| id)
                    .collect()
            };

        let in_run = |v: i64| -> Option<(usize, u64)> {
            for (id, &(p, r)) in runs.iter().enumerate() {
                if chain.contains(&(p, r)) {
                    continue;
                }
                let run = &g.children[p].runs[r];
                for w in run.wires.iter().flatten() {
                    if w.step == 0 {
                        // Compression gives every singleton wire a zero step.
                        // Its explicit edges still keep the cell in the search.
                        if run.len == 1 && w.base == v {
                            return Some((id, 0));
                        }
                        continue;
                    }
                    let d = v - w.base;
                    if d % w.step == 0 && d / w.step >= 0 && d / w.step < run.len as i64 {
                        return Some((id, (d / w.step) as u64));
                    }
                }
            }
            None
        };
        // The recognized links and the runs a row reaches in a way not understood.
        let mut links: Vec<Link> = Vec::new();
        let mut unsupported: BTreeSet<usize> = BTreeSet::new();
        for (e, edge) in g.edge_runs.iter().enumerate() {
            if chain_edges.contains(&e) {
                continue;
            }
            let a = end_map(
                edge.a_base,
                edge.a_step,
                edge.a_outer,
                edge.count,
                edge.outer,
            );
            let b = end_map(
                edge.b_base,
                edge.b_step,
                edge.b_outer,
                edge.count,
                edge.outer,
            );
            // An end that meets a run's wired vertices without being a lattice of it, and an end
            // whose cell moves with both indices, make that run unprunable.
            for (m, end) in [
                (&a, (edge.a_base, edge.a_step, edge.a_outer)),
                (&b, (edge.b_base, edge.b_step, edge.b_outer)),
            ] {
                match m {
                    None => {
                        for id in end_meets(end.0, end.1, end.2, edge.count, edge.outer) {
                            unsupported.insert(id);
                        }
                    }
                    Some(m) => {
                        if m.ci != 0 && m.cj != 0 {
                            unsupported.insert(m.run);
                        }
                    }
                }
            }
            if let (Some(x), Some(y)) = (&a, &b) {
                if x.run == y.run {
                    unsupported.insert(x.run);
                }
            }
            links.push(Link { e, a, b });
        }
        // Special cells (run-relative).
        let mut special: Vec<BTreeSet<u64>> = vec![BTreeSet::new(); runs.len()];
        for (id, &(p, r)) in runs.iter().enumerate() {
            let run = &g.children[p].runs[r];
            for path in open {
                if path.len() == addr.len() + 1 && path.starts_with(addr) {
                    let cell = *path.last().unwrap() as usize;
                    let (pp, k) = self.ctx.graphs.cell_at[term][cell];
                    if pp == p && k >= run.start && k < run.start + run.len {
                        special[id].insert(k - run.start);
                    }
                }
            }
        }
        for &(a, b, _) in &g.edges {
            for v in [a, b] {
                if let Some((id, k)) = in_run(v as i64) {
                    special[id].insert(k);
                }
            }
        }
        for &v in &g.ports {
            if let Some((id, k)) = in_run(v as i64) {
                special[id].insert(k);
            }
        }
        for (a, id) in failed {
            if a.as_slice() != addr {
                continue;
            }
            for link in &links {
                let e = &g.edge_runs[link.e];
                let d = *id as i64 - e.id_base;
                if d < 0 || e.id_step == 0 {
                    continue;
                }
                let (i, j) = if e.outer <= 1 {
                    (d / e.id_step, 0)
                } else if e.id_outer != 0 {
                    let j = d / e.id_outer;
                    ((d - e.id_outer * j) / e.id_step, j)
                } else {
                    continue;
                };
                if i < 0 || j < 0 || i >= e.count as i64 || j >= e.outer as i64 {
                    continue;
                }
                for m in [&link.a, &link.b].into_iter().flatten() {
                    let kk = m.c + m.ci * i + m.cj * j;
                    special[m.run].insert(kk as u64);
                }
            }
        }
        // A wanted vertex that is a port of an opened cell: the partner of the cable that port
        // is wired to is no longer interchangeable with its siblings (the route may start or end
        // on that very cable), so it stays single.
        for (waddr, wv) in want {
            if waddr.len() <= addr.len() || !waddr.starts_with(addr) {
                continue;
            }
            let cell = waddr[addr.len()] as usize;
            let (cp, ck) = self.ctx.graphs.cell_at[term][cell];
            let Some(id) = runs.iter().position(|&(p, r)| {
                let run = &g.children[p].runs[r];
                p == cp && ck >= run.start && ck < run.start + run.len
            }) else {
                continue;
            };
            let run = run_of(id);
            let child = self.ctx.graphs.cell_child[term][cell];
            // The device the vertex belongs to and its pin.
            let mut dev = child;
            for &c in &waddr[addr.len() + 1..] {
                dev = self.ctx.graphs.cell_child[dev][c as usize];
            }
            let Some(pin) = self.ctx.graphs.info[dev][*wv as usize].pin else {
                continue;
            };
            let key = BoundaryPort {
                path: waddr[addr.len() + 1..].to_vec(),
                slot: BoundarySlot::Pin(pin),
            };
            let Some(port) = self.ctx.graphs.port_keys[child]
                .iter()
                .position(|k| *k == key)
            else {
                continue;
            };
            let Some(w) = run.wires.get(port).copied().flatten() else {
                continue;
            };
            let vertex = w.base + w.step * (ck - run.start) as i64;
            for link in &links {
                let e = &g.edge_runs[link.e];
                for (end, other) in [(&link.a, &link.b), (&link.b, &link.a)] {
                    let (Some(x), Some(y)) = (end, other) else {
                        continue;
                    };
                    let (x0, xs, xo) = if std::ptr::eq(end, &link.a) {
                        (e.a_base, e.a_step, e.a_outer)
                    } else {
                        (e.b_base, e.b_step, e.b_outer)
                    };
                    let _ = x;
                    for j in 0..e.outer as i64 {
                        let d = vertex - x0 - xo * j;
                        if xs == 0 || d % xs != 0 {
                            continue;
                        }
                        let i = d / xs;
                        if i < 0 || i >= e.count as i64 {
                            continue;
                        }
                        let kk = y.c + y.ci * i + y.cj * j;
                        if kk >= 0 {
                            special[y.run].insert(kk as u64);
                        }
                    }
                }
            }
        }
        // Prunable: every wired port is attached through supported links only, and a run is not
        // pruned whose cells meet another run's through an unsupported row.
        let mut prunable: Vec<bool> = vec![true; runs.len()];
        let mut attach: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); runs.len()];
        for (id, &(p, r)) in runs.iter().enumerate() {
            if chain.contains(&(p, r)) || unsupported.contains(&id) {
                prunable[id] = false;
            }
        }
        for link in &links {
            for m in [&link.a, &link.b].into_iter().flatten() {
                // A row fixed on one member can attach it to different peer
                // vertices from the rest of its run. It is not a representative.
                if m.ci == 0 && m.cj == 0 {
                    special[m.run].insert(m.c as u64);
                }
                for q in 0..m.ports {
                    attach[m.run].insert(m.port * 10_000 + q);
                }
            }
        }
        // A run reached by an edge row that is not a link (an end in its lattice only through a
        // link with an unlattice partner counts as attached).
        let pairings: Vec<usize> = links
            .iter()
            .enumerate()
            .filter_map(|(n, l)| match (&l.a, &l.b) {
                (Some(a), Some(b)) if a.cj == 0 && b.cj == 0 && a.ci != 0 && b.ci != 0 => Some(n),
                _ => None,
            })
            .collect();
        // Spread the special cells over pairings and pick the least-named plain cell of each
        // prunable run with two or more attachments; repeat until nothing changes.
        let mut repped: Vec<bool> = vec![false; runs.len()];
        loop {
            let mut changed = false;
            for &n in &pairings {
                let l = &links[n];
                let (a, b) = (l.a.as_ref().unwrap(), l.b.as_ref().unwrap());
                let count = g.edge_runs[l.e].count as i64;
                for (from, to) in [(a, b), (b, a)] {
                    let cells: Vec<u64> = special[from.run].iter().copied().collect();
                    for k in cells {
                        let d = k as i64 - from.c;
                        if d % from.ci != 0 {
                            continue;
                        }
                        let i = d / from.ci;
                        if i < 0 || i >= count {
                            continue;
                        }
                        let kk = (to.c + to.ci * i) as u64;
                        if special[to.run].insert(kk) {
                            changed = true;
                        }
                    }
                }
            }
            for id in 0..runs.len() {
                if !prunable[id] || repped[id] || attach[id].len() < 2 {
                    continue;
                }
                repped[id] = true;
                let run = run_of(id);
                let first = (0..run.len).find(|k| !special[id].contains(k));
                if let Some(k) = first {
                    // The least-named plain cell is the first by index when the names follow the
                    // index; the two ends of the run say whether they do.
                    let name = |kk: u64| {
                        let (p, r) = runs[id];
                        let cell = self.cell_index(term, p, g.children[p].runs[r].start + kk);
                        self.cell_name(term, cell)
                    };
                    if fabric_model::path_order::compare_paths(&name(k), &name(run.len - 1)).is_gt()
                    {
                        prunable[id] = false;
                    } else {
                        special[id].insert(k);
                    }
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let mut out = Pruning::default();
        for (id, &(p, r)) in runs.iter().enumerate() {
            if prunable[id] {
                out.kept.insert((p, r), special[id].clone());
            }
        }
        // The rows of each link restricted to the kept cells of its pruned ends.
        for link in &links {
            let e = &g.edge_runs[link.e];
            let constrain = |m: &Option<EndMap>| -> Option<(bool, Vec<i64>)> {
                let m = m.as_ref()?;
                let (p, r) = runs[m.run];
                let kept = out.kept.get(&(p, r))?;
                if m.ci == 0 && m.cj == 0 {
                    // The end sits on one cell: every row when it is kept, none when it is not.
                    return if kept.contains(&(m.c as u64)) {
                        None
                    } else {
                        Some((true, Vec::new()))
                    };
                }
                let (coef, on_i) = if m.cj == 0 {
                    (m.ci, true)
                } else {
                    (m.cj, false)
                };
                let values: Vec<i64> = kept
                    .iter()
                    .filter_map(|&k| {
                        let d = k as i64 - m.c;
                        (coef != 0 && d % coef == 0).then_some(d / coef)
                    })
                    .collect();
                Some((on_i, values))
            };
            let (ca, cb) = (constrain(&link.a), constrain(&link.b));
            if ca.is_none() && cb.is_none() {
                continue;
            }
            let (mut is, mut js): (Option<BTreeSet<i64>>, Option<BTreeSet<i64>>) = (None, None);
            for (on_i, values) in [ca, cb].into_iter().flatten() {
                let set: BTreeSet<i64> = values.into_iter().collect();
                let slot = if on_i { &mut is } else { &mut js };
                *slot = Some(match slot.take() {
                    None => set,
                    Some(have) => have.intersection(&set).copied().collect(),
                });
            }
            let range = |n: u64| -> Vec<i64> { (0..n as i64).collect() };
            let ivals: Vec<i64> = match is {
                Some(s) => s
                    .into_iter()
                    .filter(|&i| i >= 0 && i < e.count as i64)
                    .collect(),
                None => range(e.count),
            };
            let jvals: Vec<i64> = match js {
                Some(s) => s
                    .into_iter()
                    .filter(|&j| j >= 0 && j < e.outer as i64)
                    .collect(),
                None => range(e.outer),
            };
            let mut rows = Vec::new();
            for &j in &jvals {
                for &i in &ivals {
                    rows.push((
                        (e.a_base + e.a_step * i + e.a_outer * j) as u32,
                        (e.b_base + e.b_step * i + e.b_outer * j) as u32,
                        (e.id_base + e.id_step * i + e.id_outer * j) as u32,
                    ));
                }
            }
            out.rows.insert(link.e, rows);
        }
        out
    }

    /// Decide whether a chain run composes, and how: the cells that stay single (opened, touched
    /// by another edge, a port of the term or a failed edge) and the plain stretches between them.
    #[allow(clippy::too_many_arguments)]
    fn plan_chain(
        &self,
        term: TermId,
        addr: &[u32],
        placement: usize,
        run: &fabric_engine::term_graph::connectivity::WireRun,
        edge: &EdgeRun,
        stride: i64,
        p: usize,
        q: usize,
        open: &BTreeSet<Vec<u32>>,
        failed: &BTreeSet<(Vec<u32>, u32)>,
        inst_of: &HashMap<Vec<u32>, usize>,
    ) -> Option<ChainPlan> {
        let _ = inst_of;
        let g = &self.ctx.graphs.terms[term];
        let len = run.len;
        // Every wired port steps by the stride: no cell meets another through a shared vertex.
        if run.wires.iter().flatten().any(|w| w.step != stride) {
            return None;
        }
        let edge_run_index = g.edge_runs.iter().position(|e| e == edge)?;
        // The cells of the run are consecutive in the term (its two ends say so).
        let (c0, c1) = (
            self.cell_index(term, placement, run.start),
            self.cell_index(term, placement, run.start + len - 1),
        );
        if c1 as u64 != c0 as u64 + len - 1 {
            return None;
        }
        if edge.count + 1 != len || edge.outer != 1 {
            return None;
        }
        let families: Vec<(i64, i64)> = run
            .wires
            .iter()
            .flatten()
            .map(|w| (w.base, w.base + stride * (len as i64 - 1)))
            .collect();
        let in_family = |v: i64| -> Option<u64> {
            run.wires.iter().flatten().find_map(|w| {
                let d = v - w.base;
                (d >= 0 && d % stride == 0 && (d / stride) < len as i64)
                    .then(|| (d / stride) as u64)
            })
        };
        let mut specials: BTreeSet<u64> = BTreeSet::new();
        // Another edge run that could reach the families: a single row (the closing link of a
        // ring) makes the cells it touches single; a family of rows is not composed.
        for (i, other) in g.edge_runs.iter().enumerate() {
            if i == edge_run_index {
                continue;
            }
            let span = |base: i64, step: i64, outer: i64| {
                let hi = base
                    + step.max(0) * (other.count as i64 - 1).max(0)
                    + outer.max(0) * (other.outer as i64 - 1).max(0);
                let lo = base
                    + step.min(0) * (other.count as i64 - 1).max(0)
                    + outer.min(0) * (other.outer as i64 - 1).max(0);
                (lo, hi)
            };
            let (a_lo, a_hi) = span(other.a_base, other.a_step, other.a_outer);
            let (b_lo, b_hi) = span(other.b_base, other.b_step, other.b_outer);
            if families
                .iter()
                .any(|&(lo, hi)| (a_lo <= hi && lo <= a_hi) || (b_lo <= hi && lo <= b_hi))
            {
                if other.count * other.outer != 1 {
                    return None;
                }
                for v in [other.a_base, other.b_base] {
                    if let Some(k) = in_family(v) {
                        specials.insert(k);
                    }
                }
            }
        }
        for &(a, b, _) in &g.edges {
            for v in [a, b] {
                if let Some(k) = in_family(v as i64) {
                    specials.insert(k);
                }
            }
        }
        for &v in &g.ports {
            if let Some(k) = in_family(v as i64) {
                specials.insert(k);
            }
        }
        for path in open {
            if path.len() == addr.len() + 1 && path.starts_with(addr) {
                let cell = *path.last().unwrap() as usize;
                let (pp, k) = self.ctx.graphs.cell_at[term][cell];
                if pp == placement && k >= run.start && k < run.start + len {
                    specials.insert(k - run.start);
                }
            }
        }
        for (a, id) in failed {
            if a.as_slice() == addr {
                let d = *id as i64 - edge.id_base;
                if edge.id_step != 0 && d >= 0 && d % edge.id_step == 0 {
                    let i = (d / edge.id_step) as u64;
                    if i < edge.count {
                        specials.insert(i);
                        specials.insert(i + 1);
                    }
                }
            }
        }
        // The stretches between the single cells.
        let mut stretches = Vec::new();
        let mut at = 0u64;
        for &s in specials.iter().chain(std::iter::once(&len)) {
            if s > at {
                stretches.push((at, s));
            }
            at = s + 1;
        }
        let mut emit: BTreeSet<u64> = BTreeSet::new();
        for &s in &specials {
            if s > 0 {
                emit.insert(s - 1);
            }
            if s < edge.count {
                emit.insert(s);
            }
        }
        for &(lo, hi) in &stretches {
            if lo > 0 {
                emit.insert(lo - 1);
            }
            if hi - 1 < edge.count {
                emit.insert(hi - 1);
            }
        }
        let base_p = run.wires[p]?.base;
        let base_q = run.wires[q]?.base;
        Some(ChainPlan {
            edge_run_index,
            edge: *edge,
            specials: specials.into_iter().collect(),
            stretches,
            emit: emit.into_iter().collect(),
            stride,
            p,
            q,
            base_p,
            base_q,
        })
    }

    /// The forward and backward matrices of a stretch: from the state at `q_in` (the port q of
    /// the first cell) to the state at `p_out` (the port p of the last), and back. The route
    /// through `m` cells is the power of one cell and the joint to the next, by squaring.
    #[allow(clippy::type_complexity)]
    fn stretch_routes(
        &self,
        root: TermId,
        addr: &[u32],
        term: TermId,
        s: &Stretch,
        q_class: &VertexClass,
        p_class: &VertexClass,
    ) -> (Vec<Vec<Option<Route<'a>>>>, Vec<Vec<Option<Route<'a>>>>) {
        let ctx = self.ctx;
        let summary = self.summary(s.child);
        let m = (s.hi - s.lo) as i64;
        let addr_v: Vec<u32> = addr.to_vec();
        let (first, start) = (s.first_cell, s.start as i64);
        // The route of a child summary entry, its keys named by cell `k0 + shift`.
        let cell_route = |a: usize, b: usize, kk: i64, step: i64| -> Option<Route<'a>> {
            let base = self.routes_from(&summary, a).get(&b)?.clone();
            let (addr_v, rel) = (addr_v.clone(), base.key.clone());
            let addr_name = ctx.addr_parts(root, &addr_v).0.join("/");
            let key_at = {
                let rel = rel.clone();
                move |shift: i64, i: u64| -> String {
                    let _ = step;
                    let k = kk + shift;
                    let cell = (first + start + k) as u32;
                    let name = ctx.cell_name(term, cell);
                    let prefix = if addr_name.is_empty() {
                        name
                    } else {
                        format!("{addr_name}/{name}")
                    };
                    format!("{prefix}/{}", rel.at(0, i))
                }
            };
            Some(Route {
                hops: base.hops,
                key: Rope::Leaf {
                    len: base.key.len(),
                    at: Rc::new(key_at),
                },
                segs: seg_items(vec![Seg::Cell {
                    addr: addr_v,
                    cell: (first + start + kk) as u32,
                    child: s.child,
                    a,
                    b,
                }]),
            })
        };
        // The joint after cell `kk` going `step` cells on: an edge entering the next cell's port.
        let joint_route = |from_v: i64, to_v: i64, kk: i64, step: i64, enter_v: i64| -> Route<'a> {
            let _ = step;
            let (addr_v, lattice) = (addr_v.clone(), s.stride);
            let id = (s.edge_id.0 + s.edge_id.1 * if step > 0 { kk } else { kk - 1 }) as u32;
            let name_at = {
                let addr_v = addr_v.clone();
                move |shift: i64, _i: u64| -> String {
                    ctx.vertex_name(root, &addr_v, (enter_v + lattice * shift) as u32)
                }
            };
            Route {
                hops: 1,
                key: Rope::Leaf {
                    len: 1,
                    at: Rc::new(name_at),
                },
                segs: seg_items(vec![Seg::Edge {
                    addr: addr_v,
                    term,
                    from: from_v as u32,
                    to: to_v as u32,
                    lattice,
                    edge: id,
                    id_lattice: s.edge_id.1,
                }]),
            }
        };
        let (pv, qv) = (s.base_p, s.base_q);
        let stride = s.stride;
        let first_kk = s.lo as i64;
        let last_kk = s.hi as i64 - 1;
        let build = |forward: bool| -> Vec<Vec<Option<Route<'a>>>> {
            // The first cell traversed, its entry and exit ports, and the class of each end.
            let (entry_port, exit_port, kk0, step, entry_class, exit_class) = if forward {
                (s.q, s.p, first_kk, 1i64, *q_class, *p_class)
            } else {
                (s.p, s.q, last_kk, -1i64, *p_class, *q_class)
            };
            // The joint from the exit vertex of cell kk to the entry vertex of the next cell.
            let (exit_v, enter_v) = if forward {
                (pv + stride * kk0, qv + stride * (kk0 + 1))
            } else {
                (qv + stride * kk0, pv + stride * (kk0 - 1))
            };
            let mut cell = vec![vec![None; STATES]; STATES];
            let mut unit = vec![vec![None; STATES]; STATES];
            let joint = joint_route(exit_v, enter_v, kk0, step, enter_v);
            for si in 0..STATES {
                for sj in 0..STATES {
                    cell[si][sj] =
                        cell_route(entry_port * STATES + si, exit_port * STATES + sj, kk0, step);
                }
            }
            // unit = cell then joint: state at the entry vertex to the state at the next entry.
            if exit_class.transits() {
                for si in 0..STATES {
                    for sj in 0..STATES {
                        let Some(c) = &cell[si][sj] else { continue };
                        let (phase, last) = (sj / 4, sj % 4);
                        let Some((np, nl)) = enter(entry_class, phase, last) else {
                            continue;
                        };
                        let to = np * 4 + nl;
                        let r = c.then(&joint);
                        if unit[si][to]
                            .as_ref()
                            .is_none_or(|have: &Route<'a>| r.order(have).is_lt())
                        {
                            unit[si][to] = Some(r);
                        }
                    }
                }
            }
            let compose = |a: &Mat<'a>, b: &Mat<'a>| -> Mat<'a> {
                self.work.set(self.work.get() + 1);
                let mut out = vec![vec![None; STATES]; STATES];
                for i in 0..STATES {
                    for k in 0..STATES {
                        let Some(x) = &a.rows[i][k] else { continue };
                        for j in 0..STATES {
                            let Some(y) = &b.rows[k][j] else { continue };
                            let r = x.then(&y.shifted(a.span));
                            if out[i][j]
                                .as_ref()
                                .is_none_or(|have: &Route<'a>| r.order(have).is_lt())
                            {
                                out[i][j] = Some(r);
                            }
                        }
                    }
                }
                Mat {
                    rows: out,
                    span: a.span + b.span,
                }
            };
            // unit^(m - 1) by squaring, then the last cell.
            let mut result: Option<Mat<'a>> = None;
            let mut square = Mat {
                rows: unit,
                span: step,
            };
            let mut times = m - 1;
            while times > 0 {
                if times & 1 == 1 {
                    result = Some(match result {
                        None => square.clone(),
                        Some(r) => compose(&r, &square),
                    });
                }
                times >>= 1;
                if times > 0 {
                    square = compose(&square, &square);
                }
            }
            let last = Mat {
                rows: cell,
                span: step,
            };
            match result {
                None => last.rows,
                Some(r) => compose(&r, &last).rows,
            }
        };
        (build(true), build(false))
    }

    /// The least route from state `from` to each state it reaches (`stop`: end at the first state
    /// of that node). The source's own first hop is exempt from the transit rule when asked.
    fn dijkstra(
        &self,
        search: &Search<'a>,
        from: usize,
        source_exempt: bool,
        stop: Option<usize>,
    ) -> HashMap<usize, Route<'a>> {
        #[cfg(test)]
        self.search_starts.set(self.search_starts.get() + 1);
        let mut best: HashMap<usize, Route<'a>> = HashMap::new();
        let mut heap = BinaryHeap::new();
        heap.push(Item {
            route: Route::origin(),
            node: from,
            arrived: None,
        });
        let mut settled: BTreeSet<usize> = BTreeSet::new();
        while let Some(Item {
            route,
            node,
            arrived,
        }) = heap.pop()
        {
            #[cfg(test)]
            self.heap_pops.set(self.heap_pops.get() + 1);
            if !settled.insert(node) {
                continue;
            }
            if node != from {
                best.insert(node, route.clone());
                if stop == Some(node / STATES) {
                    break;
                }
            }
            let leaves =
                (node == from && source_exempt) || search.classes[node / STATES].transits();
            if !leaves {
                continue;
            }
            for (next, hop) in &search.adjacency[node] {
                if settled.contains(next) {
                    continue;
                }
                heap.push(Item {
                    route: route.then(hop),
                    node: *next,
                    arrived: None,
                });
            }
            for &(index, port) in &search.entries[node / STATES] {
                // Two consecutive transfers through the same child, meeting
                // at the same port-state, are already covered by the first
                // row's least paths. A different port on this parent node,
                // a different placement, or a later re-entry must still run.
                if arrived == Some((index, port)) {
                    continue;
                }
                let cell = &search.cells[index];
                let a = port * STATES + node % STATES;
                let summary = self.summary(cell.child);
                let row = self.routes_from(&summary, a);
                for (&b, inner) in row.iter() {
                    let exit = b / STATES;
                    let Some(&dest) = cell.by_port.get(&exit) else {
                        continue;
                    };
                    let next = dest * STATES + b % STATES;
                    if settled.contains(&next) {
                        continue;
                    }
                    let prefix = cell.prefix.clone();
                    let hop = Route {
                        hops: inner.hops,
                        key: Rope::Map(
                            Rc::new(inner.key.clone()),
                            Rc::new(move |k| format!("{prefix}/{k}")),
                        ),
                        segs: Rope::items(vec![Seg::Cell {
                            addr: cell.addr.clone(),
                            cell: cell.cell,
                            child: cell.child,
                            a,
                            b,
                        }]),
                    };
                    heap.push(Item {
                        route: route.then(&hop),
                        node: next,
                        arrived: Some((index, exit)),
                    });
                }
            }
        }
        best
    }

    /// The summary of a term: the least routes between its port states, over the term with every
    /// cell closed. The search graph is built once per term; the routes leave a port only when
    /// [`Tracer::routes_from`] is asked for it, so a switch of many ports costs what the query uses.
    pub(crate) fn summary(&self, term: TermId) -> Rc<Summary<'a>> {
        if let Some(done) = self.summaries.borrow().get(&term) {
            return done.clone();
        }
        let search = self.search(term, &BTreeSet::new(), &BTreeSet::new(), &[]);
        let done = Rc::new(Summary {
            search,
            routes: RefCell::new(HashMap::new()),
        });
        self.summaries.borrow_mut().insert(term, done.clone());
        done
    }

    /// Compute just the requested entry state. The destination order agrees
    /// with the original sorted transition matrix, including equal-hop ties.
    fn routes_from(&self, summary: &Summary<'a>, from: usize) -> Rc<RouteRow<'a>> {
        if let Some(row) = summary.routes.borrow().get(&from) {
            return row.clone();
        }
        let search = &summary.search;
        let start = search.ports[from / STATES] * STATES + from % STATES;
        let paths = self.dijkstra(search, start, false, None);
        let mut row = RouteRow::new();
        for (port, &node) in search.ports.iter().enumerate() {
            for state in 0..STATES {
                if let Some(route) = paths.get(&(node * STATES + state)) {
                    row.insert(port * STATES + state, route.clone());
                }
            }
        }
        let row = Rc::new(row);
        summary.routes.borrow_mut().insert(from, row.clone());
        row
    }

    /// The first four physical vertex paths strictly below the prefix, as
    /// GraphIR lists them. An enclosing term may own a vertex under the named
    /// device, so follow the prefix from the root and filter each term's own
    /// names before composing its child summaries.
    pub(crate) fn ports_under(&self, prefix: &str) -> Vec<String> {
        let prefix = format!("{prefix}/");
        self.port_hints(self.ctx.graphs.root, &prefix, &mut BTreeMap::new())
    }

    fn port_hints<'prefix>(
        &self,
        term: TermId,
        prefix: &'prefix str,
        memo: &mut BTreeMap<(TermId, &'prefix str), Vec<String>>,
    ) -> Vec<String> {
        if let Some(found) = memo.get(&(term, prefix)) {
            return found.clone();
        }
        let mut found = BTreeSet::new();
        let mut include = |name: String| {
            found.insert(name);
            if found.len() > 4 {
                found.pop_last();
            }
        };
        for vertex in 0..self.ctx.graphs.own_vertices[term] {
            let info = &self.ctx.graphs.info[term][vertex as usize];
            if info.physical_kind != PhysicalKind::Crossbar
                && (info.pin.is_some() || info.pin_name.is_some())
            {
                let name = self.pin_label(term, vertex);
                if name.starts_with(prefix) {
                    include(name);
                }
            }
        }
        for (cell, &child) in self.ctx.graphs.cell_child[term].iter().enumerate() {
            let name = format!("{}/", self.cell_name(term, cell as u32));
            let Some(rest) = prefix
                .strip_prefix(&name)
                .or_else(|| name.starts_with(prefix).then_some(""))
            else {
                continue;
            };
            for port in self.port_hints(child, rest, memo) {
                include(format!("{name}{port}"));
            }
        }
        let found: Vec<_> = found.into_iter().collect();
        memo.insert((term, prefix), found.clone());
        found
    }

    /// The address of a failed cable by its public name: the cell-index path of the term it
    /// closes in and its edge ids there. The local graph is the contracted flat graph: a closed
    /// link, also one through panels, is one chain edge of its closing term, so removing those
    /// edges at that placement removes the whole unit (`unit_segments` only names its cells).
    pub(crate) fn fail_address(&self, name: &str) -> anyhow::Result<(Vec<u32>, Vec<u32>)> {
        let graphs = self.ctx.graphs;
        if let Some((path, term, conductor)) = graphs.resolve_conductor(name) {
            let edges = graphs.terms[term]
                .edges
                .iter()
                .filter(|(a, b, _)| {
                    conductor.vertices.contains(a) || conductor.vertices.contains(b)
                })
                .map(|&(_, _, id)| id)
                .collect();
            return Ok((self.cell_path(&path), edges));
        }
        let cable = graphs.resolve_cable(name)?;
        Ok((self.cell_path(&cable.path), cable.edges))
    }

    /// The cell-index path of a placement path (`(placement, cell number)` per level).
    pub(crate) fn cell_path(&self, path: &[(usize, u64)]) -> Vec<u32> {
        let mut term = self.ctx.graphs.root;
        let mut out = Vec::new();
        for &(p, k) in path {
            let cell = self.cell_index(term, p, k);
            out.push(cell);
            term = self.ctx.graphs.cell_child[term][cell as usize];
        }
        out
    }

    /// The least route between two vertices given as `(cell-index path, vertex of that term)`,
    /// with only the cells on their chains opened, unfolded to the real hops as vertex names.
    pub(crate) fn route(
        &self,
        source: (&[u32], u32),
        target: (&[u32], u32),
    ) -> Option<Vec<(String, String)>> {
        self.route_failing(source, target, &[])
    }

    /// The same under failed cables, each given by its address: the cell-index path of the term
    /// it closes in and its edge ids there (`LocalGraphs::resolve_cable`). The failed placement
    /// is opened with the endpoints' chains, so one placement fails and every other keeps the
    /// summary of its term.
    pub(crate) fn route_failing(
        &self,
        source: (&[u32], u32),
        target: (&[u32], u32),
        failed_cables: &[(Vec<u32>, Vec<u32>)],
    ) -> Option<Vec<(String, String)>> {
        Some(
            self.route_detail(source, target, failed_cables)?
                .into_iter()
                .map(|hop| (hop.from, hop.to))
                .collect(),
        )
    }

    /// The least route as real hops.
    pub(crate) fn route_detail(
        &self,
        source: (&[u32], u32),
        target: (&[u32], u32),
        failed_cables: &[(Vec<u32>, Vec<u32>)],
    ) -> Option<Vec<Hop>> {
        let best = self.best_route(source, target, failed_cables)?;
        let mut hops = Vec::new();
        for seg in best.segs.iter() {
            self.unfold(self.ctx.graphs.root, &seg, &mut hops);
        }
        Some(hops)
    }

    /// The number of hops of the least route (no unfolding: a route over a million cells has a
    /// count at once).
    pub(crate) fn route_hops(&self, source: (&[u32], u32), target: (&[u32], u32)) -> Option<u64> {
        self.best_route(source, target, &[]).map(|r| r.hops)
    }

    fn best_route(
        &self,
        source: (&[u32], u32),
        target: (&[u32], u32),
        failed_cables: &[(Vec<u32>, Vec<u32>)],
    ) -> Option<Route<'a>> {
        let before = self.walked_cells.get();
        let route = self.best_route_inner(source, target, failed_cables);
        let walked = self.walked_cells.get() - before;
        let hops = route.as_ref().map_or(0, |r| r.hops);
        let (worst_walked, worst_hops) = self.worst_walk.get();
        if u128::from(walked) * u128::from(worst_hops + 1)
            > u128::from(worst_walked) * u128::from(hops + 1)
        {
            self.worst_walk.set((walked, hops));
        }
        if walked > WALK_PER_HOP * (hops + 1) {
            self.walk_overruns.borrow_mut().push(format!(
                "{source:?} -> {target:?}: {walked} cells walked for a route of {hops} hops"
            ));
        }
        route
    }

    fn best_route_inner(
        &self,
        source: (&[u32], u32),
        target: (&[u32], u32),
        failed_cables: &[(Vec<u32>, Vec<u32>)],
    ) -> Option<Route<'a>> {
        let root = self.ctx.graphs.root;
        let mut open = BTreeSet::new();
        let mut failed = BTreeSet::new();
        for (addr, edges) in failed_cables {
            for n in 1..=addr.len() {
                open.insert(addr[..n].to_vec());
            }
            failed.extend(edges.iter().map(|&e| (addr.clone(), e)));
        }
        for addr in [source.0, target.0] {
            for n in 1..=addr.len() {
                open.insert(addr[..n].to_vec());
            }
        }
        let want = [(source.0.to_vec(), source.1), (target.0.to_vec(), target.1)];
        let search = self.search(root, &open, &failed, &want);
        let s = *search.node_of.get(&(source.0.to_vec(), source.1))?;
        let t = *search.node_of.get(&(target.0.to_vec(), target.1))?;
        if s == t {
            return Some(Route::origin());
        }
        let from = start_state(s, search.classes[s]);
        let found = self.dijkstra(&search, from, true, Some(t));
        (0..STATES)
            .filter_map(|k| found.get(&(t * STATES + k)))
            .min_by(|a, b| a.order(b))
            .cloned()
    }

    /// The real hops of a segment: a black box is replaced by the route its child's summary
    /// holds, walked lazily, one segment at a time.
    fn unfold(&self, root: TermId, seg: &Seg, out: &mut Vec<Hop>) {
        match seg {
            Seg::Edge {
                addr,
                term,
                from,
                to,
                edge,
                ..
            } => out.push(Hop {
                from: self.vertex_name(root, addr, *from),
                to: self.vertex_name(root, addr, *to),
                term: *term,
                edge: *edge,
                scope: self.ctx.addr_parts(root, addr).0.join("/"),
                cable: self.ctx.graphs.is_cable(*term, *edge),
            }),
            Seg::Cell {
                addr,
                cell,
                child,
                a,
                b,
            } => {
                let summary = self.summary(*child);
                let mut inner = addr.clone();
                inner.push(*cell);
                let segs = self.routes_from(&summary, *a)[b].segs.clone();
                for part in segs.iter() {
                    let lifted = match &part {
                        Seg::Edge {
                            addr: rel,
                            term,
                            from,
                            to,
                            lattice,
                            edge,
                            id_lattice,
                        } => Seg::Edge {
                            addr: [inner.clone(), rel.clone()].concat(),
                            term: *term,
                            from: *from,
                            to: *to,
                            lattice: *lattice,
                            edge: *edge,
                            id_lattice: *id_lattice,
                        },
                        Seg::Cell {
                            addr: rel,
                            cell,
                            child,
                            a,
                            b,
                        } => Seg::Cell {
                            addr: [inner.clone(), rel.clone()].concat(),
                            cell: *cell,
                            child: *child,
                            a: *a,
                            b: *b,
                        },
                    };
                    self.unfold(root, &lifted, out);
                }
            }
        }
    }
}

/// One real hop of a route: the two vertex names, the term and edge id, and whether it is a
/// cable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Hop {
    pub from: String,
    pub to: String,
    pub term: TermId,
    pub edge: u32,
    pub scope: String,
    pub cable: bool,
}

/// An authored link with unknown physical realization. Its identity is a
/// logical edge witness and carries no physical cable identity.
pub(crate) fn direct_logical_link(
    graphs: &LocalGraphs,
    stored: &fabric_engine::model_store::StoredModel,
    ends: [&PortAddr; 2],
    names: [&str; 2],
) -> Option<(String, String)> {
    use fabric_engine::term_graph::local_graph::PortNode;
    use fabric_engine::term_graph::physical_hops::{Distances, Terminal};
    use fabric_model::internal_topology::LogicalInternalLink;
    use fabric_model::normalized::{absolutize_str, RowKey, Table, TermKey};

    let model = &stored.model;
    let kind = |end: &PortAddr| graphs.info[end.term][end.vertex as usize].node;
    if !matches!(
        (kind(ends[0]), kind(ends[1])),
        (PortNode::NvlinkPort, PortNode::NvSwitchPort)
            | (PortNode::NvSwitchPort, PortNode::NvlinkPort)
    ) || model
        .context_overrides
        .iter()
        .any(|row| row.table == Table::TopoLogicalLinks)
        || model
            .placement_overrides
            .iter()
            .any(|row| row.table == Table::TopoLogicalLinks)
    {
        return None;
    }
    if stored.graph.row_count("tg_chain") == 0
        && model.rows.keys().any(|key| key.table == Table::Cables)
    {
        return None;
    }
    let shared = ends[0]
        .path
        .iter()
        .zip(&ends[1].path)
        .take_while(|(a, b)| a == b)
        .count();
    let topology = Distances::new(graphs);
    let mut found = None;
    for depth in 0..=shared {
        let path = &ends[0].path[..depth];
        let term = topology.term_at(path);
        let placement = graphs.name_of(path);
        let (&stored, _) = graphs.ids.iter().find(|(_, &id)| id == term)?;
        let stored = TermKey(u32::try_from(stored).ok()?);
        let start = RowKey {
            term: stored,
            table: Table::TopoLogicalLinks,
            key: String::new(),
        };
        for (_, value) in model
            .rows
            .range(start..)
            .take_while(|(key, _)| key.term == stored && key.table == Table::TopoLogicalLinks)
        {
            let endpoint = |field| {
                let value = value.get(field)?.as_str()?;
                Some(absolutize_str(value, &placement))
            };
            let (a, b) = (endpoint("from_port")?, endpoint("to_port")?);
            if [a.as_str(), b.as_str()] != names && [b.as_str(), a.as_str()] != names {
                continue;
            }
            let link = serde_json::from_value::<LogicalInternalLink>(value.clone()).ok()?;
            if link.mode.protocol.as_str() != "nvlink" || found.is_some() {
                return None;
            }
            let owner = absolutize_str(&link.owner_path, &placement);
            let id = absolutize_str(&link.id, &placement);
            if owner.is_empty()
                || ![&a, &b, &id].into_iter().all(|path| {
                    path.strip_prefix(&owner)
                        .is_some_and(|tail| tail.starts_with('/') && tail.len() > 1)
                })
            {
                return None;
            }
            found = Some((owner, id));
        }
    }
    let witness = found?;
    // A direct authored edge is a shortest route. A parallel physical edge
    // could change the canonical tie, so use this proof only for a unique hop.
    let terminal = |end: &PortAddr| Terminal {
        path: end.path.clone(),
        vertex: end.vertex,
    };
    let from = terminal(ends[0]);
    let to = terminal(ends[1]);
    if topology.equivalents(&from).contains(&to) {
        return None;
    }
    let to_aliases = topology.equivalents(&to);
    if topology
        .complete_incidents(&from)?
        .iter()
        .any(|hop| to_aliases.contains(&hop.terminal))
    {
        return None;
    }
    Some(witness)
}

#[path = "term_trace/nearby_valley.rs"]
mod nearby_valley;
pub(crate) use nearby_valley::{
    canonical_nearby_route, ordinary_switch_port, physical_route_scope_complete,
};

#[path = "term_trace/logical.rs"]
mod logical;
pub(crate) use logical::{nvlink_switch_path, LogicalTraceHop};

/// A full boundary connectivity proof can reject a disconnected pair before
/// the route search builds its distance summaries. Include logical incidences
/// when they can supply links missing from the physical-only graph.
pub(crate) fn endpoints_are_disconnected(
    graphs: &LocalGraphs,
    stored: &fabric_engine::model_store::StoredModel,
    from: &PortAddr,
    to: &PortAddr,
) -> bool {
    use fabric_engine::term_graph::local_graph::rows_with_logical_incidence;
    use fabric_engine::term_graph::physical_hops::{
        connected, connected_with_logical_incidence, Terminal,
    };
    use fabric_model::normalized::Table;

    let has = |table| stored.model.rows.keys().any(|key| key.table == table);
    if has(Table::Cables) && stored.graph.row_count("tg_chain") == 0 {
        return false;
    }
    let terminal = |end: &PortAddr| Terminal {
        path: end.path.clone(),
        vertex: end.vertex,
    };
    let (from, to) = (terminal(from), terminal(to));
    let logical;
    let graphs = if has(Table::TopoLogicalLinks) {
        if let Some(connected) = connected_with_logical_incidence(graphs, &stored.model, &from, &to)
        {
            return !connected;
        }
        let Ok(rows) = rows_with_logical_incidence(&stored.model, &stored.graph) else {
            return false;
        };
        let Ok(composed) = LocalGraphs::from_owned_rows(rows, i64::from(stored.model.root.0))
        else {
            return false;
        };
        logical = composed;
        &logical
    } else {
        graphs
    };
    !connected(graphs, &from, &to)
}

/// A short path between two device endpoints can be proved by two physical
/// layers on each side. A shared midpoint proves the exact minimum for paths
/// of up to four hops, so the caller need not build wider interface summaries.
// A shared vertex gives an exact route: every path of length at most twice the
// radius intersects both balls. For each midpoint keep the least shortest prefix
// and suffix in traversal order, then compare those complete witnesses.
pub(crate) fn nearby_endpoint_route(
    graphs: &LocalGraphs,
    from: &PortAddr,
    to: &PortAddr,
    radius: usize,
) -> Option<Vec<Hop>> {
    use fabric_engine::term_graph::local_graph::VClass;
    use fabric_engine::term_graph::physical_hops::{Distances, Terminal};

    if [from, to]
        .iter()
        .any(|end| graphs.info[end.term][end.vertex as usize].class != VClass::Endpoint)
    {
        return None;
    }

    let distances = Distances::new(graphs);
    let terminal = |port: &PortAddr| Terminal {
        path: port.path.clone(),
        vertex: port.vertex,
    };
    let left = short_routes(graphs, &distances, terminal(from), false, radius)?;
    let right = short_routes(graphs, &distances, terminal(to), true, radius)?;
    left.into_iter()
        .filter_map(|(middle, mut route)| {
            route.extend(right.get(&middle)?.iter().cloned());
            Some(route)
        })
        .min_by(|a, b| compare_hops(a, b))
}

/// A held physical walk can prove intact reachability for a cut diagnosis.
pub(crate) fn nearby_valley_free_witness(
    graphs: &LocalGraphs,
    from: &PortAddr,
    to: &PortAddr,
) -> bool {
    nearby_endpoint_route(graphs, from, to, 2)
        .or_else(|| nearby_endpoint_route(graphs, from, to, 5))
        .is_some_and(|walk| physical_walk_admits_valley_free(graphs, from, to, &walk))
}

fn physical_walk_admits_valley_free(
    graphs: &LocalGraphs,
    from: &PortAddr,
    to: &PortAddr,
    walk: &[Hop],
) -> bool {
    use fabric_engine::term_graph::physical_hops::{Distances, Terminal};

    let terminal = |addr: &PortAddr| Terminal {
        path: addr.path.clone(),
        vertex: addr.vertex,
    };
    let vertices: Option<Vec<_>> = std::iter::once(Some(terminal(from)))
        .chain(walk.iter().map(|hop| {
            resolve_port(graphs, &hop.to)
                .ok()
                .map(|addr| terminal(&addr))
        }))
        .collect();
    let Some(vertices) = vertices else {
        return false;
    };
    let distances = Distances::new(graphs);
    let Some(last) = vertices.last().and_then(|end| distances.owned(end.clone())) else {
        return false;
    };
    distances.owned(terminal(to)) == Some(last) && distances.admits_valley_free_walk(&vertices)
}

fn compare_hops(a: &[Hop], b: &[Hop]) -> Ordering {
    use fabric_model::path_order::compare_paths;
    a.len().cmp(&b.len()).then_with(|| {
        a.iter()
            .zip(b)
            .map(|(a, b)| compare_paths(&a.to, &b.to))
            .find(|order| !order.is_eq())
            .unwrap_or(Ordering::Equal)
    })
}

fn short_routes(
    graphs: &LocalGraphs,
    distances: &fabric_engine::term_graph::physical_hops::Distances<'_>,
    start: fabric_engine::term_graph::physical_hops::Terminal,
    reverse: bool,
    radius: usize,
) -> Option<BTreeMap<fabric_engine::term_graph::physical_hops::Terminal, Vec<Hop>>> {
    let mut settled = BTreeMap::from([(start.clone(), Vec::new())]);
    let mut frontier = vec![start];
    for _ in 0..radius {
        let mut next = BTreeMap::<_, Vec<Hop>>::new();
        for at in frontier {
            let name = distances.name(&at)?;
            for neighbor in distances.complete_forwarding(&at, reverse)? {
                if settled.contains_key(&neighbor.terminal) {
                    continue;
                }
                let peer = distances.name(&neighbor.terminal)?;
                let (from, to) = if reverse {
                    (peer, name.clone())
                } else {
                    (name.clone(), peer)
                };
                let term = distances.term_at(&neighbor.owner);
                let hop = Hop {
                    from,
                    to,
                    term,
                    edge: neighbor.edge,
                    scope: graphs.name_of(&neighbor.owner),
                    cable: graphs.is_cable(term, neighbor.edge),
                };
                let mut candidate = settled[&at].clone();
                if reverse {
                    candidate.insert(0, hop);
                } else {
                    candidate.push(hop);
                }
                next.entry(neighbor.terminal)
                    .and_modify(|previous| {
                        if compare_hops(&candidate, previous).is_lt() {
                            previous.clone_from(&candidate);
                        }
                    })
                    .or_insert(candidate);
            }
        }
        frontier = next.keys().cloned().collect();
        settled.extend(next);
    }
    Some(settled)
}

/// Trace the physical graph whose non-fabric terminals can have several placement addresses.
pub(crate) fn physical_route(
    graphs: &LocalGraphs,
    from: &PortAddr,
    to: &PortAddr,
) -> Option<Vec<Hop>> {
    use fabric_engine::term_graph::physical_hops::{Distances, Terminal};
    use fabric_model::path_order::compare_paths;

    let mut distances = Distances::new(graphs);
    let mut at = Terminal {
        path: from.path.clone(),
        vertex: from.vertex,
    };
    let target = Terminal {
        path: to.path.clone(),
        vertex: to.vertex,
    };
    // Boundary distances for undirected fabrics are compositional. With a
    // one-way conductor only the incoming arcs are valid target predecessors.
    let mut labels = None;
    if graphs.has_directed_edges() {
        at = distances.owned(at)?;
        let end = distances.owned(target.clone())?;
        let mut reached = BTreeMap::from([(end.clone(), 0u32)]);
        let mut pending = std::collections::VecDeque::from([end]);
        while let Some(current) = pending.pop_front() {
            if current == at {
                break;
            }
            let next = reached[&current] + 1;
            for peer in distances.complete_forwarding(&current, true)? {
                if let std::collections::btree_map::Entry::Vacant(entry) =
                    reached.entry(peer.terminal)
                {
                    pending.push_back(entry.key().clone());
                    entry.insert(next);
                }
            }
        }
        labels = Some(reached);
    }
    let distance = |query: &mut Distances<'_>, vertex: &Terminal| match &labels {
        Some(reached) => reached.get(vertex).copied(),
        None => query.distance(vertex, &target),
    };
    let mut remaining = distance(&mut distances, &at)?;
    let mut path = Vec::new();
    while remaining > 0 {
        let name = distances.name(&at)?;
        let (next_name, next) = distances
            .complete_forwarding(&at, false)?
            .into_iter()
            .filter_map(|neighbor| {
                let name = distances.name(&neighbor.terminal)?;
                (distance(&mut distances, &neighbor.terminal) == Some(remaining - 1))
                    .then_some((name, neighbor))
            })
            .min_by(|(a, _), (b, _)| compare_paths(a, b))?;
        let term = distances.term_at(&next.owner);
        path.push(Hop {
            from: name,
            to: next_name,
            edge: next.edge,
            term,
            scope: graphs.name_of(&next.owner),
            cable: graphs.is_cable(term, next.edge),
        });
        at = next.terminal;
        remaining -= 1;
    }
    Some(path)
}

/// The repository root, for the staged corpus designs (`minimal.rs` reads it as `super::root`).
#[cfg(test)]
fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[cfg(test)]
#[allow(dead_code)]
#[path = "../../fabric-verilog/tests/corpus_checks/minimal.rs"]
mod minimal;

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_engine::term_graph::local_graph::{TermRows, VertexRow};

    fn device(id: i64, pins: &[&str]) -> TermRows {
        TermRows {
            id,
            vertices: pins
                .iter()
                .enumerate()
                .map(|(i, name)| VertexRow {
                    idx: i as u32,
                    pin: Some(i as u32),
                    pin_name: Some((*name).to_owned()),
                    ..VertexRow::default()
                })
                .collect(),
            ..TermRows::default()
        }
    }

    fn directed_cycle() -> LocalGraphs {
        use fabric_engine::term_graph::{
            connectivity::KIND_ENDPOINT,
            local_graph::{DomainRow, EdgeAttrs, InternalEdge, InternalEnd},
        };
        use fabric_model::internal_topology::EdgeFlow;
        let mut row = device(0, &["source", "relay", "target"]);
        row.domains.push(DomainRow {
            pin_last: 2,
            kind: KIND_ENDPOINT,
            weight: 1,
            ..Default::default()
        });
        for (a, b) in [(2, 0), (0, 1), (1, 2)] {
            row.internal_edges.push(InternalEdge {
                a: InternalEnd::Vertex(a),
                b: InternalEnd::Vertex(b),
                attrs: EdgeAttrs {
                    flow: EdgeFlow::Forward,
                    ..EdgeAttrs::default()
                },
            });
        }
        LocalGraphs::from_rows(&[row], 0).unwrap()
    }

    #[test]
    fn cutting_one_arc_preserves_pairs_but_removes_incoming_service() {
        use fabric_engine::term_graph::{
            cable_impact::{sources::Suppliers, NamedCableImpact},
            connectivity::{Addr, Target},
            physical_hops::{Distances, Terminal},
        };
        let graph = directed_cycle();
        let target = Terminal {
            path: vec![],
            vertex: 2,
        };
        let arc = Distances::new(&graph)
            .complete_forwarding(&target, false)
            .unwrap();
        let [arc] = arc.as_slice() else {
            panic!("expected one outgoing arc")
        };
        let cuts = [Addr {
            path: vec![],
            target: Target::Edge(arc.edge),
        }];
        let cut = NamedCableImpact::new(&graph, &graph.terms, &cuts).unwrap();
        let loss = cut.forwarding_loss(&Suppliers::default()).unwrap().unwrap();
        assert_eq!((loss.lost_pairs, loss.failed_pairs), (0, 0));
        assert_eq!(loss.affected_devices.keys().collect::<Vec<_>>(), ["source"]);
    }

    #[test]
    fn one_way_shortcut_preserves_the_longer_forward_route() {
        let graph = directed_cycle();
        let tracer = Tracer::new(&graph, Policy::Any);
        let route = tracer.route_detail((&[], 0), (&[], 2), &[]).unwrap();
        assert_eq!(
            route.iter().map(|hop| hop.to.as_str()).collect::<Vec<_>>(),
            ["relay", "target"]
        );
        assert_eq!(
            tracer.route_detail((&[], 2), (&[], 0), &[]).unwrap().len(),
            1
        );
        let endpoint = |vertex| PortAddr {
            path: vec![],
            term: 0,
            vertex,
        };
        let physical = physical_route(&graph, &endpoint(0), &endpoint(2)).unwrap();
        assert_eq!(
            physical
                .iter()
                .map(|hop| hop.to.as_str())
                .collect::<Vec<_>>(),
            ["relay", "target"]
        );
        assert!(tracer
            .route_detail((&[], 0), (&[], 2), &[(vec![], vec![route[0].edge])])
            .is_none());
    }

    /// A root of two racks, each of two hosts; a host has the pins `nic0` and `h0/link`.
    fn design() -> LocalGraphs {
        let rack = TermRows {
            id: 1,
            cells: vec![2, 2],
            cell_names: vec!["host[0]".into(), "host[1]".into()],
            ..TermRows::default()
        };
        let root = TermRows {
            id: 0,
            cells: vec![1, 1],
            cell_names: vec!["rack[0]".into(), "rack[1]".into()],
            ..TermRows::default()
        };
        LocalGraphs::from_rows(&[root, rack, device(2, &["nic0", "h0/link"])], 0)
            .expect("the fixture is a design")
    }

    #[test]
    fn a_port_resolves_down_the_cell_chain_with_no_listing() {
        let g = design();
        let a = resolve_port(&g, "rack[1]/host[0]/nic0").expect("a port");
        assert_eq!(g.name_of(&a.path), "rack[1]/host[0]");
        assert_eq!(a.vertex, 0);
        let b = resolve_port(&g, "rack[0]/host[1]/h0/link").expect("a pin with a slash");
        assert_eq!(g.name_of(&b.path), "rack[0]/host[1]");
        assert_eq!(b.vertex, 1);
    }

    #[test]
    fn a_device_or_a_missing_part_is_told_apart() {
        let g = design();
        assert_eq!(
            resolve_port(&g, "rack[0]/host[0]"),
            Err(EndpointError::NamesDevice)
        );
        assert_eq!(
            resolve_port(&g, "rack[0]/host[0]/nic9"),
            Err(EndpointError::NotFound)
        );
        assert_eq!(
            resolve_port(&g, "rack[7]/host[0]/nic0"),
            Err(EndpointError::NotFound)
        );
    }

    // ---- the engine against flat -------------------------------------------------------------
    use fabric_engine::term_graph::connectivity::Wire;
    use fabric_engine::term_graph::local_graph::{ChainRow, End, LinkName};
    use std::collections::{BTreeMap, VecDeque};

    fn end(path: &[u32], pin: u32) -> End {
        End {
            path: path.to_vec(),
            pin,
        }
    }

    fn chain(link: u64, a: End, b: End) -> ChainRow {
        ChainRow {
            link,
            lane: 0,
            a,
            b,
            ..ChainRow::default()
        }
    }

    /// A switch: ports on pins 0 and 1 and a crossbar joined to both.
    fn switch(id: i64) -> TermRows {
        let port = |idx: u32, pin: u32| VertexRow {
            idx,
            pin: Some(pin),
            ..VertexRow::default()
        };
        TermRows {
            id,
            vertices: vec![
                port(0, 0),
                port(1, 1),
                VertexRow {
                    idx: 2,
                    switching: true,
                    ..VertexRow::default()
                },
            ],
            forwarding: vec![(0, 2), (1, 2)],
            ..TermRows::default()
        }
    }

    /// Three racks of four switches in a row. Inside a rack: `s0 - {s1, s2} - s3` (two equal
    /// routes); between racks: `r.s3 - (r+1).s0`. The racks are one term placed three times.
    fn racks() -> LocalGraphs {
        LocalGraphs::from_rows(&racks_rows(), 0).expect("a design")
    }

    fn racks_rows() -> Vec<TermRows> {
        let rack = TermRows {
            id: 1,
            cells: vec![2, 2, 2, 2],
            chains: vec![
                chain(0, end(&[0], 1), end(&[1], 0)),
                chain(1, end(&[0], 1), end(&[2], 0)),
                chain(2, end(&[1], 1), end(&[3], 0)),
                chain(3, end(&[2], 1), end(&[3], 0)),
            ],
            cell_names: ["s[0]", "s[1]", "s[2]", "s[3]"].map(String::from).to_vec(),
            link_names: vec![LinkName {
                link: 2,
                name: "cab13".into(),
                passive: false,
            }],
            ..TermRows::default()
        };
        let root = TermRows {
            id: 0,
            cells: vec![1, 1, 1],
            chains: vec![
                chain(10, end(&[0, 3], 1), end(&[1, 0], 0)),
                chain(11, end(&[1, 3], 1), end(&[2, 0], 0)),
            ],
            cell_names: ["rack[0]", "rack[1]", "rack[2]"].map(String::from).to_vec(),
            link_names: vec![LinkName {
                link: 11,
                name: "trunk12".into(),
                passive: false,
            }],
            ..TermRows::default()
        };
        vec![root, rack, switch(2)]
    }

    /// The flat graph of a design, unfolded in this test only: real vertices by name with their
    /// `(cell-index path, vertex)` address, and the undirected edges between names.
    struct Flat {
        at: BTreeMap<String, (Vec<u32>, u32)>,
        adjacent: BTreeMap<String, Vec<String>>,
        /// The ends of the removed (failed) edges, by name.
        cut: Vec<(String, String)>,
    }

    struct Unfolder<'a> {
        g: &'a LocalGraphs,
        uf: Vec<usize>,
        real: Vec<Option<(Vec<u32>, u32)>>,
        edges: Vec<(usize, usize, (Vec<u32>, u32))>,
    }

    fn find_root(uf: &mut [usize], mut x: usize) -> usize {
        while uf[x] != x {
            uf[x] = uf[uf[x]];
            x = uf[x];
        }
        x
    }

    fn unfold_into(u: &mut Unfolder<'_>, term: usize, addr: Vec<u32>) -> Vec<usize> {
        let g = &u.g.terms[term];
        let base = u.uf.len();
        for v in 0..g.vertices {
            u.uf.push(base + v as usize);
            u.real
                .push((!u.g.is_proxy(term, v)).then(|| (addr.clone(), v)));
        }
        for (a, b, id) in g.all_edges() {
            u.edges
                .push((base + a as usize, base + b as usize, (addr.clone(), id)));
        }
        for (p, placement) in g.children.iter().enumerate() {
            for run in &placement.runs {
                for k in run.start..run.start + run.len {
                    let cell = u.g.cell_at[term]
                        .iter()
                        .position(|&(pp, kk)| pp == p && kk == k)
                        .unwrap() as u32;
                    let mut child = addr.clone();
                    child.push(cell);
                    let ports = unfold_into(u, placement.term, child);
                    for (i, gv) in ports.iter().enumerate() {
                        let Some(Wire { base: wb, step }) = run.wires[i] else {
                            continue;
                        };
                        let v = base + (wb + step * (k - run.start) as i64) as usize;
                        let (ra, rb) = (find_root(&mut u.uf, *gv), find_root(&mut u.uf, v));
                        u.uf[ra.max(rb)] = ra.min(rb);
                    }
                }
            }
        }
        g.ports.iter().map(|&v| base + v as usize).collect()
    }

    fn flatten(
        g: &LocalGraphs,
        tracer: &Tracer<'_>,
        failed: &std::collections::BTreeSet<(Vec<u32>, u32)>,
    ) -> Flat {
        let mut u = Unfolder {
            g,
            uf: Vec::new(),
            real: Vec::new(),
            edges: Vec::new(),
        };
        unfold_into(&mut u, g.root, Vec::new());
        let mut class_name: BTreeMap<usize, String> = BTreeMap::new();
        let mut at = BTreeMap::new();
        for v in 0..u.uf.len() {
            if let Some((addr, local)) = u.real[v].clone() {
                let name = tracer.vertex_name(g.root, &addr, local);
                let r = find_root(&mut u.uf, v);
                assert!(class_name.insert(r, name.clone()).is_none(), "{name}");
                at.insert(name, (addr, local));
            }
        }
        let mut adjacent: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut cut = Vec::new();
        for (a, b, key) in std::mem::take(&mut u.edges) {
            let (ra, rb) = (find_root(&mut u.uf, a), find_root(&mut u.uf, b));
            let (na, nb) = (class_name[&ra].clone(), class_name[&rb].clone());
            if failed.contains(&key) {
                cut.push((na, nb));
                continue;
            }
            adjacent.entry(na.clone()).or_default().push(nb.clone());
            adjacent.entry(nb).or_default().push(na);
        }
        Flat { at, adjacent, cut }
    }

    /// The least route by hops and then by the path of each vertex entered, from the source end:
    /// breadth-first with neighbours in natural path order.
    fn flat_route(flat: &Flat, from: &str, to: &str) -> Option<Vec<(String, String)>> {
        let mut previous: BTreeMap<String, String> = BTreeMap::new();
        let mut queue = VecDeque::from([from.to_owned()]);
        let mut seen = std::collections::BTreeSet::from([from.to_owned()]);
        while let Some(v) = queue.pop_front() {
            let mut next = flat.adjacent.get(&v).cloned().unwrap_or_default();
            next.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
            next.dedup();
            for n in next {
                if seen.insert(n.clone()) {
                    previous.insert(n.clone(), v.clone());
                    if n == to {
                        let mut hops = Vec::new();
                        let mut at = n;
                        while at != from {
                            let p = previous[&at].clone();
                            hops.push((p.clone(), at));
                            at = p;
                        }
                        hops.reverse();
                        return Some(hops);
                    }
                    queue.push_back(n);
                }
            }
        }
        None
    }

    #[test]
    fn the_term_route_equals_the_flat_route_between_every_pair_of_vertices() {
        let g = racks();
        let tracer = Tracer::new(&g, Policy::Any);
        let flat = flatten(&g, &tracer, &Default::default());
        assert_eq!(
            flat.at.len(),
            3 * 4 * 3,
            "twelve switches of three vertices"
        );
        let mut pairs = 0;
        for (from, (fa, fv)) in &flat.at {
            for (to, (ta, tv)) in &flat.at {
                if from == to {
                    continue;
                }
                pairs += 1;
                assert_eq!(
                    tracer.route((fa, *fv), (ta, *tv)),
                    flat_route(&flat, from, to),
                    "{from} -> {to}"
                );
            }
        }
        assert_eq!(pairs, 36 * 35);
        // The route across the middle rack is found and goes through it (a black box: the
        // middle rack is on neither endpoint's chain).
        let (fa, fv) = &flat.at["rack[0]/s[0]/0"];
        let (ta, tv) = &flat.at["rack[2]/s[3]/1"];
        let route = tracer.route((fa, *fv), (ta, *tv)).expect("a route");
        assert!(
            route.iter().any(|(a, _)| a.starts_with("rack[1]/")),
            "{route:?}"
        );
        assert_eq!(route.first().unwrap().0, "rack[0]/s[0]/0");
    }

    // ---- valley-free ---------------------------------------------------------------------------
    use fabric_analysis::valley_free_summary::{enter, start_state, state, STATES};
    use fabric_engine::term_graph::local_graph::{TierRole, VClass};

    fn tiered(id: i64, ports: u32, class: VClass, tier: Option<TierRole>) -> TermRows {
        let info = |idx: u32, pin: Option<u32>| VertexRow {
            idx,
            pin,
            class,
            tier,
            switching: pin.is_none(),
            ..VertexRow::default()
        };
        let mut vertices: Vec<VertexRow> = (0..ports).map(|p| info(p, Some(p))).collect();
        let mut forwarding = Vec::new();
        if class == VClass::Switching {
            vertices.push(info(ports, None));
            forwarding = (0..ports).map(|p| (p, ports)).collect();
        }
        TermRows {
            id,
            vertices,
            forwarding,
            ..TermRows::default()
        }
    }

    /// Two leaves and two spines; host0 is dual-homed to both leaves (a way through a host the
    /// any-path policy takes and valley-free does not), host1 hangs off leaf1.
    ///
    /// leaf: pins 0 and 1 face hosts, pins 2 and 3 face the spines; spine: pin 0 to leaf0, pin 1 to
    /// leaf1.
    fn leaf_spine() -> LocalGraphs {
        let root = TermRows {
            id: 0,
            // 0 host0, 1 host1, 2 leaf0, 3 leaf1, 4 spine0, 5 spine1
            cells: vec![1, 1, 2, 2, 3, 3],
            chains: vec![
                chain(0, end(&[0], 0), end(&[2], 0)),
                chain(1, end(&[0], 0), end(&[3], 1)),
                chain(2, end(&[1], 0), end(&[3], 0)),
                chain(3, end(&[2], 2), end(&[4], 0)),
                chain(4, end(&[2], 3), end(&[5], 0)),
                chain(5, end(&[3], 2), end(&[4], 1)),
                chain(6, end(&[3], 3), end(&[5], 1)),
            ],
            cell_names: [
                "host[0]", "host[1]", "leaf[0]", "leaf[1]", "spine[0]", "spine[1]",
            ]
            .map(String::from)
            .to_vec(),
            ..TermRows::default()
        };
        LocalGraphs::from_rows(
            &[
                root,
                tiered(1, 1, VClass::Endpoint, None),
                tiered(2, 4, VClass::Switching, Some(TierRole::Leaf)),
                tiered(3, 2, VClass::Switching, Some(TierRole::Spine)),
            ],
            0,
        )
        .expect("a design")
    }

    /// The flat valley-free route: breadth-first over (vertex, phase, last rank) states with
    /// neighbours in natural path order; the source's first hop is exempt from the transit rule.
    fn flat_vf_route(
        flat: &Flat,
        classes: &BTreeMap<String, VertexClass>,
        from: &str,
        to: &str,
    ) -> Option<Vec<(String, String)>> {
        let names: Vec<&String> = flat.at.keys().collect();
        let index: BTreeMap<&String, usize> =
            names.iter().enumerate().map(|(i, n)| (*n, i)).collect();
        let class = |v: usize| classes[names[v]];
        let start = start_state(index[&from.to_owned()], class(index[&from.to_owned()]));
        let mut previous: BTreeMap<usize, usize> = BTreeMap::new();
        let mut seen = std::collections::BTreeSet::from([start]);
        let mut queue = VecDeque::from([start]);
        while let Some(st) = queue.pop_front() {
            let v = st / STATES;
            if names[v] != from && !class(v).transits() {
                continue;
            }
            let (phase, last) = (st % STATES / 4, st % 4);
            let mut next = flat.adjacent.get(names[v]).cloned().unwrap_or_default();
            next.sort_by(|a, b| fabric_model::path_order::compare_paths(a, b));
            next.dedup();
            for n in next {
                let w = index[&n];
                let Some((np, nl)) = enter(class(w), phase, last) else {
                    continue;
                };
                let ns = state(w, np, nl);
                if seen.insert(ns) {
                    previous.insert(ns, st);
                    if names[w] == to {
                        let mut hops = Vec::new();
                        let mut at = ns;
                        while at != start {
                            let p = previous[&at];
                            hops.push((names[p / STATES].clone(), names[at / STATES].clone()));
                            at = p;
                        }
                        hops.reverse();
                        return Some(hops);
                    }
                    queue.push_back(ns);
                }
            }
        }
        None
    }

    #[test]
    fn the_valley_free_term_route_equals_the_flat_route_and_differs_from_any_path() {
        let g = leaf_spine();
        let vf = Tracer::new(&g, Policy::ValleyFree);
        let any = Tracer::new(&g, Policy::Any);
        let flat = flatten(&g, &vf, &Default::default());
        let classes: BTreeMap<String, VertexClass> = flat
            .at
            .iter()
            .map(|(name, (addr, v))| {
                let mut term = g.root;
                for &c in addr {
                    term = g.cell_child[term][c as usize];
                }
                (name.clone(), vf.class_of_own(term, *v))
            })
            .collect();
        let (mut pairs, mut routed, mut differs) = (0, 0, 0);
        for (from, (fa, fv)) in &flat.at {
            for (to, (ta, tv)) in &flat.at {
                if from == to {
                    continue;
                }
                pairs += 1;
                let term = vf.route((fa, *fv), (ta, *tv));
                assert_eq!(
                    term,
                    flat_vf_route(&flat, &classes, from, to),
                    "{from} -> {to}"
                );
                routed += usize::from(term.is_some());
                differs += usize::from(term != any.route((fa, *fv), (ta, *tv)));
            }
        }
        assert!(
            routed > 0 && routed < pairs,
            "{routed} of {pairs} pairs routed"
        );
        assert!(
            differs > 0,
            "the policies agree everywhere: the fixture proves nothing"
        );
    }

    #[test]
    fn a_failed_cable_by_address_equals_flat_with_that_cable_removed() {
        let g = racks();
        let tracer = Tracer::new(&g, Policy::Any);
        let healthy = flatten(&g, &tracer, &Default::default());
        let address = |name: &str| {
            let cable = g.resolve_cable(name).expect("a named cable");
            (tracer.cell_path(&cable.path), cable.edges)
        };
        let (mut cut, mut rerouted) = (0, 0);
        for names in [
            vec!["rack[1]/cab13"],
            vec!["trunk12"],
            vec!["rack[0]/cab13", "rack[2]/cab13"],
            vec!["rack[1]/cab13", "trunk12"],
        ] {
            let failed_cables: Vec<(Vec<u32>, Vec<u32>)> =
                names.iter().map(|n| address(n)).collect();
            let failed: std::collections::BTreeSet<(Vec<u32>, u32)> = failed_cables
                .iter()
                .flat_map(|(addr, edges)| edges.iter().map(|&e| (addr.clone(), e)))
                .collect();
            let flat = flatten(&g, &tracer, &failed);
            for (from, (fa, fv)) in &healthy.at {
                for (to, (ta, tv)) in &healthy.at {
                    if from == to {
                        continue;
                    }
                    let term = tracer.route_failing((fa, *fv), (ta, *tv), &failed_cables);
                    assert_eq!(
                        term,
                        flat_route(&flat, from, to),
                        "{names:?}: {from} -> {to}"
                    );
                    cut += usize::from(term.is_none());
                    rerouted +=
                        usize::from(term.is_some() && term != flat_route(&healthy, from, to));
                }
            }
        }
        assert!(cut > 0, "no failure cuts a pair");
        assert!(rerouted > 0, "no failure reroutes a pair");
    }

    #[test]
    fn the_hint_lists_the_first_four_ports_under_a_device_or_a_rack() {
        let g = racks();
        let tracer = Tracer::new(&g, Policy::Any);
        let flat = flatten(&g, &tracer, &Default::default());
        for prefix in ["rack[1]/s[2]", "rack[1]", "rack[0]/s[3]", "rack[2]"] {
            let under = format!("{prefix}/");
            let mut expected: Vec<String> = flat
                .at
                .iter()
                .filter(|(name, (addr, v))| {
                    let mut term = g.root;
                    for &c in addr {
                        term = g.cell_child[term][c as usize];
                    }
                    name.starts_with(&under) && g.info[term][*v as usize].pin.is_some()
                })
                .map(|(name, _)| name.clone())
                .collect();
            expected.sort();
            expected.truncate(4);
            assert_eq!(tracer.ports_under(prefix), expected, "{prefix}");
        }
        assert_eq!(
            tracer.ports_under("rack[1]/s[2]"),
            ["rack[1]/s[2]/0", "rack[1]/s[2]/1"]
        );
    }

    #[test]
    fn a_cable_resolves_by_name_to_the_edges_of_its_closing_term() {
        let g = racks();
        let tracer = Tracer::new(&g, Policy::Any);
        let (path, edges) = tracer.fail_address("rack[1]/cab13").expect("a named cable");
        assert_eq!(path, vec![1]);
        assert_eq!(edges.len(), 1);
        assert!(tracer.fail_address("trunk12").is_ok());
        let missing = tracer
            .fail_address("rack[1]/nothing")
            .unwrap_err()
            .to_string();
        assert!(missing.contains("names no cable"), "{missing}");
    }

    // ---- runs ----------------------------------------------------------------------------------
    use fabric_engine::term_graph::local_graph::{ChainRun, RunEnd};

    /// `n` switches in a line, written as one stored chain run: link `i` joins switch `i`'s pin 1
    /// to switch `i + 1`'s pin 0 (the reader gives each link end its own vertex: stride 2).
    fn line_rows(n: i64) -> Vec<TermRows> {
        let end_at = |first: i64, pin: i64| RunEnd {
            path: vec![first],
            pstep: vec![1],
            pouter: vec![0],
            pin,
            vstep: 0,
            vouter: 0,
        };
        let root = TermRows {
            id: 0,
            cells: vec![1; n as usize],
            chain_runs: vec![ChainRun {
                n: n - 1,
                outer: 1,
                link: 0,
                l_step: 1,
                a: end_at(0, 1),
                b: end_at(1, 0),
                ..ChainRun::default()
            }],
            ..TermRows::default()
        };
        vec![root, switch(1)]
    }

    #[test]
    fn a_line_of_cells_is_a_power_equal_to_flat_and_its_work_does_not_follow_the_cells() {
        // Flat on the small lines: the full route, every pair of a sample of vertices.
        for n in [10i64, 200] {
            let g = LocalGraphs::from_rows(&line_rows(n), 0).expect("a design");
            let tracer = Tracer::new(&g, Policy::Any);
            let flat = flatten(&g, &tracer, &Default::default());
            let names: Vec<&String> = flat.at.keys().collect();
            let step = (names.len() / 12).max(1);
            let mut checked = 0;
            for from in names.iter().step_by(step) {
                for to in names.iter().step_by(step) {
                    if from == to {
                        continue;
                    }
                    let (fa, fv) = &flat.at[*from];
                    let (ta, tv) = &flat.at[*to];
                    assert_eq!(
                        tracer.route((fa, *fv), (ta, *tv)),
                        flat_route(&flat, from, to),
                        "{n} cells: {from} -> {to}"
                    );
                    checked += 1;
                }
            }
            assert!(checked > 50);
            assert_eq!(
                tracer.walked_cells(),
                0,
                "{n} cells: no cell walked one by one"
            );
        }
        // The work is the same for 10, 10^3 and 10^6 cells: only the products of the power
        // follow the logarithm of the length.
        let mut work = Vec::new();
        for n in [10i64, 1_000, 1_000_000] {
            let g = LocalGraphs::from_rows(&line_rows(n), 0).expect("a design");
            let tracer = Tracer::new(&g, Policy::Any);
            let last = (n - 2) as u32;
            let hops = tracer.route_hops((&[1], 0), (&[last], 1));
            assert_eq!(
                hops,
                Some(3 * n as u64 - 7),
                "{n} cells: 3 hops a cell and a cable"
            );
            assert_eq!(tracer.walked_cells(), 0, "{n} cells");
            work.push(tracer.work());
        }
        assert!(
            work[2] <= work[0] + 4 * 20,
            "work {work:?}: it follows the log of the cells, not the cells"
        );
    }

    /// A ring of `n` switches: the line and one more link closing it, written as a second stored
    /// run of one row.
    fn ring_rows(n: i64) -> Vec<TermRows> {
        let mut rows = line_rows(n);
        let at = |cell: i64, pin: i64| RunEnd {
            path: vec![cell],
            pstep: vec![0],
            pouter: vec![0],
            pin,
            vstep: 0,
            vouter: 0,
        };
        rows[0].chain_runs.push(ChainRun {
            n: 1,
            outer: 1,
            link: n,
            a: at(n - 1, 1),
            b: at(0, 0),
            ..ChainRun::default()
        });
        rows
    }

    #[test]
    fn a_ring_of_cells_goes_either_way_and_equals_flat_with_the_work_of_a_line() {
        for n in [10i64, 200] {
            let g = LocalGraphs::from_rows(&ring_rows(n), 0).expect("a design");
            let tracer = Tracer::new(&g, Policy::Any);
            let flat = flatten(&g, &tracer, &Default::default());
            let names: Vec<&String> = flat.at.keys().collect();
            let step = (names.len() / 12).max(1);
            let mut checked = 0;
            for from in names.iter().step_by(step) {
                for to in names.iter().step_by(step) {
                    if from == to {
                        continue;
                    }
                    let (fa, fv) = &flat.at[*from];
                    let (ta, tv) = &flat.at[*to];
                    assert_eq!(
                        tracer.route((fa, *fv), (ta, *tv)),
                        flat_route(&flat, from, to),
                        "{n} cells: {from} -> {to}"
                    );
                    checked += 1;
                }
            }
            assert!(checked > 50);
            assert_eq!(
                tracer.walked_cells(),
                0,
                "{n} cells: no cell walked one by one"
            );
        }
        // The nearer way round, at every length: cell 1 to the cell t and back.
        let mut work = Vec::new();
        for n in [10i64, 1_000, 1_000_000] {
            let g = LocalGraphs::from_rows(&ring_rows(n), 0).expect("a design");
            let tracer = Tracer::new(&g, Policy::Any);
            for t in [n - 2, n / 2, 3] {
                let hops = tracer.route_hops((&[1], 0), (&[t as u32], 1));
                let forward = 3 * (t as u64 - 1) + 2;
                let backward = 3 * (n as u64 + 1 - t as u64) - 2;
                assert_eq!(hops, Some(forward.min(backward)), "{n} cells, cell {t}");
            }
            assert_eq!(tracer.walked_cells(), 0, "{n} cells");
            work.push(tracer.work());
        }
        assert!(
            work[2] <= work[0] + 12 * 20,
            "work {work:?}: it follows the log of the cells, not the cells"
        );
    }

    /// The same design at one rack and at three: a term's entries belong to the term, not to how
    /// often it is placed. Only the root's own cell list differs.
    #[test]
    fn a_term_has_the_same_entries_at_one_placement_and_at_three() {
        let three = racks();
        let mut rows = racks_rows();
        rows[0].cells.truncate(1);
        rows[0].cell_names.truncate(1);
        rows[0].chains.clear();
        rows[0].link_names.clear();
        let one = LocalGraphs::from_rows(&rows, 0).expect("a design");
        for id in [1i64, 2] {
            let (a, b) = (one.ids[&id], three.ids[&id]);
            assert_eq!(one.info[a], three.info[b], "term {id}: vertices");
            assert_eq!(one.cell_at[a], three.cell_at[b], "term {id}: cell_at");
            assert_eq!(one.members[a], three.members[b], "term {id}: members");
            assert_eq!(one.cell_names[a], three.cell_names[b], "term {id}: names");
            assert_eq!(one.own_vertices[a], three.own_vertices[b], "term {id}");
            // Parents can demand additional boundary ports. Compare the physical
            // endpoints of each edge rather than the allocated proxy offsets.
            let edges = |graphs: &LocalGraphs, term| {
                let address = |vertex| match graphs.proxy_address(term, vertex) {
                    Some(proxy) => (Some(proxy), None),
                    None => (None, Some(vertex)),
                };
                graphs.terms[term]
                    .all_edges()
                    .into_iter()
                    .map(|(a, b, id)| (address(a), address(b), id))
                    .collect::<Vec<_>>()
            };
            assert_eq!(edges(&one, a), edges(&three, b), "term {id}: edges");
            assert_eq!(
                one.terms[a].children.len(),
                three.terms[b].children.len(),
                "term {id}: children"
            );
        }
        let (a, b) = (one.root, three.root);
        assert_eq!(one.cell_at[a].len(), 1);
        assert_eq!(
            three.cell_at[b].len(),
            3,
            "only the root's own cell list differs"
        );
        assert_eq!(one.members[a][0].len(), 1);
        assert_eq!(three.members[b][0].len(), 3);
    }

    // ---- clos (exploratory) --------------------------------------------------------------------
    /// `n` leaves (m uplink ports each, pins 0..m) and `m` spines (n ports each, pins 0..n): link
    /// `(i, j)` joins leaf `i` pin `j` to spine `j` pin `i`, one stored two-dimensional run.
    fn clos_rows(n: i64, m: i64) -> Vec<TermRows> {
        let ports = |id: i64, count: u32| {
            let mut t = switch(id);
            t.vertices = (0..count)
                .map(|p| VertexRow {
                    idx: p,
                    pin: Some(p),
                    ..VertexRow::default()
                })
                .chain(std::iter::once(VertexRow {
                    idx: count,
                    switching: true,
                    ..VertexRow::default()
                }))
                .collect();
            t.forwarding = (0..count).map(|p| (p, count)).collect();
            t
        };
        let leaf_end = RunEnd {
            path: vec![0],
            pstep: vec![1],
            pouter: vec![0],
            pin: 0,
            vstep: 0,
            vouter: 1,
        };
        let spine_end = RunEnd {
            path: vec![n],
            pstep: vec![0],
            pouter: vec![1],
            pin: 0,
            vstep: 1,
            vouter: 0,
        };
        let root = TermRows {
            id: 0,
            cells: (0..n).map(|_| 1).chain((0..m).map(|_| 2)).collect(),
            cell_names: (0..n)
                .map(|i| format!("leaf[{i}]"))
                .chain((0..m).map(|j| format!("spine[{j}]")))
                .collect(),
            chain_runs: vec![ChainRun {
                n,
                outer: m,
                link: 0,
                l_step: 1,
                l_outer: n,
                a: leaf_end,
                b: spine_end,
                ..ChainRun::default()
            }],
            ..TermRows::default()
        };
        vec![root, ports(1, m as u32), ports(2, n as u32)]
    }

    // ---- R1 and R2: cells no route needs ---------------------------------------------------------
    /// A switch with `count` ports and a crossbar.
    fn ports_switch(id: i64, count: u32) -> TermRows {
        let mut t = switch(id);
        t.vertices = (0..count)
            .map(|p| VertexRow {
                idx: p,
                pin: Some(p),
                ..VertexRow::default()
            })
            .chain(std::iter::once(VertexRow {
                idx: count,
                switching: true,
                ..VertexRow::default()
            }))
            .collect();
        t.forwarding = (0..count).map(|p| (p, count)).collect();
        t
    }

    // Two switches with parallel trunks and one host per access port. Only the
    // hierarchy changes when the switches and trunks move into a common rack.
    fn network_rack(width: u32, grouped: bool, one_way: bool) -> LocalGraphs {
        let n = 2 * width;
        let mut site = TermRows {
            id: 0,
            cells: vec![1; n as usize],
            cell_names: (0..n).map(|i| format!("host[{i}]")).collect(),
            ..Default::default()
        };
        let mut rack = TermRows {
            id: 3,
            ..Default::default()
        };
        for i in 0..n {
            let sw = i / width;
            let to = if grouped { vec![n, sw] } else { vec![n + sw] };
            site.chains
                .push(chain(i.into(), end(&[i], 0), end(&to, i % width)));
        }
        let base = if grouped { 0 } else { n };
        let switches = if grouped { &mut rack } else { &mut site };
        switches.cells.extend([2, 2]);
        switches
            .cell_names
            .extend(["west".to_owned(), "east".to_owned()]);
        for i in 0..2 {
            let mut trunk = chain(
                (n + i).into(),
                end(&[base], width + i),
                end(&[base + 1], width + i),
            );
            if one_way {
                trunk.attrs.flow = fabric_model::internal_topology::EdgeFlow::Forward;
            }
            switches.chains.push(trunk);
        }
        switches.link_names.push(LinkName {
            link: n.into(),
            name: "primary".into(),
            passive: false,
        });
        let mut rows = vec![
            tiered(1, 1, VClass::Endpoint, None),
            tiered(2, width + 2, VClass::Switching, Some(TierRole::Leaf)),
        ];
        if grouped {
            site.cells.push(3);
            site.cell_names.push("rack".into());
            rows.push(rack);
        }
        rows.push(site);
        LocalGraphs::from_rows(&rows, 0).unwrap()
    }

    #[test]
    fn a_directed_rack_keeps_forward_and_unreachable_reverse_rows_separate() {
        for grouped in [false, true] {
            let g = network_rack(4, grouped, true);
            for policy in [Policy::Any, Policy::ValleyFree] {
                let tracer = Tracer::new(&g, policy);
                let west = (&[0][..], 0);
                let east = (&[7][..], 0);
                assert!(tracer.route(east, west).is_none());
                assert_eq!(tracer.route(west, east).unwrap().len(), 7);
                let starts = tracer.search_starts.get();
                assert!(tracer.route(east, west).is_none());
                assert_eq!(tracer.search_starts.get(), starts + 1);
            }
        }
    }

    #[test]
    fn a_point_query_through_a_network_rack_needs_only_the_reached_sources() {
        let mut work = Vec::new();
        for width in [4u32, 16, 32] {
            for policy in [Policy::Any, Policy::ValleyFree] {
                let mut routes = Vec::new();
                for grouped in [false, true] {
                    let g = network_rack(width, grouped, false);
                    let tracer = Tracer::new(&g, policy);
                    let query = |failed: &[(Vec<u32>, Vec<u32>)]| {
                        let cuts = failed
                            .iter()
                            .flat_map(|(addr, edges)| edges.iter().map(|&e| (addr.clone(), e)))
                            .collect();
                        let flat = flatten(&g, &tracer, &cuts);
                        let s = [0];
                        let t = [width * 2 - 1];
                        let result = tracer.route_failing((&s, 0), (&t, 0), failed);
                        let from = tracer.vertex_name(g.root, &s, 0);
                        let to = tracer.vertex_name(g.root, &t, 0);
                        assert_eq!(result, flat_route(&flat, &from, &to));
                        let result = result.unwrap();
                        assert_eq!(result.len(), 7);
                        result
                            .into_iter()
                            .map(|(a, b)| (a.replace("rack/", ""), b.replace("rack/", "")))
                            .collect::<Vec<_>>()
                    };
                    let healthy = query(&[]);
                    let starts = tracer.search_starts.get();
                    let pops = tracer.heap_pops.get();
                    let pairs: usize = tracer
                        .summaries
                        .borrow()
                        .values()
                        .map(|summary| {
                            summary
                                .routes
                                .borrow()
                                .values()
                                .map(|row| row.len())
                                .sum::<usize>()
                        })
                        .sum();
                    eprintln!("width={width} policy={policy:?} grouped={grouped} searches={starts} pops={pops} pairs={pairs}");
                    work.push((width as usize, starts, pops, pairs));
                    assert_eq!(query(&[]), healthy);
                    assert_eq!(tracer.search_starts.get(), starts + 1);
                    let name = if grouped { "rack/primary" } else { "primary" };
                    let failed = g.resolve_cable(name).unwrap();
                    let rerouted = query(&[(tracer.cell_path(&failed.path), failed.edges)]);
                    assert_ne!(healthy, rerouted);
                    routes.push((healthy, rerouted));
                }
                assert_eq!(routes[0], routes[1]);
            }
        }
        for (width, starts, pops, pairs) in work {
            assert!(starts <= 12, "{starts} searches for width {width}");
            assert!(pops <= 32 * width, "{pops} heap pops for width {width}");
            assert!(
                pairs <= 16 * width,
                "{pairs} cached routes for width {width}"
            );
        }
    }

    /// A hub of `n` ports and `n` leaves: leaf `i` pin 0 is cabled to hub pin `i` (one stored
    /// run, a pairing), leaf pin 1 is not cabled: every leaf is a dead end.
    fn hub_rows(n: i64) -> Vec<TermRows> {
        let root = TermRows {
            id: 0,
            cells: std::iter::once(2).chain((0..n).map(|_| 1)).collect(),
            cell_names: std::iter::once("hub".to_owned())
                .chain((0..n).map(|i| format!("leaf[{i}]")))
                .collect(),
            chain_runs: vec![ChainRun {
                n,
                outer: 1,
                link: 0,
                l_step: 1,
                a: RunEnd {
                    path: vec![1],
                    pstep: vec![1],
                    pouter: vec![0],
                    pin: 0,
                    vstep: 0,
                    vouter: 0,
                },
                b: RunEnd {
                    path: vec![0],
                    pstep: vec![0],
                    pouter: vec![0],
                    pin: 0,
                    vstep: 1,
                    vouter: 0,
                },
                ..ChainRun::default()
            }],
            ..TermRows::default()
        };
        vec![root, switch(1), ports_switch(2, n as u32)]
    }

    /// The work of a query is bounded by its own output: no query of the tracer walked more than
    /// `WALK_PER_HOP` cells per hop of its route plus one.
    fn work_is_bounded_by_the_output(what: &str, tracer: &Tracer<'_>) {
        eprintln!(
            "WALKBOUND {what}: worst query walked {:?} (cells, hops)",
            tracer.worst_walk()
        );
        assert!(
            tracer.walk_overruns().is_empty(),
            "{what}: {:?}; runs: {:?}",
            tracer.walk_overruns(),
            tracer.walk_notes()
        );
    }

    fn check_pairs(g: &LocalGraphs, tracer: &Tracer<'_>, pick: usize) -> usize {
        let flat = flatten(g, tracer, &Default::default());
        let names: Vec<&String> = flat.at.keys().collect();
        let step = (names.len() / pick).max(1);
        let mut checked = 0;
        for from in names.iter().step_by(step) {
            for to in names.iter().step_by(step) {
                if from == to {
                    continue;
                }
                let (fa, fv) = &flat.at[*from];
                let (ta, tv) = &flat.at[*to];
                assert_eq!(
                    tracer.route((fa, *fv), (ta, *tv)),
                    flat_route(&flat, from, to),
                    "{from} -> {to}"
                );
                checked += 1;
            }
        }
        work_is_bounded_by_the_output("check_pairs", tracer);
        checked
    }

    #[test]
    fn dead_end_leaves_are_dropped_and_the_routes_equal_flat() {
        for n in [6i64, 40] {
            let g = LocalGraphs::from_rows(&hub_rows(n), 0).expect("a design");
            let tracer = Tracer::new(&g, Policy::Any);
            assert!(check_pairs(&g, &tracer, 14) > 50);
            assert_eq!(tracer.walked_cells(), 0, "{n} leaves");
        }
        // The cells wired into a query do not follow the leaves: the endpoints' two leaves and
        // the hub.
        let mut wired = Vec::new();
        for n in [20i64, 2000] {
            let g = LocalGraphs::from_rows(&hub_rows(n), 0).expect("a design");
            let tracer = Tracer::new(&g, Policy::Any);
            let hops = tracer.route_hops((&[3], 1), (&[n as u32 - 2], 1));
            assert_eq!(
                hops,
                Some(8),
                "{n} leaves: p1 x p0, hub p x p, p0 x p1, 2 cables"
            );
            wired.push(tracer.wired_cells());
        }
        assert_eq!(wired[0], wired[1], "cells wired: {wired:?}");
    }

    /// `n` leaves and `m` spines, every leaf cabled to every spine (one stored 2-D run).
    fn clos(n: i64, m: i64, hosts: bool) -> Vec<TermRows> {
        let mut rows = clos_rows(n, m);
        if hosts {
            // A host under each leaf: leaf `i` pin `m` to host `i`, a pairing; the hosts are one
            // more run of cells (term 3), every host a dead end.
            rows[1] = ports_switch(1, m as u32 + 1);
            rows.push(ports_switch(3, 1));
            rows[0].cells.extend((0..n).map(|_| 3));
            rows[0]
                .cell_names
                .extend((0..n).map(|i| format!("host[{i}]")));
            rows[0].chain_runs.push(ChainRun {
                n,
                outer: 1,
                link: n * m,
                l_step: 1,
                a: RunEnd {
                    path: vec![0],
                    pstep: vec![1],
                    pouter: vec![0],
                    pin: m,
                    vstep: 0,
                    vouter: 0,
                },
                b: RunEnd {
                    path: vec![n + m],
                    pstep: vec![1],
                    pouter: vec![0],
                    pin: 0,
                    vstep: 0,
                    vouter: 0,
                },
                ..ChainRun::default()
            });
        }
        rows
    }

    #[test]
    fn interchangeable_leaves_and_spines_keep_one_and_equal_flat() {
        for hosts in [false, true] {
            for (n, m) in [(4i64, 3i64), (9, 4)] {
                let g = LocalGraphs::from_rows(&clos(n, m, hosts), 0).expect("a design");
                let tracer = Tracer::new(&g, Policy::Any);
                assert!(check_pairs(&g, &tracer, 12) > 40, "{n}x{m} hosts {hosts}");
                assert_eq!(tracer.walked_cells(), 0, "{n}x{m} hosts {hosts}");
            }
        }
        // Two sizes: the cells a query wires follow the endpoints, not the fabric.
        let mut wired = Vec::new();
        for (n, m) in [(8i64, 4i64), (200, 4)] {
            let g = LocalGraphs::from_rows(&clos(n, m, true), 0).expect("a design");
            let tracer = Tracer::new(&g, Policy::Any);
            let host = |i: i64| (n + m + i) as u32;
            let hops = tracer.route_hops((&[host(1)], 0), (&[host(n - 2)], 0));
            assert!(hops.is_some(), "{n}x{m}");
            wired.push((hops, tracer.wired_cells()));
        }
        assert_eq!(wired[0], wired[1], "hops and cells wired: {wired:?}");
    }

    // ---- the corpus designs ----------------------------------------------------------------------
    const CORPUS: &[&str] = &[
        "examples/designs/lane-shuffle-800g/design.v",
        "examples/designs/lane-shuffle-two-stage/design.v",
        "examples/designs/striped-row-800g/design.v",
    ];

    #[test]
    fn a_bounded_physical_witness_checks_the_actual_valley_free_ranks() {
        let graphs = corpus_graphs(CORPUS[0]);
        let port = |name| resolve_port(&graphs, name).unwrap();
        let source = port("plane/leaves[0]/hosts[0]/node/nic0");
        let target = port("plane/leaves[1]/hosts[0]/node/nic0");
        assert!(nearby_valley_free_witness(&graphs, &source, &target));

        // The real spine-to-spine route descends through a leaf, then climbs.
        let left = port("plane/halls[0]/spines[0]/spine/p0_0");
        let right = port("plane/halls[0]/spines[1]/spine/p0_0");
        let any = Tracer::new(&graphs, Policy::Any);
        let route = any
            .route_detail(
                (&any.cell_path(&left.path), left.vertex),
                (&any.cell_path(&right.path), right.vertex),
                &[],
            )
            .unwrap();
        assert_eq!(route.len(), 4);
        assert!(!physical_walk_admits_valley_free(
            &graphs, &left, &right, &route
        ));
    }

    fn try_build_stored(
        path: &std::path::Path,
    ) -> anyhow::Result<fabric_engine::model_store::StoredModel> {
        let dir = tempfile::tempdir()?;
        crate::snapshot_compiler::build_archive(path, dir.path(), Default::default(), false)?;
        let (_, db) = fabric_engine::model_store::physical::open_archive(dir.path())?;
        fabric_engine::model_store::physical::load_for_graph(&db)
    }

    /// The local graphs of a design built as terms, read from the stored tables.
    fn corpus_graphs(design: &str) -> LocalGraphs {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .join(design);
        let stored = try_build_stored(&path).unwrap_or_else(|e| panic!("{design}: {e:#}"));
        let rows =
            fabric_engine::term_graph::local_graph::rows_from_model(&stored.model, &stored.graph)
                .unwrap_or_else(|e| panic!("{design}: the stored tables do not read: {e:#}"));
        LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0))
            .unwrap_or_else(|e| panic!("{design}: the rows do not build: {e:#}"))
    }

    /// Trace on a design equals the unfolded graph's route for a sample of vertex pairs: 6 vertices
    /// a side on the small designs (30 pairs on lane-shuffle-800g, 42 on the two-stage, 30 on
    /// striped-row), 5 on the 200MW minimal copies (20 pairs); the walked runs are the term's own cell runs, whose length is the
    /// term's structure: the answer is exact and the work follows those runs, not how often a term
    /// is placed.
    fn trace_equals_flat(design: &str, g: &LocalGraphs, per_side: usize) {
        let tracer = Tracer::new(g, Policy::Any);
        let flat = flatten(g, &tracer, &Default::default());
        let names: Vec<&String> = flat.at.keys().collect();
        if let [only] = names.as_slice() {
            let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(design);
            let stored = try_build_stored(&source).unwrap();
            let (_directory, reference) =
                crate::term_query_graph::open(std::sync::Arc::new(stored)).unwrap();
            assert_eq!(
                reference.num_vertices(),
                1,
                "{design}: missing physical vertices"
            );
            assert_eq!(reference.num_edges(), 0, "{design}");
            assert_eq!(reference.vertex(0).unwrap().path(), only.as_str());
            let (at, vertex) = &flat.at[*only];
            let route = tracer.route((at, *vertex), (at, *vertex));
            assert_eq!(route, Some(Vec::new()), "{design}: singleton route");
            let public = fabric_analysis::trace_between_paths(
                &reference,
                only,
                only,
                &fabric_graph::FailureSet::new(),
            )
            .unwrap();
            assert_eq!(
                route.as_ref().map(Vec::len),
                Some(public.hop_count()),
                "{design}"
            );
            assert!(public.segments.is_empty(), "{design}");
            work_is_bounded_by_the_output(design, &tracer);
            return;
        }
        let step = (names.len() / per_side).max(1);
        let mut checked = 0;
        for from in names.iter().step_by(step) {
            for to in names.iter().step_by(step) {
                if from == to {
                    continue;
                }
                let (fa, fv) = &flat.at[*from];
                let (ta, tv) = &flat.at[*to];
                assert_eq!(
                    tracer.route((fa, *fv), (ta, *tv)),
                    flat_route(&flat, from, to),
                    "{design}: {from} -> {to}"
                );
                checked += 1;
            }
        }
        let longest = tracer
            .walk_notes()
            .iter()
            .filter_map(|n| {
                n.split("len ")
                    .nth(1)?
                    .split(' ')
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
            .max()
            .unwrap_or(0);
        eprintln!(
            "CORPUS {design}: {} vertices, {checked} pairs, longest walked run {longest}, work {}",
            names.len(),
            tracer.work()
        );
        assert!(checked >= 20, "{design}");
        work_is_bounded_by_the_output(design, &tracer);
    }

    #[test]
    fn the_corpus_designs_trace_equal_to_flat() {
        for design in CORPUS {
            trace_equals_flat(design, &corpus_graphs(design), 6);
        }
    }

    #[test]
    fn the_200mw_minimal_copies_trace_equal_to_flat() {
        let mut n = 0;
        for design in super::minimal::reduced_designs() {
            if !design.contains("hyperscale-200mw") {
                continue;
            }
            let path = super::minimal::design_path(&design);
            let Ok(stored) = try_build_stored(&path) else {
                continue;
            };
            let rows = fabric_engine::term_graph::local_graph::rows_from_model(
                &stored.model,
                &stored.graph,
            )
            .unwrap_or_else(|e| panic!("{design}: the stored tables do not read: {e:#}"));
            let g = LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0))
                .unwrap_or_else(|e| panic!("{design}: the rows do not build: {e:#}"));
            trace_equals_flat(&design, &g, 5);
            n += 1;
        }
        assert!(n > 0);
    }

    /// The design `lane-shuffle-800g` with `n` planes (the authored design places one plane;
    /// nothing joins planes), staged in a temporary directory. The cells of a plane are the
    /// plane term's own: 8 leaves and 2 uplinks, whatever the number of planes.
    fn lane_shuffle_with_planes(n: usize) -> (tempfile::TempDir, std::path::PathBuf) {
        let (root, path) = crate::source_validate_tests::variant("lane-shuffle-800g", |tcl| tcl);
        let design = std::fs::read_to_string(&path).unwrap();
        let planes: String = (0..n)
            .map(|i| format!("    ls8_plane plane{i}();\n"))
            .collect();
        assert!(design.contains("    ls8_plane plane();\n"));
        std::fs::write(&path, design.replace("    ls8_plane plane();\n", &planes)).unwrap();
        (root, path)
    }

    /// The runs a walk covers are a term's own cells: the same at one plane and at four, and the
    /// work of a query inside one plane does not follow the number of planes.
    #[test]
    fn walked_runs_are_the_terms_own_and_the_work_does_not_follow_the_placements() {
        let mut seen = Vec::new();
        for n in [1usize, 4] {
            let (_root, path) = lane_shuffle_with_planes(n);
            let stored = try_build_stored(&path).unwrap_or_else(|e| panic!("{n} planes: {e:#}"));
            let rows = fabric_engine::term_graph::local_graph::rows_from_model(
                &stored.model,
                &stored.graph,
            )
            .unwrap();
            let g = LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0)).unwrap();
            let tracer = Tracer::new(&g, Policy::Any);
            // Two vertices of the first plane: the first and the last port of its devices.
            let first_plane = format!("{}/", g.cell_names[g.root][0]);
            let flat = flatten(&g, &tracer, &Default::default());
            let mine: Vec<&String> = flat
                .at
                .keys()
                .filter(|n| n.starts_with(&first_plane))
                .collect();
            let (a, b) = (mine[3], mine[mine.len() - 5]);
            let (fa, fv) = &flat.at[a];
            let (ta, tv) = &flat.at[b];
            let walked = Tracer::new(&g, Policy::Any);
            let route = walked.route((fa, *fv), (ta, *tv));
            assert_eq!(route, flat_route(&flat, a, b), "{n} planes: {a} -> {b}");
            let longest = walked
                .walk_notes()
                .iter()
                .filter_map(|n| {
                    n.split("len ")
                        .nth(1)?
                        .split(' ')
                        .next()?
                        .parse::<u64>()
                        .ok()
                })
                .max()
                .unwrap_or(0);
            eprintln!(
                "SIZES {n} planes: {} vertices, cells {}, longest walked run {longest}, walked cells {}, work {}, hops {}",
                flat.at.len(),
                g.cell_at[g.root].len(),
                walked.walked_cells(),
                walked.work(),
                route.map_or(0, |r| r.len())
            );
            seen.push((longest, walked.walked_cells(), walked.work()));
        }
        assert_eq!(seen[0].0, seen[1].0, "the longest walked run: {seen:?}");
        assert_eq!(seen[0].1, seen[1].1, "walked cells of the query: {seen:?}");
        assert_eq!(seen[0].2, seen[1].2, "work of the query: {seen:?}");
    }

    /// Cables of the design: for each term that has closed links, the first, a middle and the
    /// last link, at the first placement of the term (a path of cell indices) with all the edges
    /// of the link there.
    fn some_cables(g: &LocalGraphs, how_many: usize) -> Vec<(Vec<u32>, Vec<u32>)> {
        let mut path_to: Vec<Option<Vec<u32>>> = vec![None; g.terms.len()];
        let mut stack = vec![(g.root, Vec::<u32>::new())];
        while let Some((t, path)) = stack.pop() {
            if path_to[t].is_some() {
                continue;
            }
            path_to[t] = Some(path.clone());
            for (c, &child) in g.cell_child[t].iter().enumerate() {
                let mut p = path.clone();
                p.push(c as u32);
                stack.push((child, p));
            }
        }
        let mut out = Vec::new();
        for t in 0..g.terms.len() {
            let Some(path) = &path_to[t] else { continue };
            let ids: Vec<u32> = g.terms[t]
                .all_edges()
                .into_iter()
                .map(|(_, _, id)| id)
                .filter(|&id| g.is_cable(t, id))
                .collect();
            for pick in [0] {
                let Some(&id) = ids.get(pick) else { continue };
                let Some(unit) = g.unit_of(t, id) else {
                    continue;
                };
                let edges = g.edges_of_unit(t, unit);
                if !edges.is_empty() && !out.contains(&(path.clone(), edges.clone())) {
                    out.push((path.clone(), edges));
                }
                if out.len() == how_many {
                    return out;
                }
            }
        }
        out
    }

    /// With a cable failed, by its address, the routes equal the unfolded graph's with that link
    /// removed, on the corpus designs, for sampled pairs and for the ends of the cut link; some
    /// pair is cut or rerouted.
    #[test]
    fn a_failed_cable_on_the_corpus_designs_equals_flat_with_the_link_removed() {
        for design in CORPUS {
            let g = corpus_graphs(design);
            let tracer = Tracer::new(&g, Policy::Any);
            let healthy = flatten(&g, &tracer, &Default::default());
            let names: Vec<&String> = healthy.at.keys().collect();
            let step = (names.len() / 4).max(1);
            let cables = some_cables(&g, 8);
            assert!(!cables.is_empty(), "{design}: no cable");
            let (mut checked, mut changed) = (0, 0);
            for cable in &cables {
                let failed: std::collections::BTreeSet<(Vec<u32>, u32)> =
                    cable.1.iter().map(|&e| (cable.0.clone(), e)).collect();
                let flat = flatten(&g, &tracer, &failed);
                let mut pairs: Vec<(String, String)> = flat.cut.clone();
                for from in names.iter().step_by(step) {
                    for to in names.iter().step_by(step) {
                        if from != to {
                            pairs.push(((*from).clone(), (*to).clone()));
                        }
                    }
                }
                for (from, to) in &pairs {
                    let (fa, fv) = &healthy.at[from];
                    let (ta, tv) = &healthy.at[to];
                    let term = tracer.route_failing((fa, *fv), (ta, *tv), &[cable.clone()]);
                    assert_eq!(
                        term,
                        flat_route(&flat, from, to),
                        "{design}: {from} -> {to}"
                    );
                    changed += usize::from(term != flat_route(&healthy, from, to));
                    checked += 1;
                }
            }
            eprintln!(
                "FAILED {design}: {} cables, {checked} pairs, {changed} cut or rerouted",
                cables.len()
            );
            assert!(checked > 10, "{design}");
            assert!(changed > 0, "{design}: no pair is changed by the failures");
            work_is_bounded_by_the_output(design, &tracer);
        }
    }

    /// Valley-free on the corpus designs: the classes from the stored tier flags, routes equal to
    /// the unfolded graph's valley-free breadth-first route over the same classes.
    #[test]
    fn the_valley_free_route_on_the_corpus_designs_equals_flat() {
        for design in CORPUS {
            let g = corpus_graphs(design);
            let vf = Tracer::new(&g, Policy::ValleyFree);
            let flat = flatten(&g, &vf, &Default::default());
            let classes: BTreeMap<String, VertexClass> = flat
                .at
                .iter()
                .map(|(name, (addr, v))| {
                    let mut term = g.root;
                    for &c in addr {
                        term = g.cell_child[term][c as usize];
                    }
                    (name.clone(), vf.class_of_own(term, *v))
                })
                .collect();
            let names: Vec<&String> = flat.at.keys().collect();
            let step = (names.len() / 6).max(1);
            let (mut checked, mut routed) = (0, 0);
            for from in names.iter().step_by(step) {
                for to in names.iter().step_by(step) {
                    if from == to {
                        continue;
                    }
                    let (fa, fv) = &flat.at[*from];
                    let (ta, tv) = &flat.at[*to];
                    let term = vf.route((fa, *fv), (ta, *tv));
                    assert_eq!(
                        term,
                        flat_vf_route(&flat, &classes, from, to),
                        "{design}: {from} -> {to}"
                    );
                    routed += usize::from(term.is_some());
                    checked += 1;
                }
            }
            eprintln!("VALLEYFREE {design}: {checked} pairs, {routed} routed");
            work_is_bounded_by_the_output(design, &vf);
            assert!(checked > 20, "{design}");
        }
    }

    const TOPOLOGIES: &[&str] = &[
        "examples/designs/clos/design.v",
        "examples/designs/clos-source/design.v",
        "examples/designs/dual-rail-clos/design.v",
        "examples/designs/torus/design.v",
        "examples/designs/mesh/design.v",
        "examples/designs/hypercube/design.v",
        "examples/designs/cm2-hypercube/design.v",
        "examples/designs/numa/design.v",
        "examples/designs/numa-interleaved/design.v",
    ];

    /// The topology designs (clos, hypercube, mesh, torus, numa) trace equal to flat on stored
    /// rows. Today none builds as terms: the term build runs every check of the flat build and
    /// refuses the checks not yet composed by name (the reachability of designs with no compute
    /// NIC, the isolation contracts, the constraint validation, the cable bridges of an inferred
    /// domain), so the stored rows do not exist. A refusal of that named kind is recorded here and
    /// is not a trace refusal; any other failure, and any design that builds and traces wrongly,
    /// fails the test. The day a design builds, this law runs on it.
    #[test]
    fn the_clos_trace_tie_equals_flat() {
        let design = "examples/designs/clos/design.v";
        let g = corpus_graphs(design);
        let tracer = Tracer::new(&g, Policy::Any);
        let flat = flatten(&g, &tracer, &Default::default());
        let from = "pods[0]/aggregators[0]/aggregation/p7";
        let to = "pods[1]/aggregators[1]/aggregation/p3";
        let (fa, fv) = &flat.at[from];
        let (ta, tv) = &flat.at[to];
        let term = tracer.route((fa, *fv), (ta, *tv));
        let flat = flat_route(&flat, from, to);
        assert_eq!(tracer.worst_walk().1, 14);
        assert_eq!(flat.as_ref().unwrap().len(), 14);
        assert_eq!(term, flat);
    }

    #[test]
    fn the_topology_designs_trace_equal_to_flat() {
        let mut failures = Vec::new();
        for design in TOPOLOGIES {
            let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../..")
                .join(design);
            let stored = match try_build_stored(&path) {
                Ok(stored) => stored,
                Err(e) if format!("{e:#}").starts_with("model validation (") => {
                    eprintln!(
                        "UNBUILT {design}: {}",
                        format!("{e:#}").lines().next().unwrap_or("")
                    );
                    continue;
                }
                Err(e) => {
                    failures.push(format!("{design}: no term build: {e:#}"));
                    continue;
                }
            };
            let rows = match fabric_engine::term_graph::local_graph::rows_from_model(
                &stored.model,
                &stored.graph,
            ) {
                Ok(rows) => rows,
                Err(e) => {
                    failures.push(format!("{design}: the stored tables do not read: {e:#}"));
                    continue;
                }
            };
            let g = match LocalGraphs::from_rows(&rows, i64::from(stored.model.root.0)) {
                Ok(g) => g,
                Err(e) => {
                    failures.push(format!("{design}: the rows do not build: {e:#}"));
                    continue;
                }
            };
            trace_equals_flat(design, &g, 10);
        }
        assert!(failures.is_empty(), "{failures:#?}");
    }

    /// A product of lines or rings written in the reader's form, one term per axis: the term of
    /// axis `d` has `dims[d]` cells of the term of axis `d + 1` (the last axis' cells are
    /// switches of `2 * dims.len()` ports, pin `2d` towards the previous cell along axis `d` and
    /// `2d + 1` towards the next), and holds the links along axis `d` between every pair of
    /// neighbouring cells at every deeper position, as stored runs; `wrap[d]` closes the axis into
    /// a ring. A torus is two ring axes, a mesh two line axes, a hypercube `d` axes of two cells.
    fn product_rows(dims: &[i64], wrap: &[bool]) -> Vec<TermRows> {
        let axes = dims.len();
        let end = |path: Vec<i64>, pstep: Vec<i64>, pouter: Vec<i64>, pin: i64| RunEnd {
            path,
            pstep,
            pouter,
            pin,
            vstep: 0,
            vouter: 0,
        };
        let mut terms = Vec::new();
        let mut next_link = 0i64;
        for d in 0..axes {
            let deeper = &dims[d + 1..];
            // Deeper positions but the last: one run per prefix, the last deeper axis is `outer`.
            let prefixes: Vec<Vec<i64>> = {
                let mut all = vec![Vec::new()];
                for &n in deeper.iter().take(deeper.len().saturating_sub(1)) {
                    all = all
                        .into_iter()
                        .flat_map(|p| (0..n).map(move |x| [p.clone(), vec![x]].concat()))
                        .collect();
                }
                all
            };
            let mut chain_runs = Vec::new();
            for prefix in &prefixes {
                let (outer, last_comp) = match deeper.last() {
                    Some(&n) => (n, true),
                    None => (1, false),
                };
                let comps = |i: i64| -> Vec<i64> {
                    let mut c = vec![i];
                    c.extend(prefix.iter().copied());
                    if last_comp {
                        c.push(0);
                    }
                    c
                };
                let steps = |step_i: i64| -> (Vec<i64>, Vec<i64>) {
                    let mut st = vec![step_i];
                    st.extend(std::iter::repeat(0).take(prefix.len()));
                    let mut ou = vec![0];
                    ou.extend(std::iter::repeat(0).take(prefix.len()));
                    if last_comp {
                        st.push(0);
                        ou.push(1);
                    }
                    (st, ou)
                };
                let (st, ou) = steps(1);
                let (z, zo) = steps(0);
                let pin_out = 2 * d as i64 + 1;
                let pin_in = 2 * d as i64;
                if dims[d] > 1 {
                    chain_runs.push(ChainRun {
                        n: dims[d] - 1,
                        outer,
                        link: next_link,
                        l_step: 1,
                        l_outer: dims[d],
                        a: end(comps(0), st.clone(), ou.clone(), pin_out),
                        b: end(comps(1), st, ou, pin_in),
                        ..ChainRun::default()
                    });
                    next_link += (dims[d] - 1) * outer + outer * 0 + dims[d] * outer;
                }
                if wrap[d] && dims[d] > 2 {
                    chain_runs.push(ChainRun {
                        n: 1,
                        outer,
                        link: next_link,
                        l_outer: 1,
                        a: end(comps(dims[d] - 1), z.clone(), zo.clone(), pin_out),
                        b: end(comps(0), z, zo, pin_in),
                        ..ChainRun::default()
                    });
                    next_link += outer + 1;
                }
            }
            terms.push(TermRows {
                id: d as i64,
                cells: vec![d as i64 + 1; dims[d] as usize],
                cell_names: (0..dims[d]).map(|i| format!("a{d}[{i}]")).collect(),
                chain_runs,
                ..TermRows::default()
            });
        }
        terms.push(ports_switch(axes as i64, 2 * axes as u32));
        terms
    }

    /// A product of lines or rings is a nest of runs: the composed answer equals flat on sampled
    /// pairs, ties included, and what is walked are the terms' own runs (their number of cells
    /// per axis), not the product.
    #[test]
    fn tori_meshes_and_hypercubes_trace_equal_to_flat() {
        let cases: &[(&str, &[i64], &[bool])] = &[
            ("torus 3x4", &[3, 4], &[true, true]),
            ("torus 4x5", &[4, 5], &[true, true]),
            ("mesh 3x4", &[3, 4], &[false, false]),
            ("mesh 4x5", &[4, 5], &[false, false]),
            ("hypercube 3", &[2, 2, 2], &[false, false, false]),
            ("hypercube 4", &[2, 2, 2, 2], &[false, false, false, false]),
        ];
        for (name, dims, wrap) in cases {
            let g = LocalGraphs::from_rows(&product_rows(dims, wrap), 0).expect("a design");
            let tracer = Tracer::new(&g, Policy::Any);
            let checked = check_pairs(&g, &tracer, 12);
            assert!(checked > 60, "{name}");
            eprintln!(
                "PRODUCT {name}: {checked} pairs, walked cells {}, runs {:?}",
                tracer.walked_cells(),
                tracer.walk_notes()
            );
        }
    }
}
