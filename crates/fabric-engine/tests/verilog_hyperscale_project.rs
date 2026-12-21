#![cfg(feature = "verilog")]
//! The 2 GW design (the owner's striped row, RT-ARCH-814 decisions 35 to 38, step 4b.3i), verified
//! by analysis instead of a saved expansion (RT-ARCH-809), at reduced populations; the lane links
//! themselves are proved lane by lane in `verilog_hyperscale_fabric.rs`.
//!
//! Dimensions: `HALLS` halls on `FLOORS` floors, `SPINE_HALLS` spine halls, `ROWS` rows per hall
//! (even), `RACKS` node racks per row (even, 2 to 14; each 18 computers of four NICs, nine NVLink
//! switch trays, 8 trunks), 32 planes. Everything here is a closed formula of those parameters
//! (`support/hyperscale_closed_form.rs`): per row 4 leaf racks of 2 patch groups of `RACKS / 2`
//! panels of 9 shuffle modules and 4 leaves of `D = 9 RACKS / 2` down and up faces; per row pair
//! and group of `PL` planes a row-end rack of `PL D` two-face parts in `ceil(PL D / 8)` trays; per
//! plane, class and match of the covering round robin a spine with a patch frame.
//! `the_halls_differ_only_by_identity` compares the halls of a built model after rewriting the hall
//! identity.
#[path = "support/hyperscale_closed_form.rs"]
mod closed_form;
use closed_form::*;
use fabric_model::FabricDef;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn cfg(
    halls: usize,
    floors: usize,
    spine_halls: usize,
    rows: usize,
    racks: usize,
    floor_scope: usize,
    spine_faces: usize,
) -> Cfg {
    Cfg {
        halls,
        floors,
        spine_halls,
        rows,
        racks,
        floor_scope,
        spine_faces,
    }
}

fn split(port: &str) -> (&str, &str) {
    port.rsplit_once('/').unwrap()
}

#[cfg(unix)]
fn process_high_water_bytes() -> u64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    // A diagnostic high-water mark, not a precise allocation measurement.
    assert_eq!(
        unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) },
        0
    );
    let value = unsafe { usage.assume_init() }.ru_maxrss as u64;
    if cfg!(target_os = "macos") {
        value
    } else {
        value * 1024
    }
}

