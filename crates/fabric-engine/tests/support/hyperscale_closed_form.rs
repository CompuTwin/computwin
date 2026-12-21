#![allow(dead_code)]
//! The closed form of the 2 GW striped-row fixture (RT-ARCH-814 step 4b.3i), stated once: the
//! dimensions of a build, the paths of its parts and the mapping of every lane. Shared by
//! `verilog_hyperscale_fabric.rs` (the reduced and full-dimension builds) and
//! `term_lower_differential.rs` (the sample composed at full size). Nothing here is read from a
//! build; every number is a formula of the dimensions.
//!
//! Dimensions: HALLS compute halls on FLOORS floors, SPINE_HALLS spine halls, ROWS rows per hall
//! (even), RACKS node racks per row (even, 2 to 14), SPINE_FACES (a spine's faces, an enumerated
//! frame size; the cell is SPINE_FACES / 2 row pairs).
//!
//! * node rack `r`, node `n`, face `f` = NIC `k` breakout `b` (`f = 2k + b`, also the trunk position),
//!   lane `y`: rear position `q = 18 (r mod 2) + n`, module `m = q div 4`, in face `i = q mod 4`,
//!   out face `o = (i + y) mod 4`; plane `P = 4 f + o`; leaf rack `f div 2`, group `f mod 2`, leaf
//!   `o`; leaf down face `9 (r div 2) + m`, lane position `i`;
//! * a leaf has `D = 9 RACKS / 2` down faces and `D` up faces; row `row` of pair `q = row div 2`
//!   is in face `i = row mod 2` of the two-face part (plane `P`, up face `t`), lane `z` leaves on
//!   out face `o2 = (i + z) mod 2` at position `2 i + z div 2`; trunk `T = 2 t + o2`, to spine hall
//!   `T mod SPINE_HALLS`, class `c = T div SPINE_HALLS`;
//! * a plane of `W = HALLS ROWS / 2` row pairs (pair `w = HALLS_INDEX ROWS/2 + q`) with `W <= 2 CELL`
//!   has one spine per class and face `w`; otherwise `C = W / CELL` cells (even) and class `c` has
//!   `C / 2` spines: round `rnd = c mod (C - 1)`, spine 0 joins cells `rnd` and `C - 1`, spine `k`
//!   (1 to `C/2 - 1`) cells `(rnd - k) mod (C - 1)` and `(rnd + k) mod (C - 1)`; the pair of cell `a`
//!   at offset `e = w mod CELL` is on face `CELL slot + e` of the spine whose slot holds `a`.
use std::collections::BTreeSet;

/// One build: the dimensions the design is staged with.
#[derive(Clone, Copy, Debug)]
pub struct Cfg {
    pub halls: usize,
    pub floors: usize,
    pub spine_halls: usize,
    pub rows: usize,
    pub racks: usize,
    pub floor_scope: usize,
    pub spine_faces: usize,
}

/// The defaults of the full design.
pub const FULL: Cfg = Cfg {
    halls: 192,
    floors: 12,
    spine_halls: 4,
    rows: 8,
    racks: 10,
    floor_scope: 0,
    spine_faces: 128,
};

pub const PLANES: usize = 32;
pub const NODES: usize = 18;
pub const MODULES: usize = 9;
/// The rack units of a rack.
pub const RACK_UNITS: usize = 48;
/// Positions in a row-end tray (the SKU `tray_1u8`) and the stock lengths of the cables, in mm.
pub const EOR_TRAY_POSITIONS: usize = 8;
pub const NODE_TRUNK_MM: u64 = 15_000;
pub const PANEL_PATCH_MM: u64 = 1_500;
pub const EOR_PATCH_MM: u64 = 15_000;
pub const TRUNK_MM: u64 = 175_000;
pub const FRAME_PATCH_MM: u64 = 15_000;
/// The enumerated frame sizes (positions) of the spine patch frame.
pub const FRAME_SIZES: [usize; 7] = [2, 4, 8, 16, 32, 64, 128];

