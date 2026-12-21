#![cfg(feature = "verilog")]
//! The original authored 2 GW hall of RT-ARCH-814 step 4b.3c (16 rows of 16 racks, the structure
//! original with undeclared plane identity), restored beside the striped-row 2 GW fixture
//! (step 4b.3i): `tests/fixtures/verilog/hyperscale-2gw-structure-hall` carries its own copies of
//! the four files of the old `hyperscale-2gw` fixture it was built from, so it is unchanged by the
//! rewrite of that fixture. The formulas below describe that OLD design (4 planes, chassis
//! spines, fan-out frames); the two tests and their helpers are copied unchanged from
//! `verilog_hyperscale_project.rs` at 8d64e385.
#![allow(dead_code)]
use fabric_model::FabricDef;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

include!("support/topology_analysis.rs");
use topo::*;
include!("support/wired_design.rs");

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The specialized modules of an elaboration of the design, by original module name: one per
/// distinct parameter set a module is instantiated with, from the source.
fn expected_specialized_modules(h: &Halls) -> std::collections::BTreeMap<String, usize> {
    // A shuffle rack is specialized by its shelf count (UPLINKS + 1 - k) / 2 for k = 0, 1: two
    // forms when the uplink count is odd.
    let shelf_counts: BTreeSet<usize> = (0..2).map(|k| (h.uplinks() + 1 - k) / 2).collect();
    // A shuffle tray is specialized by the parts it holds, 4 or the remainder of its rack's parts
    // (HALF * shelves); a cassette tray by the cassettes it holds, 4 or the remainder of S.
    let shuffle_trays: BTreeSet<usize> = (0..2)
        .flat_map(|k| h.tray_populations(h.half() * ((h.uplinks() + 1 - k) / 2)))
        .collect();
    let cassette_trays: BTreeSet<usize> = h
        .tray_populations(h.spines_per_hall())
        .into_iter()
        .collect();
    let mut modules = std::collections::BTreeMap::from([
        ("design".to_owned(), 1),
        ("hs_asic".to_owned(), 1),
        ("hs_cassette".to_owned(), 1),
        ("hs_compute_rack".to_owned(), 1),
        ("hs_computer".to_owned(), 1),
        ("hs_datacenter".to_owned(), 1),
        ("hs_shuffle_tray".to_owned(), shuffle_trays.len()),
        ("hs_cassette_tray".to_owned(), cassette_trays.len()),
        ("hs_gpu".to_owned(), 1),
        ("hs_hall".to_owned(), 1),
        ("hs_incidence".to_owned(), 1),
        ("hs_leaf".to_owned(), 1),
        // One leaf rack form per GROUP: owners / 2 of them.
        ("hs_leaf_rack".to_owned(), h.owners() / 2),
        // The compute rack's panel (default size) and the leaf rack's (explicit size).
        ("hs_panel".to_owned(), 2),
        ("hs_row".to_owned(), 1),
        ("hs_shuffle".to_owned(), 1),
        ("hs_shuffle_rack".to_owned(), shelf_counts.len()),
        ("hs_spine".to_owned(), 1),
        // One spine block per plane (PLANE_ORDINAL).
        ("hs_spine_block".to_owned(), 4),
        ("hs_spine_fanout".to_owned(), 1),
        ("hs_spine_hall".to_owned(), 1),
        ("hs_spine_rack".to_owned(), 1),
        ("hs_switch_tray".to_owned(), 1),
        ("rt_duplex".to_owned(), 1),
        // The default (1500 mm) patch fiber and the 15 m row trunk.
        ("rt_fiber".to_owned(), 2),
        // The 15 m patch cable and the 200 m trunk.
        ("rt_lane_cable".to_owned(), 2),
    ]);
    if h.floors > 1 || h.floor_scope {
        modules.insert("hs_floor".to_owned(), 1);
    }
    modules
}

fn assert_specialized_inventory(actual: &std::collections::BTreeMap<String, usize>, h: &Halls) {
    assert_eq!(
        actual,
        &expected_specialized_modules(h),
        "reduced hyperscale elaboration must retain every required specialization class"
    );
}

fn assert_exact_specialized_modules(
    modules: &std::collections::BTreeMap<String, fabric_design::ir::Module>,
    h: &Halls,
) {
    let mut actual = std::collections::BTreeMap::<String, usize>::new();
    for (name, module) in modules {
        *actual
            .entry(
                module
                    .original_name(name)
                    .trim_start_matches('\\')
                    .to_owned(),
            )
            .or_default() += 1;
    }
    assert_specialized_inventory(&actual, h);
}

// Formulas of the 2 GW design.

#[derive(Clone, Copy, Debug)]
struct Halls {
    halls: usize,
    /// FLOORS, which is also the number of spine halls N (1 in the single-floor form).
    floors: usize,
    rows: usize,
    racks: usize,
    /// FLOOR_SCOPE: a single floor is still a `multi_floor` scope (the one authored hall).
    floor_scope: bool,
    /// Whether the plane scopes carry authored plane ordinals; the structure original's planes
    /// have no declared identity.
    plane_ordinals: bool,
}

const COMPUTERS_PER_RACK: usize = 18;
const NICS: usize = 4;
const TRAYS: usize = 9;
/// A leaf: 32 link-granular downlinks and 32 lane-granular uplink faces of 4 lanes each.
const LEAF_PORTS: usize = 32 + 32 * 4;
/// The leaf patch cable and the single-lane cable are 15 m, the trunk 200 m.
const LANE_LINK_SEGMENTS_MM: [u64; 3] = [15_000, 200_000, 15_000];

/// The first number in `[...]` after `key` in `path`.
fn index_after(path: &str, key: &str) -> usize {
    let at = path.find(key).unwrap_or_else(|| panic!("{key} in {path}")) + key.len();
    let end = path[at..].find(']').unwrap();
    path[at..at + end].parse().unwrap()
}

