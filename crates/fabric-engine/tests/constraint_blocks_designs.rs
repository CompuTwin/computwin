#![cfg(feature = "verilog")]
//! RT-ARCH-814 steps 4b.3a and 4b.3c: the 2GW fixture and the 200MW designs are authored per module
//! (`current_block`). Verified by analysis, not by a saved model: every rack position, rack unit,
//! row and reachability domain of a reduced population equals a closed formula written below, and
//! the domains carry their scope-path names.
#[path = "support/hyperscale_closed_form.rs"]
mod closed_form;
#[path = "support/concurrently.rs"]
mod concurrently;
use fabric_engine::model_store::physical;
use fabric_verilog::{
    constraints::ConstraintSet,
    elaborate::{ElaboratedDesign, Elaborator},
    project::Project,
};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

struct BuiltDesign {
    fabric: fabric_model::FabricDef,
    constraints: ConstraintSet,
}

fn load_built_design(entry: &Path) -> BuiltDesign {
    let archive = tempfile::tempdir().unwrap();
    physical::build_archive(entry, archive.path(), Default::default(), false).unwrap();
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let fabric = physical::load_primary(&db).unwrap().fabric().unwrap();
    let project = Project::load(entry).unwrap();
    let mut elaborator = Elaborator::default();
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    let blocks = elaborator
        .elaborate_blocks(&project, &BTreeMap::new())
        .unwrap();
    let expanded = ElaboratedDesign {
        top: blocks.top.clone(),
        modules: blocks.modules.clone(),
        declarations: blocks.declarations.clone(),
        instances: blocks.tree.expand(10_000_000).unwrap(),
        evidence: blocks.evidence.clone(),
        terms: None,
    };
    let constraints =
        fabric_engine::verilog_constraints::prepare(&project, &expanded, &BTreeMap::new()).unwrap();
    BuiltDesign {
        fabric,
        constraints,
    }
}

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn position(compiled: &BuiltDesign, rack: &str) -> [f64; 3] {
    let rack = compiled
        .fabric
        .racks
        .iter()
        .find(|r| r.id == rack)
        .unwrap_or_else(|| panic!("no rack {rack}"));
    let p = rack
        .position_3d
        .unwrap_or_else(|| panic!("rack {} has no position", rack.id));
    [p.x, p.y, p.z]
}

fn start_u(compiled: &BuiltDesign, device: &str) -> Option<i64> {
    compiled
        .fabric
        .device_rack_placements
        .get(device)
        .map(|p| i64::from(p.start_u))
}

/// Metres of a millimeter coordinate, as the build converts it.
fn metres(mm: [i64; 3]) -> [f64; 3] {
    mm.map(|v| v as f64 / 1000.0)
}

