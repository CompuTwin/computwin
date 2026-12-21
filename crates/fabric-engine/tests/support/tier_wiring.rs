//! Shared structural analysis of tiered (leaf/spine/core, host/leaf) fabrics (RT-ARCH-809).
//!
//! No design-specific code: a test states its expected tier counts, link counts and per-device
//! degrees as formulas of the design's parameters; `violations` checks the built model against
//! them with the product's materialized validation and graph analysis, and `mutations` produces
//! generic wrong variants that every family test must see rejected.
#![allow(dead_code)]
use fabric_model::{FabricDef, PortDirection};
use std::collections::{BTreeMap, BTreeSet};

/// The tier of a device path: `host` for computes, the switch tier otherwise.
pub fn tiers(f: &FabricDef) -> BTreeMap<String, String> {
    let mut map: BTreeMap<String, String> = f
        .computes
        .iter()
        .map(|c| (c.path.clone(), "host".to_owned()))
        .collect();
    map.extend(f.switches.iter().map(|s| (s.path.clone(), s.tier.clone())));
    map
}

/// The device that owns a port path, by longest device-path prefix.
pub fn owner<'a>(devices: &'a BTreeMap<String, String>, port: &str) -> Option<&'a str> {
    let mut path = port;
    while let Some((head, _)) = path.rsplit_once('/') {
        if let Some((device, _)) = devices.get_key_value(head) {
            return Some(device);
        }
        path = head;
    }
    None
}

/// What a tiered design must satisfy, as formulas of its parameters.
#[derive(Default, Clone)]
pub struct Expect {
    pub hosts: usize,
    /// Switch count per tier name.
    pub switches: BTreeMap<&'static str, usize>,
    /// Number of logical connections between a pair of tiers (names sorted lexicographically).
    pub links: BTreeMap<(&'static str, &'static str), usize>,
    /// Connections of every device of a tier to devices of each other tier: exactly this many,
    /// per (tier, other tier). Catches missing links and arity.
    pub degree: BTreeMap<(&'static str, &'static str), usize>,
    /// Every device pair of the two tiers is joined by exactly this many connections (a full
    /// bipartite stage), by sorted tier names.
    pub full_bipartite: BTreeMap<(&'static str, &'static str), usize>,
    /// Each connection's medium and positions, when uniform.
    pub positions: Option<u16>,
    /// Exact cable length in millimetres per tier pair, when the design fixes it.
    pub length_mm: BTreeMap<(&'static str, &'static str), u64>,
    /// Declared port count per switch tier.
    pub radix: BTreeMap<&'static str, usize>,
    /// Skip host-to-host reachability (a design whose planes are deliberately disjoint).
    pub skip_reachability: bool,
    /// Required direction of every host port (`None`: only that all host ports agree).
    pub host_direction: Option<PortDirection>,
    /// Only computes whose path contains this are real hosts for the port-role check (the rest
    /// are test-only probes).
    pub host_path_contains: Option<&'static str>,
    /// Skip the device placement check (a design that places only some devices).
    pub skip_placement: bool,
    /// Number of passive panels.
    pub panels: Option<usize>,
    /// Which leaf a host NIC port may attach to: `(host port path, leaf device path)`.
    pub host_rule: Option<fn(&str, &str) -> bool>,
}

fn key<'a>(a: &'a str, b: &'a str) -> (&'a str, &'a str) {
    if a <= b {
        (a, b)
    } else {
        (b, a)
    }
}

/// View of a compiled or stored model exposing its flat fabric and component tables.
pub trait DesignSource {
    fn flat_view(&self) -> std::borrow::Cow<'_, fabric_engine::model_store::FlatView>;
}

impl DesignSource for fabric_engine::model_store::FlatView {
    fn flat_view(&self) -> std::borrow::Cow<'_, fabric_engine::model_store::FlatView> {
        std::borrow::Cow::Borrowed(self)
    }
}

impl DesignSource for fabric_engine::model_store::StoredModel {
    fn flat_view(&self) -> std::borrow::Cow<'_, fabric_engine::model_store::FlatView> {
        std::borrow::Cow::Owned(self.flat_view().expect("flat view of stored model"))
    }
}