impl Halls {
    fn per_floor(&self) -> usize {
        self.halls / self.floors
    }
    fn multi_floor(&self) -> bool {
        self.floors > 1 || self.floor_scope
    }
    fn hall(&self, ordinal: usize) -> String {
        let (floor, slot) = (ordinal / self.per_floor(), ordinal % self.per_floor());
        if self.multi_floor() {
            format!("DC/multi_floor/floors[{floor}]/level/halls[{slot}]/hall")
        } else {
            format!("DC/single_floor/halls[{slot}]/hall")
        }
    }
    /// Computers per row.
    fn e(&self) -> usize {
        self.racks * COMPUTERS_PER_RACK
    }
    /// Leaf owners per row (L): each is four plane switches of a leaf rack.
    fn owners(&self) -> usize {
        2 * self.e().div_ceil(64)
    }
    /// Uplink ports per leaf (U).
    fn uplinks(&self) -> usize {
        self.e().div_ceil(self.owners())
    }
    fn half(&self) -> usize {
        self.owners() / 2
    }
    fn pairs(&self) -> usize {
        self.rows / 2
    }
    fn quads_per_hall(&self) -> usize {
        self.pairs() * self.half()
    }
    /// Spines per plane and spine hall: S = (4/N) * U.
    fn spines_per_hall(&self) -> usize {
        (4 / self.floors) * self.uplinks()
    }
    /// Single-lane ports per spine: one per leaf of its plane, 4 * QUADS_TOTAL.
    fn spine_ports(&self) -> usize {
        4 * self.halls * self.quads_per_hall()
    }
    fn compute_racks(&self) -> usize {
        self.halls * self.rows * self.racks
    }
    /// Computer NIC chains (patch, trunk, drop): four NICs of every computer.
    fn nic_chains(&self) -> usize {
        self.compute_racks() * COMPUTERS_PER_RACK * NICS
    }
    /// Leaf switches: four plane switches of each of the L owners of every row.
    fn leaves(&self) -> usize {
        self.halls * self.rows * self.owners() * 4
    }
    /// Lane links: four lanes of each of the U cabled uplink ports of every leaf.
    fn lane_links(&self) -> usize {
        4 * self.leaves() * self.uplinks()
    }
    /// End-of-row shuffle parts: ROWS * U * L per hall.
    fn parts(&self) -> usize {
        self.halls * self.rows * self.uplinks() * self.owners()
    }
    /// The modules of each tray holding `parts` modules, 4 to a tray: the last may hold fewer.
    fn tray_populations(&self, parts: usize) -> Vec<usize> {
        (0..parts.div_ceil(4))
            .map(|t| (parts - 4 * t).min(4))
            .collect()
    }
    /// Shuffle trays of one row pair and plane: the racks of even and odd uplink indexes hold
    /// HALF * ((U + 1 - k) / 2) parts each.
    fn shuffle_trays_per_pair_plane(&self) -> usize {
        (0..2)
            .map(|k| (self.half() * ((self.uplinks() + 1 - k) / 2)).div_ceil(4))
            .sum()
    }
    /// Cassette trays of one fan-out frame: its S cassettes, 4 to a tray.
    fn cassette_trays_per_frame(&self) -> usize {
        self.spines_per_hall().div_ceil(4)
    }
    /// Fan-out frames: one per quad, plane and spine hall.
    fn frames(&self) -> usize {
        4 * self.floors * self.halls * self.quads_per_hall()
    }
    /// Spine racks (rack-kind parts holding one chassis spine each).
    fn spine_racks(&self) -> usize {
        4 * self.floors * self.spines_per_hall()
    }
    /// Physical cables: three per NIC chain; per part 4 patch cables, 4 trunks and 16 single-lane
    /// cables (four per cassette, one cassette per trunk).
    fn cables(&self) -> usize {
        3 * self.nic_chains() + (4 + 4 + 16) * self.parts()
    }
    /// Instances with a specification: every instance (the top module is no instance).
    fn bound_components(&self) -> usize {
        let e = self.e();
        // A compute rack: itself, 18 computers of 4 GPUs, 9 trays of 2 ASICs, 72*9*2 incidences,
        // its panel and 72 patch fibers.
        let compute_rack = 1 + 18 + 18 * 4 + 9 + 9 * 2 + 72 * 9 * 2 + 1 + 72;
        // A row: itself, 4 * E trunk fibers to the leaf racks, and per leaf rack itself, its panel
        // and 8 switches, with 4 * E leaf patch fibers over the row.
        let row = 1 + 4 * e + 10 * self.half() + 4 * e;
        // A hall: itself, its rows and compute racks, the 4 * ROWS shuffle racks with their trays,
        // and per part the part, its 4 patch cables and 4 trunks.
        let hall = 1
            + self.rows * row
            + self.rows * self.racks * compute_rack
            + 4 * self.rows
            + self.pairs() * 4 * self.shuffle_trays_per_pair_plane()
            + 9 * self.rows * self.uplinks() * self.owners();
        // A frame: itself, its cassette trays, S cassettes and 4 single-lane cables each.
        let frame = 1 + self.cassette_trays_per_frame() + self.spines_per_hall() * (1 + 4);
        1 + if self.multi_floor() { self.floors } else { 0 }
            + self.halls * hall
            + self.floors * (1 + 4)
            + self.frames() * frame
            + 4 * self.floors * self.spines_per_hall()
            + self.spine_racks()
    }
    /// Specialized modules with a specification (the top module has none).
    fn bound_modules(&self) -> usize {
        expected_specialized_modules(self).values().sum::<usize>() - 1
    }
    /// Bindings after a source-free decode share modules of equal content: every leaf rack (a
    /// rack declares no terminals, so the leaf racks of all groups bind one specification
    /// alike), the shuffle racks of every shelf count, and the leaf panel when it has the
    /// compute panel's 72 positions.
    fn restored_bindings(&self) -> usize {
        let shelf_counts: BTreeSet<usize> = (0..2).map(|k| (self.uplinks() + 1 - k) / 2).collect();
        // The shuffle and cassette tray forms (by population) are one tray specification too.
        let modules = expected_specialized_modules(self);
        let tray_forms = modules["hs_shuffle_tray"] + modules["hs_cassette_tray"];
        self.bound_modules()
            - (self.half() - 1)
            - (shelf_counts.len() - 1)
            - (tray_forms - 1)
            - usize::from(self.leaf_positions() == 72)
    }
    /// The endpoints the leaf rack of group `g` (owners `2g`, `2g+1`) serves, per plane.
    fn first(&self, g: usize) -> usize {
        (self.e() + self.owners() - 1 - 2 * g) / self.owners()
    }
    fn second(&self, g: usize) -> usize {
        (self.e() + self.owners() - 2 - 2 * g) / self.owners()
    }
    /// Manufactured leaf panel capacity, and the positions of group `g` that carry a cable.
    fn leaf_positions(&self) -> usize {
        4 * ((self.e() + self.owners() - 1) / self.owners()
            + (self.e() + self.owners() - 2) / self.owners())
    }
    fn used_positions(&self, g: usize) -> usize {
        4 * (self.first(g) + self.second(g))
    }
    fn compute_rack(&self, hall: &str, r: usize, k: usize) -> String {
        format!("{hall}/rows[{r}]/row/computes[{k}]/unit")
    }
    fn computer(&self, hall: &str, r: usize, c: usize) -> String {
        format!(
            "{}/computers[{}]/unit",
            self.compute_rack(hall, r, c / 18),
            c % 18
        )
    }
    fn tray(&self, hall: &str, r: usize, k: usize, s: usize) -> String {
        format!("{}/switches[{s}]/unit", self.compute_rack(hall, r, k))
    }
    fn leaf_rack(&self, hall: &str, r: usize, g: usize) -> String {
        format!("{hall}/rows[{r}]/row/leaves[{g}]/unit")
    }
    fn leaf_switch(&self, hall: &str, r: usize, owner: usize, p: usize) -> String {
        format!(
            "{}/switches[{}]/unit",
            self.leaf_rack(hall, r, owner / 2),
            (owner % 2) * 4 + p
        )
    }
    fn spine(&self, spine_hall: usize, p: usize, t: usize) -> String {
        format!("DC/spine_halls[{spine_hall}]/hall/planes[{p}]/plane/racks[{t}]/unit/spine")
    }
    /// The frame of hall `ordinal`: the point of the hall cell's origin in metres and the turn in
    /// radians. The hall stands in a slot of the building's 5 x 5 grid of 20,000 by 45,000 mm slots
    /// (decisions 29 to 31): slot (i, j) is (h, 0) for h < 5, (4, h-4) for h < 8, (12-h, 4) for
    /// h < 13 and (0, 16-h) above, h the hall's index on its floor, centred at
    /// (20000 (i-2), 45000 (j-2)). A hall with i <= 2 is not turned and its origin is the centre less
    /// (7500, 19200); one with i >= 3 is turned a half turn and its origin is the centre plus
    /// (7500, 19200). Floors are 5 m apart.
    fn frame(&self, ordinal: usize) -> ([f64; 3], f64) {
        let (floor, slot) = (
            ordinal / self.per_floor(),
            (ordinal % self.per_floor()) as i64,
        );
        assert!(self.per_floor() <= 16, "a floor has 16 slots");
        let (i, j) = match slot {
            0..=4 => (slot, 0),
            5..=7 => (4, slot - 4),
            8..=12 => (12 - slot, 4),
            _ => (0, 16 - slot),
        };
        let (x, z) = (20_000 * (i - 2), 45_000 * (j - 2));
        let (x, z, turn) = if i <= 2 {
            (x - 7_500, z - 19_200, 0.0)
        } else {
            (x + 7_500, z + 19_200, std::f64::consts::PI)
        };
        (
            [x as f64 / 1000.0, floor as f64 * 5.0, z as f64 / 1000.0],
            turn,
        )
    }
    /// The world position in metres of a point `(x, z)` mm in the frame of hall `ordinal`: the
    /// frame turns, then moves.
    fn place(&self, ordinal: usize, x: usize, z: usize) -> (f64, f64, f64) {
        let (origin, turn) = self.frame(ordinal);
        let (x, z) = (x as f64 / 1000.0, z as f64 / 1000.0);
        (
            origin[0] + x * turn.cos() + z * turn.sin(),
            origin[1],
            origin[2] - x * turn.sin() + z * turn.cos(),
        )
    }
    /// The expected wiring of the compute halls (rows, leaves and the NIC chains) and, when
    /// `fabric`, the device-level edges of the leaf-spine fabric for the graph analysis: every leaf
    /// of a plane is linked to every spine of that plane.
    fn expected(&self, fabric: bool) -> Expected {
        let (e, owners) = (self.e(), self.owners());
        let (mut endpoints, mut direct) = (Vec::new(), Vec::new());
        let mut plane_members = vec![BTreeSet::new(); NICS];
        let mut sample = BTreeSet::new();
        for h in 0..self.halls {
            let hall = self.hall(h);
            for r in 0..self.rows {
                for c in 0..e {
                    let (owner, k) = (c % owners, c / 18);
                    let g = owner / 2;
                    let local = if owner % 2 == 0 { 0 } else { 4 * self.first(g) };
                    for p in 0..NICS {
                        let nic = format!("{}/nic{p}", self.computer(&hall, r, c));
                        plane_members[p].insert(nic.clone());
                        let plane_base = if owner % 2 == 0 {
                            p * self.first(g)
                        } else {
                            local + p * self.second(g)
                        };
                        endpoints.push(Endpoint {
                            nic,
                            to: End::Port(format!(
                                "{}/d{}",
                                self.leaf_switch(&hall, r, owner, p),
                                c / owners
                            )),
                            segments: [1500, 15000, 1500],
                            compute_face: Some((
                                format!("{}/panel", self.compute_rack(&hall, r, k)),
                                (c % 18) * 4 + p,
                            )),
                            switch_face: Some((
                                format!("{}/panel", self.leaf_rack(&hall, r, g)),
                                plane_base + c / owners,
                            )),
                        });
                    }
                }
                if fabric {
                    for owner in 0..owners {
                        for p in 0..NICS {
                            for sh in 0..self.floors {
                                for t in 0..self.spines_per_hall() {
                                    direct.push(Cable {
                                        key: format!(
                                            "{}/u0_0",
                                            self.leaf_switch(&hall, r, owner, p)
                                        ),
                                        end: End::Device(self.spine(sh, p, t)),
                                        mm: 0,
                                    });
                                }
                            }
                        }
                    }
                }
            }
            // Sampled computers: first and last of the first and last row, planes 0 and 1, in
            // the first and last hall, and one that shares the first computer's leaf.
            if h == 0 || h == self.halls - 1 {
                let mut picks = vec![
                    (0, 0),
                    (0, e - 1),
                    (self.rows - 1, 0),
                    (self.rows - 1, e / 2),
                ];
                if owners < e {
                    picks.push((0, owners));
                }
                for (r, c) in picks {
                    for p in 0..2 {
                        sample.insert(format!("{}/nic{p}", self.computer(&hall, r, c)));
                    }
                }
            }
        }
        let compute_racks = self.compute_racks();
        let leaf_racks = self.halls * self.rows * owners / 2;
        Expected {
            direct,
            endpoints,
            computes: compute_racks * COMPUTERS_PER_RACK,
            // The compute halls only: trays and leaves (the spines are checked by `lane_violations`).
            switches: compute_racks * TRAYS + self.leaves(),
            // Compute racks, leaf racks and shuffle racks (the fan-out frames are not placed).
            racks: compute_racks + leaf_racks + self.halls * self.rows * 4 + self.spine_racks(),
            panels: compute_racks + leaf_racks,
            radix: vec![("leaf", LEAF_PORTS), ("nvlink", 144)],
            transceivers: false,
            // One site-wide domain per plane.
            domains: plane_members,
            sample: sample.into_iter().collect(),
        }
    }
}

