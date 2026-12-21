#![allow(dead_code)]
//! The source oracle of the full 2GW over the term model (RT-ARCH-814 step 7b), test code only.
//!
//! Every expected value is a function of `closed_form::Cfg`; no number is copied from an output.
//! The first half of this file is what `term_lower_differential.rs` also uses (staging the fixture,
//! the frame rows, the NVLink state, the per-module term counts); the second half is the oracle
//! itself, `assert_source`, which never expands anything.
use crate::closed_form;
use fabric_engine::build::BuildCx;
use fabric_model::normalized::{Model, Table};
use serde_json::Value;
use std::collections::BTreeMap;

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Stage the 2GW fixture with every dimension of `cfg`.
pub fn stage_2gw_cfg(cfg: closed_form::Cfg) -> tempfile::TempDir {
    assert!(
        cfg.rows >= 2 && cfg.rows % 2 == 0,
        "ROWS_PER_HALL must be even"
    );
    assert!(cfg.halls % cfg.floors == 0 && cfg.spine_halls <= cfg.floors);
    let source = root().join("tests/fixtures/verilog/hyperscale-2gw");
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        std::fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({"HALLS":cfg.halls,"FLOORS":cfg.floors,
        "SPINE_HALLS":cfg.spine_halls,"ROWS_PER_HALL":cfg.rows,"RACKS_PER_ROW":cfg.racks,
        "FLOOR_SCOPE":cfg.floor_scope,"SPINE_FACES":cfg.spine_faces});
    manifest["resource_budgets"] = serde_json::json!({
        "constraint_seconds": 1800,
        "constraint_commands": 50000000,
        "constraint_memory_bytes": 34359738368u64
    });
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

impl closed_form::Cfg {
    /// Halls per floor.
    pub fn per_floor(&self) -> usize {
        self.halls / self.floors
    }
    /// Children of the datacenter that hold compute terminals: floors, or halls without floors.
    pub fn children(&self) -> usize {
        if self.multi_floor() {
            self.floors
        } else {
            self.halls
        }
    }
    /// The distinct class counts of the spine halls, each one a term of `hs_spine_hall`, with the
    /// first spine hall that has it.
    pub fn spine_hall_terms(&self) -> BTreeMap<usize, usize> {
        let mut terms = BTreeMap::new();
        for h in 0..self.spine_halls {
            terms.entry(self.ch(h)).or_insert(h);
        }
        terms
    }
    /// The distinct spine counts of the racks of the spine halls (each a term of `hs_spine_rack`).
    pub fn spine_rack_sizes(&self) -> std::collections::BTreeSet<usize> {
        let mut sizes = std::collections::BTreeSet::new();
        for (_, h) in self.spine_hall_terms() {
            let spines = self.spines_in_hall(h);
            for x in 0..self.spine_racks_in_hall(h) {
                sizes.insert((spines - self.spr() * x).min(self.spr()));
            }
        }
        sizes
    }
    /// The distinct populations of a row-end rack's trays.
    pub fn eor_tray_populations(&self) -> std::collections::BTreeSet<usize> {
        let parts = self.pl() * self.d();
        (0..self.trays_per_eor_rack())
            .map(|x| {
                (parts - closed_form::EOR_TRAY_POSITIONS * x).min(closed_form::EOR_TRAY_POSITIONS)
            })
            .collect()
    }
    /// Terms by module: each distinct (module, parameter set) is one term.
    pub fn terms_by_module(&self) -> BTreeMap<&'static str, usize> {
        let mut terms: BTreeMap<&'static str, usize> = [
            "design",
            "hs_datacenter",
            "hs_hall",
            "hs_row",
            "hs_trunk",
            "hs_switch_tray",
            "hs_gpu",
            "hs_asic",
            "hs_incidence",
            "hs_leaf_rack",
            "hs_group",
            "hs_panel_tray",
            "hs_leaf",
            "hs_shuffle",
            "hs_shuffle2",
            "hs_eor_rack",
            "hs_spine",
            "hs_frame",
        ]
        .into_iter()
        .map(|m| (m, 1))
        .collect();
        terms.insert("hs_lane_cable", 3);
        // The phase of a node (its rear position mod 4) and the parity of its rack fork the node
        // and the node rack: 4 and 2 terms.
        terms.insert("hs_computer", 4);
        terms.insert("hs_compute_rack", 2);
        terms.insert("hs_eor_tray", self.eor_tray_populations().len());
        terms.insert("hs_spine_hall", self.spine_hall_terms().len());
        terms.insert("hs_spine_rack", self.spine_rack_sizes().len());
        if self.multi_floor() {
            terms.insert("hs_floor", 1);
        }
        terms
    }
    /// Rows of `placement_frames` by module (one per frame of the module's body, whatever the
    /// number of its placements).
    pub fn frame_rows_by_module(&self) -> BTreeMap<&'static str, usize> {
        let mut rows: BTreeMap<&'static str, usize> = BTreeMap::new();
        // The row: RACKS node racks and the 4 leaf racks.
        rows.insert("hs_row", self.racks + 4);
        // The hall: ROWS rows and the row-end racks (ER per row pair).
        rows.insert("hs_hall", self.rows + self.hp() * self.er());
        if self.multi_floor() {
            // The floor: its n halls on the building's grid.
            rows.insert("hs_floor", self.per_floor());
        }
        // The datacenter: its floors (or its halls without floors) and its spine halls.
        rows.insert("hs_datacenter", self.children() + self.spine_halls);
        // The spine hall: one row per rack, of each of its terms.
        rows.insert(
            "hs_spine_hall",
            self.spine_hall_terms()
                .values()
                .map(|h| self.spine_racks_in_hall(*h))
                .sum(),
        );
        rows
    }
    /// Instances of one module and all it holds (the module's own instance included), by formula
    /// over the module tree of the design.
    pub fn eor_tray_instances(&self, populated: usize) -> u128 {
        // The tray, and per part the part, two patch cables and two trunk cables.
        1 + 5 * populated as u128
    }
    pub fn eor_rack_instances(&self) -> u128 {
        let parts = self.pl() * self.d();
        1 + (0..self.trays_per_eor_rack())
            .map(|x| {
                self.eor_tray_instances(
                    (parts - closed_form::EOR_TRAY_POSITIONS * x)
                        .min(closed_form::EOR_TRAY_POSITIONS),
                )
            })
            .sum::<u128>()
    }
    pub fn compute_rack_instances(&self) -> u128 {
        // 18 computers of a computer and 4 GPUs, 9 switch trays of a tray and 2 ASICs, the 72 x 9 x
        // 2 incidences and 8 trunks of a trunk and 18 cables.
        1 + 18 * 5 + 9 * 3 + 72 * 9 * 2 + 8 * (1 + 18)
    }
    pub fn leaf_rack_instances(&self) -> u128 {
        // Two groups of (1 + panels of (1 + 9 modules of a part and 4 patch cables) + 4 leaves).
        let group = 1 + (self.racks / 2) as u128 * (1 + 9 * 5) + 4;
        1 + 2 * group
    }
    pub fn row_instances(&self) -> u128 {
        1 + self.racks as u128 * self.compute_rack_instances() + 4 * self.leaf_rack_instances()
    }
    pub fn hall_instances(&self) -> u128 {
        1 + self.rows as u128 * self.row_instances()
            + (self.hp() * self.er()) as u128 * self.eor_rack_instances()
    }
    pub fn spine_rack_instances(&self, spines: usize) -> u128 {
        // Per spine the frame, the spine and a patch cable per face in use.
        1 + spines as u128 * (2 + self.faces() as u128)
    }
    pub fn spine_hall_instances(&self, h: usize) -> u128 {
        let spines = self.spines_in_hall(h);
        1 + (0..self.spine_racks_in_hall(h))
            .map(|x| self.spine_rack_instances((spines - self.spr() * x).min(self.spr())))
            .sum::<u128>()
    }
    /// Every placement of the design: the instances of the whole design with the top.
    pub fn placements(&self) -> u128 {
        let floors = if self.multi_floor() {
            self.floors as u128 * (1 + self.per_floor() as u128 * self.hall_instances())
        } else {
            self.halls as u128 * self.hall_instances()
        };
        let spine: u128 = (0..self.spine_halls)
            .map(|h| self.spine_hall_instances(h))
            .sum();
        // design, the datacenter, and what it holds.
        2 + floors + spine
    }
    /// Rack-unit clauses of the bodies (one per tray, device and panel the blocks place), by term.
    pub fn rack_unit_clauses(&self) -> usize {
        // The node rack block runs once in each of its two terms (index parity).
        let compute = 2 * (18 + 9);
        let leaf_rack = 2 * (self.racks / 2 + 4);
        let eor = self.trays_per_eor_rack();
        let spine: usize = self.spine_rack_sizes().iter().map(|s| 2 * s).sum();
        compute + leaf_rack + eor + spine
    }
    /// What the scoped domains are, counted: declarations (term, name), their own pins and
    /// inclusions, pieces and claims by placement, and the members of the claims. Row, hall, floor
    /// and datacenter each declare 32 planes; a floor of one hall and a datacenter of one child
    /// declare nothing.
    pub fn domain_stats(&self) -> fabric_engine::build::scoped::DomainStats {
        let (r, h, f) = (self.rows, self.halls, self.floors);
        let n = self.per_floor();
        let floor = usize::from(self.multi_floor() && n > 1);
        let datacenter = usize::from(self.children() > 1);
        // Inclusions per plane, per declaration: hall -> ROWS rows, floor -> n halls, datacenter ->
        // its children (the row lists the pins of its nodes itself).
        let includes = r + floor * n + datacenter * self.children();
        // Pieces: a row always (of its hall), a hall when a floor or the datacenter includes it, a
        // floor when the datacenter includes it.
        let hall_piece = floor + datacenter > 0;
        let floor_piece = floor * datacenter > 0;
        let pieces = 1 + usize::from(hall_piece) + usize::from(floor_piece);
        // Piece instances: every reference counts once per placement of its includer.
        let instances = r * h // halls include rows
            + floor * n * f // floors include halls
            + datacenter * self.children(); // the datacenter includes floors or halls, once
        let planes = closed_form::PLANES;
        fabric_engine::build::scoped::DomainStats {
            domains: planes * (2 + floor + datacenter),
            // Only the row lists pins of its own: the one lane of the plane of every node of the row.
            own_pins: planes * self.racks * closed_form::NODES,
            includes: planes * includes,
            piece_domains: planes * pieces,
            piece_instances: (planes * instances) as u128,
            // The site's plane is one claim with one placement per plane: the deepest scope that
            // holds all the terminals (the datacenter, the one floor, or the one hall).
            claim_domains: planes,
            claim_instances: planes as u128,
            members: (planes * self.nodes()) as u128,
        }
    }
}