fn domain_pins(compiled: &BuiltDesign) -> std::collections::BTreeMap<String, usize> {
    use fabric_verilog::constraints::{ConstraintProperty, ConstraintValue, ObjectKind};
    compiled
        .constraints
        .obligations
        .iter()
        .filter(|o| {
            o.kind == ObjectKind::Domain && o.property == ConstraintProperty::ReachabilityTerminals
        })
        .map(|o| {
            let ConstraintValue::PinReferences { pins } = &o.value else {
                panic!("terminals are pins")
            };
            (o.target.clone(), pins.len())
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The 2GW fixture
//
// RT-ARCH-814 steps 4b.3c, 4b.3f and 4b.3i (decisions 29 to 31, 35 to 38): the compute halls stand on
// the 5 x 5 grid of a rectangular building on each floor, turned about the vertical axis by a half
// turn on the east side, and the SPINE_HALLS spine halls are stacked in the core on the centre
// floors. Every number below is a closed formula in the fixture's parameters (HALLS, FLOORS,
// SPINE_HALLS, ROWS, RACKS):
//
//   D = 9 RACKS / 2 faces per leaf, HP = ROWS / 2, ER = row-end racks per row pair (4, or 8 when
//   D > 48), spines in a spine hall 32 CH(h) M, SPR spines in a rack of the spine hall (see
//   `closed_form::Cfg`).
//
// The floor of n <= 16 halls (n = HALLS/FLOORS, or HALLS without floor scopes): the slots are the
// cells (i, j) of a 5 x 5 grid, 15000 mm (x) by 26000 mm (z), centred at (15000 (i-2), 26000 (j-2));
// hall h takes (i, j) = (h, 0) for h < 5, (4, h-4) for h < 8, (12-h, 4) for h < 13 and (0, 16-h)
// above. A hall is 9600 by 19200 mm in its own frame (16 rack positions of 600 mm along a row, 8
// rows 2400 mm apart). For i <= 2 it is not turned and its offset is the slot's centre less
// (4800, 9600); for i >= 3 it is turned 180 degrees, so that its row-end face (its +x side) looks
// west, and its offset is the centre plus (4800, 9600). All integers. A spine hall is centred on
// the core, on floor (FLOORS - SPINE_HALLS) div 2 + s, its racks in rows of at most 46.
//
// The round ring is kept as a test of the same hall term (decision 31): a copy of the fixture whose
// hall-frame blocks are replaced by the ring's script, with n halls turned by t_k = 360 k / n degrees
// at the offset
//   R = max(24000, round(26000 / (2 tan(pi/n)))) (R = 24000 for n < 3),
//   (round(-(R+9600) cos t - 9600 sin t), 0, round((R+9600) sin t - 9600 cos t)),
// computed here in f64 the way the script computes it. A frame is "turn, then move": a point `p`
// of a cell lands at `offset + turn(p)`, turn((x,y,z)) = (x cos t + z sin t, y, -x sin t + z cos t),
// composed down the chain and rounded once at the end, half away from zero. Every point turned here
// is a multiple of 600 mm in x and of 2400 mm in z, so cos and sin of the angles used cannot make a
// half millimeter: the f64 value is never within a hair of a tie.

use closed_form::Cfg;

#[derive(Clone, Copy)]
struct Halls {
    cfg: Cfg,
    /// Stage the fixture with the round ring's hall frames instead of the building's grid.
    ring: bool,
}

/// A hall frame: the offset in millimetres and the turn in whole micro-degrees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Frame {
    offset: [i64; 3],
    rotation_udeg: i64,
}

/// The ring radius for `n` halls: the inner faces of 26000 mm frontage touch, at least 24000 mm.
fn ring_radius(n: usize) -> f64 {
    if n >= 3 {
        (26000.0 / (2.0 * (std::f64::consts::PI / n as f64).tan()))
            .round()
            .max(24000.0)
    } else {
        24000.0
    }
}

/// Frame of hall `k` of a ring of `n`, as `constraints.tcl` computes it.
fn ring_frame(n: usize, k: usize) -> Frame {
    use std::f64::consts::PI;
    let radius = ring_radius(n);
    let turn = 360.0 * k as f64 / n as f64;
    let rad = turn * PI / 180.0;
    let x = (-(radius + 9600.0) * rad.cos() - 9600.0 * rad.sin()).round();
    let z = ((radius + 9600.0) * rad.sin() - 9600.0 * rad.cos()).round();
    // `format {%.6f}` of the degrees, read as exact micro-degrees.
    let udeg: i64 = format!("{turn:.6}").replace('.', "").parse().unwrap();
    Frame {
        offset: [x as i64, 0, z as i64],
        rotation_udeg: udeg,
    }
}

/// The slot (i, j) of the 5 x 5 grid of hall `h`, clockwise from the north-west corner.
fn slot_cell(h: usize) -> (i64, i64) {
    let h = h as i64;
    match h {
        0..=4 => (h, 0),
        5..=7 => (4, h - 4),
        8..=12 => (12 - h, 4),
        13..=15 => (0, 16 - h),
        _ => panic!("hall {h}: the floor has 16 slots"),
    }
}

/// Frame of hall `h` of a floor of `n <= 16`, from the building's table (integers only).
fn slot_frame(n: usize, h: usize) -> Frame {
    assert!(h < n && n <= 16, "hall {h} of {n}");
    let (i, j) = slot_cell(h);
    let (cx, cz) = (15000 * (i - 2), 26000 * (j - 2));
    if i <= 2 {
        Frame {
            offset: [cx - 4800, 0, cz - 9600],
            rotation_udeg: 0,
        }
    } else {
        Frame {
            offset: [cx + 4800, 0, cz + 9600],
            rotation_udeg: 180_000_000,
        }
    }
}

impl Halls {
    fn multi_floor(&self) -> bool {
        self.cfg.multi_floor()
    }
    fn per_floor(&self) -> usize {
        self.cfg.halls_per_floor()
    }
    fn hall(&self, ordinal: usize) -> String {
        self.cfg.hall_path(ordinal)
    }
    /// The halls of the floor a hall stands on: those of its floor, or all without floor scopes.
    fn on_floor(&self) -> usize {
        if self.multi_floor() {
            self.per_floor()
        } else {
            self.cfg.halls
        }
    }
    /// The hall's own frame (in its floor, or in the datacenter) from the table, or the ring.
    fn frame(&self, ordinal: usize) -> Frame {
        if self.ring {
            ring_frame(self.on_floor(), ordinal % self.per_floor())
        } else {
            slot_frame(self.on_floor(), ordinal % self.per_floor())
        }
    }
    /// Height of the hall's floor in millimetres: floors 5 m apart, no floor scope means one floor.
    fn floor_y(&self, ordinal: usize) -> i64 {
        if self.multi_floor() {
            (ordinal / self.per_floor()) as i64 * 5000
        } else {
            0
        }
    }
    /// A point of the hall in its own frame to the world, in millimetres, rounded once.
    fn world(&self, ordinal: usize, p: [i64; 3]) -> [i64; 3] {
        let frame = self.frame(ordinal);
        let t = frame.rotation_udeg as f64 / 1e6 * std::f64::consts::PI / 180.0;
        let (sin, cos) = (t.sin(), t.cos());
        let [x, y, z] = p.map(|v| v as f64);
        [
            (frame.offset[0] as f64 + x * cos + z * sin).round() as i64,
            frame.offset[1] + self.floor_y(ordinal) + y as i64,
            (frame.offset[2] as f64 - x * sin + z * cos).round() as i64,
        ]
    }
}

/// The 2GW fixture staged with the dimensions. The ring builds need more constraint room than the
/// fixture's default budgets; the staged manifest authors it, the way the 200MW manifest does.
fn compile_2gw(h: &Halls) -> BuiltDesign {
    let c = &h.cfg;
    assert!(
        c.rows % 2 == 0
            && [1, 2, 4].contains(&c.spine_halls)
            && c.spine_halls <= c.floors
            && c.halls % c.floors == 0,
        "the dimensions the fixture admits: rows even, SPINE_HALLS in 1, 2, 4 not above FLOORS"
    );
    assert!(c.racks % 2 == 0 && (2..=14).contains(&c.racks));
    let source = root().join("tests/fixtures/verilog/hyperscale-2gw");
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    if h.ring {
        let script = fs::read_to_string(dir.path().join("constraints.tcl")).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            closed_form::ring_script(&script),
        )
        .unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = json!({"HALLS": c.halls, "FLOORS": c.floors,
        "SPINE_HALLS": c.spine_halls, "ROWS_PER_HALL": c.rows, "RACKS_PER_ROW": c.racks,
        "FLOOR_SCOPE": c.floor_scope, "SPINE_FACES": c.spine_faces});
    manifest["resource_budgets"] = json!({
        "constraint_seconds": 1800,
        "resolution_seconds": 1800,
        "constraint_commands": 50000000,
        "constraint_memory_bytes": 34359738368u64
    });
    fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    load_built_design(&dir.path().join("design.v"))
}

fn rack_of<'a>(compiled: &'a BuiltDesign, id: &str) -> &'a fabric_model::RackDef {
    compiled
        .fabric
        .racks
        .iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no rack {id}"))
}