/// The compute halls of a model: the lane links, the spines, the fan-out frames and the shuffle
/// parts and cassettes (the passive parts of the lane links, which carry no `height_u` and so
/// cannot be materialized) removed, so that the shared analyses of single-segment and
/// three-segment fibers apply to what is left, and so that it materializes.
fn core(f: &FabricDef) -> FabricDef {
    let is_lane = |c: &fabric_model::ConnectionDef| {
        c.src_path.contains("/spine_halls[") || c.dst_path.contains("/spine_halls[")
    };
    let lane_cables: std::collections::HashSet<&String> = f
        .connections
        .iter()
        .filter(|c| is_lane(c))
        .flat_map(|c| &c.segment_cable_ids)
        .collect();
    let mut cut = f.clone();
    cut.connections.retain(|c| !is_lane(c));
    cut.connectors.retain(|c| {
        !c.authored_cable_id
            .as_ref()
            .is_some_and(|id| lane_cables.contains(id))
    });
    // Source origins attribute entities of the whole model (provenance, not authority).
    cut.source_origins = None;
    cut.device_hardware_facts
        .retain(|path, _| !path.contains("/spine_halls["));
    // The internal topology's fabric links and services of the removed lane links.
    if let Some(topology) = cut.internal_topology.as_mut() {
        let lane = |a: &str, b: &str| a.contains("/spine_halls[") || b.contains("/spine_halls[");
        topology
            .fabric_links
            .retain(|l| !lane(&l.from_port, &l.to_port));
        topology
            .fabric
            .links
            .retain(|l| !lane(&l.from_port, &l.to_port));
    }
    cut.switches.retain(|s| s.tier != "spine");
    cut.racks.retain(|r| !r.id.contains("/frames["));
    cut.rack_equipment
        .retain(|e| !e.rack_path.contains("/frames["));
    cut.device_rack_placements
        .retain(|path, _| !path.contains("/frames["));
    cut.panels.retain(|p| {
        p.panel_type != "hyperscale.shuffle.v1" && p.panel_type != "hyperscale.cassette.v1"
    });
    cut
}

