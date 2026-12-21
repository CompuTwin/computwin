//! Per-plane connectivity and single-element failure analysis (RT-ARCH-742, slice B; design
//! sections 4.2 and 4.3). The module is topology-agnostic: switches, endpoints and link elements
//! are dense indices, so a test can drive it with small hand-made graphs and compare it with an
//! independent transitive closure.
//!
//! A plane is a set of links. An endpoint is never a transit vertex: two endpoints are connected in
//! a plane when a switch of the plane that one attaches to reaches a switch the other attaches to
//! through switch-to-switch links of the plane. Endpoints are grouped into signature classes (their
//! connected-component sets per plane); the connected-plane count of a pair is read from the class
//! pair, never from the pair.
//!
//! Single failures. A switch or a link element (cable, assembly or lane) that belongs to one plane
//! whose endpoints each attach to one switch is judged from one Tarjan decomposition of that plane
//! (articulation vertices of the plane graph with link vertices, and of a second graph with one
//! vertex per multi-link element), annotated with per-class endpoint counts by discovery-time
//! intervals: linear in V + E for all elements, no recomputation per element. An element that
//! belongs to several planes, a plane with a multi-homed endpoint, or an element that is not a
//! star of links, is evaluated by recomputing the components of the touched planes only, and only
//! when the decomposition says it can separate something; `Resilience::recomputes` counts those.
use std::collections::{BTreeMap, BTreeSet, HashMap};

mod attachments;
mod sparse_attachments;
mod switch_cuts;
mod transit_forests;

thread_local! {
    static DENSE_FAILURE_LINKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static ATTACHMENT_FAILURE_FOLDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SPARSE_ATTACHMENT_EVALUATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SPARSE_ATTACHMENT_PATTERNS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SPARSE_SWITCH_EVALUATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static INTACT_TRANSIT_EVALUATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Route rows the calling thread has revisited to recompute connectivity after cuts.
#[doc(hidden)]
pub fn dense_failure_link_visits() -> usize {
    DENSE_FAILURE_LINKS.with(std::cell::Cell::get)
}

/// Distinct repeated attachment losses judged through the joint fold on this thread.
#[doc(hidden)]
pub fn attachment_failure_folds() -> usize {
    ATTACHMENT_FAILURE_FOLDS.with(std::cell::Cell::get)
}

/// Attachment candidates evaluated from the changed endpoint signatures.
#[doc(hidden)]
pub fn sparse_attachment_evaluations() -> usize {
    SPARSE_ATTACHMENT_EVALUATIONS.with(std::cell::Cell::get)
}

/// Distinct changed attachment signatures evaluated for an endpoint class.
#[doc(hidden)]
pub fn sparse_attachment_patterns() -> usize {
    SPARSE_ATTACHMENT_PATTERNS.with(std::cell::Cell::get)
}

#[doc(hidden)]
pub fn sparse_switch_evaluations() -> usize {
    SPARSE_SWITCH_EVALUATIONS.with(std::cell::Cell::get)
}

/// Transit candidates that retain an intact spanning forest in their switch components.
#[doc(hidden)]
pub fn intact_transit_evaluations() -> usize {
    INTACT_TRANSIT_EVALUATIONS.with(std::cell::Cell::get)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum End {
    Switch(u32),
    Endpoint(u32),
}

/// One link of a plane: its two ends and the link elements (cables, assemblies, lanes) whose loss
/// takes the link down.
#[derive(Clone, Debug)]
pub struct Link {
    pub a: End,
    pub b: End,
    pub elements: Vec<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Failing {
    Switch(u32),
    Element(u32),
}

pub struct Net {
    pub switches: usize,
    pub endpoints: usize,
    pub elements: usize,
    /// Endpoints whose pairs the contract judges.
    pub judged: Vec<bool>,
    pub planes: Vec<Vec<Link>>,
}

#[derive(Clone, Copy, Debug)]
pub struct Params {
    /// The effective minimum connected planes (1 when the contract names none).
    pub min_planes: u32,
    /// Evaluate every element by recomputation (the oracle's reference path).
    pub force_recompute: bool,
    /// Test-only mutant: the bridge decomposition over-counts the pairs one cut separates by one.
    #[doc(hidden)]
    pub broken_bridge_count: bool,
}

/// Pairs connected in exactly `connected` planes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairGroup {
    pub connected: u32,
    pub pairs: u64,
    pub sample: (u32, u32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    pub failing: Failing,
    /// Planes the element is in.
    pub planes: Vec<usize>,
    /// Pairs that lose at least one plane.
    pub pairs_affected: u64,
    /// Pairs that lose `lost` planes, by `lost`.
    pub pairs_by_lost: BTreeMap<u32, u64>,
    /// Pairs that were connected in at least `min_planes` planes and are left in fewer.
    pub pairs_below_min: u64,
    pub max_lost: u32,
    /// A pair that loses `max_lost` planes, the planes it loses and the planes it keeps.
    pub sample: (u32, u32),
    pub planes_lost: Vec<usize>,
    pub remaining: Vec<usize>,
    /// Every pair it separates contains one endpoint: its loss is that endpoint's own fate.
    pub local: bool,
    /// A pair below the minimum after the failure, when there is one.
    pub below_sample: Option<(u32, u32)>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Resilience {
    pub judged_endpoints: u64,
    pub pairs: u64,
    pub classes: usize,
    pub min_connected: u32,
    pub max_connected: u32,
    /// Pairs below `min_planes`, grouped by connected count.
    pub below_min: Vec<PairGroup>,
    pub cuts: Vec<Cut>,
    pub recomputes: usize,
}

type Sets = Vec<Vec<u32>>;

fn intersects(a: &[u32], b: &[u32]) -> bool {
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            std::cmp::Ordering::Equal => return true,
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
        }
    }
    false
}

fn pairs_of(n: u64) -> u64 {
    n * n.saturating_sub(1) / 2
}

struct PlaneIdx<'a> {
    links: &'a [Link],
    /// Endpoint -> distinct switches it attaches to.
    simple: bool,
    /// At most one route from each endpoint to any switch in this plane.
    unique_attachments: bool,
    switches: BTreeSet<u32>,
    by_element: BTreeMap<u32, Vec<usize>>,
}

impl<'a> PlaneIdx<'a> {
    fn new(links: &'a [Link]) -> Self {
        let mut attach: HashMap<u32, BTreeSet<u32>> = HashMap::new();
        let mut switches = BTreeSet::new();
        let mut by_element: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        let mut unique_attachments = true;
        for (i, link) in links.iter().enumerate() {
            for end in [link.a, link.b] {
                if let End::Switch(s) = end {
                    switches.insert(s);
                }
            }
            match (link.a, link.b) {
                (End::Endpoint(e), End::Switch(s)) | (End::Switch(s), End::Endpoint(e)) => {
                    let landings = attach.entry(e).or_default();
                    unique_attachments &= landings.is_empty();
                    landings.insert(s);
                }
                _ => {}
            }
            for &x in &link.elements {
                by_element.entry(x).or_default().push(i);
            }
        }
        let simple = attach.values().all(|s| s.len() <= 1);
        Self {
            links,
            simple,
            unique_attachments,
            switches,
            by_element,
        }
    }
}

fn find(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        parent[x as usize] = parent[parent[x as usize] as usize];
        x = parent[x as usize];
    }
    x
}