/// The clause values authored on `target` for `property`.
fn authored<'a>(
    compiled: &'a BuiltDesign,
    target: &str,
    property: fabric_verilog::constraints::ConstraintProperty,
) -> Vec<&'a fabric_verilog::constraints::ConstraintValue> {
    compiled
        .constraints
        .obligations
        .iter()
        .filter(|o| o.target == target && o.property == property)
        .map(|o| &o.value)
        .collect()
}

/// A rack of hall `ordinal` at the point `p` of the hall's frame carries the hall's turn (none for
/// a hall that is not turned).
fn assert_rack(compiled: &BuiltDesign, h: &Halls, ordinal: usize, rack: &str, p: [i64; 3]) {
    assert_eq!(
        position(compiled, rack),
        metres(h.world(ordinal, p)),
        "{rack}"
    );
    let udeg = h.frame(ordinal).rotation_udeg;
    assert_eq!(
        rack_of(compiled, rack).rotation_udeg,
        (udeg != 0).then_some(udeg),
        "{rack}: turn"
    );
}

fn check_2gw(h: Halls) {
    use fabric_verilog::constraints::{ConstraintProperty, ConstraintValue};
    let compiled = compile_2gw(&h);
    let c = h.cfg;
    let (k_racks, d, pairs) = (c.racks, c.d(), c.racks / 2);
    for ordinal in 0..c.halls {
        let hall = h.hall(ordinal);
        // The hall's own frame: the offset and turn the script authored on the hall cell.
        let frame = h.frame(ordinal);
        assert_eq!(
            authored(&compiled, &hall, ConstraintProperty::PositionMm),
            vec![&ConstraintValue::PositionMm {
                coordinates: frame.offset
            }],
            "{hall}: frame offset"
        );
        assert_eq!(
            authored(&compiled, &hall, ConstraintProperty::RotationDeg),
            vec![&ConstraintValue::RotationUdeg {
                rotation_udeg: frame.rotation_udeg
            }],
            "{hall}: frame turn"
        );
        for r in 0..c.rows {
            let row = format!("{hall}/rows[{r}]/row");
            let z = r as i64 * 2400;
            // The node racks, 0.6 m apart: computers 1U each at U 1..18, then the 9 NVLink trays.
            for k in 0..c.racks {
                let rack = format!("{row}/node_racks[{k}]/rack");
                assert_rack(&compiled, &h, ordinal, &rack, [k as i64 * 600, 0, z]);
                for n in 0..18 {
                    assert_eq!(
                        start_u(&compiled, &format!("{rack}/computers[{n}]/unit")),
                        Some(n as i64 + 1)
                    );
                }
                for s in 0..9 {
                    assert_eq!(
                        start_u(&compiled, &format!("{rack}/switches[{s}]/unit")),
                        Some(19 + s as i64)
                    );
                }
            }
            // The four leaf racks after them; each stands two groups: group g from
            // U 1 + g (2 PAIRS + 8), its panels 2U each, then its four leaves 2U each.
            for g in 0..4 {
                let rack = format!("{row}/leaf_racks[{g}]/rack");
                assert_rack(
                    &compiled,
                    &h,
                    ordinal,
                    &rack,
                    [(k_racks + g) as i64 * 600, 0, z],
                );
                for grp in 0..2 {
                    let base = 1 + grp as i64 * (2 * pairs as i64 + 8);
                    let group = format!("{rack}/groups[{grp}]/group");
                    for j in 0..pairs {
                        assert_eq!(
                            start_u(&compiled, &format!("{group}/panels[{j}]/tray")),
                            Some(base + 2 * j as i64)
                        );
                    }
                    for o in 0..4 {
                        assert_eq!(
                            start_u(&compiled, &format!("{group}/leaves[{o}]/leaf")),
                            Some(base + 2 * pairs as i64 + 2 * o as i64)
                        );
                    }
                }
            }
        }
        // The row-end racks: per row pair q and rack e (ER of them), after the node and leaf racks,
        // half in each row of the pair; tray x of a rack at U 1 + x.
        let half = c.er() / 2;
        for q in 0..c.hp() {
            for e in 0..c.er() {
                let rack = format!("{hall}/pairs[{q}]/racks[{e}]/rack");
                let at = [
                    (k_racks + 4 + e % half) as i64 * 600,
                    0,
                    (2 * q + e / half) as i64 * 2400,
                ];
                assert_rack(&compiled, &h, ordinal, &rack, at);
                for x in 0..c.trays_per_eor_rack() {
                    assert_eq!(
                        start_u(&compiled, &format!("{rack}/trays[{x}]/tray")),
                        Some(1 + x as i64)
                    );
                }
            }
        }
    }
    // Floors stand at (0, 5000 f, 0).
    if h.multi_floor() {
        for f in 0..c.floors {
            let level = format!("DC/multi_floor/floors[{f}]/level");
            assert_eq!(
                authored(&compiled, &level, ConstraintProperty::PositionMm),
                vec![&ConstraintValue::PositionMm {
                    coordinates: [0, 5000 * f as i64, 0]
                }],
                "{level}"
            );
        }
    }
    // Spine halls: centred on the core, spine hall s on floor (FLOORS - SPINE_HALLS) div 2 + s; its
    // racks at ((x mod 46) 600, 0, (x div 46) 2400), a rack of SPR spines each with a frame of
    // ceil(F/24) units below the 2U spine.
    for s in 0..c.spine_halls {
        let hall = format!("DC/spine_halls[{s}]/hall");
        let racks = c.spine_racks_in_hall(s) as i64;
        let (cols, lines) = (racks.min(46), (racks + 45) / 46);
        let origin = [
            -(cols * 600 / 2),
            c.spine_floor(s) as i64 * 5000,
            -(lines * 2400 / 2),
        ];
        assert_eq!(
            authored(&compiled, &hall, ConstraintProperty::PositionMm),
            vec![&ConstraintValue::PositionMm {
                coordinates: origin
            }],
            "{hall}"
        );
        let units = c.frame_units() as i64;
        for x in 0..c.spine_racks_in_hall(s) {
            let rack = format!("{hall}/racks[{x}]/rack");
            assert_eq!(
                position(&compiled, &rack),
                metres([
                    origin[0] + (x as i64 % 46) * 600,
                    origin[1],
                    origin[2] + (x as i64 / 46) * 2400
                ]),
                "{rack}"
            );
            let in_rack = (c.spines_in_hall(s) - c.spr() * x).min(c.spr());
            for i in 0..in_rack {
                let spine = format!("{rack}/spines[{i}]");
                assert_eq!(
                    start_u(&compiled, &format!("{spine}/frame")),
                    Some(1 + (2 + units) * i as i64)
                );
                assert_eq!(
                    start_u(&compiled, &format!("{spine}/spine")),
                    Some(1 + (2 + units) * i as i64 + units)
                );
            }
        }
        // One cage per two faces in use (a spine of at most 64 cages), two faces to a cage.
        let first = format!("{hall}/racks[0]/rack/spines[0]/spine");
        let spine = compiled
            .fabric
            .switches
            .iter()
            .find(|d| d.path == first)
            .unwrap_or_else(|| panic!("no spine {first}"));
        assert_eq!(
            spine.ports.len(),
            c.ports() * 8,
            "{first}: 4-lane faces, 2 a cage"
        );
        assert!(c.ports() <= 64);
    }
    // The reachability domains. Plane P is one fabric across the site: when the datacenter holds
    // the terminals of more than one child (floors, or halls without floor scopes) its claim is
    // `DC:plane<P>` with one lane of the plane of every node of every hall; otherwise the deepest
    // scope that holds all the terminals declares it (the floor for one floor of several halls, the
    // hall for one hall). The hall, floor and row pieces below the claim are not domains of the
    // model.
    let children = if h.multi_floor() { c.floors } else { c.halls };
    let planes = closed_form::PLANES;
    let mut claims: Vec<String> = if children > 1 {
        (0..planes).map(|p| format!("DC:plane{p}")).collect()
    } else if h.multi_floor() && c.halls > 1 {
        (0..planes)
            .map(|p| format!("DC/multi_floor/floors[0]/level:plane{p}"))
            .collect()
    } else {
        (0..planes)
            .map(|p| format!("{}:plane{p}", h.hall(0)))
            .collect()
    };
    claims.sort();
    let pins = domain_pins(&compiled);
    assert_eq!(pins.keys().cloned().collect::<Vec<_>>(), claims);
    assert_eq!(compiled.constraints.domains.len(), claims.len());
    // Each claim holds one lane of the plane of every node: HALLS * ROWS * RACKS * 18.
    for (name, count) in &pins {
        assert_eq!(*count, c.nodes(), "{name}");
    }
    // The bounds ride on the datacenter's claim only: hop 10, latency 30 us, path spread 0.
    for name in &claims {
        let bound = |property| authored(&compiled, name, property);
        if children > 1 {
            assert_eq!(
                bound(ConstraintProperty::MaxHopCount),
                vec![&ConstraintValue::Unsigned(10)],
                "{name}"
            );
            assert_eq!(bound(ConstraintProperty::MaxLatencyPs).len(), 1, "{name}");
            assert_eq!(
                bound(ConstraintProperty::MaxLatencyPathSpreadPs).len(),
                1,
                "{name}"
            );
        } else {
            assert!(bound(ConstraintProperty::MaxHopCount).is_empty(), "{name}");
        }
    }
    // Every obligation of a block clause records its authoring placement.
    assert!(compiled
        .constraints
        .obligations
        .iter()
        .all(|o| o.scope.is_some()));
}