/// The materialized view of the compute halls of a model.
fn core_view(f: &FabricDef) -> fabric_model::materialized::MaterializedView {
    fabric_engine::materialization::materialize(&core(f), Default::default()).unwrap()
}

fn core_violations(
    f: &FabricDef,
    view: &fabric_model::materialized::MaterializedView,
    e: &Expected,
) -> Vec<String> {
    structure_violations(&core(f), view, e)
}

/// The authored NVL72 slot order of a rack's computers on the NVLink switch trays.
fn slot(computer: usize) -> usize {
    if computer < 2 {
        computer
    } else if computer >= 10 {
        computer - 8
    } else {
        computer + 8
    }
}

/// NVLink incidences (nine trays, two ASIC ordinals), GPU boundaries, installed optics, panel
/// capacity and spares, elevations, rack coordinates and the hierarchy of the built halls.
fn inventory_violations(
    f: &FabricDef,
    view: &fabric_model::materialized::MaterializedView,
    h: &Halls,
) -> Vec<String> {
    use fabric_model::schema::NodeKind;
    let mut bad = Vec::new();
    // NVLink: computer port `gl*18 + s*2 + a` (GPU `gl` of the computer, tray `s`, ASIC `a`) to
    // tray `s` port `(slot(computer)*4 + gl)*2 + a`.
    let mut want = BTreeSet::new();
    for ho in 0..h.halls {
        let hall = h.hall(ho);
        for r in 0..h.rows {
            for k in 0..h.racks {
                for i in 0..COMPUTERS_PER_RACK {
                    for gl in 0..4 {
                        for s in 0..TRAYS {
                            for a in 0..2 {
                                let mut ends = [
                                    format!(
                                        "{}/nvlink{}",
                                        h.computer(&hall, r, k * 18 + i),
                                        gl * 18 + s * 2 + a
                                    ),
                                    format!(
                                        "{}/nvlink{}",
                                        h.tray(&hall, r, k, s),
                                        (slot(i) * 4 + gl) * 2 + a
                                    ),
                                ];
                                ends.sort();
                                want.insert(ends);
                            }
                        }
                    }
                }
            }
        }
    }
    match f.internal_topology.as_ref() {
        None => bad.push("no internal topology".into()),
        Some(t) => {
            let got: BTreeSet<[String; 2]> = t
                .logical_links
                .iter()
                .map(|l| {
                    let mut e = [l.from_port.to_string(), l.to_port.to_string()];
                    e.sort();
                    e
                })
                .collect();
            if got.len() != t.logical_links.len() {
                bad.push("an NVLink incidence appears twice".into());
            }
            if got != want {
                bad.push(format!(
                    "NVLink incidence {} of {}; first missing {:?}, first extra {:?}",
                    got.len(),
                    want.len(),
                    want.difference(&got).next(),
                    got.difference(&want).next()
                ));
            }
            let lengths: BTreeSet<_> = t
                .logical_links
                .iter()
                .map(|l| l.physical_intent.map(|i| i.cable_length_mm))
                .collect();
            let unknown = t.logical_links.iter().all(|l| {
                l.physical_realization
                    == fabric_model::internal_topology::InternalPhysicalRealization::Unknown
            });
            if lengths != BTreeSet::from([Some(1500)]) || !unknown {
                bad.push(format!("NVLink intent {lengths:?}"));
            }
        }
    }
    // Computer and switch facts, optics, elevations.
    if f.computes
        .iter()
        .any(|d| d.ports.len() != NICS || d.nvlink_ports.len() != 72)
    {
        bad.push("computer ports".into());
    }
    // Installed optics: one per NIC port, and one per uplink face (32 faces of 4 lanes) of every
    // leaf. The leaf downlinks and the spine ports carry none.
    let nic_ports: BTreeSet<&str> = f
        .computes
        .iter()
        .flat_map(|d| d.ports.iter().map(|p| p.path.as_str()))
        .collect();
    let leaves: BTreeSet<&str> = f
        .switches
        .iter()
        .filter(|s| s.tier == "leaf")
        .map(|s| s.path.as_str())
        .collect();
    let mut bound_nics = BTreeSet::new();
    let mut faces: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    let mut downs: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for t in &f.transceivers {
        let port = t.bind_port.as_str();
        if nic_ports.contains(port) {
            if !bound_nics.insert(port) {
                bad.push(format!("two transceivers on {port}"));
            }
        } else {
            let (device, terminal) = split(port);
            // A leaf has one optic per link-granular downlink (`d<k>`) and one per uplink face
            // (`u<f>_<lane>`, the face's first lane).
            let number = |prefix: char| {
                terminal
                    .strip_prefix(prefix)
                    .and_then(|t| t.split('_').next())
                    .and_then(|n| n.parse::<usize>().ok())
            };
            match (number('u'), number('d')) {
                (Some(face), _) if leaves.contains(device) => {
                    faces.entry(device).or_default().push(face)
                }
                (_, Some(down)) if leaves.contains(device) => {
                    downs.entry(device).or_default().push(down)
                }
                _ => bad.push(format!("transceiver on {port}")),
            }
        }
    }
    if bound_nics != nic_ports {
        bad.push(format!(
            "transceivers on {} of {} NIC ports",
            bound_nics.len(),
            nic_ports.len()
        ));
    }
    for (what, optics) in [("uplink faces", &faces), ("downlinks", &downs)] {
        if optics.len() != leaves.len()
            || optics.values().any(|v| {
                let mut v = v.clone();
                v.sort();
                v != (0..32).collect::<Vec<_>>()
            })
        {
            bad.push(format!("leaf {what} without exactly one optic each"));
        }
    }
    let class: HashMap<&str, &str> = f
        .computes
        .iter()
        .map(|d| (d.path.as_str(), "nic"))
        .chain(
            f.switches
                .iter()
                .map(|s| (s.path.as_str(), s.tier.as_str())),
        )
        .collect();
    let mut catalogs: BTreeMap<String, BTreeSet<Option<&str>>> = BTreeMap::new();
    for t in &f.transceivers {
        let c = t
            .device_path
            .as_deref()
            .and_then(|d| class.get(d))
            .copied()
            .unwrap_or("?");
        // Uniform per port class: the leaf downlinks (whole links) and its uplink faces differ.
        let c = if c == "leaf" {
            let down = t.connector_lane_ports.is_empty();
            format!("leaf {}", if down { "downlink" } else { "uplink face" })
        } else {
            c.to_owned()
        };
        catalogs
            .entry(c)
            .or_default()
            .insert(t.catalog_ref.as_deref());
    }
    if catalogs.values().any(|c| c.len() != 1) {
        bad.push(format!(
            "optics are not uniform per device class: {catalogs:?}"
        ));
    }
    let placed = |path: &str, rack: &str, start: usize| {
        f.device_rack_placements
            .get(path)
            .map(|p| (p.rack_path.as_str(), p.start_u as usize))
            == Some((rack, start))
    };
    // Positions are stored to the millimetre.
    let mut at = |id: &str, (x, y, z): (f64, f64, f64)| {
        let ok = f
            .racks
            .iter()
            .find(|r| r.id == id)
            .and_then(|r| r.position_3d)
            .is_some_and(|p| {
                (p.x - x).abs() < 6e-4 && (p.y - y).abs() < 6e-4 && (p.z - z).abs() < 6e-4
            });
        if !ok {
            bad.push(format!("position of {id}"));
        }
    };
    let mut elevations = Vec::new();
    for ho in 0..h.halls {
        let hall = h.hall(ho);
        for r in 0..h.rows {
            for k in 0..h.racks {
                let rack = h.compute_rack(&hall, r, k);
                at(&rack, h.place(ho, k * 600, r * 2400));
                for c in 0..COMPUTERS_PER_RACK {
                    elevations.push((h.computer(&hall, r, k * 18 + c), rack.clone(), c + 1));
                }
                for s in 0..TRAYS {
                    elevations.push((h.tray(&hall, r, k, s), rack.clone(), 19 + s));
                }
                elevations.push((format!("{rack}/panel"), rack.clone(), 28));
            }
            for g in 0..h.owners() / 2 {
                let rack = h.leaf_rack(&hall, r, g);
                at(&rack, h.place(ho, (h.racks + g) * 600, r * 2400));
                elevations.push((format!("{rack}/panel"), rack.clone(), 1));
                let height = h.used_positions(g).div_ceil(24);
                for s in 0..8 {
                    elevations.push((
                        format!("{rack}/switches[{s}]/unit"),
                        rack.clone(),
                        1 + height + s,
                    ));
                }
            }
        }
        // The shuffle racks stand after the leaf racks at the same pitch, one position per plane:
        // the rack of even uplink indexes (k = 0) beside the first row of the pair, the rack of
        // odd uplink indexes (k = 1) beside the second.
        for q in 0..h.pairs() {
            for p in 0..NICS {
                for k in 0..2 {
                    let rack = format!("{hall}/pairs[{q}]/planes[{p}]/racks[{k}]/rack");
                    at(
                        &rack,
                        h.place(ho, (h.racks + h.owners() / 2 + p) * 600, (2 * q + k) * 2400),
                    );
                }
            }
        }
    }
    for (path, rack, start) in elevations {
        if !placed(&path, &rack, start) {
            bad.push(format!("elevation of {path}"));
            break;
        }
    }
    // Panels: compute panels carry 72 positions; a leaf panel is manufactured with the full
    // capacity of its row and only the first `used` positions of each face carry a cable.
    let connectors: HashMap<String, _> = view
        .connectors
        .iter()
        .map(|c| (c.id.to_string(), c))
        .collect();
    let mut used_ports = BTreeSet::new();
    for cable in &view.cables {
        for id in [&cable.connector_a, &cable.connector_b] {
            if let Some(port) = connectors[&id.to_string()].bind_port.as_deref() {
                used_ports.insert(port.to_owned());
            }
        }
    }
    let panels: HashMap<&str, _> = f.panels.iter().map(|p| (p.id.as_str(), p)).collect();
    for ho in 0..h.halls {
        let hall = h.hall(ho);
        for r in 0..h.rows {
            for k in 0..h.racks {
                let id = format!("{}/panel", h.compute_rack(&hall, r, k));
                if panels.get(id.as_str()).map(|p| (p.positions, p.height_u)) != Some((72, Some(3)))
                {
                    bad.push(format!("compute panel {id}"));
                }
            }
            for g in 0..h.owners() / 2 {
                let id = format!("{}/panel", h.leaf_rack(&hall, r, g));
                let positions = h.leaf_positions();
                let used = h.used_positions(g);
                match panels.get(id.as_str()) {
                    Some(p)
                        if p.positions as usize == positions
                            && p.height_u == Some(positions.div_ceil(24) as u32) =>
                    {
                        for face in ["f", "b"] {
                            let ports = if face == "f" {
                                &p.front_ports
                            } else {
                                &p.back_ports
                            };
                            let names: Vec<String> =
                                (0..positions).map(|i| format!("{id}/{face}{i}")).collect();
                            let spare: BTreeSet<&String> = names
                                .iter()
                                .filter(|n| !used_ports.contains(n.as_str()))
                                .collect();
                            if ports.as_ref() != Some(&names)
                                || spare != names[used..].iter().collect::<BTreeSet<_>>()
                            {
                                bad.push(format!("panel {id} face {face}: capacity or spares"));
                            }
                        }
                    }
                    other => bad.push(format!("leaf panel {id}: {:?}", other.map(|p| p.positions))),
                }
            }
        }
    }
    // Hierarchy: floors, compute halls, and the spine halls with their four plane blocks carrying
    // their ordinals.
    let nodes: HashMap<&str, _> = f
        .graph_hierarchy
        .iter()
        .map(|n| (n.path.as_str(), n))
        .collect();
    for ho in 0..h.halls {
        let hall = h.hall(ho);
        if nodes.get(hall.as_str()).map(|n| &n.kind) != Some(&NodeKind::Hall) {
            bad.push(format!("hall node {hall}"));
        }
    }
    for sh in 0..h.floors {
        let spine_hall = format!("DC/spine_halls[{sh}]/hall");
        if nodes.get(spine_hall.as_str()).map(|n| &n.kind) != Some(&NodeKind::Hall) {
            bad.push(format!("spine hall node {spine_hall}"));
        }
        for p in 0..NICS {
            let plane = format!("{spine_hall}/planes[{p}]/plane");
            let ok = nodes.get(plane.as_str()).is_some_and(|n| {
                n.kind == NodeKind::Plane
                    && n.logical_plane_ordinal == h.plane_ordinals.then_some(p as u32)
                    && n.parent_path.as_deref() == Some(spine_hall.as_str())
            });
            if !ok {
                bad.push(format!("plane scope {plane}"));
            }
        }
    }
    if h.multi_floor() {
        let floors = f
            .graph_hierarchy
            .iter()
            .filter(|n| n.kind == NodeKind::Floor)
            .count();
        if floors != h.floors {
            bad.push(format!("floors {floors} != {}", h.floors));
        }
    }
    bad
}

