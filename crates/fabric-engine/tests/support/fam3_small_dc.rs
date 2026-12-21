//! The small data-center halls (`edge-modular-90kw`, `enterprise-240kw` and their structural
//! twins) verified by analysis, not by comparison with a saved expansion (RT-ARCH-809).
//!
//! Everything below is a formula of the design's own parameters, read from the project's
//! `design.v` (`RACKS`, `LEAF_PORTS`, `SPINE_PORTS`, `TRUNK_MM`, `UPLINK_MM`, and for the
//! structural twins `UPLINKS`, `PANEL_POSITIONS`) and of the HDL in
//! `libraries/topologies/edge_enterprise.v` and `libraries/devices/edge_enterprise.v`:
//!
//! * Computer `n` of compute rack `r` has row-global ordinal `c = 4r + n`. Its NIC reaches leaf
//!   `c % 2` at port `c / 2` through the rack panel, the trunk and the leaf panel (the decimal
//!   permutations on both panels cancel end to end, so the logical link does not show them).
//! * Leaf `L` (`L = 2 * row + l`) uplink `k` is leaf port `LEAF_PORTS / 2 + k`; it goes to spine
//!   `(L + k) % 2` at port `L * (UPLINKS / 2) + k / 2` (`rt_small_dc_rotated_uplinks`).
//! * The physical cables are the NIC patch, the trunk, the leaf patch and the uplink. The panel
//!   faces they use follow the decimal permutation `rt_small_dc_decimal_permutation`, whose rank
//!   is the position of the value among the group sorted as decimal strings (`10` before `2`).
//! * Placement, rack spacing, port counts and optics follow from the same parameters and from the
//!   authored specification and constraints (inputs).
//!
//! `violations` returns every way a built model differs from the formulas, so the tests can show
//! it rejects a deliberately wrong model.
#[path = "fabric_analysis.rs"]
pub mod fa;
use fabric_model::FabricDef;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
};

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The authored dimensions of one project.
#[derive(Clone, Debug)]
pub struct Hall {
    pub name: &'static str,
    pub structural: bool,
    pub racks: usize,
    pub leaf_ports: usize,
    pub spine_ports: usize,
    pub trunk_mm: usize,
    pub uplink_mm: usize,
    /// Uplinks per leaf: the structural twins author it, the others use `2 * RACKS`.
    pub uplinks: usize,
    pub panel_positions: usize,
    /// Rack units of the leaf panel, from the authored specification.
    pub leaf_panel_height_u: u32,
    /// Authored `RT_RACK_U` of the rack panel, the leaf panel and the leaf (constraints.tcl).
    pub compute_panel_u: u32,
    pub leaf_panel_u: u32,
    pub leaf_u: u32,
    /// The authored spine row position when it is not `rows * 2400` mm (constraints.tcl).
    pub spine_row_z_mm: Option<usize>,
}

const RACK_PITCH_MM: usize = 600;
const ROW_PITCH_MM: usize = 2400;
const PATCH_MM: usize = 1000;
const NS_PER_MM: u64 = 1_000_000;

fn param(text: &str, name: &str) -> usize {
    let key = format!(".{name}(");
    let at = text
        .find(&key)
        .unwrap_or_else(|| panic!("design.v has no {name}"));
    text[at + key.len()..]
        .split(')')
        .next()
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

impl Hall {
    pub fn load(name: &'static str) -> Self {
        let dir = root().join("examples/designs").join(name);
        let text = fs::read_to_string(dir.join("design.v")).unwrap();
        let structural = text.contains("structural_small_dc");
        let racks = param(&text, "RACKS");
        let spec: Value =
            serde_json::from_slice(&fs::read(dir.join("specifications.json")).unwrap()).unwrap();
        let panel_u = spec_value(&spec, "configured.small_dc.leaf_panel.v1")["facts"]["rack_units"]
            ["value"]["literal"]
            .as_u64()
            .unwrap() as u32;
        let (compute_panel_u, leaf_panel_u, leaf_u, spine_row_z_mm) = match name {
            "edge-modular-90kw" | "enterprise-240kw" => (38, 42, 41, None),
            "edge-modular-structure" => (38, 41, 42, Some(4800)),
            "enterprise-structure" => (38, 40, 42, Some(4800)),
            other => panic!("unknown small data-center project {other}"),
        };
        Self {
            name,
            structural,
            racks,
            leaf_ports: param(&text, "LEAF_PORTS"),
            spine_ports: param(&text, "SPINE_PORTS"),
            trunk_mm: param(&text, "TRUNK_MM"),
            uplink_mm: param(&text, "UPLINK_MM"),
            uplinks: if structural {
                param(&text, "UPLINKS")
            } else {
                2 * racks
            },
            panel_positions: if structural {
                param(&text, "PANEL_POSITIONS")
            } else {
                2 * racks
            },
            leaf_panel_height_u: panel_u,
            compute_panel_u,
            leaf_panel_u,
            leaf_u,
            spine_row_z_mm,
        }
    }

    fn computers_per_row(&self) -> usize {
        4 * self.racks
    }
    fn leaf_down(&self) -> usize {
        2 * self.racks
    }
    /// Computers with their formula placement: (row, rack, node, row-global ordinal).
    fn computers(&self, rows: usize) -> impl Iterator<Item = (usize, usize, usize, usize)> + '_ {
        (0..rows)
            .flat_map(move |w| (0..self.computers_per_row()).map(move |c| (w, c / 4, c % 4, c)))
    }
}