/// Connected-component sets of every endpoint in a plane with some links or one switch removed.
fn plane_sets(
    plane: &PlaneIdx<'_>,
    net: &Net,
    dead_link: &dyn Fn(usize) -> bool,
    dead_switch: Option<u32>,
) -> Sets {
    let alive = |i: usize, link: &Link| {
        !dead_link(i)
            && ![link.a, link.b]
                .iter()
                .any(|e| matches!(e, End::Switch(s) if Some(*s) == dead_switch))
    };
    let mut parent = switch_components(plane, net.switches, &alive);
    let mut sets: Sets = vec![Vec::new(); net.endpoints];
    for (i, link) in plane.links.iter().enumerate() {
        if let (End::Endpoint(e), End::Switch(s)) | (End::Switch(s), End::Endpoint(e)) =
            (link.a, link.b)
        {
            if alive(i, link) {
                let c = find(&mut parent, s);
                if !sets[e as usize].contains(&c) {
                    sets[e as usize].push(c);
                }
            }
        }
    }
    for s in &mut sets {
        s.sort_unstable();
    }
    sets
}

fn switch_components(
    plane: &PlaneIdx<'_>,
    switches: usize,
    alive: &dyn Fn(usize, &Link) -> bool,
) -> Vec<u32> {
    let mut parent: Vec<u32> = (0..switches as u32).collect();
    for (i, link) in plane.links.iter().enumerate() {
        if let (End::Switch(a), End::Switch(b)) = (link.a, link.b) {
            if alive(i, link) {
                let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                if ra != rb {
                    parent[ra as usize] = rb;
                }
            }
        }
    }
    parent
}

/// A Tarjan decomposition of one graph with weighted (class-labelled) vertices.
struct Dec {
    disc: Vec<u32>,
    last: Vec<u32>,
    parent: Vec<u32>,
    sep: Vec<Vec<u32>>,
    root: Vec<u32>,
    /// Per class, the discovery times of its endpoint vertices, sorted.
    times: Vec<Vec<u32>>,
    endpoint_at: HashMap<u32, u32>,
}

const NONE: u32 = u32::MAX;

/// The first two members in endpoint order suffice for names and locality.
#[derive(Clone, Copy, Default)]
struct Members {
    count: u64,
    first: u32,
    second: u32,
}

impl Members {
    fn push(&mut self, endpoint: u32) {
        match self.count {
            0 => self.first = endpoint,
            1 => self.second = endpoint,
            _ => {}
        }
        self.count += 1;
    }
}

struct FailureGroup {
    class: u32,
    after: Vec<Vec<u32>>,
    members: Members,
    changed: bool,
}