impl Cfg {
    /// Down faces (and up faces) of a leaf.
    pub fn d(&self) -> usize {
        self.racks * MODULES / 2
    }
    /// Row pairs of a hall.
    pub fn hp(&self) -> usize {
        self.rows / 2
    }
    /// Row pairs of a plane.
    pub fn pairs(&self) -> usize {
        self.halls * self.hp()
    }
    /// Trunks per row pair and plane.
    pub fn tr(&self) -> usize {
        2 * self.d()
    }
    pub fn sq(&self) -> usize {
        self.tr() / self.spine_halls
    }
    pub fn sr(&self) -> usize {
        self.tr() % self.spine_halls
    }
    /// Classes of spine hall `h`.
    pub fn ch(&self, h: usize) -> usize {
        self.sq() + usize::from(h < self.sr())
    }
    pub fn cell(&self) -> usize {
        self.spine_faces / 2
    }
    /// A plane with more row pairs than one spine holds is covered by a round robin of cells.
    pub fn multi(&self) -> bool {
        self.pairs() > 2 * self.cell()
    }
    pub fn cells(&self) -> usize {
        self.pairs() / self.cell()
    }
    /// Spines per class and plane.
    pub fn m(&self) -> usize {
        if self.multi() {
            self.cells() / 2
        } else {
            1
        }
    }
    /// Faces in use on a spine.
    pub fn faces(&self) -> usize {
        if self.multi() {
            2 * self.cell()
        } else {
            self.pairs()
        }
    }
    /// Cages of a spine (two faces each).
    pub fn ports(&self) -> usize {
        self.faces().div_ceil(2)
    }
    /// The frame SKU: the smallest enumerated size that holds the faces in use.
    pub fn frame_size(&self) -> usize {
        *FRAME_SIZES.iter().find(|s| **s >= self.faces()).unwrap()
    }
    /// Rack units of a frame (24 positions a unit).
    pub fn frame_units(&self) -> usize {
        self.frame_size().div_ceil(24)
    }
    /// Spines in a spine rack.
    pub fn spr(&self) -> usize {
        RACK_UNITS / (2 + self.frame_units())
    }
    /// Spines of one plane in spine hall `h`, and in the whole spine hall.
    pub fn spines_per_plane(&self, h: usize) -> usize {
        self.ch(h) * self.m()
    }
    pub fn spines_in_hall(&self, h: usize) -> usize {
        PLANES * self.spines_per_plane(h)
    }
    pub fn spine_racks_in_hall(&self, h: usize) -> usize {
        self.spines_in_hall(h).div_ceil(self.spr())
    }
    /// Row-end racks per row pair, planes per rack, and trays per rack.
    pub fn pl(&self) -> usize {
        if self.d() <= 48 {
            8
        } else {
            4
        }
    }
    pub fn er(&self) -> usize {
        PLANES / self.pl()
    }
    pub fn trays_per_eor_rack(&self) -> usize {
        (self.pl() * self.d()).div_ceil(EOR_TRAY_POSITIONS)
    }
    pub fn halls_per_floor(&self) -> usize {
        self.halls / self.floors
    }
    pub fn multi_floor(&self) -> bool {
        self.floors > 1 || self.floor_scope == 1
    }
    /// Floor of spine hall `s`: the centre floors.
    pub fn spine_floor(&self, s: usize) -> usize {
        (self.floors - self.spine_halls) / 2 + s
    }
    pub fn nodes(&self) -> usize {
        self.halls * self.rows * self.racks * NODES
    }
    pub fn node_lanes(&self) -> usize {
        self.nodes() * 8 * 4
    }
    pub fn leaves(&self) -> usize {
        self.halls * self.rows * PLANES
    }
    pub fn uplink_lanes(&self) -> usize {
        self.leaves() * self.d() * 4
    }
    pub fn spines(&self) -> usize {
        (0..self.spine_halls).map(|h| self.spines_in_hall(h)).sum()
    }
    pub fn hall_path(&self, hall: usize) -> String {
        if self.multi_floor() {
            format!(
                "DC/multi_floor/floors[{}]/level/halls[{}]/hall",
                hall / self.halls_per_floor(),
                hall % self.halls_per_floor()
            )
        } else {
            format!("DC/single_floor/halls[{hall}]/hall")
        }
    }
    pub fn spine_hall_path(&self, h: usize) -> String {
        format!("DC/spine_halls[{h}]/hall")
    }
    /// Path of spine `s` of spine hall `h` (spine index in the hall, ordered
    /// `(plane * CH + class) * M + k`), the device and its rack.
    pub fn spine_rack_path(&self, h: usize, s: usize) -> String {
        format!(
            "{}/racks[{}]/rack/spines[{}]",
            self.spine_hall_path(h),
            s / self.spr(),
            s % self.spr()
        )
    }
    pub fn node_rack_path(&self, hall: usize, row: usize, rack: usize) -> String {
        format!(
            "{}/rows[{row}]/row/node_racks[{rack}]/rack",
            self.hall_path(hall)
        )
    }
    pub fn group_path(&self, hall: usize, row: usize, p: usize) -> String {
        format!(
            "{}/rows[{row}]/row/leaf_racks[{}]/rack/groups[{}]/group",
            self.hall_path(hall),
            p / 2,
            p % 2
        )
    }
    /// The row-end part of plane `plane`, up face `t` of row pair `pair`: its tray's path with the
    /// slot.
    pub fn eor_part_path(&self, hall: usize, pair: usize, plane: usize, t: usize) -> String {
        let idx = (plane % self.pl()) * self.d() + t;
        format!(
            "{}/pairs[{pair}]/racks[{}]/rack/trays[{}]/tray/slots[{}]",
            self.hall_path(hall),
            plane / self.pl(),
            idx / EOR_TRAY_POSITIONS,
            idx % EOR_TRAY_POSITIONS
        )
    }
}