fn halls(halls: usize, floors: usize, rows: usize, racks: usize, floor_scope: bool) -> Halls {
    spine_halls(
        halls,
        floors,
        match floors {
            1 => 1,
            2 | 3 => 2,
            _ => 4,
        },
        rows,
        racks,
        floor_scope,
    )
}

fn spine_halls(
    halls: usize,
    floors: usize,
    spine_halls: usize,
    rows: usize,
    racks: usize,
    floor_scope: bool,
) -> Halls {
    Halls {
        cfg: Cfg {
            halls,
            floors,
            spine_halls,
            rows,
            racks,
            floor_scope: usize::from(floor_scope),
            spine_faces: 128,
        },
        ring: false,
    }
}

fn ring_halls(halls: usize, floors: usize, rows: usize, racks: usize, floor_scope: bool) -> Halls {
    Halls {
        ring: true,
        ..self::halls(halls, floors, rows, racks, floor_scope)
    }
}

#[test]
fn the_reduced_2gw_without_floor_scopes_equals_its_formulas() {
    // Two halls on the one floor are the first two north slots, (i, j) = (0, 0) and (1, 0): neither
    // is turned; offsets (15000 (i-2) - 4800, 0, 26000 (j-2) - 9600) = (-34800, 0, -61600) and
    // (-19800, 0, -61600).
    assert_eq!(slot_frame(2, 0).offset, [-34800, 0, -61600]);
    assert_eq!(slot_frame(2, 1).offset, [-19800, 0, -61600]);
    check_2gw(halls(2, 1, 2, 2, false));
}