/// Discovery intervals and separating children in the routed graph's edge
/// order. Branch templates use this same ordering to preserve cut witnesses.
pub(crate) struct OrderedCuts {
    pub(crate) disc: Vec<u32>,
    pub(crate) last: Vec<u32>,
    pub(crate) parent: Vec<u32>,
    pub(crate) sep: Vec<Vec<u32>>,
    pub(crate) root: Vec<u32>,
}

pub(crate) fn ordered_cuts(adj: &[Vec<u32>], first: usize) -> OrderedCuts {
    let n = adj.len();
    let mut disc = vec![NONE; n];
    let mut low = vec![0u32; n];
    let mut last = vec![0u32; n];
    let mut parent = vec![NONE; n];
    let mut sep: Vec<Vec<u32>> = vec![Vec::new(); n];
    let mut root = vec![NONE; n];
    let mut timer = 0u32;
    for r in (first..n).take(1).chain(0..n) {
        if disc[r] != NONE {
            continue;
        }
        let mut stack: Vec<(u32, usize)> = vec![(r as u32, 0)];
        disc[r] = timer;
        low[r] = timer;
        timer += 1;
        root[r] = r as u32;
        while let Some(&mut (v, ref mut next)) = stack.last_mut() {
            let vu = v as usize;
            if let Some(&w) = adj[vu].get(*next) {
                *next += 1;
                let wu = w as usize;
                if disc[wu] == NONE {
                    disc[wu] = timer;
                    low[wu] = timer;
                    timer += 1;
                    parent[wu] = v;
                    root[wu] = r as u32;
                    stack.push((w, 0));
                } else if w != parent[vu] {
                    low[vu] = low[vu].min(disc[wu]);
                }
            } else {
                stack.pop();
                last[vu] = timer - 1;
                let p = parent[vu];
                if p != NONE {
                    let pu = p as usize;
                    low[pu] = low[pu].min(low[vu]);
                    if low[vu] >= disc[pu] {
                        sep[pu].push(v);
                    }
                }
            }
        }
    }
    OrderedCuts {
        disc,
        last,
        parent,
        sep,
        root,
    }
}

fn decompose(adj: &[Vec<u32>], weight: &[Option<(u32, u32)>], classes: usize) -> Dec {
    let OrderedCuts {
        disc,
        last,
        parent,
        sep,
        root,
    } = ordered_cuts(adj, 0);
    let mut times = vec![Vec::new(); classes.max(1)];
    let mut endpoint_at = HashMap::new();
    for (v, w) in weight.iter().enumerate() {
        if let Some((class, endpoint)) = w {
            times[*class as usize].push(disc[v]);
            endpoint_at.insert(disc[v], *endpoint);
        }
    }
    for t in &mut times {
        t.sort_unstable();
    }
    Dec {
        disc,
        last,
        parent,
        sep,
        root,
        times,
        endpoint_at,
    }
}

fn count_in(times: &[u32], from: u32, to: u32) -> u64 {
    (times.partition_point(|&t| t <= to) - times.partition_point(|&t| t < from)) as u64
}

/// What one failing vertex of a decomposition separates.
struct Split {
    /// Per part, the (class, endpoints) it holds; empty parts are dropped.
    parts: Vec<Vec<(u32, u64)>>,
    /// Per part, a way to find its first endpoint of a class.
    shapes: Vec<Shape>,
}

enum Shape {
    Interval(u32, u32),
    Rest {
        from: u32,
        to: u32,
        holes: Vec<(u32, u32)>,
    },
}

fn split_at(dec: &Dec, v: u32, comp_classes: &mut HashMap<u32, Vec<(u32, u64)>>) -> Split {
    let vu = v as usize;
    let r = dec.root[vu];
    let (rfrom, rto) = (dec.disc[r as usize], dec.last[r as usize]);
    let classes = comp_classes.entry(r).or_insert_with(|| {
        (0..dec.times.len() as u32)
            .filter_map(|c| {
                let n = count_in(&dec.times[c as usize], rfrom, rto);
                (n > 0).then_some((c, n))
            })
            .collect()
    });
    let classes = classes.clone();
    let mut parts = Vec::new();
    let mut shapes = Vec::new();
    let mut inside: HashMap<u32, u64> = HashMap::new();
    let mut holes = Vec::new();
    for &w in &dec.sep[vu] {
        let (from, to) = (dec.disc[w as usize], dec.last[w as usize]);
        let part: Vec<(u32, u64)> = classes
            .iter()
            .filter_map(|&(c, _)| {
                let n = count_in(&dec.times[c as usize], from, to);
                (n > 0).then_some((c, n))
            })
            .collect();
        holes.push((from, to));
        for &(c, n) in &part {
            *inside.entry(c).or_default() += n;
        }
        if !part.is_empty() {
            parts.push(part);
            shapes.push(Shape::Interval(from, to));
        }
    }
    if dec.parent[vu] != NONE {
        let rest: Vec<(u32, u64)> = classes
            .iter()
            .filter_map(|&(c, n)| {
                let m = n - inside.get(&c).copied().unwrap_or(0);
                (m > 0).then_some((c, m))
            })
            .collect();
        if !rest.is_empty() {
            parts.push(rest);
            shapes.push(Shape::Rest {
                from: rfrom,
                to: rto,
                holes,
            });
        }
    }
    Split { parts, shapes }
}