fn spec_value<'a>(spec: &'a Value, id: &str) -> &'a Value {
    spec["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("no component {id}"))
}

// --- paths ---------------------------------------------------------------------------------

fn row_path(w: usize) -> String {
    format!("DC/HALL/rows[{w}]/row")
}
fn compute_rack(w: usize, r: usize) -> String {
    format!("{}/racks[{r}]/rack", row_path(w))
}
fn node_path(w: usize, r: usize, n: usize) -> String {
    format!("{}/nodes[{n}]/node", compute_rack(w, r))
}
fn nic(w: usize, r: usize, n: usize) -> String {
    format!("{}/nic0", node_path(w, r, n))
}
fn rack_panel(w: usize, r: usize) -> String {
    format!("{}/panel", compute_rack(w, r))
}
fn leaf_rack(w: usize, l: usize) -> String {
    format!("{}/leaves[{l}]/rack", row_path(w))
}
fn leaf_path(w: usize, l: usize) -> String {
    format!("{}/leaf", leaf_rack(w, l))
}
fn leaf_port(w: usize, l: usize, p: usize) -> String {
    format!("{}/p{p}", leaf_path(w, l))
}
fn leaf_panel(w: usize, l: usize) -> String {
    format!("{}/panel", leaf_rack(w, l))
}
fn spine_rack(s: usize) -> String {
    format!("DC/HALL/spine_row/spines[{s}]/rack")
}
fn spine_path(s: usize) -> String {
    format!("{}/spine", spine_rack(s))
}
fn spine_port(s: usize, p: usize) -> String {
    format!("{}/p{p}", spine_path(s))
}

fn pair(a: &str, b: &str) -> [String; 2] {
    let mut e = [a.to_owned(), b.to_owned()];
    e.sort();
    e
}

/// `rt_small_dc_decimal_permutation`: the rank of `value` among `first + i * step` (`i < count`)
/// sorted as decimal strings.
fn rank(first: usize, step: usize, count: usize, value: usize) -> usize {
    let v = value.to_string();
    (0..count)
        .filter(|i| (first + i * step).to_string() < v)
        .count()
}

// --- expected structure ---------------------------------------------------------------------

impl Hall {
    /// The logical links, with their end-to-end length in nanometres.
    pub fn expected_links(&self, rows: usize) -> BTreeMap<[String; 2], u64> {
        let mut links = BTreeMap::new();
        let host_mm = (PATCH_MM + self.trunk_mm + PATCH_MM) as u64;
        for (w, r, n, c) in self.computers(rows) {
            links.insert(
                pair(&nic(w, r, n), &leaf_port(w, c % 2, c / 2)),
                host_mm * NS_PER_MM,
            );
        }
        for big_l in 0..2 * rows {
            let (w, l) = (big_l / 2, big_l % 2);
            for k in 0..self.uplinks {
                links.insert(
                    pair(
                        &leaf_port(w, l, self.leaf_ports / 2 + k),
                        &spine_port((big_l + k) % 2, big_l * (self.uplinks / 2) + k / 2),
                    ),
                    self.uplink_mm as u64 * NS_PER_MM,
                );
            }
        }
        links
    }