/// The device ports that must carry an installed optic, derived from the design's specifications
/// (RT-ARCH-809): every port of a device whose bound specification declares installed
/// transceivers. A test never states this; a design that authors no transceivers expects none.
pub fn optic_ports<D: DesignSource + ?Sized>(native: &D) -> BTreeSet<String> {
    let view = native.flat_view();
    let f = &view.fabric;
    f.computes
        .iter()
        .map(|d| (&d.path, &d.ports))
        .chain(f.switches.iter().map(|d| (&d.path, &d.ports)))
        .filter(|(path, _)| {
            view.components
                .get(path.as_str())
                .and_then(|id| view.component_bindings.get(id))
                .and_then(|b| b.get("specification_id"))
                .and_then(|v| v.as_str())
                .and_then(|spec_id| view.component_specifications.get(spec_id))
                .and_then(|spec| spec.get("transceivers"))
                .and_then(|t| t.as_array())
                .is_some_and(|t| !t.is_empty())
        })
        .flat_map(|(_, ports)| ports.iter().map(|p| p.path.clone()))
        .collect()
}

/// Every violation of `e` in `f`, with the product's own checks (`validate_materialized`) and the
/// graph analysis (host reachability) included.
pub fn violations(f: &FabricDef, e: &Expect, optics: &BTreeSet<String>) -> Vec<String> {
    let mut bad = Vec::new();
    let devices = tiers(f);
    let mut count = BTreeMap::<&str, usize>::new();
    for t in devices.values() {
        *count.entry(t).or_default() += 1;
    }
    if count.get("host").copied().unwrap_or(0) != e.hosts {
        bad.push(format!("hosts {:?} != {}", count.get("host"), e.hosts));
    }
    for (tier, n) in &e.switches {
        if count.get(tier).copied().unwrap_or(0) != *n {
            bad.push(format!("tier {tier}: {:?} != {n}", count.get(tier)));
        }
    }
    for s in &f.switches {
        if let Some(n) = e.radix.get(s.tier.as_str()) {
            if s.ports.len() != *n || s.num_ports as usize != *n {
                bad.push(format!("{} has {} ports, not {n}", s.path, s.ports.len()));
            }
        }
    }
    let known: BTreeSet<&str> = e.switches.keys().copied().chain(["host"]).collect();
    if let Some(t) = count.keys().find(|t| !known.contains(**t)) {
        bad.push(format!("unexpected tier {t}"));
    }
    let mut links = BTreeMap::<(&str, &str), usize>::new();
    let mut degree = BTreeMap::<(&str, &str), BTreeMap<&str, usize>>::new();
    let mut pair = BTreeMap::<(&str, &str), usize>::new();
    let mut ports = BTreeSet::new();
    for c in &f.connections {
        let (Some(a), Some(b)) = (owner(&devices, &c.src_path), owner(&devices, &c.dst_path))
        else {
            bad.push(format!(
                "connection {} - {} has a non-device end",
                c.src_path, c.dst_path
            ));
            continue;
        };
        if !ports.insert(&c.src_path) || !ports.insert(&c.dst_path) {
            bad.push("a port is cabled twice".to_owned());
        }
        if a == b {
            bad.push(format!("self connection on {a}"));
        }
        let (ta, tb) = (devices[a].as_str(), devices[b].as_str());
        *links.entry(key(ta, tb)).or_default() += 1;
        *degree.entry((ta, tb)).or_default().entry(a).or_default() += 1;
        *degree.entry((tb, ta)).or_default().entry(b).or_default() += 1;
        *pair
            .entry(if a <= b { (a, b) } else { (b, a) })
            .or_default() += 1;
        if let Some(want) = e.length_mm.get(&key(ta, tb)) {
            if c.length_nm.map(|l| l.nm()) != Some(want * 1_000_000) {
                bad.push(format!(
                    "length of {ta}-{tb} link {:?} != {want} mm",
                    c.length_nm
                ));
            }
        }
        if ta == "host" || tb == "host" {
            if let Some(rule) = e.host_rule {
                let (host_port, leaf) = if ta == "host" {
                    (&c.src_path, b)
                } else {
                    (&c.dst_path, a)
                };
                if !rule(host_port, leaf) {
                    bad.push(format!("host port {host_port} attached to {leaf}"));
                }
            }
        }
        if let Some(p) = e.positions {
            if c.positions != p {
                bad.push(format!("positions {} != {p}", c.positions));
            }
        }
    }
    for (k, n) in &e.links {
        if links.get(k).copied().unwrap_or(0) != *n {
            bad.push(format!("links {k:?}: {:?} != {n}", links.get(k)));
        }
    }
    if let Some(k) = links.keys().find(|k| !e.links.contains_key(*k)) {
        bad.push(format!("unexpected links between {k:?}"));
    }
    for ((tier, other), n) in &e.degree {
        let per = degree.get(&(*tier, *other));
        for (device, t) in &devices {
            if t == tier
                && per
                    .and_then(|p| p.get(device.as_str()))
                    .copied()
                    .unwrap_or(0)
                    != *n
            {
                bad.push(format!(
                    "{device} has degree {:?} to {other}, not {n}",
                    per.and_then(|p| p.get(device.as_str()))
                ));
                break;
            }
        }
    }
    for ((a, b), n) in &e.full_bipartite {
        for (x, tx) in &devices {
            for (y, ty) in &devices {
                if tx == a && ty == b && pair.get(&key2(x, y)).copied().unwrap_or(0) != *n {
                    bad.push(format!(
                        "{x} - {y}: {:?} links, not {n}",
                        pair.get(&key2(x, y))
                    ));
                    return bad;
                }
            }
        }
    }
    if let Some(n) = e.panels {
        if f.panels.len() != n {
            bad.push(format!("panels {} != {n}", f.panels.len()));
        }
    }
    if !e.skip_placement {
        bad.extend(placement_violations(f));
    }
    // Optics: exactly one installed optic on each port the specifications give one, none else.
    let bound: BTreeSet<&str> = f
        .transceivers
        .iter()
        .map(|t| t.bind_port.as_str())
        .collect();
    let want: BTreeSet<&str> = optics.iter().map(String::as_str).collect();
    if f.transceivers.len() != want.len() || bound != want {
        bad.push(format!(
            "transceivers {} for {} specified optic ports",
            f.transceivers.len(),
            want.len()
        ));
    }
    // Port roles: hosts face up, switch ports are fabric ports.
    let real = |c: &&fabric_model::ComputeDef| {
        e.host_path_contains
            .map_or(true, |needle| c.path.contains(needle))
    };
    let first = f
        .computes
        .iter()
        .filter(real)
        .flat_map(|c| &c.ports)
        .map(|p| p.direction)
        .next();
    let want = e.host_direction.or(first);
    if f.computes
        .iter()
        .filter(real)
        .flat_map(|c| &c.ports)
        .any(|p| Some(p.direction) != want)
    {
        bad.push("host port role".to_owned());
    }
    // Product analyses on the built model.
    if let Ok(view) = fabric_engine::materialization::materialize(f, Default::default()) {
        let failures = fabric_trust::validate_materialized(f, &view);
        if !failures.is_empty() {
            bad.push(format!(
                "validate_materialized: {} failures",
                failures.len()
            ));
        }
    } else {
        bad.push("materialization failed".to_owned());
    }
    if !e.skip_reachability {
        bad.extend(graph_violations(f));
    }
    bad
}