/// What a node lane does, by the closed form: `(plane, leaf_rack, group, leaf, down face,
/// position)` of node `n` of rack `r`, face `f`, lane `y`.
pub fn node_map(cfg: &Cfg, r: usize, n: usize, f: usize, y: usize) -> NodeMap {
    let q = NODES * (r % 2) + n;
    let (j, m, i) = (r / 2, q / 4, q % 4);
    let o = (i + y) % 4;
    NodeMap {
        plane: 4 * f + o,
        leaf_rack: f / 2,
        group: f % 2,
        leaf: o,
        face: MODULES * j + m,
        position: i,
        module: m,
        panel: j,
        out_face: o,
        in_face: i,
        cfg_d: cfg.d(),
    }
}

#[derive(Clone, Copy, Debug)]
pub struct NodeMap {
    pub plane: usize,
    pub leaf_rack: usize,
    pub group: usize,
    pub leaf: usize,
    pub face: usize,
    pub position: usize,
    pub module: usize,
    pub panel: usize,
    pub out_face: usize,
    pub in_face: usize,
    pub cfg_d: usize,
}

/// What an uplink lane does, by the closed form.
#[derive(Clone, Copy, Debug)]
pub struct UpMap {
    pub trunk: usize,
    pub out_face: usize,
    pub position: usize,
    pub spine_hall: usize,
    pub class: usize,
    /// Pair of the whole datacenter.
    pub pair: usize,
    /// Spine index in its spine hall, and the face on it.
    pub spine: usize,
    pub face: usize,
}

/// The cell round robin: `(k, slot)` of the spine of class `c` that holds cell `a`.
pub fn round_robin(cells: usize, c: usize, a: usize) -> (usize, usize) {
    let mm = cells - 1;
    let rnd = c % mm;
    if a == cells - 1 {
        return (0, 1);
    }
    if a == rnd {
        return (0, 0);
    }
    let k0 = (rnd + mm - a) % mm; // slot 0 holds (rnd - k) mod mm
    if (1..cells / 2).contains(&k0) {
        return (k0, 0);
    }
    let k1 = (a + mm - rnd) % mm; // slot 1 holds (rnd + k) mod mm
    assert!((1..cells / 2).contains(&k1));
    (k1, 1)
}

/// Lane `z` of up face `t` of the leaf of plane `plane` in row `row` of hall `hall`.
pub fn up_map(cfg: &Cfg, hall: usize, row: usize, plane: usize, t: usize, z: usize) -> UpMap {
    let i = row % 2;
    let o2 = (i + z) % 2;
    let trunk = 2 * t + o2;
    let sh = trunk % cfg.spine_halls;
    let class = trunk / cfg.spine_halls;
    let pair = hall * cfg.hp() + row / 2;
    let (k, face) = if cfg.multi() {
        let a = pair / cfg.cell();
        let (k, slot) = round_robin(cfg.cells(), class, a);
        (k, cfg.cell() * slot + pair % cfg.cell())
    } else {
        (0, pair)
    };
    UpMap {
        trunk,
        out_face: o2,
        position: 2 * i + z / 2,
        spine_hall: sh,
        class,
        pair,
        spine: (plane * cfg.ch(sh) + class) * cfg.m() + k,
        face,
    }
}