    /// The physical cables (`end pair -> length in mm`): NIC patch, trunk, leaf patch, uplink.
    pub fn expected_cables(&self, rows: usize) -> BTreeMap<[String; 2], u64> {
        let mut cables = BTreeMap::new();
        let mut put = |a: String, b: String, mm: usize| {
            assert!(cables.insert(pair(&a, &b), mm as u64).is_none());
        };
        let down = self.leaf_down();
        for (w, r, n, c) in self.computers(rows) {
            // NIC patch to the rack panel front face, then the trunk from the panel back face.
            let face = rank(4 * r, 1, 4, 4 * r + n);
            put(
                nic(w, r, n),
                format!("{}/f{face}", rack_panel(w, r)),
                PATCH_MM,
            );
            let back = rank(4 * r, 1, 4, 4 * r + c % 4);
            let l = c % 2;
            let leaf_back = rank(l, 2, down, l + 2 * (c / 2));
            put(
                format!("{}/b{back}", rack_panel(w, r)),
                format!("{}/b{leaf_back}", leaf_panel(w, l)),
                self.trunk_mm,
            );
        }
        for w in 0..rows {
            for l in 0..2 {
                for k in 0..down {
                    let face = rank(l, 2, down, l + 2 * k);
                    put(
                        leaf_port(w, l, k),
                        format!("{}/f{face}", leaf_panel(w, l)),
                        PATCH_MM,
                    );
                }
            }
        }
        for big_l in 0..2 * rows {
            let (w, l) = (big_l / 2, big_l % 2);
            for k in 0..self.uplinks {
                put(
                    leaf_port(w, l, self.leaf_ports / 2 + k),
                    spine_port((big_l + k) % 2, big_l * (self.uplinks / 2) + k / 2),
                    self.uplink_mm,
                );
            }
        }
        cables
    }

    /// Device ports of the hall (computers and switches).
    fn device_ports(&self, rows: usize) -> BTreeSet<String> {
        let mut ports = BTreeSet::new();
        for (w, r, n, _) in self.computers(rows) {
            ports.insert(nic(w, r, n));
        }
        for w in 0..rows {
            for l in 0..2 {
                ports.extend((0..self.leaf_ports).map(|p| leaf_port(w, l, p)));
            }
        }
        for s in 0..2 {
            ports.extend((0..self.spine_ports).map(|p| spine_port(s, p)));
        }
        ports
    }

    /// Expected placements: device -> (rack, start U, height U).
    fn expected_placements(&self, rows: usize) -> BTreeMap<String, (String, u32, u32)> {
        let mut p = BTreeMap::new();
        for w in 0..rows {
            for r in 0..self.racks {
                for n in 0..4 {
                    p.insert(node_path(w, r, n), (compute_rack(w, r), 42 - n as u32, 1));
                }
                p.insert(
                    rack_panel(w, r),
                    (compute_rack(w, r), self.compute_panel_u, 1),
                );
            }
            for l in 0..2 {
                p.insert(
                    leaf_panel(w, l),
                    (leaf_rack(w, l), self.leaf_panel_u, self.leaf_panel_height_u),
                );
                p.insert(leaf_path(w, l), (leaf_rack(w, l), self.leaf_u, 1));
            }
        }
        for s in 0..2 {
            p.insert(spine_path(s), (spine_rack(s), 42, 1));
        }
        p
    }

    /// Expected racks: id -> (row, x mm, z mm).
    fn expected_racks(&self, rows: usize) -> BTreeMap<String, (String, usize, usize)> {
        let mut racks = BTreeMap::new();
        for w in 0..rows {
            for r in 0..self.racks {
                racks.insert(
                    compute_rack(w, r),
                    (row_path(w), r * RACK_PITCH_MM, w * ROW_PITCH_MM),
                );
            }
            for l in 0..2 {
                racks.insert(
                    leaf_rack(w, l),
                    (
                        row_path(w),
                        (self.racks + l) * RACK_PITCH_MM,
                        w * ROW_PITCH_MM,
                    ),
                );
            }
        }
        let z = self.spine_row_z_mm.unwrap_or(rows * ROW_PITCH_MM);
        for s in 0..2 {
            racks.insert(
                spine_rack(s),
                ("DC/HALL/spine_row".into(), s * RACK_PITCH_MM, z),
            );
        }
        racks
    }