#[test]
fn the_reduced_2gw_with_floors_equals_its_formulas() {
    // Two floors of one hall each (the first slot of each floor: offset (-34800, 0, -61600), no
    // turn); SPINE_HALLS = 2 on the two floors (floor (2 - 2) div 2 + s = s).
    assert_eq!(slot_frame(1, 0).offset, [-34800, 0, -61600]);
    assert_eq!(slot_frame(1, 0).rotation_udeg, 0);
    check_2gw(halls(2, 2, 2, 2, false));
}

#[test]
fn the_building_of_16_halls_per_floor_equals_its_formulas() {
    // The full floor of 16 slots, directly under the datacenter (one floor) and in a floor scope;
    // floors of 5 halls (the north side) and of 8 halls (the north side and the first three slots
    // of the east side and south corner). The four builds are independent: side by side.
    concurrently::map(
        &[
            halls(16, 1, 2, 2, false),
            halls(16, 1, 2, 2, true),
            halls(8, 1, 2, 2, false),
            halls(5, 1, 2, 2, true),
        ],
        4,
        |_, h| check_2gw(*h),
    );
}

#[test]
fn halls_and_floors_of_the_building_equal_their_formulas() {
    // The builds are independent: side by side, after the arithmetic of the spine floors below.
    // Two floors of two halls, SPINE_HALLS = 2 on the two floors; four floors, one hall each,
    // SPINE_HALLS = 4 (spine floors 0 to 3), and a larger rack population (RACKS = 4: D = 18 faces
    // a leaf); 12 floors of one hall each with 4 spine halls on the centre floors 4 to 7 (and 2 on
    // floors 5 and 6 of 8 floors, 1 on floor 2 of 5): the spine halls are on the middle floors,
    // FLOORS and SPINE_HALLS being separate parameters; a leaf of 12 racks has 54 up faces, more
    // than the 48 units of a row-end rack take at 8 planes: 4 planes a rack, 8 racks to a row
    // pair; 14 racks: D = 63, 27 and 32 trays.
    let builds = [
        halls(4, 2, 2, 2, false),
        halls(4, 4, 2, 4, false),
        spine_halls(12, 12, 4, 2, 2, false),
        halls(1, 1, 2, 12, false),
    ];
    concurrently::map(&builds, 4, |_, h| check_2gw(*h));
    for (floors, count, first) in [(12, 4, 4), (8, 2, 3), (5, 1, 2), (12, 2, 5), (12, 1, 5)] {
        let cfg = spine_halls(floors, floors, count, 2, 2, false).cfg;
        assert_eq!(
            cfg.spine_floor(0),
            first,
            "{floors} floors, {count} spine halls"
        );
        assert_eq!(first, (floors - count) / 2);
    }
}

