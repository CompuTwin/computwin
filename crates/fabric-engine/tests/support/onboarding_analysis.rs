//! RT-ARCH-809: shared analysis for the onboarding and cut-sheet halls. Nothing here reads a saved
//! expansion.
//!
//! A test states its design as formulas of the design's own parameters and builds an [`Expected`]
//! description from them: devices, rack coordinates, rack units, logical connections, and the
//! physical cable segments (patch cable, trunk, patch cable) that realize each connection through
//! the rack panels. [`violations`] checks a built model against that description, and
//! [`check`] adds the product's own analyses on the built model: materialization,
//! `validate_materialized`, physical route tracing, port-level plane reachability and the
//! persistence round trip. Every check takes a plain `&FabricDef` so a test can feed it a mutated
//! clone and require that it is rejected.
#![allow(dead_code)]
use fabric_model::{CableMedium, FabricDef, PortDirection};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt::Debug,
    path::PathBuf,
    sync::Arc,
};

#[path = "fabric_analysis.rs"]
pub mod generic;

pub type Pair = [String; 2];

/// The sorted endpoint pair of a cable or connection.
pub fn pair(a: &str, b: &str) -> Pair {
    let mut e = [a.to_owned(), b.to_owned()];
    e.sort();
    e
}

/// The position of `value` among the decimal labels `first, first + step, ...` (`count` of them)
/// when the labels are ordered as text, the way an authored cut-sheet sorts peer port labels
/// (`10` before `2`). Patch-panel faces are laid out in this order.
pub fn lexical_rank(value: usize, first: usize, step: usize, count: usize) -> usize {
    let mut labels: Vec<String> = (0..count).map(|i| (first + i * step).to_string()).collect();
    labels.sort();
    labels
        .iter()
        .position(|l| *l == value.to_string())
        .expect("the value is one of the labels")
}