    /// Expected containment tree: path -> (kind, parent).
    fn expected_hierarchy(&self, rows: usize) -> BTreeMap<String, (&'static str, Option<String>)> {
        let mut h: BTreeMap<String, (&'static str, Option<String>)> = BTreeMap::new();
        h.insert("DC".into(), ("Datacenter", None));
        let mut put = |path: String, kind: &'static str, parent: &str| {
            h.insert(path, (kind, Some(parent.to_owned())));
        };
        put("DC/HALL".into(), "Hall", "DC");
        put("DC/HALL/spine_row".into(), "Row", "DC/HALL");
        for s in 0..2 {
            put(spine_rack(s), "Rack", "DC/HALL/spine_row");
            put(spine_path(s), "Switch", &spine_rack(s));
        }
        for w in 0..rows {
            put(row_path(w), "Row", "DC/HALL");
            for r in 0..self.racks {
                put(compute_rack(w, r), "Rack", &row_path(w));
                put(rack_panel(w, r), "PatchPanel", &compute_rack(w, r));
                for n in 0..4 {
                    put(node_path(w, r, n), "Compute", &compute_rack(w, r));
                }
            }
            for l in 0..2 {
                put(leaf_rack(w, l), "Rack", &row_path(w));
                put(leaf_path(w, l), "Switch", &leaf_rack(w, l));
                put(leaf_panel(w, l), "PatchPanel", &leaf_rack(w, l));
            }
        }
        h
    }
}

// --- the checks -----------------------------------------------------------------------------