#[test]
fn the_table_of_hall_slots_is_a_non_overlapping_building_with_shuffle_faces_to_the_centre_line() {
    // The 16 halls of a floor at full hall size (9600 by 19200 mm in the hall's frame), placed by
    // the table, as boxes [x0, x1] x [z0, z1] in the floor's frame (turn: (x, z) -> (-x, -z) at 180).
    let boxes: Vec<[i64; 4]> = (0..16)
        .map(|h| {
            let f = slot_frame(16, h);
            let turned = f.rotation_udeg != 0;
            assert!(matches!(f.rotation_udeg, 0 | 180_000_000));
            let (x0, x1) = if turned {
                (f.offset[0] - 9600, f.offset[0])
            } else {
                (f.offset[0], f.offset[0] + 9600)
            };
            let (z0, z1) = if turned {
                (f.offset[2] - 19200, f.offset[2])
            } else {
                (f.offset[2], f.offset[2] + 19200)
            };
            [x0, x1, z0, z1]
        })
        .collect();
    // The grid is 5 x 5 slots of 15000 by 26000: 75000 by 130000 mm, centred on the origin, the
    // hall stands inside its own slot, and the 16 slots are distinct cells of the outer ring of
    // the grid (the middle 3 x 3 slots, 45000 by 78000 mm, are the core and stay empty).
    let mut cells = std::collections::BTreeSet::new();
    for (h, b) in boxes.iter().enumerate() {
        let (i, j) = slot_cell(h);
        assert!(
            i == 0 || i == 4 || j == 0 || j == 4,
            "hall {h} is on the outer ring of slots"
        );
        assert!(cells.insert((i, j)), "hall {h}: the slot is taken");
        let (sx, sz) = (15000 * (i - 2), 26000 * (j - 2));
        assert!(
            b[0] >= sx - 7500 && b[1] <= sx + 7500,
            "hall {h} x in its slot"
        );
        assert!(
            b[2] >= sz - 13000 && b[3] <= sz + 13000,
            "hall {h} z in its slot"
        );
        assert!(b[0] >= -37500 && b[1] <= 37500 && b[2] >= -65000 && b[3] <= 65000);
        // Clear of the core (open box |x| < 22500, |z| < 39000).
        assert!(
            b[1] <= -22500 || b[0] >= 22500 || b[3] <= -39000 || b[2] >= 39000,
            "hall {h}"
        );
        // Centred in the slot: 2700 mm clear in x, 3400 mm in z on each side.
        assert_eq!((b[0] + b[1]) / 2, sx, "hall {h} centred in x");
        assert_eq!((b[2] + b[3]) / 2, sz, "hall {h} centred in z");
    }
    assert_eq!(cells.len(), 16);
    // No two halls overlap (shared edges are allowed, areas are not).
    for a in 0..16 {
        for c in a + 1..16 {
            let (p, q) = (boxes[a], boxes[c]);
            let apart = p[1] <= q[0] || q[1] <= p[0] || p[3] <= q[2] || q[3] <= p[2];
            assert!(apart, "halls {a} and {c} overlap: {p:?} {q:?}");
        }
    }
    // Every hall's row-end face is its +x side: the line x = offset.x + 9600 for a hall that is not
    // turned, x = offset.x - 9600 for a turned one. A hall west of the centre line (i < 2) is not
    // turned and its face looks east, toward x = 0; a hall east of it (i > 2) is turned and its face
    // looks west, toward x = 0; the centre column (i = 2) is not turned and its face looks east.
    for (h, b) in boxes.iter().enumerate() {
        let f = slot_frame(16, h);
        let (i, _) = slot_cell(h);
        let (face, outward) = if f.rotation_udeg == 0 {
            (f.offset[0] + 9600, 1)
        } else {
            (f.offset[0] - 9600, -1)
        };
        // The face is the box side the normal points to, and it is a rack row end: 19200 mm long.
        assert_eq!(face, if outward == 1 { b[1] } else { b[0] }, "hall {h}");
        assert_eq!(b[3] - b[2], 19200);
        let centre = (b[0] + b[1]) / 2;
        if i != 2 {
            assert_eq!(
                outward,
                -centre.signum(),
                "hall {h}: its face looks to the centre line"
            );
        } else {
            assert_eq!(outward, 1);
        }
        // The face stands on a fixed line per column: x = 15000 (i-2) + 4800 (east of the hall's
        // slot centre for a hall not turned), x = 15000 (i-2) - 4800 for a turned one.
        assert_eq!(face, 15000 * (i - 2) + 4800 * outward, "hall {h}");
    }
}