/// The module of a term label: `$paramod$<hash>\hs_hall`, `$paramod\hs_frame\F=...` or a plain
/// module name.
pub fn module_of(label: &str) -> &str {
    let rest = if label.starts_with("$paramod") {
        label.split_once('\\').map_or(label, |(_, rest)| rest)
    } else {
        label
    };
    rest.split('\\').next().unwrap()
}

/// The frame rows of a model equal the formulas, row by row: each is the position (and turn) its
/// block's script states, by the module's body and the index in the key.
pub fn assert_frame_rows_equal_formulas(d: &closed_form::Cfg, model: &Model) {
    let mut found: BTreeMap<&str, usize> = BTreeMap::new();
    for (row, value) in model
        .rows
        .iter()
        .filter(|(r, _)| r.table == Table::PlacementFrames)
    {
        let module = module_of(&model.terms[&row.term].label);
        *found.entry(module).or_default() += 1;
        // The row key is `<prefix>\u{1}<path relative to the block>`; the path is the target.
        let key = row.key.rsplit('\u{1}').next().unwrap();
        // The numbers inside the brackets of the key, in order.
        let digits: Vec<i64> = key
            .split('[')
            .skip(1)
            .map(|s| s.split(']').next().unwrap().parse().unwrap())
            .collect();
        let offset: Vec<i64> = value["offset_mm"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap())
            .collect();
        let turn = value
            .get("rotation_udeg")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let what = format!("{module} {key}");
        let at = |i: usize| -> i64 {
            *digits.get(i).unwrap_or_else(|| {
                panic!("{what}: no bracket {i} in {digits:?} {key:?} {module:?}")
            })
        };
        let k = d.racks as i64;
        let want: ([i64; 3], i64) = match (module, key) {
            ("hs_row", _) if key.starts_with("/node_racks[") => ([at(0) * 600, 0, 0], 0),
            ("hs_row", _) => ([(k + at(0)) * 600, 0, 0], 0),
            ("hs_hall", _) if key.starts_with("/rows[") => ([0, 0, at(0) * 2400], 0),
            // The row-end racks: after the node and leaf racks, ER / 2 to a row.
            ("hs_hall", _) => {
                let half = d.er() as i64 / 2;
                (
                    [
                        (k + 4 + at(1) % half) * 600,
                        0,
                        (2 * at(0) + at(1) / half) * 2400,
                    ],
                    0,
                )
            }
            // The grid of the floor: hall h of n = H/F.
            ("hs_floor", _) => slot_frame(d.per_floor(), at(0) as usize),
            ("hs_datacenter", _) if key.starts_with("/single_floor/halls[") => {
                slot_frame(d.halls, at(0) as usize)
            }
            ("hs_datacenter", _) if key.starts_with("/multi_floor/floors[") => {
                ([0, 5000 * at(0), 0], 0)
            }
            // A spine hall: centred on the core, on its floor of the centre floors; its racks in
            // rows of at most 46.
            ("hs_datacenter", _) => {
                let s = at(0) as usize;
                let racks = d.spine_racks_in_hall(s) as i64;
                let (cols, lines) = (racks.min(46), (racks + 45) / 46);
                (
                    [
                        -(cols * 600 / 2),
                        d.spine_floor(s) as i64 * 5000,
                        -(lines * 2400 / 2),
                    ],
                    0,
                )
            }
            ("hs_spine_hall", _) => ([(at(0) % 46) * 600, 0, (at(0) / 46) * 2400], 0),
            _ => panic!("a frame row of {what} that no formula covers"),
        };
        assert_eq!((offset, turn), (want.0.to_vec(), want.1), "{what}");
    }
    let want = d.frame_rows_by_module();
    assert_eq!(
        found,
        want.iter()
            .map(|(m, c)| (*m, *c))
            .collect::<BTreeMap<_, _>>(),
        "{d:?}"
    );
}

/// The slot (i, j) of the 5 x 5 grid of hall `h` (decision 30): (h, 0) for h < 5, (4, h-4) for h < 8,
/// (12-h, 4) for h < 13 and (0, 16-h) above, in slots of 15000 mm (x) by 26000 mm (z).
pub fn slot_cell(h: i64) -> (i64, i64) {
    match h {
        0..=4 => (h, 0),
        5..=7 => (4, h - 4),
        8..=12 => (12 - h, 4),
        13..=15 => (0, 16 - h),
        _ => panic!("hall {h}: a floor has 16 slots"),
    }
}