/// Every device is placed in a rack of the design at its own height; no two placed items overlap.
pub fn placement_violations(f: &FabricDef) -> Vec<String> {
    let mut bad = Vec::new();
    let racks: BTreeSet<&str> = f.racks.iter().map(|r| r.id.as_str()).collect();
    for (path, height) in f
        .computes
        .iter()
        .map(|d| (&d.path, d.height_u))
        .chain(f.switches.iter().map(|d| (&d.path, d.height_u)))
    {
        match f.device_rack_placements.get(path) {
            Some(p) if racks.contains(p.rack_path.as_str()) && Some(p.height_u) == height => {}
            other => {
                if !(other.is_none() && f.device_rack_placements.is_empty()) {
                    bad.push(format!("placement of {path}: {other:?}"));
                }
            }
        }
    }
    let mut by_rack: BTreeMap<&str, Vec<(u32, u32)>> = BTreeMap::new();
    for p in f.device_rack_placements.values() {
        by_rack
            .entry(&p.rack_path)
            .or_default()
            .push((p.start_u, p.start_u + p.height_u));
    }
    for (rack, mut spans) in by_rack {
        spans.sort();
        if spans.windows(2).any(|w| w[0].1 > w[1].0) {
            bad.push(format!("overlap in {rack}"));
        }
    }
    bad
}