/// Every way the built model differs from the formulas for `rows` rows. Empty means it is right.
pub fn violations(h: &Hall, rows: usize, f: &FabricDef) -> Vec<String> {
    let mut bad = Vec::new();
    macro_rules! note {
        ($ok:expr, $what:expr $(,)?) => {
            if !$ok {
                bad.push($what);
            }
        };
    }
    let links = h.expected_links(rows);
    let cables = h.expected_cables(rows);
    let ports = h.device_ports(rows);
    let computers = 4 * h.racks * rows;
    let leaves = 2 * rows;
    note!(
        f.computes.len() == computers,
        format!("computes {}", f.computes.len()),
    );
    note!(
        f.switches.len() == leaves + 2,
        format!("switches {}", f.switches.len()),
    );
    note!(
        f.racks.len() == rows * (h.racks + 2) + 2,
        format!("racks {}", f.racks.len()),
    );
    note!(
        f.panels.len() == rows * (h.racks + 2),
        format!("panels {}", f.panels.len()),
    );
    note!(
        f.connections.len() == computers + leaves * h.uplinks,
        format!("connections {}", f.connections.len()),
    );
    note!(
        f.connectors.len() == 2 * cables.len(),
        format!("connectors {}", f.connectors.len()),
    );
    // Optics: the configured projects install one transceiver in every device port; the
    // structural twins author none.
    let optics = if h.structural { 0 } else { ports.len() };
    note!(
        f.transceivers.len() == optics,
        format!("transceivers {}", f.transceivers.len()),
    );
    if !h.structural {
        let bound: BTreeSet<&str> = f
            .transceivers
            .iter()
            .map(|t| t.bind_port.as_str())
            .collect();
        note!(
            bound.len() == f.transceivers.len()
                && bound == ports.iter().map(String::as_str).collect(),
            "an optic is not bound once to each device port".into(),
        );
    }
    // Device shape and port directions (the authored terminals' topology direction).
    note!(
        f.computes.iter().all(|c| {
            c.num_nics == 1
                && c.position_3d.is_none()
                && c.part.is_none()
                && c.height_u == Some(1)
                && c.ports.len() == 1
                && format!("{:?}", c.ports[0].direction) == "Up"
        }),
        "computer shape or port direction".into(),
    );
    for sw in &f.switches {
        let radix = if sw.path.starts_with("DC/HALL/spine_row") {
            h.spine_ports
        } else {
            h.leaf_ports
        };
        let tier = if sw.path.starts_with("DC/HALL/spine_row") {
            "spine"
        } else {
            "leaf"
        };
        note!(
            sw.ports.len() == radix
                && sw.num_ports as usize == radix
                && sw.tier == tier
                && sw.height_u == Some(1)
                && sw.position_3d.is_none()
                && sw.part.is_none()
                && sw
                    .ports
                    .iter()
                    .all(|p| format!("{:?}", p.direction) == "Fabric"),
            format!("radix, tier or port direction of {}", sw.path),
        );
    }
    // Device world geometry is unknown (only rack coordinates are authored).
    note!(
        f.device_geometry.is_empty(),
        "device geometry that nothing authors".into(),
    );
    // Wiring: the connection set equals the formula set, with end-to-end lengths.
    let actual: BTreeMap<[String; 2], u64> = f
        .connections
        .iter()
        .map(|c| (fa::ends(c), c.length_nm.map_or(0, |l| l.nm())))
        .collect();
    for (ends, length) in &links {
        match actual.get(ends) {
            Some(got) if got == length => {}
            Some(got) => note!(false, format!("{ends:?} has length {got}, want {length}")),
            None => note!(false, format!("missing link {ends:?}")),
        }
    }
    note!(
        actual.len() == f.connections.len(),
        "a link is cabled twice".into(),
    );
    note!(
        actual.keys().all(|e| links.contains_key(e)),
        "a link that no formula explains".into(),
    );
    note!(
        f.connections
            .iter()
            .all(|c| c.positions == 2 && format!("{:?}", c.medium) == "Fiber"),
        "strand count or medium of a link".into(),
    );
    bad.extend(fa::port_use_violations(f));
    // Physical cables: every cable is a two-connector mate group on the formula's endpoints.
    let mut groups: BTreeMap<&str, Vec<&fabric_model::ConnectorDef>> = BTreeMap::new();
    let mut unmated = 0usize;
    for c in &f.connectors {
        match c.mate_key.as_deref() {
            Some(key) => groups.entry(key).or_default().push(c),
            None => unmated += 1,
        }
    }
    let mut physical = BTreeMap::new();
    let mut malformed = unmated;
    for pair_of in groups.values() {
        if pair_of.len() != 2 || pair_of[0].length_m != pair_of[1].length_m {
            malformed += 1;
            continue;
        }
        let end = |c: &fabric_model::ConnectorDef| {
            c.bind_port.clone().unwrap_or_else(|| c.id.to_string())
        };
        let mm = (pair_of[0].length_m.unwrap_or(0.0) * 1000.0).round() as u64;
        physical.insert(pair(&end(pair_of[0]), &end(pair_of[1])), mm);
    }
    note!(
        malformed == 0,
        format!("{malformed} malformed cable mate groups"),
    );
    for (ends, mm) in &cables {
        match physical.get(ends) {
            Some(got) if got == mm => {}
            Some(got) => note!(false, format!("cable {ends:?} is {got} mm, want {mm}")),
            None => note!(false, format!("missing cable {ends:?}")),
        }
    }
    note!(
        physical.keys().all(|e| cables.contains_key(e)),
        "a cable that no formula explains".into(),
    );
    // Panels: a straight-through pass-through of the authored size, in the formula's rack.
    let dir = root().join("examples/designs").join(h.name);
    let spec: Value =
        serde_json::from_slice(&fs::read(dir.join("specifications.json")).unwrap()).unwrap();
    let panel_spec = |id: &str| spec_value(&spec, id)["panel"].clone();
    for p in &f.panels {
        let is_leaf = p.id.contains("/leaves[");
        let (positions, spec_panel) = if is_leaf {
            (
                h.panel_positions,
                panel_spec("configured.small_dc.leaf_panel.v1"),
            )
        } else {
            (4, panel_spec("configured.small_dc.compute_panel.v1"))
        };
        note!(
            p.positions as usize == positions
                && p.rack_id == p.id.trim_end_matches("/panel")
                && p.front_ports
                    == Some((0..positions).map(|i| format!("{}/f{i}", p.id)).collect())
                && p.back_ports == Some((0..positions).map(|i| format!("{}/b{i}", p.id)).collect())
                && format!("{:?}", p.wiring).contains("StraightThrough")
                && spec_panel["wiring"] == "straight_through"
                && serde_json::to_value(&p.row_layout).unwrap()
                    == spec_panel.get("row_layout").cloned().unwrap_or(Value::Null)
                && p.geometry.is_none()
                && p.position_3d.is_none(),
            format!("panel {}", p.id),
        );
    }
    // Placement: rack units per the authored constraints, no overlap, rack positions on the grid.
    let want = h.expected_placements(rows);
    for (device, (rack, start, height)) in &want {
        let got = f.device_rack_placements.get(device);
        note!(
            got.is_some_and(|g| {
                g.rack_path == *rack && g.start_u == *start && g.height_u == *height
            }),
            format!("placement of {device}"),
        );
    }
    note!(
        f.device_rack_placements.len() == want.len(),
        "a placement that no formula explains".into(),
    );
    bad.extend(fa::placement_violations(f));
    let racks = h.expected_racks(rows);
    for r in &f.racks {
        let at = r.position_3d;
        let ok = racks.get(&r.id).is_some_and(|(row, x, z)| {
            r.row.as_deref() == Some(row.as_str())
                && at.is_some_and(|p| {
                    (p.x - *x as f64 / 1000.0).abs() < 1e-9
                        && p.y == 0.0
                        && (p.z - *z as f64 / 1000.0).abs() < 1e-9
                })
        });
        if !ok {
            bad.push(format!("rack {}", r.id));
        }
    }
    // Containment tree.
    let tree: BTreeMap<String, (String, Option<String>)> = f
        .graph_hierarchy
        .iter()
        .map(|n| {
            (
                n.path.clone(),
                (format!("{:?}", n.kind), n.parent_path.clone()),
            )
        })
        .collect();
    let want_tree: BTreeMap<String, (String, Option<String>)> = h
        .expected_hierarchy(rows)
        .into_iter()
        .map(|(p, (k, parent))| (p, (k.to_owned(), parent)))
        .collect();
    if tree != want_tree {
        bad.push("containment hierarchy differs".into());
    }
    // Hop distances between computers: 2 within a leaf, 4 across leaves (every leaf reaches both
    // spines). The leaf of computer `c` of row `w` is `(w, c % 2)`.
    let g = fa::DeviceGraph::new(f);
    for (w, r, n, c) in h.computers(rows) {
        let a = node_path(w, r, n);
        let dist = g.distances(&a, false);
        for (w2, r2, n2, c2) in h.computers(rows) {
            let b = node_path(w2, r2, n2);
            if a == b {
                continue;
            }
            let want = if (w, c % 2) == (w2, c2 % 2) { 2 } else { 4 };
            if dist.get(&b) != Some(&want) {
                bad.push(format!("hops {a} to {b}: {:?}, want {want}", dist.get(&b)));
                return bad;
            }
        }
    }
    bad
}