/// Hall `h` of a floor of `n <= 16`: the offset of its frame and its turn in micro-degrees. A hall
/// west of the centre line (i <= 2) is not turned and its origin is its slot's centre less
/// (4800, 9600); one east of it (i >= 3) is turned a half turn and its origin is the centre plus
/// (4800, 9600) (the hall is 9,600 mm by 19,200 mm). Integers only.
pub fn slot_frame(n: usize, h: usize) -> ([i64; 3], i64) {
    assert!(h < n && n <= 16);
    let (i, j) = slot_cell(h as i64);
    let (x, z) = (15000 * (i - 2), 26000 * (j - 2));
    if i <= 2 {
        ([x - 4800, 0, z - 9600], 0)
    } else {
        ([x + 4800, 0, z + 9600], 180_000_000)
    }
}

/// The NVLink state of the term track: chip nodes and required ports over every placement, by
/// formula from the node rack (72 GPUs and 2 ASICs in each of 9 switch trays), and the check.
pub fn nvlink_state(cx: &BuildCx<'_>) -> (u128, u128) {
    let ids = cx.ids();
    let (mut chips, mut required) = (0u128, 0u128);
    for term in ids.keys() {
        let ports = cx
            .get::<fabric_engine::build::internal::NvlinkPorts>(cx.internal_class(term))
            .unwrap();
        chips += ports.chips.len() as u128 * ids.block(term).placements;
        required += ports.required.len() as u128 * ids.block(term).placements;
    }
    (chips, required)
}

// =============================================================================================
// The oracle (RT-ARCH-814 step 7b)

use closed_form::{Cfg, NodeLane, UpLane, PLANES};
use fabric_engine::build::{
    constraints::Whole,
    domains::{ClaimSet, Domains},
    paths::closed_flat,
    routes::{CableTypes, ModelSource},
    skeleton::{site_path, strands_of, Component, ComponentEdges, Skeleton},
    wiring::{self, LanePath, Locator, Step, WireSource},
};
use std::collections::BTreeSet;
use std::time::Instant;

type Pairs = BTreeMap<(String, String), u64>;

/// How S9 walks the node lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Walk {
    /// Every node lane of the design.
    Every,
    /// Every node lane of one placement of the row term (the only term that holds node lanes),
    /// and the placement count of that term by formula: exact because a term's rows are the same
    /// at every placement (type purity).
    OneRow,
}

/// What `check_source` measured and counted.
#[derive(Debug, Default, Clone)]
pub struct SourceReport {
    pub walk: Option<Walk>,
    pub node_lanes_walked: u128,
    pub up_lanes_sampled: u64,
    pub up_pairs: u64,
    /// Distinct flat classes of `paths::closed_flat`, and the shapes they fall into.
    pub flat_classes: usize,
    pub link_shapes: usize,
    pub seconds: Vec<(&'static str, f64)>,
    /// The peak resident MiB of the whole process after each step (printed, never asserted).
    pub peaks: Vec<(&'static str, u64)>,
}

fn peak_mib() -> u64 {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) };
    let unit = if cfg!(target_os = "macos") {
        1024 * 1024
    } else {
        1024
    };
    usage.ru_maxrss as u64 / unit
}

macro_rules! need {
    ($cond:expr, $($arg:tt)*) => {
        if !($cond) {
            return Err(format!($($arg)*));
        }
    };
}

fn same<T: PartialEq + std::fmt::Debug>(what: &str, got: T, want: T) -> Result<(), String> {
    need!(
        got == want,
        "{what}: the model has {got:?}, the source {want:?}"
    );
    Ok(())
}

fn e<T>(r: anyhow::Result<T>) -> Result<T, String> {
    r.map_err(|x| format!("{x:#}"))
}

/// The unchanged full 2GW fixture.
pub fn fixture_dir() -> std::path::PathBuf {
    root().join("tests/fixtures/verilog/hyperscale-2gw")
}

/// S1: the `design.json` in `dir` states no parameter: every dimension of the design is a default
/// of `design.v`, which is the full 2GW.
pub fn check_no_parameters(dir: &std::path::Path) -> Result<(), String> {
    let manifest: Value = serde_json::from_slice(
        &std::fs::read(dir.join("design.json")).map_err(|e| format!("S1: {e}"))?,
    )
    .map_err(|e| format!("S1: {e}"))?;
    same(
        "S1 parameters of design.json",
        manifest["parameters"].clone(),
        serde_json::json!({}),
    )
}

// ---- Node lanes ----

/// What the panel of a node lane showed on the walk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelRead {
    /// The panel's path (a module slot of a tray) and the faces and lane positions it crossed.
    pub path: String,
    pub in_face: usize,
    pub lane: usize,
    pub out_face: usize,
    pub position: usize,
}

fn digits(text: &str, prefix: char) -> Result<(usize, usize), String> {
    let (a, b) = text
        .strip_prefix(prefix)
        .and_then(|r| r.split_once('_'))
        .ok_or_else(|| format!("terminal {text} is not {prefix}<face>_<position>"))?;
    Ok((
        a.parse().map_err(|_| format!("terminal {text}"))?,
        b.parse().map_err(|_| format!("terminal {text}"))?,
    ))
}

fn cables_of<S: WireSource + ?Sized>(s: &S, found: &LanePath) -> BTreeSet<String> {
    found
        .cables()
        .map(|chain| wiring::render_chain(s, s.root(), chain))
        .collect()
}

/// The node lane the term model gives for the NIC terminal of `lane` (the walk from the node's
/// terminal `n<face>_<lane>`: the leaf port at the end, the cables along it), with what its
/// panel crossed.
pub fn node_walk_at<S: WireSource>(
    source: &S,
    locator: &Locator<'_, '_>,
    cfg: &Cfg,
    lane: &NodeLane,
) -> Result<(NodeLane, PanelRead), String> {
    let rack = cfg.node_rack_path(lane.hall, lane.row, lane.rack);
    let device = format!("{rack}/computers[{}]/unit", lane.node);
    let chain = e(locator.locate(&device))?;
    let start = e(locator.terminal(&chain, &format!("n{}_{}", lane.face, lane.lane)))?;
    let at = format!("{device}/n{}_{}", lane.face, lane.lane);
    let found =
        e(wiring::lane_path(source, &start))?.ok_or_else(|| format!("{at}: no lane path"))?;
    let root = source.root();
    let end = e(wiring::render_terminal(source, root, &found.end))?;
    let group = cfg.group_path(lane.hall, lane.row, lane.face);
    need!(
        end.starts_with(&format!("{group}/leaves[")),
        "{at}: the lane ends at {end}, not under {group}"
    );
    let (face, position) = digits(end.rsplit('/').next().unwrap(), 'd')?;
    let (leaf_rack, group_index, leaf) = (
        closed_form::num(&end, "leaf_racks["),
        closed_form::num(&end, "groups["),
        closed_form::num(&end, "leaves["),
    );
    let mut panel = None;
    for step in &found.steps {
        if let Step::Crossing { panel: p, from, to } = step {
            need!(
                panel.is_none(),
                "{at}: more than one passive part on the path"
            );
            let terms = wiring::terms_along(source, root, p);
            let term = *terms.last().expect("a panel");
            let (in_face, lane_pos) = digits(&e(wiring::terminal_id(source, term, *from))?, 'f')?;
            let (out_face, pos) = digits(&e(wiring::terminal_id(source, term, *to))?, 'b')?;
            panel = Some(PanelRead {
                path: wiring::render_chain(source, root, p),
                in_face,
                lane: lane_pos,
                out_face,
                position: pos,
            });
        }
    }
    let panel = panel.ok_or_else(|| format!("{at}: no panel on the path"))?;
    let found_lane = NodeLane {
        hall: lane.hall,
        row: lane.row,
        rack: lane.rack,
        node: lane.node,
        face: lane.face,
        lane: lane.lane,
        plane: 4 * (2 * leaf_rack + group_index) + leaf,
        leaf_rack,
        group: group_index,
        leaf,
        leaf_face: face,
        position,
        cables: cables_of(source, &found),
    };
    Ok((found_lane, panel))
}