impl Split {
    fn first(&self, dec: &Dec, part: usize, class: u32) -> Option<u32> {
        let times = &dec.times[class as usize];
        let (from, to, holes): (u32, u32, &[(u32, u32)]) = match &self.shapes[part] {
            Shape::Interval(a, b) => (*a, *b, &[]),
            Shape::Rest { from, to, holes } => (*from, *to, holes),
        };
        let mut i = times.partition_point(|&t| t < from);
        while i < times.len() && times[i] <= to {
            let t = times[i];
            if !holes.iter().any(|&(a, b)| t >= a && t <= b) {
                return dec.endpoint_at.get(&t).copied();
            }
            i += 1;
        }
        None
    }
}

struct Built {
    dec: Dec,
    /// Failing element -> its vertex.
    vertex: HashMap<Failing, u32>,
}

pub struct Analyzer<'a> {
    net: &'a Net,
    params: Params,
    plane_idx: Vec<PlaneIdx<'a>>,
    base: Vec<Sets>,
    class_of: Vec<u32>,
    class_sig: Vec<Vec<Vec<u32>>>,
    class_members: Vec<Vec<u32>>,
    conn: std::cell::RefCell<HashMap<(u32, u32), u32>>,
}

impl<'a> Analyzer<'a> {
    pub fn new(net: &'a Net, params: Params) -> Self {
        let plane_idx: Vec<PlaneIdx<'a>> = net.planes.iter().map(|l| PlaneIdx::new(l)).collect();
        let base: Vec<Sets> = plane_idx
            .iter()
            .map(|p| plane_sets(p, net, &|_| false, None))
            .collect();
        let mut by_sig: BTreeMap<Vec<Vec<u32>>, Vec<u32>> = BTreeMap::new();
        for e in 0..net.endpoints {
            if !net.judged[e] {
                continue;
            }
            let sig: Vec<Vec<u32>> = base.iter().map(|b| b[e].clone()).collect();
            by_sig.entry(sig).or_default().push(e as u32);
        }
        let mut class_of = vec![NONE; net.endpoints];
        let mut class_sig = Vec::new();
        let mut class_members = Vec::new();
        for (sig, members) in by_sig {
            for &e in &members {
                class_of[e as usize] = class_sig.len() as u32;
            }
            class_sig.push(sig);
            class_members.push(members);
        }
        Self {
            net,
            params,
            plane_idx,
            base,
            class_of,
            class_sig,
            class_members,
            conn: Default::default(),
        }
    }

    fn connected(&self, a: u32, b: u32) -> u32 {
        let key = (a.min(b), a.max(b));
        if let Some(&c) = self.conn.borrow().get(&key) {
            return c;
        }
        let (sa, sb) = (&self.class_sig[a as usize], &self.class_sig[b as usize]);
        let c = (0..self.net.planes.len())
            .filter(|&p| intersects(&sa[p], &sb[p]))
            .count() as u32;
        self.conn.borrow_mut().insert(key, c);
        c
    }