/// The product's graph shortest paths between computer NICs: every pair on one leaf has one
/// distance, every pair across leaves has one longer distance, and everything is reachable.
pub fn graph_violations(h: &Hall, rows: usize, f: &FabricDef) -> Vec<String> {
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
    let nics: Vec<(String, (usize, usize))> = h
        .computers(rows)
        .map(|(w, r, n, c)| (nic(w, r, n), (w, c % 2)))
        .collect();
    let mut same = BTreeSet::new();
    let mut across = BTreeSet::new();
    for (a, la) in &nics {
        let Some(src) = graph.vertex_by_path(a).map(|v| v.index()) else {
            return vec![format!("no vertex for {a}")];
        };
        let result = ::fabric_analysis::reachability::bfs_reachable_with_distances(
            &graph,
            src,
            &fabric_graph::FailureSet::new(),
        );
        let dist = result.distances.as_ref().unwrap();
        for (b, lb) in &nics {
            let Some(dst) = graph.vertex_by_path(b).map(|v| v.index()) else {
                return vec![format!("no vertex for {b}")];
            };
            if a == b {
                continue;
            }
            let d = dist[dst as usize];
            if d == u32::MAX {
                return vec![format!("{a} cannot reach {b}")];
            }
            if la == lb {
                same.insert(d);
            } else {
                across.insert(d);
            }
        }
    }
    let mut bad = Vec::new();
    if same.len() != 1 || across.len() != 1 {
        bad.push(format!("distance classes {same:?} {across:?}"));
    } else if same.first() >= across.first() {
        bad.push("across-leaf distance is not longer".into());
    }
    bad
}

pub struct BuiltSmallDc {
    pub archive_dir: tempfile::TempDir,
    pub fabric: FabricDef,
}