pub fn node_lane_at<S: WireSource>(
    source: &S,
    locator: &Locator<'_, '_>,
    cfg: &Cfg,
    lane: &NodeLane,
) -> Result<NodeLane, String> {
    Ok(node_walk_at(source, locator, cfg, lane)?.0)
}

/// The panel of a node lane by the closed form: slot `module` of tray `panel` of the lane's
/// group, entered at face `i` lane `y` and left by face `o` at position `i`.
fn expected_panel(cfg: &Cfg, lane: &NodeLane) -> PanelRead {
    let m = closed_form::node_map(cfg, lane.rack, lane.node, lane.face, lane.lane);
    PanelRead {
        path: format!(
            "{}/panels[{}]/tray/slots[{}]/part",
            cfg.group_path(lane.hall, lane.row, lane.face),
            m.panel,
            m.module
        ),
        in_face: m.in_face,
        lane: lane.lane,
        out_face: m.out_face,
        position: m.position,
    }
}

pub fn domain_key(plane: usize) -> String {
    format!("domain:DC%3Aplane{plane}")
}

/// One node lane's checks: the walk equals the closed form, the panel read equals it, and the NIC
/// terminal is a member of the domain of its plane (and, when `all_domains`, of no other).
fn check_node_lane<S: WireSource>(
    source: &S,
    locator: &Locator<'_, '_>,
    cfg: &Cfg,
    domains: &ClaimSet,
    all_domains: bool,
    lane: &NodeLane,
) -> Result<(), String> {
    let want = closed_form::expected_node_lane(
        cfg, lane.hall, lane.row, lane.rack, lane.node, lane.face, lane.lane,
    );
    let (got, panel) = node_walk_at(source, locator, cfg, &want)?;
    let at = format!(
        "node lane hall {} row {} rack {} node {} n{}_{}",
        want.hall, want.row, want.rack, want.node, want.face, want.lane
    );
    let expect = expected_panel(cfg, &want);
    need!(
        panel == expect,
        "S9 {at}: the panel is {panel:?}, the source {expect:?}"
    );
    need!(
        got == want,
        "S9 {at}: the model gives {got:?}, the source {want:?}"
    );
    let nic = format!(
        "{}/computers[{}]/unit/n{}_{}",
        cfg.node_rack_path(want.hall, want.row, want.rack),
        want.node,
        want.face,
        want.lane
    );
    for p in 0..PLANES {
        if p != got.plane && !all_domains {
            continue;
        }
        let index = domains
            .domains
            .iter()
            .position(|d| d.key == domain_key(p))
            .ok_or_else(|| format!("S8: no domain {}", domain_key(p)))?;
        let at_position = e(domains.position(index, &nic))?;
        if p == got.plane {
            need!(
                at_position.is_some(),
                "S9 {at}: {nic} is no member of {}",
                domain_key(p)
            );
        } else {
            need!(
                at_position.is_none(),
                "S9 {at}: {nic} is also a member of {} (its plane is {})",
                domain_key(p),
                got.plane
            );
        }
    }
    Ok(())
}

// ---- Uplinks ----

/// The uplink lane the term model gives from the leaf of `plane` in row `row` of hall `hall`,
/// up face `t`, lane `z`.
pub fn up_lane_at<S: WireSource>(
    cfg: &Cfg,
    source: &S,
    locator: &Locator<'_, '_>,
    hall: usize,
    row: usize,
    plane: usize,
    t: usize,
    z: usize,
) -> Result<UpLane, String> {
    let device = leaf_path(cfg, hall, row, plane);
    let chain = e(locator.locate(&device))?;
    let start = e(locator.terminal(&chain, &format!("u{t}_{z}")))?;
    let at = format!("{device}/u{t}_{z}");
    let found =
        e(wiring::lane_path(source, &start))?.ok_or_else(|| format!("{at}: no lane path"))?;
    let end = e(wiring::render_terminal(source, source.root(), &found.end))?;
    need!(
        end.contains("/spine/s"),
        "{at}: the lane ends at {end}, not on a spine"
    );
    let (spine_face, position) = digits(end.rsplit('/').next().unwrap(), 's')?;
    Ok(UpLane {
        hall,
        row,
        plane,
        face: t,
        lane: z,
        spine_hall: closed_form::num(&end, "spine_halls["),
        spine: closed_form::num(&end, "racks[") * cfg.spr() + closed_form::num(&end, "spines["),
        spine_face,
        position,
        cables: cables_of(source, &found),
    })
}

fn leaf_path(cfg: &Cfg, hall: usize, row: usize, plane: usize) -> String {
    format!(
        "{}/leaves[{}]/leaf",
        cfg.group_path(hall, row, plane / 4),
        plane % 4
    )
}

fn spine_path(cfg: &Cfg, spine_hall: usize, spine: usize) -> String {
    format!("{}/spine", cfg.spine_rack_path(spine_hall, spine))
}

/// The pairs (leaf device, spine device) of one plane with their lanes, by the closed form of
/// `up_map`.
pub fn expected_up_pairs_of_plane(cfg: &Cfg, plane: usize) -> Pairs {
    let mut pairs = Pairs::new();
    for hall in 0..cfg.halls {
        for row in 0..cfg.rows {
            let leaf = leaf_path(cfg, hall, row, plane);
            for t in 0..cfg.d() {
                for z in 0..4 {
                    let m = closed_form::up_map(cfg, hall, row, plane, t, z);
                    *pairs
                        .entry((leaf.clone(), spine_path(cfg, m.spine_hall, m.spine)))
                        .or_default() += 1;
                }
            }
        }
    }
    pairs
}

/// The pairs of the whole design, from the list of `expected_up_lanes` (reduced sizes).
pub fn expected_up_pairs(cfg: &Cfg) -> Pairs {
    pairs_of_lanes(cfg, &closed_form::expected_up_lanes(cfg))
}

/// The pairs of a list of uplink lanes (the flat model's `up_lanes`, or the expected ones).
pub fn pairs_of_lanes(cfg: &Cfg, lanes: &[UpLane]) -> Pairs {
    let mut pairs = Pairs::new();
    for l in lanes {
        *pairs
            .entry((
                leaf_path(cfg, l.hall, l.row, l.plane),
                spine_path(cfg, l.spine_hall, l.spine),
            ))
            .or_default() += 1;
    }
    pairs
}

fn plane_of(key: &str) -> Result<usize, String> {
    let at = key
        .rfind("plane")
        .ok_or_else(|| format!("component {key} names no plane"))?;
    key[at + 5..]
        .parse()
        .map_err(|_| format!("component {key} names no plane"))
}