    fn build(&self, p: usize, groups: bool) -> Built {
        struct G {
            adj: Vec<Vec<u32>>,
            weight: Vec<Option<(u32, u32)>>,
        }
        impl G {
            fn vertex(&mut self, w: Option<(u32, u32)>) -> u32 {
                self.adj.push(Vec::new());
                self.weight.push(w);
                (self.adj.len() - 1) as u32
            }
            fn edge(&mut self, x: u32, y: u32) {
                self.adj[x as usize].push(y);
                self.adj[y as usize].push(x);
            }
        }
        let net = self.net;
        let plane = &self.plane_idx[p];
        let simple = plane.simple;
        let sw: HashMap<u32, u32> = plane
            .switches
            .iter()
            .enumerate()
            .map(|(i, &s)| (s, i as u32))
            .collect();
        let mut g = G {
            adj: vec![Vec::new(); sw.len()],
            weight: vec![None; sw.len()],
        };
        let mut vertex = HashMap::new();
        for (&s, &v) in &sw {
            vertex.insert(Failing::Switch(s), v);
        }
        // Group elements: multi-link stars that no other multi-link star shares a link with.
        let mut group_of: HashMap<usize, u32> = HashMap::new();
        if groups {
            let mut owners: HashMap<usize, usize> = HashMap::new();
            let stars: Vec<(&u32, &Vec<usize>)> = plane
                .by_element
                .iter()
                .filter(|(_, links)| links.len() >= 2 && self.is_star(plane, links))
                .collect();
            for (_, links) in &stars {
                for &l in *links {
                    *owners.entry(l).or_default() += 1;
                }
            }
            for (&x, links) in stars {
                if links.iter().all(|l| owners[l] == 1) {
                    let v = g.vertex(None);
                    vertex.insert(Failing::Element(x), v);
                    for &l in links {
                        group_of.insert(l, v);
                    }
                }
            }
        }
        let mut ep_vertex: HashMap<u32, u32> = HashMap::new();
        let mut link_vertex: HashMap<usize, u32> = HashMap::new();
        for (i, link) in plane.links.iter().enumerate() {
            if matches!((link.a, link.b), (End::Endpoint(_), End::Endpoint(_))) {
                continue;
            }
            let mut ends = [0u32; 2];
            for (slot, end) in [link.a, link.b].into_iter().enumerate() {
                ends[slot] = match end {
                    End::Switch(s) => sw[&s],
                    End::Endpoint(e) => {
                        let judged = net.judged[e as usize];
                        let w =
                            judged.then(|| (if simple { self.class_of[e as usize] } else { 0 }, e));
                        if simple {
                            match ep_vertex.get(&e) {
                                Some(&v) => v,
                                None => {
                                    let v = g.vertex(w);
                                    ep_vertex.insert(e, v);
                                    v
                                }
                            }
                        } else {
                            g.vertex(w)
                        }
                    }
                };
            }
            let mid = if groups {
                group_of.get(&i).copied()
            } else {
                let m = g.vertex(None);
                link_vertex.insert(i, m);
                Some(m)
            };
            match mid {
                Some(m) => {
                    g.edge(ends[0], m);
                    g.edge(m, ends[1]);
                }
                None => g.edge(ends[0], ends[1]),
            }
        }
        if !groups {
            for (&x, links) in &plane.by_element {
                if let [l] = links.as_slice() {
                    if let Some(&m) = link_vertex.get(l) {
                        vertex.insert(Failing::Element(x), m);
                    }
                }
            }
        }
        let classes = if simple { self.class_sig.len() } else { 1 };
        let dec = decompose(&g.adj, &g.weight, classes);
        Built { dec, vertex }
    }

    /// All links share one end vertex (a switch or an endpoint).
    fn is_star(&self, plane: &PlaneIdx<'_>, links: &[usize]) -> bool {
        let ends = |l: usize| [plane.links[l].a, plane.links[l].b];
        ends(links[0])
            .iter()
            .any(|e| links.iter().all(|&l| ends(l).contains(e)))
    }