/// The checks every project satisfies, plus the product's own analyses.
pub fn check(h: &Hall, rows: usize, native: &BuiltSmallDc) {
    use fabric_engine::model_store::physical;
    let f = &native.fabric;
    let bad = violations(h, rows, f);
    assert!(bad.is_empty(), "{:#?}", &bad[..bad.len().min(12)]);
    let bad = graph_violations(h, rows, f);
    assert!(bad.is_empty(), "{bad:#?}");
    let mv = fabric_engine::materialization::materialize(f, Default::default()).unwrap();
    assert_eq!(mv.cables.len(), h.expected_cables(rows).len());
    let failures = fabric_trust::validate_materialized(f, &mv);
    assert!(failures.is_empty(), "{failures:#?}");
    let (_seal, db) = physical::open_archive(native.archive_dir.path()).unwrap();
    let replay = physical::replay_authored_clauses(&db).unwrap();
    assert!(replay
        .unsupported_clauses
        .iter()
        .all(|c| c.rule != "RT_PHYSICAL_PORT"));
    let restored = physical::load_primary(&db).unwrap().fabric().unwrap();
    assert_eq!(
        serde_json::to_value(restored).unwrap(),
        serde_json::to_value(f).unwrap()
    );
}

/// Deliberately wrong models: each must be reported by [`violations`] (or, for the isolated leaf,
/// by [`graph_violations`] alone).
pub fn assert_mutations_rejected(h: &Hall, rows: usize, f: &FabricDef) {
    assert!(
        violations(h, rows, f).is_empty(),
        "the unmutated model is clean"
    );
    let check = |m: &FabricDef| violations(h, rows, m);
    let standard = fa::standard_mutations();
    let mut mutations: Vec<(&str, &dyn Fn(&mut FabricDef))> = standard
        .iter()
        .map(|(what, edit)| (*what, edit.as_ref() as &dyn Fn(&mut FabricDef)))
        .collect();
    let swap_uplinks = |m: &mut FabricDef| {
        let up: Vec<usize> = m
            .connections
            .iter()
            .enumerate()
            .filter(|(_, c)| c.dst_path.contains("spine_row") || c.src_path.contains("spine_row"))
            .map(|(i, _)| i)
            .collect();
        let (a, b) = (up[0], up[up.len() / 2]);
        let spine = |c: &fabric_model::ConnectionDef| {
            if c.dst_path.contains("spine_row") {
                c.dst_path.clone()
            } else {
                c.src_path.clone()
            }
        };
        let (sa, sb) = (spine(&m.connections[a]), spine(&m.connections[b]));
        for (i, s) in [(a, sb), (b, sa)] {
            let c = &mut m.connections[i];
            if c.dst_path.contains("spine_row") {
                c.dst_path = s;
            } else {
                c.src_path = s;
            }
        }
    };
    let removed_uplink = |m: &mut FabricDef| {
        let at = m
            .connections
            .iter()
            .position(|c| c.dst_path.contains("spine_row") || c.src_path.contains("spine_row"))
            .unwrap();
        m.connections.remove(at);
    };
    let spine_missing_port = |m: &mut FabricDef| {
        let s = m
            .switches
            .iter_mut()
            .find(|s| s.path.contains("spine_row"))
            .unwrap();
        s.ports.pop();
    };
    let overlap = |m: &mut FabricDef| {
        let key = m
            .device_rack_placements
            .keys()
            .find(|k| k.ends_with("nodes[1]/node"))
            .cloned()
            .unwrap();
        m.device_rack_placements.get_mut(&key).unwrap().start_u += 1;
    };
    let moved_rack = |m: &mut FabricDef| {
        let r = m
            .racks
            .iter_mut()
            .find(|r| r.id.contains("racks[1]/rack"))
            .unwrap();
        r.position_3d.as_mut().unwrap().x += 0.6;
    };
    let wrong_row = |m: &mut FabricDef| {
        let r = m
            .racks
            .iter_mut()
            .find(|r| r.id.contains("leaves[0]/rack"))
            .unwrap();
        r.row = Some("DC/HALL/spine_row".into());
    };
    let wrong_panel_size = |m: &mut FabricDef| {
        m.panels
            .iter_mut()
            .find(|p| p.id.contains("leaves[0]"))
            .unwrap()
            .positions += 1;
    };
    let swapped_panel_faces = |m: &mut FabricDef| {
        let faces: Vec<usize> = m
            .connectors
            .iter()
            .enumerate()
            .filter(|(_, c)| {
                c.bind_port
                    .as_deref()
                    .is_some_and(|b| b.contains("racks[0]/rack/panel/f"))
            })
            .map(|(i, _)| i)
            .take(2)
            .collect();
        let (a, b) = (
            m.connectors[faces[0]].bind_port.clone(),
            m.connectors[faces[1]].bind_port.clone(),
        );
        m.connectors[faces[0]].bind_port = b;
        m.connectors[faces[1]].bind_port = a;
    };
    let lost_connector = |m: &mut FabricDef| {
        m.connectors.pop();
    };
    let lost_optic = |m: &mut FabricDef| {
        m.transceivers.pop();
    };
    let wrong_hierarchy = |m: &mut FabricDef| {
        let n = m
            .graph_hierarchy
            .iter_mut()
            .find(|n| n.path.ends_with("nodes[0]/node"))
            .unwrap();
        n.parent_path = Some("DC/HALL".into());
    };
    mutations.extend([
        (
            "two swapped uplink endpoints",
            &swap_uplinks as &dyn Fn(&mut FabricDef),
        ),
        ("a removed uplink", &removed_uplink),
        ("a spine missing a port", &spine_missing_port),
        ("overlapping rack units", &overlap),
        ("a rack moved off the grid", &moved_rack),
        ("a rack in the wrong row", &wrong_row),
        ("a wrong panel size", &wrong_panel_size),
        ("two swapped panel faces", &swapped_panel_faces),
        ("a cable end without its mate", &lost_connector),
        ("a computer under the wrong parent", &wrong_hierarchy),
    ]);
    if !h.structural {
        mutations.push(("a missing optic", &lost_optic));
    }
    fa::assert_rejects(f, &check, &mutations);
    // A leaf cut off from both spines: only the graph analysis (distances) sees it.
    let mut isolated = f.clone();
    let leaf0 = leaf_path(0, 0);
    isolated.connections.retain(|c| {
        !((c.src_path.starts_with(&leaf0) && c.dst_path.contains("spine_row"))
            || (c.dst_path.starts_with(&leaf0) && c.src_path.contains("spine_row")))
    });
    assert!(!violations(h, rows, &isolated).is_empty());
    assert!(!graph_violations(h, rows, &isolated).is_empty());
}

