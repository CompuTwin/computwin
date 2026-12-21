//! The joint summary (RT-ARCH-1018, planes; B5's device groups use the same form): several
//! parallel connectivity layers over one hierarchy (a plane is a layer: its own edges, the same
//! vertices), and endpoint groups keyed by the tuple of each endpoint's component in every layer.
//!
//! A tuple entry is `Port(k)` (class `k` of that layer's partition of the term's ports, so the
//! parent can relabel it), `Local(id)` (a component of the term that touches no port) or
//! `Inst(id)` (a component private to one instance of a child: a child's `Local` and `Inst`
//! entries become `Inst` in its parent, one per instance). A group is `members` endpoints per instance and `copies` alike instances (a run on
//! shared vertices is one entry, multiplied; each copy has its own private components, so two
//! copies of a group are connected only through their `Port`-derived, shared entries). Two groups
//! are connected in a layer when their entries are equal. Pair counts by connected-layer count
//! follow exactly from the root groups, no per-pair listing:
//!
//! - groups `g != h`: `n_g c_g * n_h c_h` pairs connected in the layers where the entries are
//!   equal, except that when they share an instance (an equal `Private` entry and `c > 1`), the
//!   `c * n_g n_h` same-instance pairs use every equal layer and the `c (c - 1) n_g n_h`
//!   cross-instance pairs use the equal layers that are not `Private`;
//! - one group with itself: `c * C(n, 2)` pairs in every layer, `C(c, 2) n^2` pairs in the layers
//!   whose entry is not `Private`.
use super::connectivity::{Addr, Dsu, Placement, Target, Wire};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ref {
    Port(u32),
    /// A component of this term that touches no port: shared by every instance of the term at
    /// this level (equal entries are connected, also across copies).
    Local(u64),
    /// A component private to one instance (one copy of a run): equal entries are connected only
    /// inside that instance.
    Inst(u64),
}

#[derive(Debug, Clone, Copy)]
pub struct JEdge {
    pub a: u32,
    pub b: u32,
    pub id: u32,
    pub layer: usize,
}

/// No device: the member stands alone.
pub const NO_DEVICE: u32 = u32::MAX;
/// A member of the source kind (power feeds and the like): kept apart from endpoint pairs.
pub const SOURCE: u8 = 1;
/// A member on a failed element, reported apart from the survivors.
pub const FAILED: u8 = 2;

/// An endpoint (or source) held by a vertex of a term.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Member {
    pub vertex: u32,
    pub count: u64,
    /// The device (a per-term local id, stable across placements) the member belongs to, or
    /// [`NO_DEVICE`].
    pub device: u32,
    pub flags: u8,
}

impl Member {
    pub fn endpoint(vertex: u32, count: u64) -> Self {
        Self {
            vertex,
            count,
            device: NO_DEVICE,
            flags: 0,
        }
    }