/// The leaf-spine fabric above the leaves by counts and structure (the exact lane mapping is in
/// `verilog_hyperscale_fabric.rs`): the spines, the lane links with their three cables, and the
/// port each leaf is on.
fn lane_violations(f: &FabricDef, h: &Halls) -> Vec<String> {
    let mut bad = Vec::new();
    let spine_ports = h.spine_ports();
    // 4 planes x N spine halls x S chassis spines, each with one port per leaf of its plane.
    let spines: HashMap<&str, _> = f
        .switches
        .iter()
        .filter(|s| s.tier == "spine")
        .map(|s| (s.path.as_str(), s))
        .collect();
    if spines.len() != 4 * h.floors * h.spines_per_hall() {
        bad.push(format!("spines {}", spines.len()));
    }
    for sh in 0..h.floors {
        for p in 0..NICS {
            for t in 0..h.spines_per_hall() {
                match spines.get(h.spine(sh, p, t).as_str()) {
                    Some(s) if s.ports.len() == spine_ports => {}
                    other => bad.push(format!(
                        "spine {sh}/{p}/{t}: {:?} ports",
                        other.map(|s| s.ports.len())
                    )),
                }
            }
        }
    }
    let hall_ordinal: HashMap<String, usize> = (0..h.halls).map(|o| (h.hall(o), o)).collect();
    let lengths: HashMap<&str, u64> = f
        .connectors
        .iter()
        .filter_map(|c| {
            Some((
                c.authored_cable_id.as_deref()?,
                (c.length_m? * 1000.0).round() as u64,
            ))
        })
        .collect();
    let mut per_leaf: BTreeMap<String, BTreeSet<(usize, usize)>> = BTreeMap::new();
    let mut per_spine: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
    let mut count = 0usize;
    for c in &f.connections {
        let (leaf_end, spine_end) = if c.src_path.contains("/spine_halls[") {
            (&c.dst_path, &c.src_path)
        } else if c.dst_path.contains("/spine_halls[") {
            (&c.src_path, &c.dst_path)
        } else {
            continue;
        };
        count += 1;
        let (leaf, terminal) = split(leaf_end);
        let (spine, port) = split(spine_end);
        let hall_path = &leaf[..leaf.find("/rows[").unwrap()];
        let Some(&ordinal) = hall_ordinal.get(hall_path) else {
            bad.push(format!("lane link from {leaf}"));
            continue;
        };
        let (row, group, s) = (
            index_after(leaf, "rows["),
            index_after(leaf, "leaves["),
            index_after(leaf, "switches["),
        );
        // Leaf `l` of the row and its plane.
        let (l, plane) = (2 * group + s / 4, s % 4);
        let (uplink, lane) = terminal[1..].split_once('_').unwrap();
        let (uplink, lane): (usize, usize) = (uplink.parse().unwrap(), lane.parse().unwrap());
        if !terminal.starts_with('u') || uplink >= h.uplinks() || lane >= 4 {
            bad.push(format!(
                "lane link on {terminal}: only the first U faces are cabled"
            ));
        }
        let (spine_hall, spine_plane) = (
            index_after(spine, "spine_halls["),
            index_after(spine, "planes["),
        );
        if spine_plane != plane || spine_hall >= h.floors {
            bad.push(format!("lane link {leaf_end} reaches {spine_end}"));
        }
        // The leaf is on the same port number of every spine: 4Q + i for the datacenter-wide quad
        // Q and the input face i of its end-of-row part.
        let quad = ordinal * h.quads_per_hall() + h.half() * (row / 2) + l % h.half();
        let face = 2 * (row % 2) + l / h.half();
        let number: usize = port[1..].parse().unwrap();
        if number != 4 * quad + face {
            bad.push(format!(
                "{leaf_end} is on port {number}, not {}",
                4 * quad + face
            ));
        }
        // Patch cable, trunk and single-lane cable: 15 m, 200 m, 15 m.
        let mut got: Vec<u64> = c
            .segment_cable_ids
            .iter()
            .map(|id| lengths.get(id.as_str()).copied().unwrap_or(0))
            .collect();
        got.sort();
        let mut want = LANE_LINK_SEGMENTS_MM.to_vec();
        want.sort();
        if got != want
            || c.length_nm.map(|l| l.nm() / 1_000_000)
                != Some(LANE_LINK_SEGMENTS_MM.iter().sum::<u64>())
        {
            bad.push(format!("cables of {leaf_end}: {got:?}"));
        }
        if !per_leaf
            .entry(leaf.to_owned())
            .or_default()
            .insert((uplink, lane))
        {
            bad.push(format!("{leaf_end} linked twice"));
        }
        if !per_spine
            .entry(spine.to_owned())
            .or_default()
            .insert(number)
        {
            bad.push(format!("{spine_end} cabled twice"));
        }
    }
    if count != h.lane_links() {
        bad.push(format!("lane links {count} != {}", h.lane_links()));
    }
    if per_leaf.len() != h.leaves()
        || per_leaf
            .values()
            .any(|lanes| lanes.len() != 4 * h.uplinks())
    {
        bad.push("every leaf has four lanes on each of U uplink ports".into());
    }
    if per_spine.len() != spines.len() || per_spine.values().any(|used| used.len() != spine_ports) {
        bad.push("every spine port carries one lane link".into());
    }
    bad
}