#[test]
fn the_rings_of_three_four_and_six_halls_equal_the_ring_formula() {
    // The round ring survives as a test of the unchanged hall term (decision 31): the fixture's hall
    // frames replaced by the ring script, non-quarter turns at 120 and 60 degrees.
    // n = 3: R = 24000 (26000/(2 tan 60 deg) = 7,505 is below the floor), turns 0, 120, 240.
    check_2gw(ring_halls(3, 1, 2, 2, false));
    // n = 4: quarter turns; R = max(24000, 26000/2 = 13000) = 24000.
    check_2gw(ring_halls(4, 1, 2, 2, false));
    // n = 6 on one floor under a floor scope: turns of 60 degrees.
    check_2gw(ring_halls(6, 1, 2, 2, true));
    // n = 8 (R = 26000/(2 tan 22.5 deg) = 31,384, turns of 45 degrees) on one floor, and a ring of
    // two halls on each of two floors, with the spine halls stacked in the core.
    check_2gw(ring_halls(8, 1, 2, 2, false));
    check_2gw(ring_halls(4, 2, 2, 2, false));
}

#[test]
fn the_ring_radius_floor_is_reached_only_for_large_rings() {
    // The frontage radius 26000/(2 tan(pi/n)) first exceeds 24000 at n = 7 (about 26,990 mm);
    // smaller rings stand at 24000. Arithmetic on the formula used by the checks above.
    assert_eq!(ring_radius(3), 24000.0);
    assert_eq!(ring_radius(6), 24000.0);
    assert!(ring_radius(7) > 24000.0 && ring_radius(16) > ring_radius(7));
    // The full floor of 16 halls: hall 0 is at (-(R + 9600), 0, -9600), R = 26000 / (2 tan 11.25 deg).
    let r = ring_radius(16) as i64;
    assert_eq!(ring_frame(16, 0).offset, [-(r + 9600), 0, -9600]);
    assert_eq!(ring_frame(16, 4).rotation_udeg, 90_000_000);
}

#[test]
fn the_domain_is_owned_by_the_deepest_scope_that_holds_all_its_terminals() {
    // One hall of two rows: a hall holds all the terminals of a plane, so the hall's domain is the
    // claim (the datacenter of one child declares nothing and so authors no bound).
    let one = halls(1, 1, 2, 2, false);
    let compiled = compile_2gw(&one);
    let hall = one.hall(0);
    assert_eq!(
        domain_pins(&compiled).keys().cloned().collect::<Vec<_>>(),
        (0..32)
            .map(|p| format!("{hall}:plane{p}"))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    );
    // One floor scope with several halls: the floor is the owner.
    let floor = halls(2, 1, 2, 2, true);
    let compiled = compile_2gw(&floor);
    assert_eq!(
        domain_pins(&compiled).keys().cloned().collect::<Vec<_>>(),
        (0..32)
            .map(|p| format!("DC/multi_floor/floors[0]/level:plane{p}"))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>()
    );
    // Several floors, or several halls without floors: the datacenter is the owner.
    for many in [halls(2, 1, 2, 2, false), halls(2, 2, 2, 2, false)] {
        let compiled = compile_2gw(&many);
        assert_eq!(
            domain_pins(&compiled).keys().cloned().collect::<Vec<_>>(),
            (0..32)
                .map(|p| format!("DC:plane{p}"))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>()
        );
    }
}

// ---------------------------------------------------------------------------------------------
// The 200MW designs

struct Hall200 {
    project: &'static str,
    nics: usize,
    panel_u: Option<i64>,
    rows: usize,
    racks: usize,
    leaf_racks: usize,
    spines: usize,
}

/// Compile a named hall at small authored dimensions from a copy with flattened libraries.
fn compile_200mw(h: &Hall200) -> BuiltDesign {
    let original = root().join("examples/designs").join(h.project);
    let dir = tempfile::tempdir().unwrap();
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), dir.path().join(file)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    fs::create_dir(dir.path().join("lib")).unwrap();
    let mut sources = vec![Value::from("design.v")];
    for source in manifest["sources"].as_array().unwrap().iter().skip(1) {
        let path = original.join(source.as_str().unwrap());
        let name = format!(
            "{}_{}",
            path.parent()
                .unwrap()
                .file_name()
                .unwrap()
                .to_str()
                .unwrap(),
            path.file_name().unwrap().to_str().unwrap()
        );
        fs::copy(&path, dir.path().join("lib").join(&name)).unwrap();
        sources.push(format!("lib/{name}").into());
    }
    manifest["sources"] = sources.into();
    let mut specifications = Vec::new();
    for (index, specification) in manifest["specifications"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        let name = format!("specifications{index}.json");
        fs::copy(
            original.join(specification.as_str().unwrap()),
            dir.path().join(&name),
        )
        .unwrap();
        specifications.push(Value::from(name));
    }
    manifest["specifications"] = specifications.into();
    manifest["parameters"] = json!({"ROWS": h.rows, "RACKS": h.racks, "LEAF_RACKS": h.leaf_racks,
        "UPLINKS": 30, "SPINES": h.spines});
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    load_built_design(&dir.path().join("design.v"))
}