/// The pairs (leaf device, spine device) of one component of the skeleton, with their lanes:
/// the strands of the edge classes between the two hubs, divided by the strands of a lane.
fn component_pairs(cx: &BuildCx<'_>, component: &Component, strands: u64) -> Result<Pairs, String> {
    let mut pairs = Pairs::new();
    for edge in &component.edges {
        let a = e(site_path(cx, u64::from(component.hubs[edge.lo as usize])))?;
        let b = e(site_path(cx, u64::from(component.hubs[edge.hi as usize])))?;
        let (leaf_first, count) = uplink_edge(&component.key, &a, &b, edge.lanes, strands)?;
        let key = if leaf_first { (a, b) } else { (b, a) };
        *pairs.entry(key).or_default() += count;
    }
    Ok(pairs)
}

fn uplink_edge(
    key: &str,
    a: &str,
    b: &str,
    lanes: u64,
    strands: u64,
) -> Result<(bool, u64), String> {
    let (leaf, spine, leaf_first) = if a.ends_with("/leaf") && b.ends_with("/spine") {
        (a, b, true)
    } else if b.ends_with("/leaf") && a.ends_with("/spine") {
        (b, a, false)
    } else {
        return Err(format!(
            "S10 {key}: an edge class joins {a} and {b}, not a leaf and a spine"
        ));
    };
    need!(
        lanes % strands == 0,
        "S10 {key}: {lanes} strands between {leaf} and {spine} are no whole number of lanes of {strands} strands"
    );
    Ok((leaf_first, lanes / strands))
}

/// The strands of a lane link of the design's uplink class (the lane positions of its cables).
fn uplink_strands(cx: &BuildCx<'_>) -> Result<u64, String> {
    let mut found = None;
    for link in e(closed_flat(cx))?.keys() {
        let names = (cx.ids().name(link.a.0), cx.ids().name(link.b.0));
        if [names.0, names.1]
            .iter()
            .any(|n| module_of(n) == "hs_spine")
        {
            let s = u64::from(e(strands_of(cx, link))?);
            match found {
                None => found = Some(s),
                Some(f) => need!(f == s, "S10: uplink classes of {f} and {s} strands"),
            }
        }
    }
    found.ok_or_else(|| "S10: no uplink class".to_string())
}

fn skeleton_of(
    cx: &BuildCx<'_>,
) -> Result<std::sync::Arc<fabric_engine::build::skeleton::SkeletonOf>, String> {
    let skeleton = e(cx.get::<Skeleton>(Whole))?;
    if let Some(why) = &skeleton.unsupported {
        return Err(format!(
            "S10: the skeleton does not model the design: {why}"
        ));
    }
    Ok(skeleton)
}

/// The pairs of the whole design from the skeleton's edge classes (leaf hub, spine hub, lanes).
pub fn up_pairs(cx: &BuildCx<'_>, _cfg: &Cfg) -> Pairs {
    let skeleton = skeleton_of(cx).unwrap();
    let strands = uplink_strands(cx).unwrap();
    let mut all = Pairs::new();
    for c in &skeleton.components {
        for (k, v) in component_pairs(cx, c, strands).unwrap() {
            *all.entry(k).or_default() += v;
        }
    }
    all
}

// Compare canonical path bytes through one per-plane dictionary. A site ID is local to
// the observed model; the closed form must still independently name its endpoints.
#[derive(Default)]
struct PairNames {
    ids: std::collections::HashMap<std::sync::Arc<str>, u32>,
    paths: Vec<std::sync::Arc<str>>,
}

impl PairNames {
    fn intern(&mut self, path: String) -> u32 {
        if let Some(&id) = self.ids.get(path.as_str()) {
            return id;
        }
        let id = u32::try_from(self.paths.len()).expect("a plane's named hubs fit in u32");
        let path: std::sync::Arc<str> = path.into();
        self.ids.insert(path.clone(), id);
        self.paths.push(path);
        id
    }

    fn path(&self, id: u32) -> &str {
        &self.paths[id as usize]
    }

    fn pair(&self, (leaf, spine): (u32, u32)) -> (&str, &str) {
        (self.path(leaf), self.path(spine))
    }
}

type PairCounts = Vec<((u32, u32), u64)>;

fn fold_pair_counts(pairs: &mut PairCounts) {
    pairs.sort_unstable_by_key(|entry| entry.0);
    pairs.dedup_by(|later, first| {
        if later.0 != first.0 {
            return false;
        }
        first.1 += later.1;
        true
    });
}

fn compact_component_pairs(
    cx: &BuildCx<'_>,
    cfg: &Cfg,
    component: ComponentEdges<'_>,
    plane: usize,
    strands: u64,
) -> Result<u64, String> {
    let mut names = PairNames::default();
    let mut hubs = vec![None; component.hubs.len()];
    let rows = component.rows();
    let mut got = Vec::with_capacity(rows.len());
    for (edge, _) in rows {
        let mut hub_id = |index: u32| -> Result<u32, String> {
            let id = &mut hubs[index as usize];
            if let Some(id) = *id {
                return Ok(id);
            }
            let path = e(site_path(cx, u64::from(component.hubs[index as usize])))?;
            Ok(*id.insert(names.intern(path)))
        };
        let a = hub_id(edge.lo)?;
        let b = hub_id(edge.hi)?;
        let (leaf_first, count) = uplink_edge(
            component.key,
            names.path(a),
            names.path(b),
            edge.lanes,
            strands,
        )?;
        got.push((if leaf_first { (a, b) } else { (b, a) }, count));
    }

    let mut want = Vec::with_capacity(cfg.halls * cfg.rows * cfg.d() * 4);
    let mut spines = std::collections::HashMap::new();
    for hall in 0..cfg.halls {
        for row in 0..cfg.rows {
            let leaf = names.intern(leaf_path(cfg, hall, row, plane));
            for t in 0..cfg.d() {
                for z in 0..4 {
                    let m = closed_form::up_map(cfg, hall, row, plane, t, z);
                    let spine = *spines
                        .entry((m.spine_hall, m.spine))
                        .or_insert_with(|| names.intern(spine_path(cfg, m.spine_hall, m.spine)));
                    want.push(((leaf, spine), 1));
                }
            }
        }
    }
    fold_pair_counts(&mut got);
    fold_pair_counts(&mut want);
    if got == want {
        return Ok(got.len() as u64);
    }

    // The IDs are in discovery order. Match the legacy diagnostic by taking the first
    // differing actual pair in path order, or the first missing pair when all actuals agree.
    let count = |pairs: &PairCounts, key| {
        pairs
            .binary_search_by_key(&key, |entry| entry.0)
            .ok()
            .map(|index| pairs[index].1)
    };
    let first = got
        .iter()
        .filter_map(|&(key, lanes)| {
            let expected = count(&want, key);
            (expected != Some(lanes)).then(|| (names.pair(key), lanes, expected))
        })
        .min_by_key(|entry| entry.0)
        .map(|(key, lanes, expected)| {
            format!("{key:?}: the model has {lanes} lanes, the source {expected:?}")
        })
        .or_else(|| {
            want.iter()
                .filter(|&&(key, _)| count(&got, key).is_none())
                .min_by_key(|entry| names.pair(entry.0))
                .map(|&(key, lanes)| {
                    format!(
                        "{:?}: the source has {lanes} lanes, the model none",
                        names.pair(key)
                    )
                })
        })
        .unwrap_or_default();
    Err(format!(
        "S10 plane {plane}: {} pairs in the model and {} in the source; first difference {first}",
        got.len(),
        want.len()
    ))
}