// --- compiling variants ---------------------------------------------------------------------

pub fn copied(name: &str, rows: usize) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let project = root().join("examples/designs").join(name);
    for file in [
        "design.json",
        "design.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        fs::copy(project.join(file), dir.path().join(file)).unwrap();
    }
    for kind in ["devices", "topologies"] {
        fs::create_dir(dir.path().join(kind)).unwrap();
        fs::copy(
            root().join(format!("libraries/{kind}/edge_enterprise.v")),
            dir.path().join(kind).join("edge_enterprise.v"),
        )
        .unwrap();
    }
    if name.ends_with("structure") {
        fs::copy(
            root().join("libraries/devices/edge_enterprise_structures.v"),
            dir.path().join("devices/edge_enterprise_structures.v"),
        )
        .unwrap();
    }
    let path = dir.path().join("design.json");
    let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    value["include_dirs"] = serde_json::json!([]);
    value["library_dirs"] = serde_json::json!(["devices", "topologies"]);
    value["parameters"] = serde_json::json!({ "ROWS": rows });
    fs::write(path, value.to_string()).unwrap();
    dir
}

pub fn compile_path(entry: &std::path::Path) -> anyhow::Result<BuiltSmallDc> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive_dir = tempfile::tempdir()?;
    physical::build_archive(entry, archive_dir.path(), ConstraintMode::Strict, false)?;
    let (_seal, db) = physical::open_archive(archive_dir.path())?;
    let fabric = physical::load_primary(&db)?.fabric()?;
    Ok(BuiltSmallDc {
        archive_dir,
        fabric,
    })
}

pub fn compile(name: &str, rows: usize) -> BuiltSmallDc {
    let dir = copied(name, rows);
    compile_path(&dir.path().join("design.v"))
        .unwrap_or_else(|error| panic!("{name} rows={rows}: {error:#}"))
}