fn check_200mw(h: Hall200) {
    let compiled = compile_200mw(&h);
    let hall = "DC/HALL";
    for r in 0..h.rows {
        let row = format!("{hall}/rows[{r}]/row");
        for k in 0..h.racks {
            let rack = format!("{row}/racks[{k}]/unit");
            assert_eq!(
                position(&compiled, &rack),
                metres([k as i64 * 600, 0, r as i64 * 2400]),
                "{rack}"
            );
            assert_eq!(
                compiled
                    .fabric
                    .racks
                    .iter()
                    .find(|x| x.id == rack)
                    .unwrap()
                    .row,
                Some(row.clone())
            );
            for t in 0..8 {
                assert_eq!(
                    start_u(&compiled, &format!("{rack}/computers[{t}]/unit")),
                    Some(48 - t as i64)
                );
                assert_eq!(
                    start_u(&compiled, &format!("{rack}/trays[{t}]/unit")),
                    Some(40 - t as i64)
                );
            }
            assert_eq!(start_u(&compiled, &format!("{rack}/panel")), h.panel_u);
        }
        for p in 0..h.nics {
            for l in 0..h.leaf_racks {
                let rack = format!("{row}/leaf_planes[{p}]/plane/leaf_racks[{l}]/unit");
                assert_eq!(
                    position(&compiled, &rack),
                    metres([
                        (h.racks + p * h.leaf_racks + l) as i64 * 600,
                        0,
                        r as i64 * 2400
                    ]),
                    "{rack}"
                );
                assert_eq!(
                    compiled
                        .fabric
                        .racks
                        .iter()
                        .find(|x| x.id == rack)
                        .unwrap()
                        .row,
                    Some(row.clone())
                );
                assert_eq!(start_u(&compiled, &format!("{rack}/leaf")), Some(46));
                assert_eq!(start_u(&compiled, &format!("{rack}/panel")), Some(47));
            }
        }
    }
    for p in 0..h.nics {
        let spine_row = format!("{hall}/planes[{p}]/plane/spine_row");
        for s in 0..h.spines {
            let rack = format!("{spine_row}/racks[{s}]/unit");
            assert_eq!(
                position(&compiled, &rack),
                metres([s as i64 * 600, 0, (h.rows + p) as i64 * 2400]),
                "{rack}"
            );
            assert_eq!(
                compiled
                    .fabric
                    .racks
                    .iter()
                    .find(|x| x.id == rack)
                    .unwrap()
                    .row,
                Some(spine_row.clone())
            );
            assert_eq!(start_u(&compiled, &format!("{rack}/spine")), Some(48));
        }
    }
    // The hall's plane domains: `DC/HALL:plane<P>` with the NIC of every compute tray.
    let pins = domain_pins(&compiled);
    assert_eq!(
        pins.keys().cloned().collect::<Vec<_>>(),
        (0..h.nics)
            .map(|p| format!("{hall}:plane{p}"))
            .collect::<Vec<_>>()
    );
    for (name, count) in &pins {
        assert_eq!(*count, h.rows * h.racks * 8, "{name}");
    }
    assert_eq!(compiled.constraints.domains.len(), h.nics);
}

#[test]
fn the_reduced_200mw_structure_equals_its_formulas() {
    check_200mw(Hall200 {
        project: "hyperscale-200mw-structure",
        nics: 2,
        panel_u: None,
        rows: 2,
        racks: 3,
        leaf_racks: 2,
        spines: 4,
    });
}

#[test]
fn the_reduced_200mw_designs_keep_their_panel_units_and_plane_counts() {
    for (project, nics, panel_u) in [
        ("hyperscale-200mw", 2, Some(32)),
        ("hyperscale-200mw-planar", 4, Some(1)),
        ("hyperscale-200mw-planar-structure", 4, Some(1)),
    ] {
        check_200mw(Hall200 {
            project,
            nics,
            panel_u,
            rows: 2,
            racks: 3,
            leaf_racks: 2,
            spines: 4,
        });
    }
}

#[test]
fn a_one_row_200mw_hall_owns_its_domain_at_the_row() {
    let compiled = compile_200mw(&Hall200 {
        project: "hyperscale-200mw-structure",
        nics: 2,
        panel_u: None,
        rows: 1,
        racks: 2,
        leaf_racks: 2,
        spines: 4,
    });
    assert_eq!(
        domain_pins(&compiled).keys().cloned().collect::<Vec<_>>(),
        vec!["DC/HALL/rows[0]/row:plane0", "DC/HALL/rows[0]/row:plane1"]
    );
}