/// S10: compare each plane's full pair relation with the independent closed form.
fn check_up_pairs(cx: &BuildCx<'_>, cfg: &Cfg) -> Result<u64, String> {
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::OnceLock;

    // Each of the four workers reads and compares one plane before its temporary rows are freed.
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(4)
        .build()
        .map_err(|x| x.to_string())?;
    let total = AtomicU64::new(0);
    let strands = OnceLock::new();
    let unsupported = e(pool.install(|| {
        Skeleton::visit_component_edges(
            cx,
            |count| {
                let width = uplink_strands(cx).map_err(anyhow::Error::msg)?;
                strands
                    .set(width)
                    .expect("the component count is checked once");
                same("S10 components", count, PLANES).map_err(anyhow::Error::msg)
            },
            |component| {
                let plane = plane_of(component.key).map_err(anyhow::Error::msg)?;
                let width = *strands.get().expect("the component count was checked");
                let count = compact_component_pairs(cx, cfg, component, plane, width)
                    .map_err(anyhow::Error::msg)?;
                total.fetch_add(count, Ordering::Relaxed);
                Ok(())
            },
        )
    }))?;
    if let Some(why) = unsupported {
        return Err(format!(
            "S10: the skeleton does not model the design: {why}"
        ));
    }
    Ok(total.into_inner())
}

// ---- S4: rows by table ----

/// The sum over terms of the rows of a table times the placements of the term, by the part of a
/// row that tells its kind (the tier of a switch, the rack type, the positions of a panel, the
/// role of an equipment row, the stock length of a cable).
fn weighted_rows(model: &Model) -> Result<BTreeMap<(Table, String), u128>, String> {
    let mut length_of: BTreeMap<&str, u64> = BTreeMap::new();
    for (row, value) in &model.rows {
        if row.table == Table::CableTypes {
            let nm = value["length_nm"]
                .as_u64()
                .ok_or_else(|| format!("S4: cable type {} states no length", row.term.0))?;
            length_of.insert(model.terms[&row.term].label.as_str(), nm / 1_000_000);
        }
    }
    let mut out: BTreeMap<(Table, String), u128> = BTreeMap::new();
    for (row, value) in &model.rows {
        let kind = match row.table {
            Table::Computes | Table::Transceivers | Table::TopoLogicalLinks => String::new(),
            Table::Switches => value["tier"].as_str().unwrap_or("?").to_string(),
            Table::Racks => value["rack_type"].as_str().unwrap_or("?").to_string(),
            Table::Panels => value["front_ports"]
                .as_array()
                .map_or(0, Vec::len)
                .to_string(),
            Table::RackEquipment => value["role"].as_str().unwrap_or("?").to_string(),
            Table::Cables => {
                let ty = value["cable_type"].as_str().unwrap_or("?");
                length_of
                    .get(ty)
                    .ok_or_else(|| format!("S4: a cable of the unknown type {ty}"))?
                    .to_string()
            }
            _ => continue,
        };
        *out.entry((row.table, kind)).or_default() += model.placement_counts[&row.term];
    }
    Ok(out)
}

/// The same counts from the dimensions.
fn expected_rows(cfg: &Cfg) -> BTreeMap<(Table, String), u128> {
    let n = |x: usize| x as u128;
    let (halls, rows, racks, d) = (cfg.halls, cfg.rows, cfg.racks, cfg.d());
    let node_racks = n(halls * rows * racks);
    // 4 leaf racks of 2 groups to a row; a group has `RACKS / 2` panel trays of 9 modules; a row
    // pair has `PLANES * D` row-end parts and each of its `ER` racks holds `PL * D` of them.
    let panel_trays = n(halls * rows * 8 * (racks / 2));
    let modules = panel_trays * 9;
    let eor_racks = n(halls * cfg.hp() * cfg.er());
    let eor_parts = n(halls * cfg.hp() * PLANES * d);
    let spine_racks: usize = (0..cfg.spine_halls)
        .map(|h| cfg.spine_racks_in_hall(h))
        .sum();
    let mut want: BTreeMap<(Table, String), u128> = BTreeMap::new();
    let mut put = |table: Table, kind: &str, count: u128| {
        *want.entry((table, kind.to_string())).or_default() += count;
    };
    put(Table::Computes, "", n(cfg.nodes()));
    put(Table::Switches, "leaf", n(cfg.leaves()));
    put(Table::Switches, "spine", n(cfg.spines()));
    // One NVLink switch to each of the 9 switch trays of a node rack.
    put(Table::Switches, "nvlink", node_racks * 9);
    put(Table::Racks, "hyperscale.compute_rack.v1", node_racks);
    put(Table::Racks, "hyperscale.leaf_rack.v1", n(halls * rows * 4));
    put(Table::Racks, "hyperscale.eor_rack.v1", eor_racks);
    put(Table::Racks, "hyperscale.spine_rack.v1", n(spine_racks));
    put(Table::Panels, &4.to_string(), modules);
    put(Table::Panels, &2.to_string(), eor_parts);
    put(
        Table::Panels,
        &cfg.frame_size().to_string(),
        n(cfg.spines()),
    );
    put(
        Table::RackEquipment,
        "module_tray",
        panel_trays + eor_racks * n(cfg.trays_per_eor_rack()),
    );
    // Two transceivers (down and up) to each of the `D` faces of a leaf.
    put(Table::Transceivers, "", n(cfg.leaves() * 2 * d));
    // 1,296 NVLink incidences to a node rack.
    put(Table::TopoLogicalLinks, "", node_racks * 1296);
    // Cables: a trunk of 18 to each of the 8 faces of a node; the 4 legs of every panel module;
    // two patches and two trunks to a row-end part; a patch to each face in use of a spine.
    put(
        Table::Cables,
        &closed_form::PANEL_PATCH_MM.to_string(),
        modules * 4,
    );
    put(
        Table::Cables,
        &closed_form::NODE_TRUNK_MM.to_string(),
        n(cfg.nodes() * 8) + eor_parts * 2 + n(cfg.spines() * cfg.faces()),
    );
    put(
        Table::Cables,
        &closed_form::TRUNK_MM.to_string(),
        eor_parts * 2,
    );
    want
}

fn check_rows(model: &Model, cfg: &Cfg) -> Result<(), String> {
    let got: BTreeMap<_, _> = weighted_rows(model)?
        .into_iter()
        .filter(|((table, _), _)| *table != Table::TopoLogicalLinks)
        .collect();
    let mut want = expected_rows(cfg);
    want.retain(|(table, _), v| *v > 0 && *table != Table::TopoLogicalLinks);
    // Every kind of either side, so a kind the source does not state is as much a difference as a
    // count that is wrong.
    let kinds: BTreeSet<&(Table, String)> = got.keys().chain(want.keys()).collect();
    for key in kinds {
        same(
            &format!("S4 {} {:?}", key.0.name(), key.1),
            got.get(key).copied().unwrap_or(0),
            want.get(key).copied().unwrap_or(0),
        )?;
    }
    Ok(())
}

// ---- S7: link classes ----

/// The part of a link class that the source states: the module of each end and the steps between
/// them (a cable with its stock length in mm, a passive part with its module), the same read from
/// either end.
fn shape_of(
    cx: &BuildCx<'_>,
    link: &fabric_engine::build::paths::FlatLink,
) -> Result<String, String> {
    let ids = cx.ids();
    let mut parts = vec![module_of(ids.name(link.a.0)).to_string()];
    for step in &link.steps {
        if step.cable {
            let row = e(cx.get::<CableTypes>(step.ty))?;
            let nm = row
                .as_ref()
                .as_ref()
                .and_then(|r| r.length_nm)
                .ok_or_else(|| "S7: a cable of no stated length".to_string())?
                .nm();
            parts.push(format!("cable:{}", nm / 1_000_000));
        } else {
            parts.push(format!("panel:{}", module_of(ids.name(step.ty))));
        }
    }
    parts.push(module_of(ids.name(link.b.0)).to_string());
    Ok(canonical_shape(parts))
}