    /// The leading active switch component and the first endpoint of each
    /// intact signature, in the same lexical ID order used by the pair judge.
    pub(crate) fn leading_components(&self) -> impl Iterator<Item = (Option<u32>, u32)> + '_ {
        self.class_sig
            .iter()
            .zip(&self.class_members)
            .map(|(signature, members)| {
                (
                    signature.iter().find_map(|plane| plane.first().copied()),
                    members[0],
                )
            })
    }

    pub fn run(&self) -> Resilience {
        self.run_with_attachment_folds(false)
    }

    pub(crate) fn run_with_attachment_folds(&self, fold_attachments: bool) -> Resilience {
        let mut out = Resilience {
            classes: self.class_members.len(),
            ..Default::default()
        };
        let k = self.params.min_planes;
        let sizes: Vec<u64> = self.class_members.iter().map(|m| m.len() as u64).collect();
        out.judged_endpoints = sizes.iter().sum();
        out.min_connected = u32::MAX;
        let mut groups: BTreeMap<u32, PairGroup> = BTreeMap::new();
        for a in 0..sizes.len() as u32 {
            for b in a..sizes.len() as u32 {
                let pairs = if a == b {
                    pairs_of(sizes[a as usize])
                } else {
                    sizes[a as usize] * sizes[b as usize]
                };
                if pairs == 0 {
                    continue;
                }
                let c = self.connected(a, b);
                out.pairs += pairs;
                out.min_connected = out.min_connected.min(c);
                out.max_connected = out.max_connected.max(c);
                if c < k {
                    let sample = if a == b {
                        (
                            self.class_members[a as usize][0],
                            self.class_members[a as usize][1],
                        )
                    } else {
                        (
                            self.class_members[a as usize][0],
                            self.class_members[b as usize][0],
                        )
                    };
                    let entry = groups.entry(c).or_insert(PairGroup {
                        connected: c,
                        pairs: 0,
                        sample,
                    });
                    entry.pairs += pairs;
                    entry.sample = entry.sample.min(sample);
                }
            }
        }
        if out.min_connected == u32::MAX {
            out.min_connected = 0;
        }
        out.below_min = groups.into_values().collect();
        self.cuts(&mut out, fold_attachments);
        out
    }

    fn cuts(&self, out: &mut Resilience, fold_attachments: bool) {
        let nplanes = self.net.planes.len();
        let mut touched: BTreeMap<Failing, Vec<usize>> = BTreeMap::new();
        for (p, plane) in self.plane_idx.iter().enumerate() {
            for &s in &plane.switches {
                touched.entry(Failing::Switch(s)).or_default().push(p);
            }
            for &x in plane.by_element.keys() {
                touched.entry(Failing::Element(x)).or_default().push(p);
            }
        }
        // Decompositions for the planes that can use them.
        let mut d1: Vec<Option<Built>> = Vec::new();
        let mut d2: Vec<Option<Built>> = Vec::new();
        let mut comp_cache: Vec<[HashMap<u32, Vec<(u32, u64)>>; 2]> = Vec::new();
        for p in 0..nplanes {
            d1.push(Some(self.build(p, false)));
            d2.push(Some(self.build(p, true)));
            comp_cache.push(Default::default());
        }
        let mut attachments = if fold_attachments && !self.params.force_recompute {
            attachments::AttachmentFolds::new(self)
        } else {
            None
        };
        let mut sparse = None;
        let mut switch_cuts = None;
        let mut forests = None;
        for (failing, planes) in &touched {
            let single = planes.len() == 1;
            let p = planes[0];
            let simple = self.plane_idx[p].simple;
            // The decomposition vertex that stands for this element in each touched plane.
            let find_vertex = |q: usize| -> Option<(u32, usize)> {
                if let Some(&v) = d1[q].as_ref().and_then(|b| b.vertex.get(failing)) {
                    // A single-link element has its link vertex in the first graph.
                    return Some((v, 0));
                }
                d2[q]
                    .as_ref()
                    .and_then(|b| b.vertex.get(failing))
                    .map(|&v| (v, 1))
            };
            let fast_vertex = find_vertex(p);
            if single && simple && !self.params.force_recompute {
                if let Some((v, which)) = fast_vertex {
                    let built = (if which == 0 { &d1[p] } else { &d2[p] }).as_ref().unwrap();
                    if let Some(cut) =
                        self.fast_cut(built, v, *failing, p, &mut comp_cache[p][which])
                    {
                        out.cuts.push(cut);
                    }
                    continue;
                }
            }
            // Recompute path. Prefilter: it can separate something only if it is a cut vertex of
            // the decomposition in some touched plane; an element with no vertex there is slow.
            let mut candidate = self.params.force_recompute;
            if !candidate {
                for &q in planes {
                    match find_vertex(q) {
                        None => candidate = true,
                        Some((v, which)) => {
                            let built =
                                (if which == 0 { &d1[q] } else { &d2[q] }).as_ref().unwrap();
                            let s = split_at(&built.dec, v, &mut comp_cache[q][which]);
                            if s.parts.len() >= 2 {
                                candidate = true;
                            }
                        }
                    }
                }
            }
            if candidate {
                // Count logical recomputation candidates as the persisted report always has.
                out.recomputes += 1;
                let folded = attachments
                    .as_mut()
                    .and_then(|attachments| attachments.cut(self, *failing, planes))
                    .map(Some);
                let cut = folded
                    .or_else(|| {
                        if fold_attachments && !self.params.force_recompute {
                            sparse_attachments::evaluate(self, &mut sparse, *failing, planes)
                                .or_else(|| {
                                    transit_forests::preserves_switch_components(
                                        self,
                                        &mut forests,
                                        *failing,
                                        planes,
                                    )
                                    .then_some(None)
                                })
                                .or_else(|| {
                                    switch_cuts::evaluate(
                                        self,
                                        &mut switch_cuts,
                                        &mut sparse,
                                        *failing,
                                        planes,
                                    )
                                })
                        } else {
                            None
                        }
                    })
                    .unwrap_or_else(|| self.recompute(*failing, planes));
                if let Some(cut) = cut {
                    out.cuts.push(cut);
                }
            }
        }
        out.cuts.sort_by(|a, b| a.failing.cmp(&b.failing));
    }

    fn fast_cut(
        &self,
        built: &Built,
        v: u32,
        failing: Failing,
        plane: usize,
        cache: &mut HashMap<u32, Vec<(u32, u64)>>,
    ) -> Option<Cut> {
        let k = self.params.min_planes;
        let split = split_at(&built.dec, v, cache);
        if split.parts.len() < 2 {
            return None;
        }
        let mut seen: BTreeSet<u32> = BTreeSet::new();
        for part in &split.parts {
            seen.extend(part.iter().map(|&(c, _)| c));
        }
        let classes: Vec<u32> = seen.into_iter().collect();
        let total: HashMap<u32, u64> = classes
            .iter()
            .map(|&c| {
                (
                    c,
                    split
                        .parts
                        .iter()
                        .flatten()
                        .filter(|x| x.0 == c)
                        .map(|x| x.1)
                        .sum(),
                )
            })
            .collect();
        let mut inside: HashMap<(u32, u32), u64> = HashMap::new();
        for part in &split.parts {
            for (i, &(a, na)) in part.iter().enumerate() {
                *inside.entry((a, a)).or_default() += pairs_of(na);
                for &(b, nb) in &part[i + 1..] {
                    *inside.entry((a.min(b), a.max(b))).or_default() += na * nb;
                }
            }
        }
        let mut affected = 0u64;
        let mut below = 0u64;
        let mut sample: Option<(u32, u32, u32)> = None;
        let mut below_sample = None;
        for (i, &a) in classes.iter().enumerate() {
            for &b in &classes[i..] {
                let all = if a == b {
                    pairs_of(total[&a])
                } else {
                    total[&a] * total[&b]
                };
                let sep = all - inside.get(&(a, b)).copied().unwrap_or(0);
                if sep == 0 {
                    continue;
                }
                affected += sep;
                let pair = self.sample_pair(&built.dec, &split, a, b);
                if sample.is_none() {
                    sample = pair.map(|(x, y)| (x, y, 0));
                }
                // The pair is connected in `c` planes, one of them this one.
                if self.connected(a, b) == k {
                    below += sep;
                    if below_sample.is_none() {
                        below_sample = pair;
                    }
                }
            }
        }
        if affected == 0 {
            return None;
        }
        if self.params.broken_bridge_count {
            affected += 1;
        }
        let min_part = split
            .parts
            .iter()
            .map(|p| p.iter().map(|x| x.1).sum::<u64>())
            .min()
            .unwrap_or(0);
        let local = split.parts.len() == 2 && min_part == 1;
        let (x, y, _) = match below_sample {
            Some((x, y)) => (x, y, 0),
            None => sample?,
        };
        let c = self.connected(self.class_of[x as usize], self.class_of[y as usize]);
        let remaining: Vec<usize> = (0..self.net.planes.len())
            .filter(|&q| {
                q != plane && intersects(&self.base[q][x as usize], &self.base[q][y as usize])
            })
            .collect();
        debug_assert_eq!(remaining.len() as u32 + 1, c);
        Some(Cut {
            failing,
            planes: vec![plane],
            pairs_affected: affected,
            pairs_by_lost: BTreeMap::from([(1, affected)]),
            pairs_below_min: below,
            max_lost: 1,
            sample: (x, y),
            planes_lost: vec![plane],
            remaining,
            local,
            below_sample,
        })
    }

    fn sample_pair(&self, dec: &Dec, split: &Split, a: u32, b: u32) -> Option<(u32, u32)> {
        for (i, pa) in split.parts.iter().enumerate() {
            if !pa.iter().any(|x| x.0 == a) {
                continue;
            }
            for (j, pb) in split.parts.iter().enumerate() {
                if i == j || !pb.iter().any(|x| x.0 == b) {
                    continue;
                }
                let x = split.first(dec, i, a)?;
                let y = split.first(dec, j, b)?;
                return Some((x.min(y), x.max(y)));
            }
        }
        None
    }

    fn recompute(&self, failing: Failing, planes: &[usize]) -> Option<Cut> {
        let dead_switch = match failing {
            Failing::Switch(s) => Some(s),
            _ => None,
        };
        let mut news: Vec<(usize, Sets)> = Vec::new();
        for &p in planes {
            let plane = &self.plane_idx[p];
            DENSE_FAILURE_LINKS.with(|count| count.set(count.get() + plane.links.len()));
            let dead = |i: usize| match failing {
                Failing::Element(x) => plane.links[i].elements.contains(&x),
                _ => false,
            };
            news.push((p, plane_sets(plane, self.net, &dead, dead_switch)));
        }
        let mut groups: BTreeMap<(u32, Vec<Vec<u32>>), Members> = BTreeMap::new();
        for e in 0..self.net.endpoints {
            if !self.net.judged[e] {
                continue;
            }
            let key: Vec<Vec<u32>> = news.iter().map(|(_, s)| s[e].clone()).collect();
            groups
                .entry((self.class_of[e], key))
                .or_default()
                .push(e as u32);
        }
        let list: Vec<FailureGroup> = groups
            .into_iter()
            .map(|((class, after), members)| FailureGroup {
                class,
                after,
                members,
                changed: true,
            })
            .collect();
        self.cut_from_groups(failing, planes, &list)
    }

    fn cut_from_groups(
        &self,
        failing: Failing,
        planes: &[usize],
        list: &[FailureGroup],
    ) -> Option<Cut> {
        cut_groups(
            failing,
            planes,
            list,
            &self.class_sig,
            self.net.planes.len(),
            self.params.min_planes,
            |a, b| self.connected(a, b),
        )
    }
}