pub fn front(panel: &str, i: usize) -> String {
    format!("{panel}/f{i}")
}
pub fn back(panel: &str, i: usize) -> String {
    format!("{panel}/b{i}")
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A component of a configured specification (an input the design is authored against).
pub fn spec_component(files: &[&str], id: &str) -> Value {
    for file in files {
        let path = root().join("specifications/configured").join(file);
        let doc: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        if let Some(c) = doc["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
        {
            return c.clone();
        }
    }
    panic!("specification {id} not found in {files:?}");
}

/// `rack_units` fact of a configured component.
pub fn spec_rack_units(files: &[&str], id: &str) -> u32 {
    spec_component(files, id)["facts"]["rack_units"]["value"]["literal"]
        .as_u64()
        .unwrap_or_else(|| panic!("{id} has no literal rack_units")) as u32
}

pub struct Compute {
    pub nics: u32,
    pub nvlink: u32,
    pub height: u32,
}
pub struct Switch {
    pub tier: &'static str,
    pub ports: u32,
    pub height: u32,
}
pub struct Panel {
    pub rack: String,
    /// The configured panel component the panel is bound to.
    pub spec: String,
}
pub struct Rack {
    pub row: String,
    pub x_mm: i64,
    pub z_mm: i64,
}

/// What a built model must contain, derived from the design's parameters.
pub struct Expected {
    pub spec_files: Vec<&'static str>,
    pub computes: BTreeMap<String, Compute>,
    pub switches: BTreeMap<String, Switch>,
    pub racks: BTreeMap<String, Rack>,
    pub panels: BTreeMap<String, Panel>,
    /// device or panel path -> (rack, start U, height U)
    pub placements: BTreeMap<String, (String, u32, u32)>,
    /// Logical connection endpoints -> (fiber positions, length in nm).
    pub links: BTreeMap<Pair, (u32, u64)>,
    /// Physical cable segments: endpoint faces and length in mm.
    pub cables: BTreeSet<(Pair, u64)>,
    pub planes: BTreeMap<String, BTreeSet<String>>,
    pub rate_bps: u64,
    pub connector: String,
    /// Catalog identity and form factor of every installed optic.
    pub optic: (String, String),
    /// Ports that carry an installed optic, in addition to every computer NIC.
    pub optic_switch_tiers: Vec<&'static str>,
}

impl Expected {
    /// The expected model of a design whose devices are authored against `files`, with the link
    /// rate, connector and installed optics the specification of `device` declares.
    pub fn for_device(spec_files: &[&'static str], device: &str) -> Self {
        let component = spec_component(spec_files, device);
        let rate_bps = component["modes"][0]["rate_bps"]["literal"]
            .as_u64()
            .unwrap();
        let connector = component["terminals"][0]["connector"]
            .as_str()
            .unwrap()
            .to_owned();
        let optic = (
            component["transceivers"][0]["catalog_ref"]
                .as_str()
                .unwrap()
                .to_owned(),
            component["port_capacity_partitions"][0]["form_factor"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
        Self {
            spec_files: spec_files.to_vec(),
            computes: BTreeMap::new(),
            switches: BTreeMap::new(),
            racks: BTreeMap::new(),
            panels: BTreeMap::new(),
            placements: BTreeMap::new(),
            links: BTreeMap::new(),
            cables: BTreeSet::new(),
            planes: BTreeMap::new(),
            rate_bps,
            connector,
            optic,
            optic_switch_tiers: vec!["leaf", "spine", "core"],
        }
    }

    pub fn rack(&mut self, id: &str, row: &str, x_mm: i64, z_mm: i64) {
        let row = row.to_owned();
        assert!(self
            .racks
            .insert(id.to_owned(), Rack { row, x_mm, z_mm })
            .is_none());
    }

    pub fn compute(&mut self, path: &str, nics: u32, nvlink: u32, height: u32) {
        assert!(self
            .computes
            .insert(
                path.to_owned(),
                Compute {
                    nics,
                    nvlink,
                    height
                }
            )
            .is_none());
    }

    pub fn switch(&mut self, path: &str, tier: &'static str, ports: u32, height: u32) {
        assert!(self
            .switches
            .insert(
                path.to_owned(),
                Switch {
                    tier,
                    ports,
                    height
                }
            )
            .is_none());
    }

    pub fn place(&mut self, device: &str, rack: &str, start_u: u32, height_u: u32) {
        assert!(self
            .placements
            .insert(device.to_owned(), (rack.to_owned(), start_u, height_u))
            .is_none());
    }

    /// A passive panel at `start_u`; its height follows from the specification's row layout.
    pub fn panel(&mut self, id: &str, rack: &str, spec: &str, start_u: u32) {
        let component = spec_component(&self.spec_files, spec);
        let positions = component["panel"]["front"].as_array().unwrap().len() as u32;
        let layout: fabric_model::PanelRowLayout =
            serde_json::from_value(component["panel"]["row_layout"].clone()).unwrap();
        let height = layout.required_height_u(positions, positions).unwrap();
        self.panels.insert(
            id.to_owned(),
            Panel {
                rack: rack.to_owned(),
                spec: spec.to_owned(),
            },
        );
        self.place(id, rack, start_u, height);
    }

    /// One logical connection that is a single cable between two device ports.
    pub fn direct(&mut self, a: &str, b: &str, positions: u32, length_mm: u64) {
        self.link(a, b, positions, length_mm);
        assert!(self.cables.insert((pair(a, b), length_mm)));
    }

    fn link(&mut self, a: &str, b: &str, positions: u32, length_mm: u64) {
        assert!(self
            .links
            .insert(pair(a, b), (positions, length_mm * 1_000_000))
            .is_none());
    }

    /// One logical connection `a` to `b` realized as patch cable, trunk and patch cable:
    /// `a` to face `ia` of `panel_a`, the straight-through back face `ia` of `panel_a` to back
    /// face `ib` of `panel_b`, and front face `ib` of `panel_b` to `b`.
    #[allow(clippy::too_many_arguments)]
    pub fn routed(
        &mut self,
        (a, panel_a, ia): (&str, &str, usize),
        (b, panel_b, ib): (&str, &str, usize),
        positions: u32,
        patch_a_mm: u64,
        trunk_mm: u64,
        patch_b_mm: u64,
    ) {
        self.link(a, b, positions, patch_a_mm + trunk_mm + patch_b_mm);
        for cable in [
            (pair(a, &front(panel_a, ia)), patch_a_mm),
            (pair(&back(panel_a, ia), &back(panel_b, ib)), trunk_mm),
            (pair(&front(panel_b, ib), b), patch_b_mm),
        ] {
            assert!(self.cables.insert(cable), "cable listed twice");
        }
    }
}

/// Record the difference between two maps (missing, unexpected and differing keys).
fn diff<K: Ord + Debug + Clone, V: PartialEq + Debug>(
    bad: &mut Vec<String>,
    what: &str,
    actual: &BTreeMap<K, V>,
    want: &BTreeMap<K, V>,
) {
    let missing: Vec<&K> = want.keys().filter(|k| !actual.contains_key(*k)).collect();
    let extra: Vec<&K> = actual.keys().filter(|k| !want.contains_key(*k)).collect();
    let differing: Vec<(&K, &V, &V)> = want
        .iter()
        .filter_map(|(k, w)| actual.get(k).filter(|a| *a != w).map(|a| (k, a, w)))
        .collect();
    if !missing.is_empty() || !extra.is_empty() || !differing.is_empty() {
        bad.push(format!(
            "{what}: {} missing {:?}, {} unexpected {:?}, {} differing {:?}",
            missing.len(),
            &missing[..missing.len().min(2)],
            extra.len(),
            &extra[..extra.len().min(2)],
            differing.len(),
            &differing[..differing.len().min(2)]
        ));
    }
}

fn set_diff<T: Ord + Debug + Clone>(
    bad: &mut Vec<String>,
    what: &str,
    actual: &BTreeSet<T>,
    want: &BTreeSet<T>,
) {
    let missing: Vec<&T> = want.difference(actual).collect();
    let extra: Vec<&T> = actual.difference(want).collect();
    if !missing.is_empty() || !extra.is_empty() {
        bad.push(format!(
            "{what}: {} missing {:?}, {} unexpected {:?}",
            missing.len(),
            &missing[..missing.len().min(2)],
            extra.len(),
            &extra[..extra.len().min(2)]
        ));
    }
}

fn ports_of(ports: &[fabric_model::PortDef]) -> Vec<(u32, String, PortDirection)> {
    ports
        .iter()
        .map(|p| (p.index as u32, p.path.clone(), p.direction))
        .collect()
}

/// The physical cables of a model: connectors grouped by mate key, each group exactly two faces
/// with the same stock length and connector type. Endpoint is the bound port or face.
fn cable_groups(f: &FabricDef, bad: &mut Vec<String>) -> BTreeSet<(Pair, u64)> {
    let mut groups: BTreeMap<String, Vec<&fabric_model::ConnectorDef>> = BTreeMap::new();
    for c in &f.connectors {
        match &c.mate_key {
            Some(k) => groups.entry(k.clone()).or_default().push(c),
            None => bad.push(format!("unmated connector {}", c.id)),
        }
    }
    let mut cables = BTreeSet::new();
    let mut faces = BTreeSet::new();
    for (key, g) in groups {
        if g.len() != 2 {
            bad.push(format!("cable {key} has {} connectors", g.len()));
            continue;
        }
        let (a, b) = (g[0], g[1]);
        if a.length_m != b.length_m
            || a.connector_type != b.connector_type
            || a.medium != b.medium
            || a.medium != Some(CableMedium::Fiber)
        {
            bad.push(format!("cable {key} ends disagree"));
        }
        let end = |c: &fabric_model::ConnectorDef| {
            c.bind_port.clone().unwrap_or_else(|| c.id.to_string())
        };
        let (ea, eb) = (end(a), end(b));
        for e in [&ea, &eb] {
            if !faces.insert(e.clone()) {
                bad.push(format!("face {e} carries two cables"));
            }
        }
        let mm = (a.length_m.unwrap_or(0.0) * 1000.0).round() as u64;
        cables.insert((pair(&ea, &eb), mm));
    }
    cables
}

/// Every deviation of the built model from the description. Empty means the model is right.
pub fn violations(f: &FabricDef, e: &Expected) -> Vec<String> {
    let mut bad = Vec::new();

    // Devices: identity, counts, heights and the exact port inventory with roles.
    let actual: BTreeMap<_, _> = f
        .computes
        .iter()
        .map(|c| {
            (
                c.path.clone(),
                (
                    c.num_nics,
                    c.num_nvlink_ports,
                    c.height_u,
                    ports_of(&c.ports),
                    ports_of(&c.nvlink_ports),
                ),
            )
        })
        .collect();
    let want: BTreeMap<_, _> = e
        .computes
        .iter()
        .map(|(p, c)| {
            (
                p.clone(),
                (
                    c.nics,
                    c.nvlink,
                    Some(c.height),
                    (0..c.nics)
                        .map(|i| (i, format!("{p}/nic{i}"), PortDirection::Up))
                        .collect::<Vec<_>>(),
                    (0..c.nvlink)
                        .map(|g| (g, format!("{p}/nvlink{g}"), PortDirection::Fabric))
                        .collect::<Vec<_>>(),
                ),
            )
        })
        .collect();
    diff(&mut bad, "computers", &actual, &want);
    let actual: BTreeMap<_, _> = f
        .switches
        .iter()
        .map(|s| {
            (
                s.path.clone(),
                (s.tier.clone(), s.num_ports, s.height_u, ports_of(&s.ports)),
            )
        })
        .collect();
    let want: BTreeMap<_, _> = e
        .switches
        .iter()
        .map(|(p, s)| {
            (
                p.clone(),
                (
                    s.tier.to_owned(),
                    s.ports,
                    Some(s.height),
                    (0..s.ports)
                        .map(|i| (i, format!("{p}/p{i}"), PortDirection::Fabric))
                        .collect::<Vec<_>>(),
                ),
            )
        })
        .collect();
    diff(&mut bad, "switches", &actual, &want);

    // Racks: row ownership and floor coordinates; heights above the floor are not authored.
    let actual: BTreeMap<_, _> = f
        .racks
        .iter()
        .map(|r| {
            let p = r.position_3d.as_ref();
            (
                r.id.clone(),
                (
                    r.row.clone(),
                    p.map(|p| ((p.x * 1000.0).round() as i64, (p.y * 1000.0).round() as i64)),
                    p.map(|p| (p.z * 1000.0).round() as i64),
                ),
            )
        })
        .collect();
    let want: BTreeMap<_, _> = e
        .racks
        .iter()
        .map(|(id, r)| {
            (
                id.clone(),
                (Some(r.row.clone()), Some((r.x_mm, 0)), Some(r.z_mm)),
            )
        })
        .collect();
    diff(&mut bad, "racks", &actual, &want);

    // Panels: bound to their rack, sized and wired as the specification declares.
    let actual: BTreeMap<_, _> = f
        .panels
        .iter()
        .map(|p| (p.id.clone(), p.rack_id.clone()))
        .collect();
    let want: BTreeMap<_, _> = e
        .panels
        .iter()
        .map(|(id, p)| (id.clone(), p.rack.clone()))
        .collect();
    diff(&mut bad, "panels", &actual, &want);
    for p in &f.panels {
        let Some(want) = e.panels.get(&p.id) else {
            continue;
        };
        let spec = spec_component(&e.spec_files, &want.spec);
        let faces = |side: &str| -> Vec<String> {
            spec["panel"][side]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| format!("{}/{}", p.id, t.as_str().unwrap()))
                .collect()
        };
        let layout: fabric_model::PanelRowLayout =
            serde_json::from_value(spec["panel"]["row_layout"].clone()).unwrap();
        let ok = p.positions as usize == faces("front").len()
            && p.effective_back_positions() as usize == faces("back").len()
            && p.front_ports.as_deref() == Some(&faces("front")[..])
            && p.back_ports.as_deref() == Some(&faces("back")[..])
            && p.row_layout == Some(layout)
            && serde_json::to_value(&p.wiring)
                .unwrap()
                .to_string()
                .to_lowercase()
                .replace('_', "")
                .contains(&spec["panel"]["wiring"].as_str().unwrap().replace('_', ""))
            && p.height_u == Some(layout.required_height_u(p.positions, p.positions).unwrap())
            && p.geometry.is_none()
            && p.position_3d.is_none()
            && p.part.is_none()
            && e.placements.get(&p.id).map(|pl| pl.2) == p.height_u;
        if !ok {
            bad.push(format!("panel {} differs from its specification", p.id));
        }
    }

    // Rack units, devices and panels together.
    let actual: BTreeMap<_, _> = f
        .device_rack_placements
        .iter()
        .map(|(k, p)| (k.clone(), (p.rack_path.clone(), p.start_u, p.height_u)))
        .collect();
    diff(&mut bad, "rack units", &actual, &e.placements);
    bad.extend(generic::placement_violations(f));
    for (path, p) in &f.device_rack_placements {
        if p.start_u + p.height_u > 43 {
            bad.push(format!("{path} extends above the 42U rack"));
        }
    }

    // Logical connections: endpoints, fiber count and total length.
    let mut seen = BTreeSet::new();
    let actual: BTreeMap<Pair, (u32, u64)> = f
        .connections
        .iter()
        .map(|c| {
            if c.medium != CableMedium::Fiber {
                bad.push(format!("{} is not fiber", c.src_path));
            }
            let key = pair(&c.src_path, &c.dst_path);
            if !seen.insert(key.clone()) {
                bad.push(format!("duplicate connection {key:?}"));
            }
            (key, (c.positions as u32, c.length_nm.map_or(0, |l| l.nm())))
        })
        .collect();
    diff(&mut bad, "connections", &actual, &e.links);
    bad.extend(generic::port_use_violations(f));

    // Physical cables, one per segment.
    let cables = cable_groups(f, &mut bad);
    set_diff(&mut bad, "cables", &cables, &e.cables);
    if f.connectors.iter().any(|c| c.connector_type != e.connector) {
        bad.push(format!("a connector is not {}", e.connector));
    }

    // Installed optics: one per computer NIC and per fabric switch port, at the authored rate.
    let optic_ports: BTreeSet<String> = f
        .computes
        .iter()
        .flat_map(|c| c.ports.iter().map(|p| p.path.clone()))
        .chain(
            f.switches
                .iter()
                .filter(|s| e.optic_switch_tiers.contains(&s.tier.as_str()))
                .flat_map(|s| s.ports.iter().map(|p| p.path.clone())),
        )
        .collect();
    let (catalog, form) = (e.optic.0.as_str(), e.optic.1.as_str());
    let mut bound = BTreeSet::new();
    for t in &f.transceivers {
        let device = t.bind_port.rsplit_once('/').map(|(d, _)| d.to_owned());
        let ok = t.capacity_bps == e.rate_bps
            && t.catalog_ref.as_deref() == Some(catalog)
            && t.form_factor.as_deref() == Some(form)
            && t.connector_ids == [t.bind_port.clone()]
            && t.connector_types == [e.connector.clone()]
            && t.device_path == device
            && t.part.is_none()
            && t.connector_lane_ports.is_empty()
            && Some(t.id.clone())
                == device
                    .zip(t.port_index)
                    .map(|(d, i)| format!("{d}/xcvr{i}"));
        if !ok {
            bad.push(format!(
                "installed optic {} is wrong: {}",
                t.id,
                serde_json::to_string(t).unwrap()
            ));
        }
        if !bound.insert(t.bind_port.clone()) {
            bad.push(format!("two optics on {}", t.bind_port));
        }
    }
    set_diff(&mut bad, "optic ports", &bound, &optic_ports);

    // Reachability requirements: the domains the design declares.
    let actual: BTreeMap<_, _> = f
        .required_reachability_domains
        .iter()
        .map(|(k, v)| (k.clone(), v.iter().cloned().collect::<BTreeSet<_>>()))
        .collect();
    diff(&mut bad, "reachability domains", &actual, &e.planes);

    // No invented geometry, and a consistent hierarchy.
    if f.computes.iter().any(|c| c.position_3d.is_some())
        || f.switches.iter().any(|s| s.position_3d.is_some())
        || !f.device_geometry.is_empty()
    {
        bad.push("invented device coordinates or geometry".into());
    }
    bad.extend(hierarchy_violations(f));
    bad
}

/// The module hierarchy is a tree whose leaves are the placed devices: every node's parent exists
/// and is a path prefix, racks are under their row, and every placed device or panel is a child
/// of the rack that holds it.
pub fn hierarchy_violations(f: &FabricDef) -> Vec<String> {
    let mut bad = Vec::new();
    let nodes: BTreeMap<&str, Option<&str>> = f
        .graph_hierarchy
        .iter()
        .map(|n| (n.path.as_str(), n.parent_path.as_deref()))
        .collect();
    if nodes.len() != f.graph_hierarchy.len() {
        bad.push("duplicate hierarchy identity".into());
    }
    for (path, parent) in &nodes {
        match parent {
            Some(p) if nodes.contains_key(p) && path.starts_with(&format!("{p}/")) => {}
            None if !path.contains('/') => {}
            other => bad.push(format!("hierarchy node {path} has parent {other:?}")),
        }
    }
    // A rack's row is an ancestor of the rack in the hierarchy (a plane scope may sit between).
    for r in &f.racks {
        let mut at = nodes.get(r.id.as_str()).copied().flatten();
        let mut under_row = r.row.is_none();
        while let Some(parent) = at {
            under_row |= Some(parent) == r.row.as_deref();
            at = nodes.get(parent).copied().flatten();
        }
        if !under_row {
            bad.push(format!("rack {} is not under its row", r.id));
        }
    }
    for (device, p) in &f.device_rack_placements {
        if nodes.get(device.as_str()).copied().flatten() != Some(p.rack_path.as_str()) {
            bad.push(format!("{device} is not under its rack {}", p.rack_path));
        }
    }
    bad
}

/// Port-level hop distances from every computer NIC: a NIC terminates paths (computers do not
/// relay between their NICs) and every port of a switch is the one switch vertex.
pub fn nic_distances(f: &FabricDef) -> BTreeMap<String, BTreeMap<String, usize>> {
    let nics: BTreeSet<&str> = f
        .computes
        .iter()
        .flat_map(|d| d.ports.iter().map(|p| p.path.as_str()))
        .collect();
    let vertex = |port: &str| -> String {
        if nics.contains(port) {
            port.to_owned()
        } else {
            generic::device_of(port).to_owned()
        }
    };
    let mut adj: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for c in &f.connections {
        let (a, b) = (vertex(&c.src_path), vertex(&c.dst_path));
        adj.entry(a.clone()).or_default().push(b.clone());
        adj.entry(b).or_default().push(a);
    }
    nics.iter()
        .map(|start| {
            let mut dist = BTreeMap::from([((*start).to_owned(), 0usize)]);
            let mut queue = VecDeque::from([(*start).to_owned()]);
            while let Some(v) = queue.pop_front() {
                if v != *start && nics.contains(v.as_str()) {
                    continue;
                }
                for w in adj.get(&v).into_iter().flatten() {
                    if !dist.contains_key(w) {
                        dist.insert(w.clone(), dist[&v] + 1);
                        queue.push_back(w.clone());
                    }
                }
            }
            let reached = nics
                .iter()
                .filter_map(|n| dist.get(*n).map(|d| ((*n).to_owned(), *d)))
                .collect();
            ((*start).to_owned(), reached)
        })
        .collect()
}

/// Each declared plane is its own island: from any NIC the reachable NICs are exactly the NICs
/// of the plane that NIC belongs to (including itself at distance 0), and `expected_hops`, when
/// given, states the hop count between two NICs of a plane.
pub fn plane_violations(
    f: &FabricDef,
    e: &Expected,
    expected_hops: Option<&dyn Fn(&str, &str) -> usize>,
) -> Vec<String> {
    let mut bad = Vec::new();
    let islands: Vec<&BTreeSet<String>> = if e.planes.is_empty() {
        vec![]
    } else {
        e.planes.values().collect()
    };
    let dist = nic_distances(f);
    for (start, reached) in &dist {
        let island: BTreeSet<&String> = if islands.is_empty() {
            dist.keys().collect()
        } else {
            match islands.iter().find(|i| i.contains(start)) {
                Some(i) => i.iter().collect(),
                None => {
                    bad.push(format!("{start} is in no plane"));
                    continue;
                }
            }
        };
        let got: BTreeSet<&String> = reached.keys().collect();
        if got != island {
            bad.push(format!(
                "{start} reaches {} NICs, its plane has {}",
                got.len(),
                island.len()
            ));
        }
        if let Some(hops) = expected_hops {
            for (other, d) in reached {
                if other != start && *d != hops(start, other) {
                    bad.push(format!("{start} to {other}: {d} hops"));
                }
            }
        }
    }
    bad
}

/// Physical routes by the product's own tracer: every logical connection is one cable, or a
/// patch cable, trunk and patch cable through two panels, whose lengths add up to the logical
/// length and whose cables are exactly the connection's authored segments.
pub fn route_violations(f: &FabricDef) -> Vec<String> {
    use fabric_engine::physical_routes::{
        diagnose_physical_route_for_connection, diagnose_physical_routes, PhysicalCableRole,
        PhysicalRouteSegment,
    };
    let index = match diagnose_physical_routes(Arc::new(f.clone())) {
        Ok(index) => index,
        Err(error) => return vec![format!("physical routes cannot be established: {error}")],
    };
    let mut bad = Vec::new();
    for (ordinal, c) in f.connections.iter().enumerate() {
        let route = match diagnose_physical_route_for_connection(&index, ordinal) {
            Ok(route) => route.into_route_for_diagnostic_rendering(),
            Err(error) => {
                bad.push(format!("route of {}: {error}", c.src_path));
                continue;
            }
        };
        let cables: Vec<_> = route
            .segments
            .iter()
            .filter_map(|s| match s {
                PhysicalRouteSegment::Cable {
                    mate_key,
                    role,
                    length,
                    ..
                } => Some((mate_key.clone(), *role, *length)),
                PhysicalRouteSegment::PanelCross { .. } => None,
            })
            .collect();
        let roles: Vec<_> = cables.iter().map(|c| c.1).collect();
        let shape_ok = match cables.len() {
            1 => true,
            3 => {
                roles
                    == [
                        PhysicalCableRole::PatchSrc,
                        PhysicalCableRole::Trunk,
                        PhysicalCableRole::PatchDst,
                    ]
            }
            _ => false,
        };
        let keys: BTreeSet<&String> = cables.iter().map(|c| &c.0).collect();
        let authored: BTreeSet<&String> = c.segment_cable_ids.iter().collect();
        let total: Option<u64> = cables
            .iter()
            .map(|c| c.2.map(|l| l.nm()))
            .sum::<Option<u64>>();
        if !shape_ok || keys != authored || total != c.length_nm.map(|l| l.nm()) {
            bad.push(format!(
                "route of {} is not its authored cable chain",
                c.src_path
            ));
        }
    }
    bad
}

/// A compute rack with its NVLink switch, for [`nvlink_violations`].
pub struct NvRack {
    pub rack: String,
    pub nodes: Vec<String>,
    pub switch: String,
}

/// The GPU ownership and NVLink incidence of eight-GPU computers: each computer owns `gpus`
/// GPU packages bound to its NVLink ports, the rack's NVLink switch forwards among all its
/// ports, and GPU `g` of node `n` is wired to switch port `n * gpus + g`. Nothing about GPU
/// capacity or link rate is invented.
pub fn nvlink_violations(f: &FabricDef, racks: &[NvRack], gpus: u32) -> Vec<String> {
    use fabric_model::internal_topology::{
        ComponentKind, InternalPhysicalRealization, PortForwarding,
    };
    let mut bad = Vec::new();
    let Some(topology) = f.internal_topology.as_ref() else {
        return vec!["no internal topology".into()];
    };
    let computers: BTreeSet<&String> = racks.iter().flat_map(|r| &r.nodes).collect();
    if topology.instances.len() != computers.len() {
        bad.push(format!("{} computer instances", topology.instances.len()));
    }
    for owner in &computers {
        let Some(instance) = topology.instances.iter().find(|i| &&i.owner_path == owner) else {
            bad.push(format!("{owner} has no internal topology"));
            continue;
        };
        let comps: BTreeSet<String> = instance
            .topology
            .components
            .iter()
            .map(|c| c.id.clone())
            .collect();
        let want: BTreeSet<String> = (0..gpus).map(|g| format!("gpus[{g}]/chip")).collect();
        let binds: BTreeSet<(String, Option<String>, String)> = instance
            .bindings
            .iter()
            .map(|b| {
                (
                    b.endpoint.component.clone(),
                    b.endpoint.port.clone(),
                    b.fabric_port_path.clone(),
                )
            })
            .collect();
        let want_binds: BTreeSet<_> = (0..gpus)
            .map(|g| {
                (
                    format!("gpus[{g}]/chip"),
                    Some("n0".to_owned()),
                    format!("{owner}/nvlink{g}"),
                )
            })
            .collect();
        let ok = comps == want
            && instance.topology.components.len() == gpus as usize
            && instance.topology.components.iter().all(|c| {
                c.kind == ComponentKind::GpuPackage
                    && c.capacity_bytes.is_none()
                    && c.forwarding.is_none()
            })
            && instance.topology.links.is_empty()
            && instance.topology.resources.is_empty()
            && binds == want_binds
            && f.device_hardware_facts
                .get(owner.as_str())
                .and_then(|h| h.configured_gpu_count)
                == Some(gpus as u64);
        if !ok {
            bad.push(format!("GPU ownership of {owner}"));
        }
    }
    let nvlink_switches: BTreeSet<&String> = racks.iter().map(|r| &r.switch).collect();
    if topology.device_forwarding.len() != nvlink_switches.len() {
        bad.push("NVLink switch forwarding count".into());
    }
    for fwd in &topology.device_forwarding {
        let Some(switch) = f.switches.iter().find(|s| s.path == fwd.owner_path) else {
            bad.push(format!("forwarding owner {}", fwd.owner_path));
            continue;
        };
        let ok = switch.tier == "nvlink"
            && nvlink_switches.contains(&switch.path)
            && fwd.forwarding == PortForwarding::AllPorts
            && fwd.port_modes.keys().cloned().collect::<BTreeSet<_>>()
                == switch
                    .ports
                    .iter()
                    .map(|p| p.path.clone())
                    .collect::<BTreeSet<_>>()
            && fwd
                .port_modes
                .values()
                .flatten()
                .all(|m| m.protocol == "nvlink" && m.rate_bps.is_none() && m.lanes.is_none());
        if !ok {
            bad.push(format!("forwarding of {}", fwd.owner_path));
        }
    }
    let mut want_links = BTreeSet::new();
    for rack in racks {
        for (n, node) in rack.nodes.iter().enumerate() {
            for g in 0..gpus as usize {
                want_links.insert(pair(
                    &format!("{node}/nvlink{g}"),
                    &format!("{}/p{}", rack.switch, n * gpus as usize + g),
                ));
            }
        }
    }
    let mut owners_ok = true;
    let got: BTreeSet<Pair> = topology
        .logical_links
        .iter()
        .map(|l| {
            owners_ok &= l.physical_realization == InternalPhysicalRealization::Unknown
                && l.physical_intent.map(|i| i.cable_length_mm) == Some(1000)
                && l.mode.protocol == "nvlink"
                && l.mode.rate_bps.is_none()
                && l.mode.lanes.is_none()
                && racks.iter().any(|r| {
                    r.rack == l.owner_path && l.from_port.to_string().starts_with(&r.rack)
                });
            pair(&l.from_port.to_string(), &l.to_port.to_string())
        })
        .collect();
    if !owners_ok {
        bad.push("NVLink link realization, mode or owner".into());
    }
    if topology.logical_links.len() != got.len() {
        bad.push("duplicate NVLink link".into());
    }
    set_diff(&mut bad, "NVLink incidence", &got, &want_links);
    bad
}

/// The number of physical cables (two-connector mate groups) of a model.
pub fn fabric_cable_count(f: &FabricDef) -> usize {
    f.connectors
        .iter()
        .filter_map(|c| c.mate_key.as_deref())
        .collect::<BTreeSet<_>>()
        .len()
}

pub struct BuiltHall {
    pub archive_dir: tempfile::TempDir,
    pub checks: fabric_engine::model_store::physical::SourceReport,
    pub stored: fabric_engine::model_store::StoredModel,
    pub fabric: FabricDef,
    pub components: BTreeMap<String, Arc<fabric_verilog::specification::BoundSpecification>>,
}

impl std::fmt::Debug for BuiltHall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BuiltHall")
            .field("archive_dir", &self.archive_dir.path())
            .finish_non_exhaustive()
    }
}

pub fn compile_path(entry: &std::path::Path) -> anyhow::Result<BuiltHall> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive_dir = tempfile::tempdir()?;
    let built = physical::build_archive(entry, archive_dir.path(), ConstraintMode::Strict, false)?;
    let (_seal, db) = physical::open_archive(archive_dir.path())?;
    let replay = physical::replay_authored_clauses(&db)?;
    assert!(
        replay
            .unsupported_clauses
            .iter()
            .all(|c| c.rule != "RT_PHYSICAL_PORT"),
        "authored replay found unsupported RT_PHYSICAL_PORT clauses"
    );
    let stored = physical::load_primary(&db)?;
    let flat = stored.flat_view()?;
    let mut by_id = BTreeMap::new();
    for id in flat.component_bindings.keys() {
        let bound = fabric_engine::verilog_persistence::bound_from_tables(
            &flat.component_specifications,
            &flat.component_bindings,
            id,
        )?;
        by_id.insert(id.clone(), Arc::new(bound));
    }
    let components = flat
        .components
        .iter()
        .map(|(path, id)| (path.clone(), Arc::clone(&by_id[id])))
        .collect();
    Ok(BuiltHall {
        archive_dir,
        checks: built.checks,
        stored,
        fabric: flat.fabric,
        components,
    })
}

/// Run the full set of analyses on a built design and fail with the violations.
pub fn check(native: &BuiltHall, e: &Expected) {
    let f = &native.fabric;
    let bad = violations(f, e);
    assert!(bad.is_empty(), "{:#?}", &bad[..bad.len().min(8)]);
    let mv = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    assert_eq!(mv.cables.len(), e.cables.len(), "materialized cables");
    assert!(mv.cables.iter().all(|c| c.medium == CableMedium::Fiber));
    let failures = fabric_trust::validate_materialized(f, &mv);
    assert!(failures.is_empty(), "{failures:#?}");
    let bad = route_violations(f);
    assert!(bad.is_empty(), "{:#?}", &bad[..bad.len().min(8)]);
    persistence_round_trip(native);
}

pub fn persistence_round_trip(native: &BuiltHall) {
    use fabric_engine::model_store::physical;
    let (_seal, db) = physical::open_archive(native.archive_dir.path()).unwrap();
    let replay = physical::replay_authored_clauses(&db).unwrap();
    assert!(
        replay
            .unsupported_clauses
            .iter()
            .all(|c| c.rule != "RT_PHYSICAL_PORT"),
        "authored replay found unsupported RT_PHYSICAL_PORT clauses"
    );
    let restored = physical::load_primary(&db).unwrap();
    let restored_fabric = restored.fabric().unwrap();
    assert_eq!(
        serde_json::to_value(&restored_fabric).unwrap(),
        serde_json::to_value(&native.fabric).unwrap()
    );
}

/// A named mutation of a built model.
pub type Mutation = (&'static str, Box<dyn Fn(&mut FabricDef)>);

/// Deliberately wrong models; the unmutated model must be clean and every mutation of every
/// group must be reported by `check`.
pub fn assert_rejects(
    f: &FabricDef,
    check: &dyn Fn(&FabricDef) -> Vec<String>,
    groups: Vec<Vec<Mutation>>,
) {
    let all: Vec<Mutation> = groups.into_iter().flatten().collect();
    let refs: Vec<(&str, &dyn Fn(&mut FabricDef))> =
        all.iter().map(|(n, m)| (*n, &**m as _)).collect();
    generic::assert_rejects(f, check, &refs);
}

/// The standard mutations of every wiring check (removed link, swapped endpoints, wrong length,
/// wrong port role).
pub fn standard_mutations() -> Vec<Mutation> {
    generic::standard_mutations()
}

/// Mutations common to every hall. Panel and cable mutations apply only when the model has panels.
pub fn common_mutations() -> Vec<Mutation> {
    vec![
        (
            "a rack moved one slot over",
            Box::new(|m: &mut FabricDef| m.racks[0].position_3d.as_mut().unwrap().x += 0.6),
        ),
        (
            "a rack in another row",
            Box::new(|m: &mut FabricDef| {
                m.racks[0].row = Some("DC/HALL/another_row".into());
            }),
        ),
        (
            "a device moved one unit",
            Box::new(|m: &mut FabricDef| {
                m.device_rack_placements
                    .values_mut()
                    .next()
                    .unwrap()
                    .start_u += 1
            }),
        ),
        (
            "an installed optic of another catalog part",
            Box::new(|m: &mut FabricDef| {
                m.transceivers[0].catalog_ref = Some("OTHER-OPTIC".into())
            }),
        ),
        (
            "a switch of another tier",
            Box::new(|m: &mut FabricDef| m.switches[0].tier = "other-tier".into()),
        ),
        (
            "a switch missing a port",
            Box::new(|m: &mut FabricDef| {
                m.switches[0].ports.pop();
            }),
        ),
        (
            "a cable of another stock length",
            Box::new(|m: &mut FabricDef| {
                let c = m
                    .connectors
                    .iter_mut()
                    .find(|c| c.bind_port.is_some())
                    .unwrap();
                c.length_m = Some(c.length_m.unwrap() + 1.0);
            }),
        ),
        (
            "a removed computer",
            Box::new(|m: &mut FabricDef| {
                m.computes.pop();
            }),
        ),
    ]
}

/// Mutations of the panels and of the cables through them.
pub fn panel_mutations() -> Vec<Mutation> {
    vec![
        (
            "a panel with one position more",
            Box::new(|m: &mut FabricDef| m.panels[0].positions += 1),
        ),
        (
            "a panel with another row layout",
            Box::new(|m: &mut FabricDef| {
                m.panels[0].row_layout.as_mut().unwrap().positions_per_row += 1
            }),
        ),
        (
            "two patch cables swapped between panel faces",
            Box::new(|m: &mut FabricDef| {
                let faces: Vec<usize> = m
                    .connectors
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| {
                        c.bind_port
                            .as_deref()
                            .is_some_and(|p| p.contains("/panel/f"))
                    })
                    .map(|(i, _)| i)
                    .take(2)
                    .collect();
                let a = m.connectors[faces[0]].bind_port.clone();
                m.connectors[faces[0]].bind_port = m.connectors[faces[1]].bind_port.clone();
                m.connectors[faces[1]].bind_port = a;
            }),
        ),
        (
            "a panel in the wrong rack",
            Box::new(|m: &mut FabricDef| {
                let other = m.racks.last().unwrap().id.clone();
                m.panels[0].rack_id = other;
            }),
        ),
    ]
}