fn canonical_shape(parts: Vec<String>) -> String {
    let mut back = parts.clone();
    back.reverse();
    parts.min(back).join(" > ")
}

/// S7: the flat classes of the design fall into exactly two shapes, the node link and the
/// uplink, with their lane counts and the stock lengths of the source.
fn check_classes(cx: &BuildCx<'_>, cfg: &Cfg, report: &mut SourceReport) -> Result<(), String> {
    let flat = e(closed_flat(cx))?;
    report.flat_classes = flat.len();
    let mut shapes: BTreeMap<String, u128> = BTreeMap::new();
    for (link, count) in &flat {
        *shapes.entry(shape_of(cx, link)?).or_default() += *count;
    }
    report.link_shapes = shapes.len();
    let s = |x: &str| x.to_string();
    let node = canonical_shape(vec![
        s("hs_computer"),
        format!("cable:{}", closed_form::NODE_TRUNK_MM),
        s("panel:hs_shuffle"),
        format!("cable:{}", closed_form::PANEL_PATCH_MM),
        s("hs_leaf"),
    ]);
    let up = canonical_shape(vec![
        s("hs_leaf"),
        format!("cable:{}", closed_form::EOR_PATCH_MM),
        s("panel:hs_shuffle2"),
        format!("cable:{}", closed_form::TRUNK_MM),
        s("panel:hs_frame"),
        format!("cable:{}", closed_form::FRAME_PATCH_MM),
        s("hs_spine"),
    ]);
    let want: BTreeMap<String, u128> = [
        (node, cfg.node_lanes() as u128),
        (up, cfg.uplink_lanes() as u128),
    ]
    .into_iter()
    .collect();
    need!(
        shapes == want,
        "S7: the design has the link shapes {shapes:#?} and the source {want:#?}"
    );
    // Decisions 30 and 38 (the equal lengths, formerly asserted lane by lane on one built hall):
    // every lane link of the design has one of the two shapes above, with all its lanes, so every
    // uplink lane link of every plane has the total cable length of patch + trunk + spine patch,
    // 205 m, and every node lane link 1.5 m + 15 m = 16.5 m.
    same(
        "S7 the total cable length of an uplink lane link, nm",
        (closed_form::EOR_PATCH_MM + closed_form::TRUNK_MM + closed_form::FRAME_PATCH_MM)
            * 1_000_000,
        205_000_000_000,
    )?;
    same(
        "S7 the total cable length of a node lane link, nm",
        (closed_form::NODE_TRUNK_MM + closed_form::PANEL_PATCH_MM) * 1_000_000,
        16_500_000_000,
    )?;
    Ok(())
}

// ---- The oracle ----

/// Whether S9 walks every lane: a design whose node lanes fit in `EVERY_LANE_LIMIT` is walked
/// whole; larger ones by one placement of the row term (see `Walk::OneRow`).
pub const EVERY_LANE_LIMIT: usize = 2_000_000;

/// The seconds `wiring::lane_path` alone takes for the first `lanes` node lanes of the design (in
/// the order of the closed form), over the rows of `model`: the measurement that decides the form of
/// S9. Every lane is read to its end.
pub fn lane_path_seconds(cx: &BuildCx<'_>, model: &Model, cfg: &Cfg, lanes: u64) -> f64 {
    let source = ModelSource::new(model, cx);
    let locator = Locator::new(cx);
    let mut spent = std::time::Duration::ZERO;
    let mut walked = 0;
    for hall in 0..cfg.halls {
        for row in 0..cfg.rows {
            for rack in 0..cfg.racks {
                for node in 0..closed_form::NODES {
                    let device = format!(
                        "{}/computers[{node}]/unit",
                        cfg.node_rack_path(hall, row, rack)
                    );
                    let chain = locator.locate(&device).unwrap();
                    for face in 0..8 {
                        for lane in 0..4 {
                            let start = locator
                                .terminal(&chain, &format!("n{face}_{lane}"))
                                .unwrap();
                            let began = Instant::now();
                            let found = wiring::lane_path(&source, &start).unwrap().unwrap();
                            spent += began.elapsed();
                            assert!(!found.steps.is_empty());
                            walked += 1;
                            if walked == lanes {
                                return spent.as_secs_f64();
                            }
                        }
                    }
                }
            }
        }
    }
    spent.as_secs_f64()
}

/// The seconds the whole per-lane check of S9 (the walk, the panel, the plane's domain, the
/// closed form to compare with) takes for the first `lanes` node lanes of the design, on one thread.
pub fn walk_seconds(cx: &BuildCx<'_>, model: &Model, cfg: &Cfg, lanes: u64) -> f64 {
    let source = ModelSource::new(model, cx);
    let locator = Locator::new(cx);
    let domains = cx
        .get::<Domains>(Whole)
        .and_then(|set| set.claims_taking(cx, &|class| set.classes[class].count))
        .unwrap();
    let began = Instant::now();
    let mut walked = 0;
    for hall in 0..cfg.halls {
        for row in 0..cfg.rows {
            for rack in 0..cfg.racks {
                for node in 0..closed_form::NODES {
                    for face in 0..8 {
                        for lane in 0..4 {
                            let at = closed_form::expected_node_lane(
                                cfg, hall, row, rack, node, face, lane,
                            );
                            check_node_lane(&source, &locator, cfg, &domains, false, &at).unwrap();
                            walked += 1;
                            if walked == lanes {
                                return began.elapsed().as_secs_f64();
                            }
                        }
                    }
                }
            }
        }
    }
    began.elapsed().as_secs_f64()
}

pub fn walk_for(cfg: &Cfg) -> Walk {
    if cfg.node_lanes() <= EVERY_LANE_LIMIT {
        Walk::Every
    } else {
        Walk::OneRow
    }
}

/// S2 to S11 of the design (`/tmp/rt814-briefs/7-design.md` section 5) of the design in `cx` and
/// `model`, over the dimensions `cfg`. The first difference is the error, naming the element and
/// both values.
pub fn check_source(
    cx: &BuildCx<'_>,
    model: &Model,
    cfg: &Cfg,
    walk: Walk,
) -> Result<SourceReport, String> {
    check_steps(cx, model, cfg, walk, &[])
}