fn cut_groups(
    failing: Failing,
    planes: &[usize],
    list: &[FailureGroup],
    class_sig: &[Sets],
    plane_count: usize,
    k: u32,
    connected: impl Fn(u32, u32) -> u32,
) -> Option<Cut> {
    let changed: Vec<usize> = list
        .iter()
        .enumerate()
        .filter_map(|(i, group)| group.changed.then_some(i))
        .collect();
    let mut affected = 0u64;
    let mut by_lost: BTreeMap<u32, u64> = BTreeMap::new();
    let mut below = 0u64;
    let mut best: Option<(bool, u32, (u32, u32), Vec<usize>, Vec<usize>)> = None;
    let mut below_sample = None;
    let mut hit_groups: Vec<(usize, usize)> = Vec::new();
    for (i, a) in list.iter().enumerate() {
        let (all, affected_indices) = if a.changed {
            (i..list.len(), &[][..])
        } else {
            (i..i, &changed[changed.partition_point(|&j| j < i)..])
        };
        for j in all.chain(affected_indices.iter().copied()) {
            let b = &list[j];
            let (ca, cb) = (a.class, b.class);
            let (na, nb) = (&a.after, &b.after);
            let (ma, mb) = (&a.members, &b.members);
            let pairs = if i == j {
                pairs_of(ma.count)
            } else {
                ma.count * mb.count
            };
            if pairs == 0 {
                continue;
            }
            let (sa, sb) = (&class_sig[ca as usize], &class_sig[cb as usize]);
            let mut lost_planes = Vec::new();
            let mut kept = Vec::new();
            for (idx, p) in planes.iter().enumerate() {
                let before = intersects(&sa[*p], &sb[*p]);
                let after = intersects(&na[idx], &nb[idx]);
                if before && !after {
                    lost_planes.push(*p);
                } else if after {
                    kept.push(*p);
                }
            }
            let lost = lost_planes.len() as u32;
            if lost == 0 {
                continue;
            }
            let c_old = connected(ca, cb);
            let pair = if i == j {
                (ma.first, ma.second)
            } else {
                (ma.first.min(mb.first), ma.first.max(mb.first))
            };
            affected += pairs;
            *by_lost.entry(lost).or_default() += pairs;
            hit_groups.push((i, j));
            if c_old >= k && c_old - lost < k {
                below += pairs;
                if below_sample.is_none() {
                    below_sample = Some(pair);
                }
            }
            let is_below = c_old >= k && c_old - lost < k;
            if best.as_ref().is_none_or(|b| (is_below, lost) > (b.0, b.1)) {
                let mut remaining: Vec<usize> = (0..plane_count)
                    .filter(|q| !planes.contains(q) && intersects(&sa[*q], &sb[*q]))
                    .collect();
                remaining.extend(kept);
                remaining.sort_unstable();
                best = Some((is_below, lost, pair, lost_planes, remaining));
            }
        }
    }
    let (_, max_lost, sample, planes_lost, remaining) = best?;
    // Local: one endpoint is in every separated pair. Members of a group are symmetric, so
    // testing a representative of each group of the first hit pair is enough.
    let local = hit_groups.first().is_some_and(|&(i0, j0)| {
        [i0, j0].into_iter().any(|g| {
            let size = list[g].members.count;
            let with: u64 = hit_groups
                .iter()
                .map(|&(i, j)| {
                    let (si, sj) = (list[i].members.count, list[j].members.count);
                    if i == g && j == g {
                        size - 1
                    } else if i == g {
                        sj
                    } else if j == g {
                        si
                    } else {
                        0
                    }
                })
                .sum();
            with == affected
        })
    });
    Some(Cut {
        failing,
        planes: planes.to_vec(),
        pairs_affected: affected,
        pairs_by_lost: by_lost,
        pairs_below_min: below,
        max_lost,
        sample,
        planes_lost,
        remaining,
        local,
        below_sample,
    })
}