/// One lane link from a node to its leaf, read from the lowered connections.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct NodeLane {
    pub hall: usize,
    pub row: usize,
    pub rack: usize,
    pub node: usize,
    pub face: usize,
    pub lane: usize,
    pub plane: usize,
    pub leaf_rack: usize,
    pub group: usize,
    pub leaf: usize,
    pub leaf_face: usize,
    pub position: usize,
    pub cables: BTreeSet<String>,
}

/// One lane link from a leaf up face to a spine.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct UpLane {
    pub hall: usize,
    pub row: usize,
    pub plane: usize,
    pub face: usize,
    pub lane: usize,
    pub spine_hall: usize,
    pub spine: usize,
    pub spine_face: usize,
    pub position: usize,
    pub cables: BTreeSet<String>,
}

/// The first number after `key` in `path`.
pub fn num(path: &str, key: &str) -> usize {
    let at = path.find(key).unwrap_or_else(|| panic!("{key} in {path}")) + key.len();
    path[at..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .unwrap()
}

/// The hall index of a path under `cfg`'s halls.
pub fn hall_of(cfg: &Cfg, path: &str) -> usize {
    if cfg.multi_floor() {
        num(path, "floors[") * cfg.halls_per_floor() + num(path, "/halls[")
    } else {
        num(path, "halls[")
    }
}

pub fn node_lane_of(cfg: &Cfg, c: &fabric_model::ConnectionDef) -> Option<NodeLane> {
    let (node, leaf) = if c.src_path.contains("/unit/n") && c.dst_path.contains("/leaf/d") {
        (&c.src_path, &c.dst_path)
    } else if c.dst_path.contains("/unit/n") && c.src_path.contains("/leaf/d") {
        (&c.dst_path, &c.src_path)
    } else {
        return None;
    };
    let terminal = node.rsplit('/').next().unwrap(); // n<f>_<y>, face f = 2k + b
    let (face, lane) = terminal[1..].split_once('_').unwrap();
    let leaf_terminal = leaf.rsplit('/').next().unwrap(); // d<face>_<position>
    let (lface, position) = leaf_terminal[1..].split_once('_').unwrap();
    let (leaf_rack, group, lf) = (
        num(leaf, "leaf_racks["),
        num(leaf, "groups["),
        num(leaf, "leaves["),
    );
    Some(NodeLane {
        hall: hall_of(cfg, node),
        row: num(node, "rows["),
        rack: num(node, "node_racks["),
        node: num(node, "computers["),
        face: face.parse().unwrap(),
        lane: lane.parse().unwrap(),
        plane: 4 * (2 * leaf_rack + group) + lf,
        leaf_rack,
        group,
        leaf: lf,
        leaf_face: lface.parse().unwrap(),
        position: position.parse().unwrap(),
        cables: c.segment_cable_ids.iter().cloned().collect(),
    })
}

pub fn node_lanes(cfg: &Cfg, fabric: &fabric_model::FabricDef) -> Vec<NodeLane> {
    let mut result: Vec<_> = fabric
        .connections
        .iter()
        .filter_map(|c| node_lane_of(cfg, c))
        .collect();
    result.sort();
    result
}

/// Lane `y` of face `f` of node `n` of rack `r`, row `row`, hall `hall`, by the closed form.
pub fn expected_node_lane(
    cfg: &Cfg,
    hall: usize,
    row: usize,
    r: usize,
    n: usize,
    f: usize,
    y: usize,
) -> NodeLane {
    let m = node_map(cfg, r, n, f, y);
    let rack = cfg.node_rack_path(hall, row, r);
    let group = cfg.group_path(hall, row, f);
    let cables = [
        format!("{rack}/trunks[{f}]/trunk/cables[{n}]/cable"),
        format!(
            "{group}/panels[{}]/tray/slots[{}]/legs[{}]/patch",
            m.panel, m.module, m.out_face
        ),
    ];
    NodeLane {
        hall,
        row,
        rack: r,
        node: n,
        face: f,
        lane: y,
        plane: m.plane,
        leaf_rack: m.leaf_rack,
        group: m.group,
        leaf: m.leaf,
        leaf_face: m.face,
        position: m.position,
        cables: cables.into_iter().collect(),
    }
}

pub fn expected_node_lanes(cfg: &Cfg) -> Vec<NodeLane> {
    let mut result = Vec::new();
    for hall in 0..cfg.halls {
        for row in 0..cfg.rows {
            for r in 0..cfg.racks {
                for n in 0..NODES {
                    for f in 0..8 {
                        for y in 0..4 {
                            result.push(expected_node_lane(cfg, hall, row, r, n, f, y));
                        }
                    }
                }
            }
        }
    }
    result.sort();
    result
}

pub fn up_lane_of(cfg: &Cfg, c: &fabric_model::ConnectionDef) -> Option<UpLane> {
    let (spine, leaf) = if c.src_path.contains("/spine/s") && c.dst_path.contains("/leaf/u") {
        (&c.src_path, &c.dst_path)
    } else if c.dst_path.contains("/spine/s") && c.src_path.contains("/leaf/u") {
        (&c.dst_path, &c.src_path)
    } else {
        return None;
    };
    let terminal = leaf.rsplit('/').next().unwrap(); // u<face>_<lane>
    let (face, lane) = terminal[1..].split_once('_').unwrap();
    let sp = spine.rsplit('/').next().unwrap(); // s<face>_<position>
    let (spine_face, position) = sp[1..].split_once('_').unwrap();
    let plane = 4 * (2 * num(leaf, "leaf_racks[") + num(leaf, "groups[")) + num(leaf, "leaves[");
    Some(UpLane {
        hall: hall_of(cfg, leaf),
        row: num(leaf, "rows["),
        plane,
        face: face.parse().unwrap(),
        lane: lane.parse().unwrap(),
        spine_hall: num(spine, "spine_halls["),
        spine: num(spine, "racks[") * cfg.spr() + num(spine, "spines["),
        spine_face: spine_face.parse().unwrap(),
        position: position.parse().unwrap(),
        cables: c.segment_cable_ids.iter().cloned().collect(),
    })
}

pub fn up_lanes(cfg: &Cfg, fabric: &fabric_model::FabricDef) -> Vec<UpLane> {
    let mut result: Vec<_> = fabric
        .connections
        .iter()
        .filter_map(|c| up_lane_of(cfg, c))
        .collect();
    result.sort();
    result
}

pub fn expected_up_lane(
    cfg: &Cfg,
    hall: usize,
    row: usize,
    plane: usize,
    t: usize,
    z: usize,
) -> UpLane {
    let m = up_map(cfg, hall, row, plane, t, z);
    let part = cfg.eor_part_path(hall, row / 2, plane, t);
    let spine = cfg.spine_rack_path(m.spine_hall, m.spine);
    let cables = [
        format!("{part}/patches[{}]/patch", row % 2),
        format!("{part}/trunks[{}]/trunk", m.out_face),
        format!("{spine}/faces[{}]/patch", m.face),
    ];
    UpLane {
        hall,
        row,
        plane,
        face: t,
        lane: z,
        spine_hall: m.spine_hall,
        spine: m.spine,
        spine_face: m.face,
        position: m.position,
        cables: cables.into_iter().collect(),
    }
}

pub fn expected_up_lanes(cfg: &Cfg) -> Vec<UpLane> {
    let mut result = Vec::new();
    for hall in 0..cfg.halls {
        for row in 0..cfg.rows {
            for plane in 0..PLANES {
                for t in 0..cfg.d() {
                    for z in 0..4 {
                        result.push(expected_up_lane(cfg, hall, row, plane, t, z));
                    }
                }
            }
        }
    }
    result.sort();
    result
}

/// The two lines of the fixture's hall-frame blocks that choose a hall's slot, offset and turn.
pub const GRID_LINES: [&str; 2] = [
    "        if {$h<5} {set i $h; set j 0} elseif {$h<8} {set i 4; set j [expr {$h-4}]} elseif {$h<13} {set i [expr {12-$h}]; set j 4} else {set i 0; set j [expr {16-$h}]}\n",
    "        if {$i<=2} {set turn 0; set x [expr {15000*($i-2)-4800}]; set z [expr {26000*($j-2)-9600}]} else {set turn 180; set x [expr {15000*($i-2)+4800}]; set z [expr {26000*($j-2)+9600}]}\n",
];

/// The fixture's script with the round ring's frame arithmetic (decision 24) in place of the grid
/// table, in the floor block (`$n` halls) and the datacenter block (`$halls` halls): the hall term
/// is not touched, only where its parent places it. The ring's radius is taken from the 26,000 mm
/// frontage a hall has in the grid (at least 24,000 mm), the hall being 9,600 mm deep and 19,200 mm
/// long, hall `k` of `n` turned `360 k / n` degrees.
pub fn ring_script(script: &str) -> String {
    let (floor, datacenter) = script.split_once("current_block hs_datacenter").unwrap();
    let ring = |count: &str| {
        format!(
            "        set radius 24000\n        if {{${count} >= 3}} {{set radius [expr {{max(24000, round(26000/(2*tan(3.14159265358979323846/${count}))))}}]}}\n        set turn [expr {{360.0*$h/${count}}}]\n        set rad [expr {{$turn*3.14159265358979323846/180}}]\n        set x [expr {{round(-($radius+9600)*cos($rad)-9600*sin($rad))}}]\n        set z [expr {{round(($radius+9600)*sin($rad)-9600*cos($rad))}}]\n        set turn [format {{%.6f}} $turn]\n"
        )
    };
    let swap = |part: &str, count: &str| {
        assert_eq!(part.matches(GRID_LINES[0]).count(), 1);
        let part = part.replace(GRID_LINES[0], &ring(count));
        assert_eq!(part.matches(GRID_LINES[1]).count(), 1);
        part.replace(GRID_LINES[1], "")
    };
    format!(
        "{}current_block hs_datacenter{}",
        swap(floor, "n"),
        swap(datacenter, "halls")
    )
}

/// Flat instances of the design (every instance of the elaboration except the top module), a
/// closed formula of the dimensions, `R` = RACKS, `D = 9 R / 2` (added by the project tests):
///   a computer holds itself and 4 GPUs (5); a switch tray itself and 2 ASICs (3); a trunk itself
///   and 18 cables (19); a node rack itself, 18 computers, 9 trays, 72 * 9 * 2 NVLink incidences
///   and 8 trunks (1 + 90 + 27 + 1296 + 152); a panel tray itself and 9 modules of 4 patch cables
///   each (1 + 9 * 5); a group itself, `R / 2` panels and 4 leaves; a leaf rack itself and 2
///   groups; a row itself, `R` node racks and 4 leaf racks; a row-end tray of `POP` parts itself
///   and `5 POP` (a part, 2 patches, 2 trunks); a row-end rack of `PARTS = PL D` parts itself,
///   `ceil(PARTS / 8)` trays and `5 PARTS`; a hall itself, `ROWS` rows and `HP * ER` row-end
///   racks; a floor itself and its halls; a spine rack of `s` spines itself and `s (2 + FACES)`
///   (frame, spine, one patch cable per face in use); a spine hall itself and its racks; the
///   datacenter itself, the floors (when floors are scoped), the halls and the spine halls.
pub fn flat_instances(cfg: &Cfg) -> u128 {
    let (r, d) = (cfg.racks as u128, cfg.d() as u128);
    let node_rack = 1 + 18 * 5 + 9 * 3 + 72 * 9 * 2 + 8 * 19;
    let panel = 1 + 9 * 5;
    let group = 1 + (r / 2) * panel + 4;
    let leaf_rack = 1 + 2 * group;
    let row = 1 + r * node_rack + 4 * leaf_rack;
    let parts = cfg.pl() as u128 * d;
    let eor_rack = 1 + parts.div_ceil(8) + 5 * parts;
    let hall = 1 + cfg.rows as u128 * row + cfg.hp() as u128 * cfg.er() as u128 * eor_rack;
    let spine_rack = |s: u128| 1 + s * (2 + cfg.faces() as u128);
    let spine_hall = |h: usize| {
        let (spines, spr) = (cfg.spines_in_hall(h) as u128, cfg.spr() as u128);
        1 + (0..spines.div_ceil(spr))
            .map(|x| spine_rack((spines - spr * x).min(spr)))
            .sum::<u128>()
    };
    1 + if cfg.multi_floor() {
        cfg.floors as u128
    } else {
        0
    } + cfg.halls as u128 * hall
        + (0..cfg.spine_halls).map(spine_hall).sum::<u128>()
}

/// Instances of modules without a specification (a trunk, a patch group): in the flat count but
/// not among the bound components.
pub fn plain_instances(cfg: &Cfg) -> u128 {
    let node_racks = (cfg.halls * cfg.rows * cfg.racks) as u128;
    let rows = (cfg.halls * cfg.rows) as u128;
    8 * node_racks + 8 * rows
}