/// `check_source` restricted to the named steps (`"S2"` ... `"S11"`); none named runs them all.
/// The negative controls use it to show that each step fails on its own.
pub fn check_steps(
    cx: &BuildCx<'_>,
    model: &Model,
    cfg: &Cfg,
    walk: Walk,
    only: &[&str],
) -> Result<SourceReport, String> {
    let on = |step: &str| only.is_empty() || only.contains(&step);
    let mut report = SourceReport {
        walk: Some(walk),
        ..Default::default()
    };
    let mut clock = Instant::now();
    let mut lap = |report: &mut SourceReport, name: &'static str| {
        report.seconds.push((name, clock.elapsed().as_secs_f64()));
        report.peaks.push((name, peak_mib()));
        clock = Instant::now();
    };
    // S2: the instances of the block tree.
    if on("S2") {
        same(
            "S2 flat instances",
            cx.design().tree.flat_instances(),
            closed_form::flat_instances(cfg),
        )?;
    }
    lap(&mut report, "S2");
    // S3: terms and placements.
    if on("S3") {
        let mut found: BTreeMap<&str, usize> = BTreeMap::new();
        for term in model.terms.values() {
            *found.entry(module_of(&term.label)).or_default() += 1;
        }
        let want: BTreeMap<&str, usize> = cfg.terms_by_module().into_iter().collect();
        same("S3 terms by module", found, want)?;
        let stats = model.stats();
        same("S3 placements", stats.placements as u128, cfg.placements())?;
    }
    lap(&mut report, "S3");
    // S4: rows by table.
    if on("S4") {
        check_rows(model, cfg)?;
    }
    lap(&mut report, "S4");
    // S5: frames and rack units.
    if on("S5") {
        let frames = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_frame_rows_equal_formulas(cfg, model)
        }));
        if let Err(panic) = frames {
            let why = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            return Err(format!("S5 frames: {why}"));
        }
        if let Some(evaluated) = cx.scoped() {
            let units = evaluated
                .scoped
                .iter()
                .filter(|c| {
                    c.obligation.property == fabric_verilog::constraints::ConstraintProperty::RackU
                })
                .count();
            same("S5 rack unit clauses", units, cfg.rack_unit_clauses())?;
        }
    }
    lap(&mut report, "S5");
    // S6: NVLink.
    if on("S6") {
        let racks = (cfg.halls * cfg.rows * cfg.racks) as u128;
        let (chips, required) = nvlink_state(cx);
        same("S6 NVLink chips", chips, 90 * racks)?;
        same(
            "S6 NVLink required ports",
            required,
            (72 * 18 + 18 * 72) * racks,
        )?;
        let incidences = weighted_rows(model)?
            .get(&(Table::TopoLogicalLinks, String::new()))
            .copied()
            .unwrap_or(0);
        same("S6 NVLink incidences", incidences, 1296 * racks)?;
        let open = e(fabric_engine::build::checks::open_ports(cx))?;
        need!(
            open.is_empty(),
            "S6: {} NVLink ports are not covered, the first {:?}",
            open.len(),
            open.first()
        );
    }
    lap(&mut report, "S6");
    // S7: link classes.
    if on("S7") {
        check_classes(cx, cfg, &mut report)?;
    }
    lap(&mut report, "S7");
    // S8: domains.
    let domains = e(cx
        .get::<Domains>(Whole)
        .and_then(|set| set.claims_taking(cx, &|class| set.classes[class].count)))?;
    if on("S8") {
        same("S8 domains", domains.domains.len(), PLANES)?;
        for p in 0..PLANES {
            let index = domains
                .domains
                .iter()
                .position(|d| d.key == domain_key(p))
                .ok_or_else(|| format!("S8: no domain {}", domain_key(p)))?;
            same(
                &format!("S8 members of {}", domain_key(p)),
                domains.len(index),
                (cfg.node_lanes() / PLANES) as u128,
            )?;
        }
    }
    lap(&mut report, "S8");
    // S9: node lanes.
    let source = ModelSource::new(model, cx);
    let locator = Locator::new(cx);
    let (halls, rows) = match walk {
        _ if !on("S9") => (0, 0),
        Walk::Every => (cfg.halls, cfg.rows),
        Walk::OneRow => {
            // The row term is placed once for every row of every hall, and is the only term that
            // holds node lanes.
            let row_terms: Vec<_> = model
                .terms
                .iter()
                .filter(|(_, t)| module_of(&t.label) == "hs_row")
                .collect();
            same("S9 terms of the row module", row_terms.len(), 1)?;
            same(
                "S9 placements of the row term",
                model.placement_counts[row_terms[0].0],
                (cfg.halls * cfg.rows) as u128,
            )?;
            (1, 1)
        }
    };
    let mut walked = 0u128;
    for hall in 0..halls {
        for row in 0..rows {
            for rack in 0..cfg.racks {
                for node in 0..closed_form::NODES {
                    for face in 0..8 {
                        for lane in 0..4 {
                            let at = closed_form::expected_node_lane(
                                cfg, hall, row, rack, node, face, lane,
                            );
                            check_node_lane(
                                &source,
                                &locator,
                                cfg,
                                &domains,
                                walk == Walk::OneRow || cfg.node_lanes() <= 100_000,
                                &at,
                            )?;
                            walked += 1;
                        }
                    }
                }
            }
        }
    }
    report.node_lanes_walked = walked;
    lap(&mut report, "S9");
    // S10: uplink pairs.
    if on("S10") {
        report.up_pairs = check_up_pairs(cx, cfg)?;
        same(
            "S10 pairs",
            report.up_pairs as u128,
            (cfg.halls * cfg.rows * PLANES) as u128 * pairs_per_leaf(cfg),
        )?;
    }
    lap(&mut report, "S10");
    // S11: uplink lanes by path, from the first, the middle and the last hall.
    let mut halls: Vec<usize> = vec![0, cfg.halls / 2, cfg.halls - 1];
    halls.sort_unstable();
    halls.dedup();
    if !on("S11") {
        halls.clear();
    }
    for hall in halls {
        for row in [0, cfg.rows - 1] {
            for plane in 0..PLANES {
                for t in [0, cfg.d() / 2, cfg.d() - 1] {
                    for z in 0..4 {
                        let got = up_lane_at(cfg, &source, &locator, hall, row, plane, t, z)?;
                        let want = closed_form::expected_up_lane(cfg, hall, row, plane, t, z);
                        need!(
                            got == want,
                            "S11 hall {hall} row {row} plane {plane} u{t}_{z}: the model gives {got:?}, the source {want:?}"
                        );
                        report.up_lanes_sampled += 1;
                    }
                }
            }
        }
    }
    lap(&mut report, "S11");
    Ok(report)
}

/// Spines a leaf reaches: the pairs of one leaf, by formula from the lanes of its up faces (`4 D`)
/// and the lanes of a pair (2).
fn pairs_per_leaf(cfg: &Cfg) -> u128 {
    (cfg.d() * 4 / 2) as u128
}

/// `check_source` that panics with its error, the walk chosen by `walk_for`.
pub fn assert_source(cx: &BuildCx<'_>, model: &Model, cfg: &Cfg) -> SourceReport {
    check_source(cx, model, cfg, walk_for(cfg)).unwrap_or_else(|why| panic!("{why}"))
}

// ---- Staging and lowering ----

/// The fixture staged with the dimensions of `cfg`, each of its four source files passed through
/// `edit` (the file name and its text).
pub fn stage_2gw_edited(
    cfg: closed_form::Cfg,
    edit: impl Fn(&str, String) -> String,
) -> tempfile::TempDir {
    let dir = stage_2gw_cfg(cfg);
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        let path = dir.path().join(name);
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, edit(name, text)).unwrap();
    }
    dir
}

/// The elaborator of the term track tests.
pub fn elaborator() -> fabric_verilog::elaborate::Elaborator {
    let mut elaborator = fabric_verilog::elaborate::Elaborator::default();
    elaborator.limits.timeout = std::time::Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    elaborator
}

/// Lower the design staged in `dir` on the term track (no flat model) and hand the context and
/// the model to `body`.
pub fn lowered<R>(
    dir: &std::path::Path,
    body: impl FnOnce(&BuildCx<'_>, &Model, &fabric_engine::build::ConstraintReport) -> R,
) -> R {
    let project = fabric_verilog::project::Project::load(dir.join("design.v")).unwrap();
    let mut blocks = elaborator()
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    // Scoped contexts and net attachments both use cell slots. Apply the current producer's
    // ordering before evaluating either, so the oracle can compare the exact normalized model.
    blocks.order_term_cells().unwrap();
    let evaluated = fabric_engine::build::scoped::evaluate(&project, &blocks).unwrap();
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let cx = BuildCx::new(&blocks, &registry)
        .unwrap()
        .with_scoped(&evaluated);
    let (model, report, _) = fabric_engine::build::term_lower_with_report(&cx).unwrap();
    body(&cx, &model, &report)
}