fn key2<'a>(x: &'a str, y: &'a str) -> (&'a str, &'a str) {
    if x <= y {
        (x, y)
    } else {
        (y, x)
    }
}

/// The product graph's reachability: every host NIC reaches every other host NIC.
pub fn graph_violations(f: &FabricDef) -> Vec<String> {
    use fabric_graph::EdgeSink;
    let out = tempfile::tempdir().unwrap();
    let Ok(count) = fabric_engine::graph_lowering_cardinality(f) else {
        return vec!["graph lowering cardinality".into()];
    };
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        out.path(),
        fabric_graph::TopologyMetadata {
            name: f.name.clone(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    let Ok(scope) = fabric_engine::native_reachability_scope_contract(f) else {
        return vec!["reachability scope".into()];
    };
    if fabric_engine::lower_fabric_to_graph(f, scope, &mut builder).is_err() {
        return vec!["graph lowering".into()];
    }
    builder.finish().unwrap();
    let graph = fabric_graph::FabricGraph::open(out.path()).unwrap();
    let nics: Vec<u32> = f
        .computes
        .iter()
        .filter_map(|c| c.ports.first())
        .filter_map(|p| graph.vertex_by_path(&p.path).map(|v| v.index()))
        .collect();
    let mut bad = Vec::new();
    if nics.len() != f.computes.len() {
        bad.push("a host NIC has no graph vertex".to_owned());
    }
    if let Some(&first) = nics.first() {
        let reach = fabric_analysis::reachability::bfs_reachable(&graph, first);
        if nics.iter().any(|n| !reach.is_reachable(*n)) {
            bad.push("a host is unreachable".to_owned());
        }
    }
    bad
}

/// Generic wrong variants of a design: a removed link per tier pair, two swapped far-apart
/// endpoints per tier pair, a wrong host port role and a switch missing a port.
pub fn mutations(f: &FabricDef, e: &Expect, optics: &BTreeSet<String>) -> Vec<(String, FabricDef)> {
    let devices = tiers(f);
    let mut out = Vec::new();
    let mut by_pair: BTreeMap<(String, String), Vec<usize>> = BTreeMap::new();
    for (i, c) in f.connections.iter().enumerate() {
        if let (Some(a), Some(b)) = (owner(&devices, &c.src_path), owner(&devices, &c.dst_path)) {
            let (ta, tb) = (devices[a].clone(), devices[b].clone());
            by_pair
                .entry(if ta <= tb { (ta, tb) } else { (tb, ta) })
                .or_default()
                .push(i);
        }
    }
    for ((a, b), idx) in &by_pair {
        let mut m = f.clone();
        m.connections.remove(idx[0]);
        out.push((format!("removed {a}-{b} link"), m));
        // Swap the far ends of two links whose endpoints are all different devices.
        let dev = |i: usize| {
            (
                owner(&devices, &f.connections[i].src_path)
                    .unwrap()
                    .to_owned(),
                owner(&devices, &f.connections[i].dst_path)
                    .unwrap()
                    .to_owned(),
            )
        };
        let first = dev(idx[0]);
        if let Some(&j) = idx.iter().rev().find(|&&j| {
            let d = dev(j);
            d.0 != first.0 && d.1 != first.1 && d.0 != first.1 && d.1 != first.0
        }) {
            let mut m = f.clone();
            let (x, y) = (
                m.connections[idx[0]].dst_path.clone(),
                m.connections[j].dst_path.clone(),
            );
            m.connections[idx[0]].dst_path = y;
            m.connections[j].dst_path = x;
            out.push((format!("swapped {a}-{b} endpoints"), m));
        }
    }
    let mut m = f.clone();
    let host = m
        .computes
        .iter()
        .position(|c| {
            e.host_path_contains
                .map_or(true, |needle| c.path.contains(needle))
        })
        .unwrap();
    m.computes[host].ports[0].direction = match m.computes[host].ports[0].direction {
        PortDirection::Fabric => PortDirection::Up,
        _ => PortDirection::Fabric,
    };
    out.push(("host port role".to_owned(), m));
    let mut m = f.clone();
    m.switches[0].ports.pop();
    m.switches[0].num_ports -= 1;
    out.push(("switch missing a port".to_owned(), m));
    if !optics.is_empty() {
        let mut m = f.clone();
        m.transceivers.clear();
        out.push(("no optics installed".to_owned(), m));
        let mut m = f.clone();
        m.transceivers.pop();
        out.push(("an optic missing".to_owned(), m));
    } else {
        // Not expected: installing one must be flagged.
        let mut m = f.clone();
        m.transceivers.push(
            serde_json::from_value(serde_json::json!({
                "id": "extra", "capacity_bps": 1_000_000_000u64,
                "bind_port": f.computes[0].ports[0].path, "connector_ids": []
            }))
            .expect("a minimal transceiver"),
        );
        out.push(("an unexpected optic".to_owned(), m));
    }
    out
}

/// The design satisfies `e` and every generic mutation of it is rejected.
pub fn assert_verified<D: DesignSource + ?Sized>(name: &str, native: &D, e: &Expect) {
    assert_verified_with(name, native, e, &|_| Vec::new());
}

/// As [`assert_verified`], with design-specific checks `extra` that mutations must also trip. The
/// installed optics expected are derived from the design's specifications ([`optic_ports`]).
pub fn assert_verified_with<D: DesignSource + ?Sized>(
    name: &str,
    native: &D,
    e: &Expect,
    extra: &dyn Fn(&FabricDef) -> Vec<String>,
) {
    let view = native.flat_view();
    let f = &view.fabric;
    let optics = optic_ports(&*view);
    let all = |f: &FabricDef| {
        let mut bad = violations(f, e, &optics);
        bad.extend(extra(f));
        bad
    };
    let bad = all(f);
    assert!(bad.is_empty(), "{name}: {bad:#?}");
    for (what, m) in mutations(f, e, &optics) {
        assert!(
            !all(&m).is_empty(),
            "{name}: mutation `{what}` must be rejected"
        );
    }
}

/// Segment of `path` through the first segment that starts with `marker` (a scope such as a row).
pub fn scope<'a>(path: &'a str, marker: &str) -> Option<&'a str> {
    let start = path.find(marker)?;
    let end = path[start..].find('/').map(|i| start + i)?;
    // include the following `/row`-style segment
    let tail = path[end + 1..]
        .find('/')
        .map(|i| end + 1 + i)
        .unwrap_or(path.len());
    Some(&path[..tail])
}