fn hall_violations(
    f: &FabricDef,
    view: &fabric_model::materialized::MaterializedView,
    h: &Halls,
) -> Vec<String> {
    let mut bad = core_violations(f, view, &h.expected(false));
    bad.extend(inventory_violations(f, view, h));
    bad.extend(lane_violations(f, h));
    bad.extend(graph_violations(f, &h.expected(true)));
    bad
}

fn assert_hall_model(f: &FabricDef, h: &Halls) {
    let view = core_view(f);
    let violations = hall_violations(f, &view, h);
    assert!(
        violations.is_empty(),
        "{h:?}: {:#?}",
        &violations[..violations.len().min(8)]
    );
    let trust = fabric_trust::validate_materialized(&core(f), &view);
    assert!(trust.is_empty(), "{:?}", &trust[..trust.len().min(5)]);
}

/// Deliberately wrong halls: each must be flagged by the analyses.
fn mutations_are_rejected(h: &Halls, good: &FabricDef) {
    let view = core_view(good);
    let e = h.expected(false);
    assert_eq!(hall_violations(good, &view, h), Vec::<String>::new());
    let nic = |c: &fabric_model::ConnectionDef| {
        c.src_path.contains("/nic") || c.dst_path.contains("/nic")
    };
    let endpoints: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| nic(c))
        .map(|(i, _)| i)
        .collect();
    // The lane links of the leaf-spine fabric (the former leaf uplink fibers).
    let uplinks: Vec<usize> = good
        .connections
        .iter()
        .enumerate()
        .filter(|(_, c)| !nic(c))
        .map(|(i, _)| i)
        .collect();
    let mut broken = good.clone();
    broken.connections.remove(endpoints[0]);
    assert!(
        !core_violations(&broken, &view, &e).is_empty(),
        "removed endpoint chain must reject"
    );
    for index in [
        uplinks[0],
        uplinks[uplinks.len() / 2],
        uplinks[uplinks.len() - 1],
    ] {
        let mut broken = good.clone();
        broken.connections.remove(index);
        assert!(
            !lane_violations(&broken, h).is_empty(),
            "removed lane link {index} must reject"
        );
    }
    let mut cut = good.clone();
    cut.connections.remove(endpoints[0]);
    assert!(
        !graph_violations(&cut, &h.expected(true)).is_empty(),
        "graph analysis must see a cut endpoint chain"
    );
    // Miswired pairs: two lane links of different planes trade spine ends; two endpoint chains
    // trade computers.
    let plane_of_spine = |c: &fabric_model::ConnectionDef| {
        let end = if c.src_path.contains("/spine_halls[") {
            &c.src_path
        } else {
            &c.dst_path
        };
        index_after(end, "planes[")
    };
    let a = uplinks[0];
    let b = *uplinks
        .iter()
        .find(|i| plane_of_spine(&good.connections[**i]) != plane_of_spine(&good.connections[a]))
        .unwrap();
    let mut swapped = good.clone();
    let spine_end = |c: &fabric_model::ConnectionDef| {
        if c.src_path.contains("/spine_halls[") {
            c.src_path.clone()
        } else {
            c.dst_path.clone()
        }
    };
    let set_spine_end = |c: &mut fabric_model::ConnectionDef, to: String| {
        if c.src_path.contains("/spine_halls[") {
            c.src_path = to;
        } else {
            c.dst_path = to;
        }
    };
    let (sa, sb) = (
        spine_end(&swapped.connections[a]),
        spine_end(&swapped.connections[b]),
    );
    set_spine_end(&mut swapped.connections[a], sb);
    set_spine_end(&mut swapped.connections[b], sa);
    assert!(
        !lane_violations(&swapped, h).is_empty(),
        "lane links trading planes must reject"
    );
    let mut crossed = good.clone();
    let last = *endpoints.last().unwrap();
    let (sa, sb) = (
        crossed.connections[endpoints[0]].src_path.clone(),
        crossed.connections[last].src_path.clone(),
    );
    assert_ne!(sa, sb);
    crossed.connections[endpoints[0]].src_path = sb;
    crossed.connections[last].src_path = sa;
    assert!(
        !core_violations(&crossed, &view, &e).is_empty(),
        "crossed endpoints must reject"
    );
    // Two lane links landing on one spine trade ports: the device-level wiring is unchanged.
    let mut by_spine: HashMap<String, Vec<usize>> = HashMap::new();
    for &i in &uplinks {
        by_spine
            .entry(device(&spine_end(&good.connections[i])).to_owned())
            .or_default()
            .push(i);
    }
    let pair = by_spine.values().find(|v| v.len() >= 2).unwrap();
    let mut traded = good.clone();
    let (pa, pb) = (
        spine_end(&traded.connections[pair[0]]),
        spine_end(&traded.connections[pair[1]]),
    );
    assert_ne!(pa, pb);
    set_spine_end(&mut traded.connections[pair[0]], pb);
    set_spine_end(&mut traded.connections[pair[1]], pa);
    assert!(
        !lane_violations(&traded, h).is_empty(),
        "traded spine ports must reject"
    );
    let mut chain = good.clone();
    chain.connections[endpoints[0]].segment_cable_ids.pop();
    assert!(
        !core_violations(&chain, &view, &e).is_empty(),
        "broken cable chain must reject"
    );
    // Wrong arity: another row count (even), another rack count; a short switch.
    for wrong in [
        Halls {
            rows: h.rows + 2,
            ..*h
        },
        Halls {
            racks: h.racks + 1,
            ..*h
        },
    ] {
        assert!(
            !core_violations(good, &view, &wrong.expected(false)).is_empty(),
            "wrong arity must reject"
        );
    }
    let mut short = good.clone();
    short
        .switches
        .iter_mut()
        .find(|s| s.tier == "spine")
        .unwrap()
        .ports
        .pop();
    assert!(
        !lane_violations(&short, h).is_empty(),
        "short spine must reject"
    );
    let mut role = good.clone();
    role.computes[0].ports[0].direction = fabric_model::PortDirection::Fabric;
    assert!(
        !core_violations(&role, &view, &e).is_empty(),
        "role mutation must reject"
    );
    let mut length = good.clone();
    length.connections[uplinks[0]].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
    assert!(
        !lane_violations(&length, h).is_empty(),
        "lane link length mutation must reject"
    );
    let mut length = good.clone();
    length.connections[endpoints[0]].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
    assert!(
        !core_violations(&length, &view, &e).is_empty(),
        "endpoint length mutation must reject"
    );
    let mut domain = good.clone();
    domain
        .required_reachability_domains
        .values_mut()
        .next()
        .unwrap()
        .pop();
    assert!(
        !core_violations(&domain, &view, &e).is_empty(),
        "short domain must reject"
    );
    // NVLink, elevation, rack coordinate and panel capacity.
    let mut nvlink = good.clone();
    let links = &mut nvlink.internal_topology.as_mut().unwrap().logical_links;
    let last = links.len() - 1;
    let first = links.get(0).unwrap().to_port.to_string();
    let last_port = links.get(last).unwrap().to_port.to_string();
    links.get_mut(0).unwrap().to_port = last_port;
    links.get_mut(last).unwrap().to_port = first;
    assert!(
        !inventory_violations(&nvlink, &view, h).is_empty(),
        "NVLink endpoint swap must reject"
    );
    // The first device's placement (the shuffle and fan-out trays are placed too, but the device
    // inventory is what this check reads).
    let mut elevated = good.clone();
    elevated
        .device_rack_placements
        .iter_mut()
        .find(|(path, _)| !path.contains("/trays["))
        .unwrap()
        .1
        .start_u += 1;
    assert!(
        !inventory_violations(&elevated, &view, h).is_empty(),
        "elevation mutation must reject"
    );
    let mut moved = good.clone();
    moved.racks[0].position_3d.as_mut().unwrap().x += 0.6;
    assert!(
        !inventory_violations(&moved, &view, h).is_empty(),
        "rack coordinate mutation must reject"
    );
    let mut shuffle = good.clone();
    shuffle
        .racks
        .iter_mut()
        .find(|r| r.id.contains("/pairs["))
        .unwrap()
        .position_3d
        .as_mut()
        .unwrap()
        .z += 0.6;
    assert!(
        !inventory_violations(&shuffle, &view, h).is_empty(),
        "shuffle rack coordinate mutation must reject"
    );
    let mut optic = good.clone();
    optic.transceivers[0].catalog_ref = Some("OTHER-OPTIC".into());
    assert!(
        !inventory_violations(&optic, &view, h).is_empty(),
        "installed optic mutation must reject"
    );
    let mut face = good.clone();
    let at = face
        .transceivers
        .iter()
        .position(|t| t.bind_port.contains("/u"))
        .unwrap();
    face.transceivers.remove(at);
    assert!(
        !inventory_violations(&face, &view, h).is_empty(),
        "a missing uplink face optic must reject"
    );
    let mut shrunk = good.clone();
    let panel = shrunk.panels.iter_mut().find(|p| p.positions > 72).unwrap();
    panel.positions -= 8;
    assert!(
        !inventory_violations(&shrunk, &view, h).is_empty(),
        "shrunk leaf panel must reject"
    );
}