/// Judge weighted post-failure components of the intact signature classes
/// with the same group ordering, witness selection, and locality law as replay.
pub(crate) fn weighted_cut(
    planes: &[usize],
    intact: &[Vec<bool>],
    minimum: u32,
    groups: &BTreeMap<(usize, Vec<Vec<String>>), (u64, [String; 2])>,
) -> Option<(Cut, [String; 2])> {
    let endpoints: Vec<_> = groups
        .values()
        .flat_map(|(_, pair)| pair.iter())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let switches: Vec<_> = groups
        .keys()
        .flat_map(|(_, s)| s)
        .flatten()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let list: Vec<_> = groups
        .iter()
        .map(|((class, sig), (n, pair))| FailureGroup {
            class: *class as u32,
            changed: true,
            after: sig
                .iter()
                .map(|s| {
                    s.iter()
                        .map(|name| switches.binary_search(&name).unwrap() as u32)
                        .collect()
                })
                .collect(),
            members: Members {
                count: *n,
                first: endpoints.binary_search(&&pair[0]).unwrap() as u32,
                second: endpoints.binary_search(&&pair[1]).unwrap() as u32,
            },
        })
        .collect();
    let signatures: Vec<Sets> = intact
        .iter()
        .map(|sig| {
            sig.iter()
                .map(|&p| if p { vec![0] } else { vec![] })
                .collect()
        })
        .collect();
    let cut = cut_groups(
        Failing::Switch(0),
        planes,
        &list,
        &signatures,
        intact.first()?.len(),
        minimum,
        |a, b| {
            intact[a as usize]
                .iter()
                .zip(&intact[b as usize])
                .filter(|(a, b)| **a && **b)
                .count() as u32
        },
    )?;
    let sample = [
        endpoints[cut.sample.0 as usize].clone(),
        endpoints[cut.sample.1 as usize].clone(),
    ];
    Some((cut, sample))
}

pub fn analyze(net: &Net, params: Params) -> Resilience {
    Analyzer::new(net, params).run()
}

#[cfg(test)]
fn analyze_terms(net: &Net, params: Params) -> Resilience {
    Analyzer::new(net, params).run_with_attachment_folds(true)
}