/// A rotated-uplink stage (`rt_small_dc_rotated_uplinks`): leaf `l` uplink `k`, on leaf port
/// `leaf_base + k`, goes to spine `(l + k) % spines` port `l * (uplinks / spines) + k / spines`.
pub struct Rotated {
    pub leaves: Vec<String>,
    pub spines: Vec<String>,
    pub uplinks: usize,
    pub leaf_base: usize,
}

pub fn rotated_violations(f: &FabricDef, r: &Rotated) -> Vec<String> {
    let have: BTreeSet<(String, String)> = f
        .connections
        .iter()
        .map(|c| {
            let mut ends = [c.src_path.clone(), c.dst_path.clone()];
            ends.sort();
            let [a, b] = ends;
            (a, b)
        })
        .collect();
    let s = r.spines.len();
    let mut bad = Vec::new();
    for (l, leaf) in r.leaves.iter().enumerate() {
        for k in 0..r.uplinks {
            let a = format!("{leaf}/p{}", r.leaf_base + k);
            let b = format!("{}/p{}", r.spines[(l + k) % s], l * (r.uplinks / s) + k / s);
            let pair = if a <= b {
                (a.clone(), b.clone())
            } else {
                (b.clone(), a.clone())
            };
            if !have.contains(&pair) {
                bad.push(format!("missing rotated uplink {a} - {b}"));
                return bad;
            }
        }
    }
    bad
}