    pub fn source(vertex: u32, count: u64) -> Self {
        Self {
            vertex,
            count,
            device: NO_DEVICE,
            flags: SOURCE,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct JTerm {
    pub vertices: u32,
    pub edges: Vec<JEdge>,
    /// The members (endpoints, and sources with the `SOURCE` flag) the term's own vertices hold.
    pub endpoints: Vec<Member>,
    /// Boundary: port `i` is this own vertex, in every layer.
    pub ports: Vec<u32>,
    pub children: Vec<Placement>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub tuple: Vec<Ref>,
    /// A group of sources (not counted in endpoint pairs).
    pub source: bool,
    /// A group of failed members (their pairs are reported apart).
    pub failed: bool,
    /// Endpoints per instance.
    pub members: u128,
    /// Alike instances (each with its own private components).
    pub copies: u128,
}

/// A device: the members it holds, each as `(tuple, flags, count)`, sorted. Identical member
/// lists are one entry; `copies` counts the devices (alike instances multiply it).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceGroup {
    pub members: Vec<(Vec<Ref>, u8, u64)>,
    pub copies: u128,
    /// The depth-first-first instance: the `(placement, cell)` chain from the summary's term,
    /// then `device`, the device's local id in the term that owns it.
    pub witness: Vec<(usize, u64)>,
    pub device: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JSummary {
    /// Per layer, the classes of ports: `classes[layer][k]` is the port list of class `k`.
    pub classes: Vec<Vec<Vec<u32>>>,
    pub groups: Vec<Group>,
    /// The devices (members with a device id), composed like groups.
    pub devices: Vec<DeviceGroup>,
}

/// Pairs by the number of layers they are connected in.
pub type PairsByLayers = BTreeMap<u32, u128>;

#[derive(Default)]
pub struct JointEngine {
    base: HashMap<usize, JSummary>,
    pub computed: usize,
    #[cfg(test)]
    composed_child_ranges: usize,
    /// `Some(L)`: layers `0..L` are the design before a failure and `L..2 L` the same layers with
    /// the failure applied (see [`JointEngine::summarize_with_failure`]).
    mirror: Option<usize>,
}

/// Boundaries of contiguous parent vertices that are already equivalent in
/// the same plane before child composition. Subsequent joins only coarsen them.
fn landing_bands(layer: &mut Dsu, n: usize, dead: &BTreeSet<u32>) -> Vec<usize> {
    let mut starts = vec![0];
    for vertex in 1..n {
        if dead.contains(&(vertex as u32)) != dead.contains(&((vertex - 1) as u32))
            || layer.find(vertex - 1) != layer.find(vertex)
        {
            starts.push(vertex);
        }
    }
    starts.push(n);
    starts
}

/// End of the portion whose wire columns stay inside the same landing bands.
/// Each column is affine and monotonic, so its first exit is exact.
fn landing_end(columns: &[(Wire, &[usize])], origin: u64, start: u64, end: u64) -> u64 {
    let mut length = end - start;
    for (wire, bands) in columns {
        let vertex = i128::from(wire.base) + i128::from(wire.step) * i128::from(start - origin);
        let vertex = usize::try_from(vertex).expect("valid affine wire");
        let next = bands.partition_point(|&v| v <= vertex);
        let distance = if wire.step > 0 {
            bands[next] - 1 - vertex
        } else {
            vertex - bands[next - 1]
        };
        length = length.min(1 + distance as u64 / wire.step.unsigned_abs());
    }
    start + length
}

impl JointEngine {
    /// Whether the failures apply in `layer` (every layer, or the after-layers of a mirrored run).
    fn applies(&self, layer: usize) -> bool {
        self.mirror.is_none_or(|l| layer >= l)
    }

    /// Before and after in one summary: `base_layers` layers are given by the terms' edges
    /// (`JEdge::layer < base_layers`); the result has `2 * base_layers` layers, layer `l + base`
    /// being layer `l` with `failed` applied along its path only. A group's tuple then holds the
    /// component before and after, so what a failure changes is decided at the root over groups.
    pub fn summarize_with_failure(
        &mut self,
        terms: &[JTerm],
        base_layers: usize,
        root: usize,
        failed: &[Addr],
    ) -> JSummary {
        self.base.clear();
        self.mirror = Some(base_layers);
        let s = self.summarize(terms, 2 * base_layers, root, failed);
        self.mirror = None;
        self.base.clear();
        s
    }

    pub fn summarize(
        &mut self,
        terms: &[JTerm],
        layers: usize,
        root: usize,
        failed: &[Addr],
    ) -> JSummary {
        let rel: Vec<(&[(usize, u64)], Target)> = failed
            .iter()
            .map(|a| (a.path.as_slice(), a.target))
            .collect();
        self.term(terms, layers, root, &rel)
    }

    fn term(
        &mut self,
        terms: &[JTerm],
        layers: usize,
        t: usize,
        failed: &[(&[(usize, u64)], Target)],
    ) -> JSummary {
        if failed.is_empty() {
            if let Some(s) = self.base.get(&t) {
                return s.clone();
            }
        }
        self.computed += 1;
        let g = &terms[t];
        let n = g.vertices as usize;
        let mut dead_edges = BTreeSet::new();
        let mut dead_vertices = BTreeSet::new();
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
        // One union-find per layer over the own vertices, then the child class nodes.
        let mut dsu: Vec<Dsu> = (0..layers).map(|_| Dsu::new(n)).collect();
        for e in &g.edges {
            let mut targets = vec![e.layer];
            if let Some(l) = self.mirror {
                targets.push(e.layer + l);
            }
            for ly in targets {
                if self.applies(ly)
                    && (dead_edges.contains(&e.id)
                        || dead_vertices.contains(&e.a)
                        || dead_vertices.contains(&e.b))
                {
                    continue;
                }
                dsu[ly].union(e.a as usize, e.b as usize);
            }
        }
        // Child instances: (summary, multiplicity, wires of the cell's ports).
        struct Instance {
            at: (usize, u64),
            summary: JSummary,
            mult: u128,
            /// Per layer, per class: the node in that layer's union-find, or None when the class
            /// reaches nothing (private to the instance).
            nodes: Vec<Vec<Option<usize>>>,
        }
        let mut bands = None;

        let mut instances: Vec<Instance> = Vec::new();
        for (pi, placement) in g.children.iter().enumerate() {
            for run in &placement.runs {
                let end = run.start + run.len;
                let mut exceptions: Vec<u64> = failed
                    .iter()
                    .filter_map(|(p, _)| p.first().copied())
                    .filter(|&(i, c)| i == pi && c >= run.start && c < end)
                    .map(|(_, c)| c)
                    .collect();
                exceptions.sort_unstable();
                exceptions.dedup();
                let shared = run.wires.iter().flatten().all(|w| w.step == 0);
                let mut cells: Vec<(u64, u128, Vec<(&[(usize, u64)], Target)>)> = Vec::new();
                for &cell in &exceptions {
                    let sub = failed
                        .iter()
                        .filter(|(p, _)| p.first() == Some(&(pi, cell)))
                        .map(|(p, tg)| (&p[1..], *tg))
                        .collect();
                    cells.push((cell, 1, sub));
                }
                let plain = run.len - exceptions.len() as u64;
                if plain > 0 {
                    if shared {
                        let first = (run.start..end)
                            .find(|c| exceptions.binary_search(c).is_err())
                            .expect("a plain cell exists");
                        cells.push((first, u128::from(plain), Vec::new()));
                    } else {
                        let bands = bands.get_or_insert_with(|| {
                            dsu.iter_mut()
                                .map(|layer| landing_bands(layer, n, &dead_vertices))
                                .collect::<Vec<_>>()
                        });
                        let child = self.term(terms, layers, placement.term, &[]);
                        let mut columns = Vec::new();
                        for (layer, classes) in child.classes.iter().enumerate() {
                            let occupied: BTreeSet<_> = child
                                .groups
                                .iter()
                                .filter_map(|g| match g.tuple[layer] {
                                    Ref::Port(k) => Some(k as usize),
                                    _ => None,
                                })
                                .collect();
                            for (k, ports) in classes.iter().enumerate() {
                                let wires = ports.iter().filter_map(|&p| run.wires[p as usize]);
                                // A port with no members and no second wire cannot join
                                // parent components or change any endpoint's signature.
                                if occupied.contains(&k) || wires.clone().nth(1).is_some() {
                                    columns.extend(
                                        wires
                                            .filter(|wire| wire.step != 0)
                                            .map(|wire| (wire, bands[layer].as_slice())),
                                    );
                                }
                            }
                        }
                        let mut start = run.start;
                        for stop in exceptions.iter().copied().chain(std::iter::once(end)) {
                            while start < stop {
                                let next = landing_end(&columns, run.start, start, stop);
                                cells.push((start, u128::from(next - start), Vec::new()));
                                start = next;
                            }
                            start = stop.saturating_add(1);
                        }
                    }
                }
                #[cfg(test)]
                {
                    self.composed_child_ranges += cells.len();
                }
                for (cell, mult, sub) in cells {
                    let summary = self.term(terms, layers, placement.term, &sub);
                    let mut nodes = Vec::new();
                    for l in 0..layers {
                        let mut per = Vec::new();
                        for class in &summary.classes[l] {
                            let live: Vec<usize> = class
                                .iter()
                                .filter_map(|&port| {
                                    let w = run.wires[port as usize]?;
                                    let v = (w.base + w.step * (cell - run.start) as i64) as u32;
                                    (!(self.applies(l) && dead_vertices.contains(&v)))
                                        .then_some(v as usize)
                                })
                                .collect();
                            if live.is_empty() {
                                per.push(None);
                                continue;
                            }
                            let node = live[0];
                            for &v in &live[1..] {
                                dsu[l].union(node, v);
                            }
                            per.push(Some(node));
                        }
                        nodes.push(per);
                    }
                    instances.push(Instance {
                        at: (pi, cell),
                        summary,
                        mult,
                        nodes,
                    });
                }
            }
        }
        // Resolve components: a root touching a port of this term is class k of its layer.
        let mut class_of: Vec<HashMap<usize, u32>> = Vec::new();
        let mut classes: Vec<Vec<Vec<u32>>> = Vec::new();
        for l in 0..layers {
            let mut map: HashMap<usize, u32> = HashMap::new();
            let mut list: Vec<Vec<u32>> = Vec::new();
            for (i, &v) in g.ports.iter().enumerate() {
                if self.applies(l) && dead_vertices.contains(&v) {
                    list.push(vec![i as u32]);
                    continue;
                }
                let root = dsu[l].find(v as usize);
                let k = *map.entry(root).or_insert_with(|| {
                    list.push(Vec::new());
                    (list.len() - 1) as u32
                });
                list[k as usize].push(i as u32);
            }
            class_of.push(map);
            classes.push(list);
        }
        let mut next_private = 0u64;
        let mut shared_private: HashMap<(usize, usize), u64> = HashMap::new();
        let mut groups: Vec<Group> = Vec::new();
        // Own members.
        let mut devices: Vec<DeviceGroup> = Vec::new();
        let mut own_devices: BTreeMap<u32, Vec<(Vec<Ref>, u8, u64)>> = BTreeMap::new();
        for m in &g.endpoints {
            if self.mirror.is_none() && dead_vertices.contains(&m.vertex) {
                continue;
            }
            let mut tuple = Vec::new();
            for l in 0..layers {
                let root = dsu[l].find(m.vertex as usize);
                tuple.push(resolve(
                    l,
                    root,
                    &class_of,
                    &mut shared_private,
                    &mut next_private,
                ));
            }
            if m.device != NO_DEVICE {
                own_devices
                    .entry(m.device)
                    .or_default()
                    .push((tuple.clone(), m.flags, m.count));
            }
            groups.push(Group {
                tuple,
                source: m.flags & SOURCE != 0,
                failed: m.flags & FAILED != 0,
                members: u128::from(m.count),
                copies: 1,
            });
        }
        for (device, mut members) in own_devices {
            members.sort();
            devices.push(DeviceGroup {
                members,
                copies: 1,
                witness: Vec::new(),
                device,
            });
        }
        // Child groups and devices, relabelled.
        for inst in &instances {
            let mut instance_private: HashMap<u64, u64> = HashMap::new();
            let mut isolated: HashMap<(usize, u32), u64> = HashMap::new();
            let mut relabel = |tuple: &[Ref]| -> (Vec<Ref>, bool) {
                let mut out = Vec::new();
                let mut has_instance_private = false;
                for (l, entry) in tuple.iter().enumerate() {
                    let r = match *entry {
                        Ref::Port(k) => match inst.nodes[l][k as usize] {
                            Some(node) => {
                                let root = dsu[l].find(node);
                                resolve(l, root, &class_of, &mut shared_private, &mut next_private)
                            }
                            None => {
                                has_instance_private = true;
                                Ref::Inst(
                                    *isolated
                                        .entry((l, k))
                                        .or_insert_with(|| fresh(&mut next_private)),
                                )
                            }
                        },
                        Ref::Local(id) | Ref::Inst(id) => {
                            has_instance_private = true;
                            Ref::Inst(
                                *instance_private
                                    .entry(id)
                                    .or_insert_with(|| fresh(&mut next_private)),
                            )
                        }
                    };
                    out.push(r);
                }
                (out, has_instance_private)
            };
            for group in &inst.summary.groups {
                let (tuple, has_instance_private) = relabel(&group.tuple);
                let copies = if has_instance_private {
                    group.copies * inst.mult
                } else {
                    1
                };
                let members = if has_instance_private {
                    group.members
                } else {
                    group.members * group.copies * inst.mult
                };
                groups.push(Group {
                    tuple,
                    source: group.source,
                    failed: group.failed,
                    members,
                    copies,
                });
            }
            for dg in &inst.summary.devices {
                let mut members: Vec<(Vec<Ref>, u8, u64)> = dg
                    .members
                    .iter()
                    .map(|(tuple, flags, count)| (relabel(tuple).0, *flags, *count))
                    .collect();
                members.sort();
                let mut witness = vec![inst.at];
                witness.extend(dg.witness.iter().copied());
                devices.push(DeviceGroup {
                    members,
                    copies: dg.copies * inst.mult,
                    witness,
                    device: dg.device,
                });
            }
        }
        // Merge identical tuples.
        let mut merged: Vec<Group> = Vec::new();
        let mut index: HashMap<(Vec<Ref>, bool, bool), usize> = HashMap::new();
        for g in groups {
            match index.get(&(g.tuple.clone(), g.source, g.failed)) {
                Some(&i) => {
                    merged[i].members += g.members;
                }
                None => {
                    index.insert((g.tuple.clone(), g.source, g.failed), merged.len());
                    merged.push(g);
                }
            }
        }
        // Identical member lists are one device entry; the witness is the depth-first first.
        let mut merged_devices: Vec<DeviceGroup> = Vec::new();
        let mut device_index: HashMap<Vec<(Vec<Ref>, u8, u64)>, usize> = HashMap::new();
        for d in devices {
            match device_index.get(&d.members) {
                Some(&i) => {
                    let e = &mut merged_devices[i];
                    e.copies += d.copies;
                    if (&d.witness, d.device) < (&e.witness, e.device) {
                        e.witness = d.witness;
                        e.device = d.device;
                    }
                }
                None => {
                    device_index.insert(d.members.clone(), merged_devices.len());
                    merged_devices.push(d);
                }
            }
        }
        let summary = JSummary {
            classes,
            groups: merged,
            devices: merged_devices,
        };
        if failed.is_empty() {
            self.base.insert(t, summary.clone());
        }
        summary
    }
}

fn fresh(counter: &mut u64) -> u64 {
    *counter += 1;
    *counter
}

fn resolve(
    l: usize,
    root: usize,
    class_of: &[HashMap<usize, u32>],
    shared_private: &mut HashMap<(usize, usize), u64>,
    next_private: &mut u64,
) -> Ref {
    if let Some(k) = class_of[l].get(&root) {
        Ref::Port(*k)
    } else {
        Ref::Local(
            *shared_private
                .entry((l, root))
                .or_insert_with(|| fresh(next_private)),
        )
    }
}

fn c2(n: u128) -> u128 {
    n * n.saturating_sub(1) / 2
}

impl JSummary {
    /// Pairs of endpoints by the number of layers they are connected in (a root summary).
    pub fn pairs_by_layers(&self) -> PairsByLayers {
        self.pairs_over(&|_| true)
    }

    /// Pairs between survivors, and pairs with at least one failed member (both by connected
    /// layers), apart.
    pub fn pairs_by_layers_split(&self) -> (PairsByLayers, PairsByLayers) {
        let survivors = self.pairs_over(&|g| !g.failed);
        let mut with_failed = self.pairs_by_layers();
        for (k, v) in &survivors {
            if let Some(all) = with_failed.get_mut(k) {
                *all -= v;
            }
        }
        with_failed.retain(|_, v| *v > 0);
        (survivors, with_failed)
    }

    fn pairs_over(&self, keep: &dyn Fn(&Group) -> bool) -> PairsByLayers {
        self.pairs_keyed(keep, |layers| layers.len() as u32)
    }

    /// Pairs by how many layers before and after a failure connect them (a summary from
    /// [`JointEngine::summarize_with_failure`] with `base_layers` layers before): the key is
    /// `(connected before, connected after)`.
    pub fn pairs_by_change(&self, base_layers: usize) -> BTreeMap<(u32, u32), u128> {
        self.pairs_keyed(&|_| true, |layers| {
            let before = layers.iter().filter(|&&l| l < base_layers).count() as u32;
            (before, layers.len() as u32 - before)
        })
    }

    /// Every pair of endpoints under `key(the layers the pair is connected in)`.
    fn pairs_keyed<K: Ord>(
        &self,
        keep: &dyn Fn(&Group) -> bool,
        key: impl Fn(&[usize]) -> K,
    ) -> BTreeMap<K, u128> {
        let layers = self.groups.first().map_or(0, |g| g.tuple.len());
        let mut out: BTreeMap<K, u128> = BTreeMap::new();
        let ends: Vec<&Group> = self
            .groups
            .iter()
            .filter(|g| !g.source && keep(g))
            .collect();
        let add = |at: &[usize], pairs: u128, out: &mut BTreeMap<K, u128>| {
            if pairs > 0 {
                *out.entry(key(at)).or_default() += pairs;
            }
        };
        for (i, g) in ends.iter().enumerate() {
            let all: Vec<usize> = (0..layers).collect();
            let shared: Vec<usize> = (0..layers)
                .filter(|&l| !matches!(g.tuple[l], Ref::Inst(_)))
                .collect();
            // The group with itself.
            add(&all, g.copies * c2(g.members), &mut out);
            add(&shared, c2(g.copies) * g.members * g.members, &mut out);
            for h in &ends[i + 1..] {
                let equal: Vec<usize> = (0..layers).filter(|&l| g.tuple[l] == h.tuple[l]).collect();
                let shared_equal: Vec<usize> = equal
                    .iter()
                    .copied()
                    .filter(|&l| !matches!(g.tuple[l], Ref::Inst(_)))
                    .collect();
                if shared_equal.len() < equal.len() && g.copies == h.copies {
                    let c = g.copies;
                    add(&equal, c * g.members * h.members, &mut out);
                    add(&shared_equal, c * (c - 1) * g.members * h.members, &mut out);
                } else {
                    add(
                        &equal,
                        g.members * g.copies * h.members * h.copies,
                        &mut out,
                    );
                }
            }
        }
        out
    }
}

impl JSummary {
    /// Endpoints that reached a source in layer `layer` before and reach none after (a summary
    /// from [`JointEngine::summarize_with_failure`] with `base_layers` layers before): the
    /// layer's components are compared through the group tuples, copies multiplied.
    pub fn members_lost(&self, layer: usize, base_layers: usize) -> u128 {
        let mut lost = 0u128;
        for g in self.groups.iter().filter(|g| !g.source) {
            if self.member_lost(&g.tuple, layer, base_layers) {
                lost += g.members * g.copies;
            }
        }
        lost
    }

    /// Whether a member with this tuple reached a source in `layer` before the failure and
    /// reaches none after.
    pub fn member_lost(&self, tuple: &[Ref], layer: usize, base_layers: usize) -> bool {
        let after = layer + base_layers;
        let mut before = false;
        let mut kept = false;
        for s in self.groups.iter().filter(|g| g.source) {
            before |= s.tuple[layer] == tuple[layer];
            kept |= s.tuple[after] == tuple[after];
        }
        before && !kept
    }
}

#[cfg(test)]
mod landing_tests {
    use super::*;
    use crate::term_graph::connectivity::WireRun;

    #[test]
    fn signed_steps_stop_at_each_distinct_plane_partition_or_failed_landing() {
        let mut layer = Dsu::new(12);
        for v in 1..12 {
            if v != 4 && v != 9 {
                layer.union(v - 1, v);
            }
        }
        let bands = landing_bands(&mut layer, 12, &BTreeSet::from([6]));
        assert_eq!(bands, [0, 4, 6, 7, 9, 12]);
        for (base, step, expected) in [(0, 2, vec![2, 3, 4, 5, 6]), (11, -2, vec![2, 3, 4, 6])] {
            let mut cell = 10;
            let mut ends = Vec::new();
            while cell < 16 {
                cell = landing_end(&[(Wire { base, step }, &bands)], 10, cell, 16);
                ends.push(cell - 10);
            }
            assert_eq!(ends, expected);
        }
    }

    #[test]
    fn repeated_ring_uses_one_range_despite_idle_ports_in_the_other_plane() {
        let count = 256;
        let mut root = JTerm {
            vertices: count + 1,
            ..Default::default()
        };
        for a in 0..count {
            root.edges.push(JEdge {
                a,
                b: (a + 1) % count,
                id: a,
                layer: 0,
            });
        }
        root.children.push(Placement {
            term: 1,
            cells: u64::from(count),
            runs: vec![WireRun {
                start: 0,
                len: u64::from(count),
                wires: vec![
                    Some(Wire { base: 0, step: 1 }),
                    Some(Wire {
                        base: i64::from(count),
                        step: 0,
                    }),
                ],
            }],
        });
        let leaf = JTerm {
            vertices: 3,
            ports: vec![0, 1],
            endpoints: vec![Member::endpoint(2, 1)],
            edges: vec![
                JEdge {
                    a: 2,
                    b: 0,
                    id: 0,
                    layer: 0,
                },
                JEdge {
                    a: 2,
                    b: 1,
                    id: 1,
                    layer: 1,
                },
            ],
            ..Default::default()
        };
        let mut engine = JointEngine::default();
        let summary = engine.summarize(&[root, leaf], 2, 0, &[]);
        assert_eq!(
            summary.pairs_by_layers(),
            BTreeMap::from([(2, u128::from(count) * u128::from(count - 1) / 2)])
        );
        assert_eq!(engine.composed_child_ranges, 1);
    }
}