/// The one authored hall (16 rows of 16 racks), compiled from the structure-hall manifest with
/// optional parameter edits.
fn structure_hall(rows: usize) -> (tempfile::TempDir, Halls) {
    use std::fs;
    let original = root().join("tests/fixtures/verilog/hyperscale-2gw-structure-hall");
    let dir = tempfile::tempdir().unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    manifest["parameters"]["ROWS_PER_HALL"] = rows.into();
    for field in ["sources", "specifications", "constraints"] {
        let mut copied = Vec::new();
        for (index, input) in manifest[field].as_array().unwrap().iter().enumerate() {
            let input = original.join(input.as_str().unwrap());
            let name = format!(
                "{field}{index}.{}",
                input.extension().unwrap().to_str().unwrap()
            );
            fs::copy(&input, dir.path().join(&name)).unwrap();
            copied.push(serde_json::Value::from(name));
        }
        manifest[field] = copied.into();
    }
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    (
        dir,
        Halls {
            halls: 1,
            floors: 1,
            rows,
            racks: 16,
            floor_scope: true,
            plane_ordinals: false,
        },
    )
}

/// Additional reduced-scope qualification: one complete, unchanged authored hall.
#[test]
#[ignore = "one full authored 256-rack hall with 331776 NVLink relations; run explicitly with --release"]
fn pinned_structure_one_authored_hall_preserves_original_facts() {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let (dir, h) = structure_hall(16);
    let archive = tempfile::tempdir().unwrap();
    physical::build_archive(
        &dir.path().join("design.json"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let native_fabric = physical::load_primary(&db).unwrap().fabric().unwrap();
    assert_hall_model(&native_fabric, &h);
    drop(native_fabric);
    dir.close().unwrap();
    let (_, reopened_db) = physical::open_archive(archive.path()).unwrap();
    let reopened = physical::load_primary(&reopened_db)
        .unwrap()
        .fabric()
        .unwrap();
    assert_hall_model(&reopened, &h);
}

/// Manufactured panel capacity survives an incompletely occupied authored row.
#[test]
fn authored_leaf_panel_preserves_full_capacity_and_spares() {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    // Two rows: a row needs a partner (rows are even).
    let (dir, h) = structure_hall(2);
    let archive = tempfile::tempdir().unwrap();
    physical::build_archive(
        &dir.path().join("design.json"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let native_fabric = physical::load_primary(&db).unwrap().fabric().unwrap();
    // The authored numbers: 288 endpoints per row, ten owners, five leaf racks; every leaf panel
    // is manufactured with 232 positions, of which the last rack uses 224 (eight spares).
    assert_eq!(
        (h.e(), h.owners(), h.leaf_positions(), h.used_positions(4)),
        (288, 10, 232, 224)
    );
    assert_hall_model(&native_fabric, &h);
    drop(native_fabric);
    dir.close().unwrap();
    let (_, reopened_db) = physical::open_archive(archive.path()).unwrap();
    let reopened = physical::load_primary(&reopened_db)
        .unwrap()
        .fabric()
        .unwrap();
    assert_hall_model(&reopened, &h);
}