#[cfg(unix)]
fn measured_elaborator(dir: &std::path::Path) -> fabric_verilog::elaborate::Elaborator {
    use std::os::unix::fs::PermissionsExt;
    // The measurement wraps Yosys, so it forces the Yosys front end; unset, the default
    // (native) front end runs.
    if std::env::var_os("COMPUTWIN_MEASURE_YOSYS").is_none() {
        return fabric_verilog::elaborate::Elaborator::default();
    }
    // Resolve the interpreter once. A fresh `/usr/bin/env` shebang can stall in
    // the macOS loader before Python starts; it is not part of Yosys execution.
    let python = std::process::Command::new("python3")
        .args(["-c", "import sys; print(sys.executable)"])
        .output()
        .unwrap();
    assert!(python.status.success());
    let python = String::from_utf8(python.stdout).unwrap();
    let python = python.trim();
    assert!(std::path::Path::new(python).is_absolute());
    let original = fabric_verilog::elaborate::Elaborator::default();
    let path = dir.join("measure-yosys.py");
    let real = serde_json::to_string(&original.executable).unwrap();
    let stats = serde_json::to_string(&dir.join("yosys-output-metrics.json")).unwrap();
    std::fs::write(&path, format!(r#"#!{python}
import json,pathlib,resource,subprocess,sys,time
start=time.monotonic()
result=subprocess.run([{real},*sys.argv[1:]])
output=pathlib.Path('elaborated.json')
if result.returncode==0 and output.exists():
    usage=resource.getrusage(resource.RUSAGE_CHILDREN)
    pathlib.Path({stats}).write_text(json.dumps({{'raw_yosys_json_bytes':output.stat().st_size,'yosys_seconds':time.monotonic()-start,'yosys_child_peak_rss_bytes':usage.ru_maxrss*(1 if sys.platform=='darwin' else 1024)}}))
sys.exit(result.returncode)
"#)).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let mut measured = fabric_verilog::elaborate::Elaborator::new(path);
    measured.frontend = fabric_verilog::elaborate::Frontend::Yosys;
    measured
}

/// Room for the reduced builds of the fixture (the constraint evaluator's default budgets are
/// sized for far smaller designs).
fn fixture_budgets() -> serde_json::Value {
    serde_json::json!({
        "constraint_seconds": 1800,
        "resolution_seconds": 1800,
        "constraint_commands": 5_000_000,
        "constraint_memory_bytes": 4_294_967_296u64,

    })
}

/// A reduced build of the fixture in a temporary directory (the manifest's parameters are the
/// dimensions).
fn staged(c: &Cfg) -> tempfile::TempDir {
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
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({
        "HALLS": c.halls, "FLOORS": c.floors, "SPINE_HALLS": c.spine_halls,
        "ROWS_PER_HALL": c.rows, "RACKS_PER_ROW": c.racks, "FLOOR_SCOPE": c.floor_scope,
        "SPINE_FACES": c.spine_faces
    });
    manifest["resource_budgets"] = fixture_budgets();
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    dir
}

// ---------------------------------------------------------------------------------------------
// Specialized modules and counts, by formula.

/// The specialized modules of an elaboration of the design, by original module name: one per
/// distinct parameter set a module is instantiated with, from the source.
fn expected_specialized_modules(c: &Cfg) -> BTreeMap<String, usize> {
    // Row-end trays are specialized by the parts they hold: 8, or the remainder of the rack's
    // PL D parts.
    let parts = c.pl() * c.d();
    let eor_trays: BTreeSet<usize> = (0..parts.div_ceil(8))
        .map(|x| (parts - 8 * x).min(8))
        .collect();
    // A spine hall is specialized by its class count (CH is SQ + 1 for the first SR halls); a
    // spine rack by the spines it holds (SPR, or the remainder of its hall).
    let spine_halls: BTreeSet<usize> = (0..c.spine_halls).map(|h| c.ch(h)).collect();
    let spine_racks: BTreeSet<usize> = (0..c.spine_halls)
        .flat_map(|h| {
            let spines = c.spines_in_hall(h);
            (0..c.spine_racks_in_hall(h)).map(move |x| (spines - c.spr() * x).min(c.spr()))
        })
        .collect();
    // The cable lengths in use: the panel patch (1.5 m), the 15 m node trunk, row-end patch and
    // frame patch (one parameter set), the row-end trunk.
    let lengths: BTreeSet<u64> = [
        NODE_TRUNK_MM,
        PANEL_PATCH_MM,
        EOR_PATCH_MM,
        TRUNK_MM,
        FRAME_PATCH_MM,
    ]
    .into_iter()
    .collect();
    let mut modules = BTreeMap::from([
        ("design".to_owned(), 1),
        ("hs_asic".to_owned(), 1),
        // A node rack is specialized by its parity (the rack index mod 2) and a computer by its
        // phase (2 parity + node) mod 4, the shuffle in face of its connectors, which make a
        // node's plane membership a property of its term.
        ("hs_compute_rack".to_owned(), 2),
        ("hs_computer".to_owned(), 4),
        ("hs_datacenter".to_owned(), 1),
        ("hs_eor_rack".to_owned(), 1),
        ("hs_eor_tray".to_owned(), eor_trays.len()),
        ("hs_frame".to_owned(), 1),
        ("hs_gpu".to_owned(), 1),
        ("hs_group".to_owned(), 1),
        ("hs_hall".to_owned(), 1),
        ("hs_incidence".to_owned(), 1),
        ("hs_lane_cable".to_owned(), lengths.len()),
        ("hs_leaf".to_owned(), 1),
        ("hs_leaf_rack".to_owned(), 1),
        ("hs_panel_tray".to_owned(), 1),
        ("hs_row".to_owned(), 1),
        ("hs_shuffle".to_owned(), 1),
        ("hs_shuffle2".to_owned(), 1),
        ("hs_spine".to_owned(), 1),
        ("hs_spine_hall".to_owned(), spine_halls.len()),
        ("hs_spine_rack".to_owned(), spine_racks.len()),
        ("hs_switch_tray".to_owned(), 1),
        ("hs_trunk".to_owned(), 1),
    ]);
    if c.multi_floor() {
        modules.insert("hs_floor".to_owned(), 1);
    }
    modules
}

fn assert_specialized_inventory(actual: &BTreeMap<String, usize>, c: &Cfg) {
    assert_eq!(
        actual,
        &expected_specialized_modules(c),
        "reduced hyperscale elaboration must retain every required specialization class"
    );
}

fn assert_exact_specialized_modules(
    modules: &BTreeMap<String, fabric_design::ir::Module>,
    c: &Cfg,
) {
    let mut actual = BTreeMap::<String, usize>::new();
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
    assert_specialized_inventory(&actual, c);
}

#[test]
#[should_panic(expected = "retain every required specialization class")]
fn specialized_module_inventory_rejects_a_missing_class() {
    let c = cfg(2, 1, 1, 2, 2, 0, 128);
    let mut incomplete = expected_specialized_modules(&c);
    incomplete.remove("hs_spine_hall");
    assert_specialized_inventory(&incomplete, &c);
}

/// Components with a specification: every instance but the trunks and the patch groups, which
/// are plain modules (one failure unit each, no specification needed).
fn bound_components(c: &Cfg) -> usize {
    (flat_instances(c) - plain_instances(c)) as usize
}

fn bound_modules(c: &Cfg) -> usize {
    expected_specialized_modules(c).values().sum::<usize>() - 3
}

/// Bindings after a source-free decode share modules of equal content: a specification with the
/// same facts binds once however many parameter sets of its module there were. By specification:
/// the NVLink parts and scopes (gpu, asic, switch tray, incidence, datacenter, hall, row, spine
/// hall, and the floor when scoped), the computer, the leaf and the spine (one each, their cage
/// counts being fixed per build), one cable per length in use, the 4 x 4 and two-face shuffle
/// parts, the frame size in use, the two tray SKUs and the four rack SKUs.
fn restored_bindings(c: &Cfg) -> usize {
    let lengths: BTreeSet<u64> = [
        NODE_TRUNK_MM,
        PANEL_PATCH_MM,
        EOR_PATCH_MM,
        TRUNK_MM,
        FRAME_PATCH_MM,
    ]
    .into_iter()
    .collect();
    let scopes = 5 + usize::from(c.multi_floor()) - 1; // datacenter, hall, row, spine hall (+ floor)
    4 + scopes + 3 + lengths.len() + 2 + 1 + 2 + 4
}

// ---------------------------------------------------------------------------------------------
// The building.

/// The frame of hall `ordinal`: the point of the hall cell's origin in metres and the turn in
/// radians. The hall stands in a slot of the building's 5 x 5 grid of 15,000 by 26,000 mm slots
/// (decisions 29 to 31 and 37): slot (i, j) is (h, 0) for h < 5, (4, h-4) for h < 8, (12-h, 4) for
/// h < 13 and (0, 16-h) above, h the hall's index on its floor, centred at
/// (15000 (i-2), 26000 (j-2)). A hall with i <= 2 is not turned and its origin is the centre less
/// (4800, 9600); one with i >= 3 is turned a half turn and its origin is the centre plus
/// (4800, 9600). Floors are 5 m apart.
fn frame(c: &Cfg, ordinal: usize) -> ([f64; 3], f64) {
    let (floor, slot) = (
        ordinal / c.halls_per_floor(),
        (ordinal % c.halls_per_floor()) as i64,
    );
    assert!(c.halls_per_floor() <= 16, "a floor has 16 slots");
    let (i, j) = match slot {
        0..=4 => (slot, 0),
        5..=7 => (4, slot - 4),
        8..=12 => (12 - slot, 4),
        _ => (0, 16 - slot),
    };
    let (x, z) = (15_000 * (i - 2), 26_000 * (j - 2));
    let (x, z, turn) = if i <= 2 {
        (x - 4_800, z - 9_600, 0.0)
    } else {
        (x + 4_800, z + 9_600, std::f64::consts::PI)
    };
    (
        [x as f64 / 1000.0, floor as f64 * 5.0, z as f64 / 1000.0],
        turn,
    )
}

/// The world position in metres of a point `(x, z)` mm in the frame of hall `ordinal`: the frame
/// turns, then moves.
fn place(c: &Cfg, ordinal: usize, x: usize, z: usize) -> (f64, f64, f64) {
    let (origin, turn) = frame(c, ordinal);
    let (x, z) = (x as f64 / 1000.0, z as f64 / 1000.0);
    (
        origin[0] + x * turn.cos() + z * turn.sin(),
        origin[1],
        origin[2] - x * turn.sin() + z * turn.cos(),
    )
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

/// NVLink incidences (nine trays, two ASIC ordinals), installed optics, elevations, rack
/// coordinates and the hierarchy of the built halls, by formula.
fn inventory_violations(f: &FabricDef, c: &Cfg) -> Vec<String> {
    use fabric_model::schema::NodeKind;
    let mut bad = Vec::new();
    // NVLink: computer port `gl*18 + s*2 + a` (GPU `gl` of the computer, tray `s`, ASIC `a`) to
    // tray `s` port `(slot(computer)*4 + gl)*2 + a`.
    let mut want = BTreeSet::new();
    for ho in 0..c.halls {
        for r in 0..c.rows {
            for k in 0..c.racks {
                let rack = c.node_rack_path(ho, r, k);
                for i in 0..NODES {
                    for gl in 0..4 {
                        for s in 0..9 {
                            for a in 0..2 {
                                let mut ends = [
                                    format!(
                                        "{rack}/computers[{i}]/unit/nvlink{}",
                                        gl * 18 + s * 2 + a
                                    ),
                                    format!(
                                        "{rack}/switches[{s}]/unit/nvlink{}",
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
    if f.computes.len() != c.nodes() || f.computes.iter().any(|d| d.nvlink_ports.len() != 72) {
        bad.push("computers".into());
    }
    // Installed optics: one per NIC cage (4 per computer), one per leaf cage (D) and one per spine
    // cage (PORTS); each cage is one transceiver.
    let mut per_device: BTreeMap<&str, usize> = BTreeMap::new();
    for t in &f.transceivers {
        *per_device
            .entry(t.device_path.as_deref().unwrap_or("?"))
            .or_default() += 1;
    }
    let mut want_optics = 0;
    for d in &f.computes {
        want_optics += 4;
        if per_device.get(d.path.as_str()) != Some(&4) {
            bad.push(format!("optics of {}", d.path));
            break;
        }
    }
    for s in f.switches.iter().filter(|s| s.tier == "leaf") {
        want_optics += c.d();
        if per_device.get(s.path.as_str()) != Some(&c.d()) {
            bad.push(format!("optics of {}", s.path));
            break;
        }
    }
    for s in f.switches.iter().filter(|s| s.tier == "spine") {
        want_optics += c.ports();
        if per_device.get(s.path.as_str()) != Some(&c.ports()) {
            bad.push(format!("optics of {}", s.path));
            break;
        }
    }
    if f.transceivers.len() != 4 * c.nodes() + c.d() * c.leaves() + c.ports() * c.spines()
        || want_optics != f.transceivers.len()
    {
        bad.push(format!("{} optics", f.transceivers.len()));
    }
    // Positions are stored to the millimetre; elevations by rack unit.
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
    let pairs = c.racks / 2;
    for ho in 0..c.halls {
        let hall = c.hall_path(ho);
        for r in 0..c.rows {
            for k in 0..c.racks {
                let rack = c.node_rack_path(ho, r, k);
                at(&rack, place(c, ho, k * 600, r * 2400));
                for i in 0..NODES {
                    elevations.push((format!("{rack}/computers[{i}]/unit"), rack.clone(), i + 1));
                }
                for s in 0..9 {
                    elevations.push((format!("{rack}/switches[{s}]/unit"), rack.clone(), 19 + s));
                }
            }
            for k in 0..4 {
                let rack = format!("{hall}/rows[{r}]/row/leaf_racks[{k}]/rack");
                at(&rack, place(c, ho, (c.racks + k) * 600, r * 2400));
                let height = 2 * pairs + 8;
                for g in 0..2 {
                    let base = 1 + g * height;
                    for j in 0..pairs {
                        elevations.push((
                            format!("{rack}/groups[{g}]/group/panels[{j}]/tray"),
                            rack.clone(),
                            base + 2 * j,
                        ));
                    }
                    for o in 0..4 {
                        elevations.push((
                            format!("{rack}/groups[{g}]/group/leaves[{o}]/leaf"),
                            rack.clone(),
                            base + 2 * pairs + 2 * o,
                        ));
                    }
                }
            }
        }
        // The row-end racks stand after the leaf racks at the same pitch, half of them in each
        // row of the pair.
        for q in 0..c.hp() {
            for e in 0..c.er() {
                let rack = format!("{hall}/pairs[{q}]/racks[{e}]/rack");
                let (col, row) = (e % (c.er() / 2), e / (c.er() / 2));
                at(
                    &rack,
                    place(c, ho, (c.racks + 4 + col) * 600, (2 * q + row) * 2400),
                );
                for x in 0..c.trays_per_eor_rack() {
                    elevations.push((format!("{rack}/trays[{x}]/tray"), rack.clone(), 1 + x));
                }
            }
        }
    }
    // The spine halls: centred on the core on the centre floors; racks in rows of 46.
    for sh in 0..c.spine_halls {
        let racks = c.spine_racks_in_hall(sh);
        let (cols, lines) = (racks.min(46), racks.div_ceil(46));
        let origin = (
            -((cols * 600 / 2) as f64) / 1000.0,
            c.spine_floor(sh) as f64 * 5.0,
            -((lines * 2400 / 2) as f64) / 1000.0,
        );
        let ru = c.frame_units();
        for x in 0..racks {
            let rack = format!("{}/racks[{x}]/rack", c.spine_hall_path(sh));
            at(
                &rack,
                (
                    origin.0 + ((x % 46) * 600) as f64 / 1000.0,
                    origin.1,
                    origin.2 + ((x / 46) * 2400) as f64 / 1000.0,
                ),
            );
            let here = (c.spines_in_hall(sh) - c.spr() * x).min(c.spr());
            for s in 0..here {
                elevations.push((
                    format!("{rack}/spines[{s}]/frame"),
                    rack.clone(),
                    1 + (2 + ru) * s,
                ));
                elevations.push((
                    format!("{rack}/spines[{s}]/spine"),
                    rack.clone(),
                    1 + (2 + ru) * s + ru,
                ));
            }
        }
    }
    let placed = |path: &str, rack: &str, start: usize| {
        f.device_rack_placements
            .get(path)
            .map(|p| (p.rack_path.as_str(), p.start_u as usize))
            == Some((rack, start))
    };
    for (path, rack, start) in elevations {
        if !placed(&path, &rack, start) {
            bad.push(format!("elevation of {path}"));
            break;
        }
    }
    // Hierarchy: floors, compute halls and the spine halls.
    let nodes: HashMap<&str, _> = f
        .graph_hierarchy
        .iter()
        .map(|n| (n.path.as_str(), n))
        .collect();
    for ho in 0..c.halls {
        let hall = c.hall_path(ho);
        if nodes.get(hall.as_str()).map(|n| &n.kind) != Some(&NodeKind::Hall) {
            bad.push(format!("hall node {hall}"));
        }
    }
    for sh in 0..c.spine_halls {
        let spine_hall = c.spine_hall_path(sh);
        if nodes.get(spine_hall.as_str()).map(|n| &n.kind) != Some(&NodeKind::Hall) {
            bad.push(format!("spine hall node {spine_hall}"));
        }
    }
    if c.multi_floor() {
        let floors = f
            .graph_hierarchy
            .iter()
            .filter(|n| n.kind == NodeKind::Floor)
            .count();
        if floors != c.floors {
            bad.push(format!("floors {floors} != {}", c.floors));
        }
    }
    bad
}

/// Counts of the fabric by formula: leaves, spines (each with its ports and frame), lane links,
/// racks, panels by type and the cables by authored name.
fn count_violations(f: &FabricDef, c: &Cfg) -> Vec<String> {
    let mut bad = Vec::new();
    fn expect(bad: &mut Vec<String>, what: &str, got: usize, want: usize) {
        if got != want {
            bad.push(format!("{what}: {got}, want {want}"));
        }
    }
    let by_type = |kind: &str| f.panels.iter().filter(|p| p.panel_type == kind).count();
    let modules = c.halls * c.rows * 4 * 2 * (c.racks / 2) * 9;
    let parts = c.halls * c.hp() * PLANES * c.d();
    expect(
        &mut bad,
        "panels",
        f.panels.len(),
        modules + parts + c.spines(),
    );
    expect(
        &mut bad,
        "4 x 4 modules",
        by_type("hyperscale.shuffle4.v1"),
        modules,
    );
    expect(
        &mut bad,
        "two-face parts",
        by_type("hyperscale.shuffle2.v1"),
        parts,
    );
    expect(
        &mut bad,
        "frames",
        by_type(&format!("hyperscale.frame{}.v1", c.frame_size())),
        c.spines(),
    );
    let ids: BTreeSet<&String> = f
        .connections
        .iter()
        .flat_map(|x| &x.segment_cable_ids)
        .collect();
    let cables = |kinds: &[&str]| {
        ids.iter()
            .filter(|id| kinds.iter().all(|k| id.contains(k)))
            .count()
    };
    expect(
        &mut bad,
        "node cables",
        cables(&["/trunks[", "/cables["]),
        c.node_lanes() / 4,
    );
    expect(
        &mut bad,
        "panel patches",
        cables(&["/panels[", "/patch"]),
        4 * modules,
    );
    expect(
        &mut bad,
        "row-end patches",
        cables(&["/pairs[", "/patches["]),
        2 * parts,
    );
    expect(
        &mut bad,
        "row-end trunks",
        cables(&["/pairs[", "/slots[", "/trunks["]),
        2 * parts,
    );
    expect(
        &mut bad,
        "spine patches",
        cables(&["/spine_halls[", "/faces["]),
        c.spines() * c.faces(),
    );
    let cable_ends =
        c.node_lanes() / 4 + 4 * modules + 2 * parts + 2 * parts + c.spines() * c.faces();
    expect(&mut bad, "cable ends", f.connectors.len(), 2 * cable_ends);
    // Racks: node, leaf, row-end and spine racks.
    let racks_of = |kind: &str| f.racks.iter().filter(|r| r.id.contains(kind)).count();
    expect(
        &mut bad,
        "node racks",
        racks_of("/node_racks["),
        c.halls * c.rows * c.racks,
    );
    expect(
        &mut bad,
        "leaf racks",
        racks_of("/leaf_racks["),
        c.halls * c.rows * 4,
    );
    expect(
        &mut bad,
        "row-end racks",
        racks_of("/pairs["),
        c.halls * c.hp() * c.er(),
    );
    expect(
        &mut bad,
        "spine racks",
        f.racks
            .iter()
            .filter(|r| r.id.starts_with("DC/spine_halls["))
            .count(),
        (0..c.spine_halls).map(|h| c.spine_racks_in_hall(h)).sum(),
    );
    // Switches: leaves, spines (the ports of a spine: its two-face cages), NVLink trays.
    let spines: Vec<_> = f.switches.iter().filter(|s| s.tier == "spine").collect();
    expect(&mut bad, "spines", spines.len(), c.spines());
    expect(
        &mut bad,
        "leaves",
        f.switches.iter().filter(|s| s.tier == "leaf").count(),
        c.leaves(),
    );
    expect(
        &mut bad,
        "NVLink trays",
        f.switches.iter().filter(|s| s.tier == "nvlink").count(),
        c.halls * c.rows * c.racks * 9,
    );
    for s in &spines {
        if s.ports.len() != 8 * c.ports() {
            bad.push(format!("spine ports {}", s.path));
            break;
        }
    }
    // Lane links: node lanes and uplink lanes; every spine face lane carries one.
    let uplinks = f
        .connections
        .iter()
        .filter(|x| x.src_path.contains("/spine/") || x.dst_path.contains("/spine/"))
        .count();
    expect(&mut bad, "uplink lanes", uplinks, c.uplink_lanes());
    expect(
        &mut bad,
        "uplink lanes by spine",
        uplinks,
        c.spines() * c.faces() * 4,
    );
    expect(
        &mut bad,
        "connections",
        f.connections.len(),
        c.node_lanes() + c.uplink_lanes(),
    );
    bad
}

// ---------------------------------------------------------------------------------------------
// Builds.

// These cases are run with separate exact filters for stage-memory measurements.
#[cfg(unix)]
fn native_only_stage_profile(c: Cfg) {
    use std::{collections::HashSet, io::Write, sync::Arc, time::Instant};

    #[derive(Default)]
    struct ByteCount(u64);
    impl Write for ByteCount {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0 += bytes.len() as u64;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    fn bytes(value: &impl serde::Serialize) -> u64 {
        let mut sink = ByteCount::default();
        serde_json::to_writer(&mut sink, value).unwrap();
        sink.0
    }
    fn stage(name: &str, started: Instant, facts: serde_json::Value) {
        // ps reports resident KiB on both supported Unix hosts. Current RSS is
        // observational; allocator retention means dropping a value need not
        // reduce it. High-water RSS includes every preceding stage in this case.
        let output = std::process::Command::new("ps")
            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
            .output()
            .unwrap();
        assert!(output.status.success());
        let rss = String::from_utf8(output.stdout)
            .unwrap()
            .trim()
            .parse::<u64>()
            .unwrap()
            * 1024;
        eprintln!(
            "native_stage_metrics {}",
            serde_json::json!({"stage":name,"seconds":started.elapsed().as_secs_f64(),
                "current_rss_bytes":rss,"process_high_water_bytes":process_high_water_bytes(),
                "facts":facts})
        );
    }
    fn populations(
        fabric: &fabric_model::FabricDef,
        tables: &fabric_engine::model_store::ComponentTables,
        c: &Cfg,
        expected_unique_bindings: usize,
    ) {
        assert_eq!(tables.components.len(), bound_components(c));
        assert_eq!(fabric.computes.len(), c.nodes());
        assert_eq!(fabric.connections.len(), c.node_lanes() + c.uplink_lanes());
        // One site-wide domain per plane.
        assert_eq!(fabric.required_reachability_domains.len(), PLANES);
        assert_eq!(
            fabric
                .internal_topology
                .as_ref()
                .unwrap()
                .logical_links
                .len(),
            c.halls * c.rows * c.racks * 1296
        );
        let unique_bindings = tables.component_bindings.len();
        assert_eq!(
            unique_bindings, expected_unique_bindings,
            "specialized modules must retain the exact shared immutable-binding inventory"
        );
    }

    let count = c.halls * c.rows * c.racks;
    let dir = staged(&c);
    let project_path = dir.path().join("design.v");
    let started = Instant::now();
    let project = fabric_verilog::project::Project::load(&project_path).unwrap();
    let elaborated = fabric_verilog::elaborate::Elaborator::default()
        .elaborate(&project, &Default::default())
        .unwrap();
    // Every instance but the plain modules has a specification: the trays are specified scopes.
    assert_eq!(elaborated.instances.len() as u128, flat_instances(&c));
    assert_exact_specialized_modules(&elaborated.modules, &c);
    stage(
        "elaborated",
        started,
        serde_json::json!({"compute_racks":count,
        "instances":elaborated.instances.len(),"modules":elaborated.modules.len(),
        "module_json_bytes":bytes(&elaborated.modules),"instance_json_bytes":bytes(&elaborated.instances)}),
    );
    drop(elaborated);
    drop(project);
    stage(
        "elaboration_dropped",
        Instant::now(),
        serde_json::json!({"compute_racks":count}),
    );

    let started = Instant::now();
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &project_path,
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let tables = stored.component_tables().unwrap();
    let fabric = stored.fabric().unwrap();
    populations(&fabric, &tables, &c, restored_bindings(&c));
    stage(
        "compiled",
        started,
        serde_json::json!({"compute_racks":count,
        "bound_components":tables.components.len(),"unique_bindings":tables.component_bindings.len(),
        "physical_cables":fabric.connectors.len()/2,
        "logical_lane_connections":fabric.connections.len(),
        "logical_nvlink_relations":fabric.internal_topology.as_ref().unwrap().logical_links.len()}),
    );

    let encoded_bytes =
        std::fs::metadata(archive.path().join(fabric_engine::model_store::MODEL_FILE))
            .unwrap()
            .len();
    stage(
        "encoded_model_and_value_retained",
        started,
        serde_json::json!({"compute_racks":count,"persisted_sqlite_bytes":encoded_bytes}),
    );
    drop(fabric);
    drop(tables);
    drop(stored);
    drop(db);
    dir.close().unwrap();
    assert!(!project_path.exists());
    stage(
        "model_and_sources_dropped",
        Instant::now(),
        serde_json::json!({"compute_racks":count}),
    );

    let started = Instant::now();
    let (_, restored_db) =
        fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let restored_stored = fabric_engine::model_store::physical::load_primary(&restored_db).unwrap();
    fabric_engine::model_store::physical::replay_authored_clauses(&restored_db).unwrap();
    let restored_tables = restored_stored.component_tables().unwrap();
    let restored_fabric = restored_stored.fabric().unwrap();
    populations(
        &restored_fabric,
        &restored_tables,
        &c,
        restored_bindings(&c),
    );
    stage(
        "source_free_decoded",
        started,
        serde_json::json!({"compute_racks":count,"bound_components":restored_tables.components.len(),"unique_bindings":restored_tables.component_bindings.len()}),
    );
}

#[test]
#[cfg(unix)]
fn native_only_eight_rack_stage_profile() {
    // 2 halls x 2 rows x 2 racks.
    native_only_stage_profile(cfg(2, 1, 1, 2, 2, 0, 128));
}

#[test]
#[cfg(unix)]
fn native_only_sixteen_rack_stage_profile() {
    // 2 halls x 2 rows x 4 racks.
    native_only_stage_profile(cfg(2, 1, 1, 2, 4, 0, 128));
}

#[test]
fn datacenter_source_contract_and_native_entry_point() {
    let path = root().join("tests/fixtures/verilog/hyperscale-2gw/design.v");
    assert!(
        path.is_file(),
        "missing faithful native datacenter project: {}",
        path.display()
    );
}

#[test]
fn reduced_project_preserves_source_populations() {
    // One hall, two floors with a floor scope, four floors of one hall each, and a covering of
    // four cells of two row pairs (8 halls on two floors, spine faces 4).
    for c in [
        cfg(2, 1, 1, 2, 2, 0, 128),
        cfg(2, 2, 2, 2, 2, 0, 128),
        cfg(4, 4, 4, 2, 2, 0, 128),
        cfg(8, 2, 2, 2, 2, 0, 4),
    ] {
        let dir = staged(&c);
        let project = fabric_verilog::project::Project::load(dir.path().join("design.v")).unwrap();
        let started = std::time::Instant::now();
        let elaborated = measured_elaborator(dir.path())
            .elaborate(&project, &Default::default())
            .unwrap();
        eprintln!("elaboration_metrics {c:?} seconds={} modules={} instances={} module_json_bytes={} instance_json_bytes={}", started.elapsed().as_secs_f64(), elaborated.modules.len(), elaborated.instances.len(), serde_json::to_vec(&elaborated.modules).unwrap().len(), serde_json::to_vec(&elaborated.instances).unwrap().len());
        if std::env::var_os("COMPUTWIN_MEASURE_YOSYS").is_some() {
            eprintln!(
                "yosys_metrics {}",
                std::fs::read_to_string(dir.path().join("yosys-output-metrics.json")).unwrap()
            );
        }
        for (name, module) in &elaborated.modules {
            for (cell_name, cell) in &module.cells {
                assert!(
                    cell.parameters.is_empty(),
                    "unspecialized {name}/{cell_name} type={} params={:?}",
                    cell.module_type,
                    cell.parameters
                );
            }
        }
        let module_count = elaborated.modules.len();
        assert_eq!(
            elaborated.instances.len() as u128,
            flat_instances(&c),
            "{c:?}"
        );
        assert_exact_specialized_modules(&elaborated.modules, &c);
        drop(elaborated);
        let started = std::time::Instant::now();
        let archive = tempfile::tempdir().unwrap();
        let built = fabric_engine::model_store::physical::build_archive(
            &dir.path().join("design.v"),
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap();
        let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
        let tables = stored.component_tables().unwrap();
        let disclosures = stored.disclosures().unwrap();
        let fabric = stored.fabric().unwrap();
        let unique_bindings = tables.component_bindings.len();
        assert!(
            unique_bindings <= module_count,
            "bindings must share each specialized module's immutable storage"
        );
        assert_eq!(unique_bindings, restored_bindings(&c), "{c:?}");
        eprintln!("compile_metrics {c:?} seconds={} process_high_water_bytes={} bound_components={} unique_bindings={}",started.elapsed().as_secs_f64(),process_high_water_bytes(),tables.components.len(),unique_bindings);
        let count = c.halls * c.rows * c.racks;
        assert_eq!(tables.components.len(), bound_components(&c));
        assert_eq!(fabric.computes.len(), count * NODES);
        assert_eq!(
            fabric
                .internal_topology
                .as_ref()
                .unwrap()
                .logical_links
                .len(),
            count * 1296
        );
        // One site-wide domain per plane (the datacenter holds the terminals of several children).
        assert_eq!(fabric.required_reachability_domains.len(), PLANES);
        // The lane connections: node lanes (trunk cable and panel patch: two segments) and uplink
        // lanes (row-end patch, trunk and frame patch: three segments).
        let segments = |n: usize| {
            fabric
                .connections
                .iter()
                .filter(|x| x.segment_cable_ids.len() == n)
                .count()
        };
        assert_eq!(segments(2), c.node_lanes());
        assert_eq!(segments(3), c.uplink_lanes());
        assert_eq!(fabric.connections.len(), c.node_lanes() + c.uplink_lanes());
        assert!(disclosures.power_budgets.is_empty());
        // The lane links equal the closed form, node side and uplink side.
        assert_eq!(node_lanes(&c, &fabric), expected_node_lanes(&c), "{c:?}");
        assert_eq!(up_lanes(&c, &fabric), expected_up_lanes(&c), "{c:?}");
        let counts = count_violations(&fabric, &c);
        assert!(counts.is_empty(), "{c:?}: {counts:#?}");
        let inventory = inventory_violations(&fabric, &c);
        assert!(
            inventory.is_empty(),
            "{c:?}: {:#?}",
            &inventory[..inventory.len().min(8)]
        );
        let sqlite_path = archive.path().join(fabric_engine::model_store::MODEL_FILE);
        eprintln!(
            "persisted_metrics {c:?} sqlite_bytes={}",
            std::fs::metadata(&sqlite_path).unwrap().len()
        );
        fabric_engine::model_store::physical::replay_authored_clauses(&db).unwrap();
        let replay = tempfile::tempdir().unwrap();
        let rebuilt = fabric_engine::model_store::physical::rebuild_matching(
            &dir.path().join("design.v"),
            replay.path(),
            Default::default(),
            &built.seal,
        )
        .unwrap();
        assert_eq!(rebuilt, built.seal);
        if c.halls == 2 && c.floors == 1 {
            // A permutation of the 9 shuffle modules of a leaf panel keeps every population and
            // moves lanes: the closed form must reject it.
            let path = dir.path().join("design.v");
            let original = std::fs::read_to_string(&path).unwrap();
            let mutated = original.replace(
                "hs_shuffle part(.front(rear[m*16+:16]),.back(back));",
                "hs_shuffle part(.front(rear[((m+1)%9)*16+:16]),.back(back));",
            );
            assert_ne!(mutated, original);
            std::fs::write(&path, mutated).unwrap();
            let changed_archive = tempfile::tempdir().unwrap();
            fabric_engine::model_store::physical::build_archive(
                &dir.path().join("design.v"),
                changed_archive.path(),
                Default::default(),
                false,
            )
            .unwrap();
            let (_, changed_db) =
                fabric_engine::model_store::physical::open_archive(changed_archive.path()).unwrap();
            let changed_fabric = fabric_engine::model_store::physical::load_primary(&changed_db)
                .unwrap()
                .fabric()
                .unwrap();
            assert_eq!(changed_fabric.connections.len(), fabric.connections.len());
            assert_eq!(changed_fabric.connectors.len(), fabric.connectors.len());
            assert_ne!(
                node_lanes(&c, &changed_fabric),
                expected_node_lanes(&c),
                "the panel-module permutation must be detected despite equal populations"
            );
            assert_eq!(
                up_lanes(&c, &changed_fabric),
                expected_up_lanes(&c),
                "the uplink side is untouched by a node-side permutation"
            );
            std::fs::write(&path, original).unwrap();
            let path = dir.path().join("constraints.tcl");
            let original = std::fs::read_to_string(&path).unwrap();
            let mutated = original.replace(
                "set_property RT_REACHABILITY_TERMINALS $pins [get_domains plane$P]",
                "if {$P != 3} {set_property RT_REACHABILITY_TERMINALS $pins [get_domains plane$P]}",
            );
            assert_ne!(mutated, original);
            std::fs::write(&path, mutated).unwrap();
            let err_out = tempfile::tempdir().unwrap();
            let error = fabric_engine::model_store::physical::build_archive(
                &dir.path().join("design.v"),
                err_out.path(),
                Default::default(),
                false,
            )
            .err()
            .unwrap();
            assert!(format!("{error:#}").contains("domain"), "{error:#}");
        }
    }
}

/// Cardinalities of the fabric by formula: the counts of parts, cables, racks, spines and frames
/// of a built model are closed forms of the dimensions (the replacement of the shuffle shelves,
/// breakout cassettes and chassis spines of the lane-shuffled fixture, none of which exist now).
/// The lane mapping itself is proved in `verilog_hyperscale_fabric.rs`.
#[test]
fn fabric_cardinalities_follow_the_formulas() {
    // One, two and four spine halls; 2 and 4 racks per row; a covering of cells.
    for c in [
        cfg(2, 1, 1, 2, 2, 0, 128),
        cfg(2, 2, 2, 2, 2, 0, 128),
        cfg(4, 4, 4, 2, 2, 0, 128),
        cfg(4, 2, 2, 2, 4, 0, 128),
        cfg(8, 2, 2, 2, 2, 0, 4),
    ] {
        let dir = staged(&c);
        let archive = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            &dir.path().join("design.v"),
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap();
        let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let fabric = fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        let counts = count_violations(&fabric, &c);
        assert!(counts.is_empty(), "{c:?}: {counts:#?}");
    }
}

/// Deliberately wrong models: each must be flagged by the count and inventory analyses.
#[test]
fn wrong_models_are_rejected_by_the_counts_and_the_inventory() {
    let c = cfg(2, 1, 1, 2, 2, 0, 128);
    let dir = staged(&c);
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let fabric = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    let good = &fabric;
    assert!(count_violations(good, &c).is_empty());
    assert!(inventory_violations(good, &c).is_empty());
    let mut fewer_lanes = good.clone();
    fewer_lanes.connections.pop();
    assert!(
        !count_violations(&fewer_lanes, &c).is_empty(),
        "a missing lane link"
    );
    let mut no_optic = good.clone();
    no_optic.transceivers.pop();
    assert!(
        !inventory_violations(&no_optic, &c).is_empty(),
        "a missing optic"
    );
    let mut no_spine = good.clone();
    let at = no_spine
        .switches
        .iter()
        .position(|s| s.tier == "spine")
        .unwrap();
    no_spine.switches.remove(at);
    assert!(
        !count_violations(&no_spine, &c).is_empty(),
        "a missing spine"
    );
    let mut moved = good.clone();
    let rack = moved
        .device_rack_placements
        .keys()
        .find(|p| p.contains("/computers[3]/"))
        .unwrap()
        .clone();
    moved.device_rack_placements.get_mut(&rack).unwrap().start_u += 1;
    assert!(
        !inventory_violations(&moved, &c).is_empty(),
        "a moved elevation"
    );
    let mut wrong_spine_end = good.clone();
    let up: Vec<usize> = (0..wrong_spine_end.connections.len())
        .filter(|i| wrong_spine_end.connections[*i].dst_path.contains("/spine/"))
        .take(2)
        .collect();
    let end = wrong_spine_end.connections[up[0]].dst_path.clone();
    wrong_spine_end.connections[up[0]].dst_path =
        wrong_spine_end.connections[up[1]].dst_path.clone();
    wrong_spine_end.connections[up[1]].dst_path = end;
    assert_ne!(
        up_lanes(&c, &wrong_spine_end),
        expected_up_lanes(&c),
        "two spine ends swapped"
    );
}

/// A leaf panel is a full 9-module tray and every leaf face is cabled: there are no spare
/// positions (the replacement of the manufactured leaf-panel capacity and its spares of the
/// former fixture): `D = 9 RACKS / 2` down faces of four lanes per leaf are exactly the
/// `RACKS / 2` trays' 36 modules-faces each.
#[test]
fn every_leaf_face_is_cabled_and_every_panel_tray_is_full() {
    for racks in [2, 4] {
        let c = cfg(1, 1, 1, 2, racks, 0, 128);
        let dir = staged(&c);
        let archive = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            &dir.path().join("design.v"),
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap();
        let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let fabric = fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        let nodes = node_lanes(&c, &fabric);
        let mut faces: BTreeMap<(usize, usize, usize, usize), BTreeSet<usize>> = BTreeMap::new();
        for l in &nodes {
            faces
                .entry((l.row, l.leaf_rack, l.group, l.leaf))
                .or_default()
                .insert(l.leaf_face);
        }
        assert_eq!(faces.len(), c.rows * PLANES);
        assert!(faces
            .values()
            .all(|f| *f == (0..c.d()).collect::<BTreeSet<_>>()));
        // Modules per tray: 9, positions in use = 36 per tray.
        let mut per_tray: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for p in fabric
            .panels
            .iter()
            .filter(|p| p.panel_type == "hyperscale.shuffle4.v1")
        {
            let (tray, module) = p.id.rsplit_once("/slots[").unwrap();
            per_tray
                .entry(tray.to_owned())
                .or_default()
                .insert(module.to_owned());
        }
        assert_eq!(per_tray.len(), c.rows * 4 * 2 * (c.racks / 2));
        assert!(per_tray.values().all(|m| m.len() == MODULES));
    }
}

/// RT-ARCH-127 scale argument: the compute halls of a built model differ only by their identity.
/// Everything inside a hall (every node lane, NVLink incidence and the hall's share of each plane
/// domain) lies within one hall, and rewriting the hall path to a placeholder makes the halls'
/// wiring identical; a hall's uplink lanes differ only by the hall's offset in the datacenter-wide
/// row-pair index (spine face `64 slot + e` for the pair at offset `e` of its cell). Each plane
/// domain spans every hall.
#[test]
fn the_halls_differ_only_by_identity() {
    // Four halls of one row pair each, one per floor: the plane fits one spine, so the face of a
    // pair is its datacenter-wide index and a hall's uplink lanes differ by the face alone.
    let c = cfg(4, 4, 4, 2, 2, 0, 128);
    let dir = staged(&c);
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let fabric = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    let f = &fabric;
    let halls: Vec<String> = (0..c.halls).map(|i| c.hall_path(i)).collect();
    let hall_of_path = |path: &str| {
        halls
            .iter()
            .position(|hall| path.starts_with(&format!("{hall}/")))
    };
    let normalize = |path: &str, hall: &str| path.replacen(hall, "HALL", 1);
    let mut cables: Vec<BTreeSet<(String, String, u64)>> = vec![BTreeSet::new(); c.halls];
    let mut lanes: Vec<BTreeSet<(String, String, u64)>> = vec![BTreeSet::new(); c.halls];
    for x in &f.connections {
        let (a, b) = (hall_of_path(&x.src_path), hall_of_path(&x.dst_path));
        let length = x.length_nm.unwrap().nm();
        if x.src_path.contains("/spine_halls[") || x.dst_path.contains("/spine_halls[") {
            // An uplink lane: a leaf of one hall to a spine face; the face loses the hall's
            // offset in the row-pair index (the plane fits one spine: face w = hall * HP + q).
            let (leaf, spine) = if a.is_some() {
                (&x.src_path, &x.dst_path)
            } else {
                (&x.dst_path, &x.src_path)
            };
            let hall = hall_of_path(leaf).expect("an uplink lane starts in a compute hall");
            let (device, terminal) = split(spine);
            let (face, lane) = terminal[1..].split_once('_').unwrap();
            let face: usize = face.parse().unwrap();
            lanes[hall].insert((
                normalize(leaf, &halls[hall]),
                format!("{device}/s{}_{lane}", face - hall * c.hp()),
                length,
            ));
            continue;
        }
        assert!(a.is_some() && a == b, "{} crosses halls", x.src_path);
        let hall = &halls[a.unwrap()];
        let (p, q) = {
            let (s, d) = (normalize(&x.src_path, hall), normalize(&x.dst_path, hall));
            if s <= d {
                (s, d)
            } else {
                (d, s)
            }
        };
        cables[a.unwrap()].insert((p, q, length));
    }
    let mut nvlinks: Vec<BTreeSet<[String; 2]>> = vec![BTreeSet::new(); c.halls];
    for l in f.internal_topology.as_ref().unwrap().logical_links.iter() {
        let (from, to) = (l.from_port.to_string(), l.to_port.to_string());
        let hall = hall_of_path(&from).expect("NVLink inside a hall");
        assert_eq!(hall_of_path(&to), Some(hall));
        let mut ends = [normalize(&from, &halls[hall]), normalize(&to, &halls[hall])];
        ends.sort();
        nvlinks[hall].insert(ends);
    }
    // The site-wide plane domains: each holds the same normalized share from every hall.
    let mut shares: Vec<Vec<BTreeSet<String>>> = vec![Vec::new(); c.halls];
    assert_eq!(
        f.required_reachability_domains.len(),
        PLANES,
        "32 plane domains"
    );
    for members in f.required_reachability_domains.values() {
        let mut share: Vec<BTreeSet<String>> = vec![BTreeSet::new(); c.halls];
        for m in members {
            let hall = hall_of_path(m).expect("a domain member inside a hall");
            share[hall].insert(normalize(m, &halls[hall]));
        }
        for (hall, s) in share.into_iter().enumerate() {
            assert!(!s.is_empty(), "a plane domain spans every hall");
            shares[hall].push(s);
        }
    }
    for hall in 0..c.halls {
        shares[hall].sort();
    }
    for hall in 1..c.halls {
        assert_eq!(
            cables[hall], cables[0],
            "hall {hall} cables differ beyond identity"
        );
        assert_eq!(
            lanes[hall].len(),
            lanes[0].len(),
            "hall {hall} uplink lane count differs"
        );
        assert_eq!(
            nvlinks[hall], nvlinks[0],
            "hall {hall} NVLink differs beyond identity"
        );
        assert_eq!(
            shares[hall], shares[0],
            "hall {hall} domains differ beyond identity"
        );
    }
    // Every connection inside a hall is a node lane; the uplink lanes are shared out evenly.
    assert_eq!(cables[0].len(), c.node_lanes() / c.halls);
    assert_eq!(lanes[0].len(), c.uplink_lanes() / c.halls);
    // A hall that differs beyond identity is detected: one cable moved to another hall's port.
    let mut moved = f.clone();
    // A node lane is a connection with a computer terminal at one end and a leaf at the other.
    let inside = |x: &fabric_model::ConnectionDef| node_lane_of(&c, x).is_some();
    let idx = moved
        .connections
        .iter()
        .position(|x| inside(x) && hall_of_path(&x.src_path) == Some(0))
        .unwrap();
    let other = moved
        .connections
        .iter()
        .find(|x| inside(x) && hall_of_path(&x.src_path) == Some(1))
        .unwrap()
        .dst_path
        .clone();
    moved.connections[idx].dst_path = other;
    let crosses = moved.connections.iter().any(|x| {
        !x.dst_path.contains("/spine_halls[")
            && !x.src_path.contains("/spine_halls[")
            && hall_of_path(&x.src_path) != hall_of_path(&x.dst_path)
    });
    assert!(crosses, "the mutation creates a cable between halls");
}

/// One authored hall (8 rows of 10 node racks, one spine hall) built flat from the fixture's own
/// defaults for the hall, its populations by formula and its persisted model reopened without
/// sources. Run explicitly (one flat hall is about 130 s and 10 GB).
#[test]
#[ignore = "one full authored hall (8 rows x 10 racks, HALLS=1 FLOORS=1) built flat with 645,120 NVLink relations; run explicitly with --release"]
fn pinned_structure_one_authored_hall_preserves_original_facts() {
    let c = cfg(1, 1, 1, 8, 10, 1, 128);
    let dir = staged(&c);
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    dir.close().unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    fabric_engine::model_store::physical::replay_authored_clauses(&db).unwrap();
    let tables = stored.component_tables().unwrap();
    let fabric = stored.fabric().unwrap();
    assert_eq!(tables.components.len(), bound_components(&c));
    assert_eq!(fabric.computes.len(), c.nodes());
    assert_eq!(fabric.connections.len(), c.node_lanes() + c.uplink_lanes());
    assert_eq!(
        fabric
            .internal_topology
            .as_ref()
            .unwrap()
            .logical_links
            .len(),
        c.halls * c.rows * c.racks * 1296
    );
    let counts = count_violations(&fabric, &c);
    assert!(counts.is_empty(), "{counts:#?}");
    let inventory = inventory_violations(&fabric, &c);
    assert!(
        inventory.is_empty(),
        "{:#?}",
        &inventory[..inventory.len().min(8)]
    );
}

/// The datacenter at one rack per row is gone with the 16-rack rows: the smallest building of
/// the new design is two racks per row. Sixteen halls on one floor and four spine halls need four
/// floors; this compiles the smallest admitted building with its floors, 16 halls on 4 floors of
/// 4, two rows of two racks each, with the covering spine faces of 8, against the formulas.
#[test]
fn full_floor_and_hall_count_at_two_racks_per_row_preserves_source() {
    let c = cfg(16, 4, 4, 2, 2, 0, 8);
    let dir = staged(&c);
    let path = dir.path().join("design.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["resource_budgets"] = serde_json::json!({
        "elaboration_seconds": 600,
        "constraint_seconds": 1800,
        "constraint_memory_bytes": 8_589_934_592u64,
        "constraint_commands": 50_000_000,
        "constraint_output_bytes": 1_073_741_824,
        "resolution_seconds": 7200,
    });
    std::fs::write(&path, manifest.to_string()).unwrap();
    let started = std::time::Instant::now();
    let archive = tempfile::tempdir().unwrap();
    let built = fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let fabric = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    eprintln!(
        "compile_metrics {c:?} seconds={} process_high_water_bytes={}",
        started.elapsed().as_secs_f64(),
        process_high_water_bytes()
    );
    assert_eq!(fabric.computes.len(), c.nodes());
    assert_eq!(fabric.required_reachability_domains.len(), PLANES);
    let counts = count_violations(&fabric, &c);
    assert!(counts.is_empty(), "{counts:#?}");
    let inventory = inventory_violations(&fabric, &c);
    assert!(
        inventory.is_empty(),
        "{:#?}",
        &inventory[..inventory.len().min(8)]
    );
    drop(fabric);
    let replay = tempfile::tempdir().unwrap();
    let rebuilt = fabric_engine::model_store::physical::rebuild_matching(
        &dir.path().join("design.v"),
        replay.path(),
        Default::default(),
        &built.seal,
    )
    .unwrap();
    assert_eq!(rebuilt, built.seal);
    let (_, reopened_db) =
        fabric_engine::model_store::physical::open_archive(replay.path()).unwrap();
    let reopened_fabric = fabric_engine::model_store::physical::load_primary(&reopened_db)
        .unwrap()
        .fabric()
        .unwrap();
    assert!(count_violations(&reopened_fabric, &c).is_empty());
}
