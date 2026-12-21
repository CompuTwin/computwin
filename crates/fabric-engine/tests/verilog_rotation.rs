#![cfg(feature = "verilog")]
//! RT-ARCH-814 step 4b.3c: `RT_ROTATION_DEG`, a turn about the vertical axis on a placement frame.
//!
//! Oracle: coordinates and spans computed by hand from the authored values. The panel-racks
//! fixture has a source rack at the origin and a destination rack at (X, 0, 0), both 600 x 1000 x
//! 2000 mm, in a row whose racks face +z. A turn is counter-clockwise seen from above, so +x goes
//! to -z and +z goes to +x. The destination rack turned by 90 degrees therefore faces +x, and its
//! front ports, which sit at x = -45 + 30 i mm to the right of the face center when seen from
//! outside, sit in the plane x = X + 500 mm (half the depth from the center) at z = 45 - 30 i
//! (the viewer of a +x face looks along -x and its right hand is -z). The source ends are
//! unchanged: (45 - 30 i, 198.9, -500). The destination panel sits at U5 (287.8 mm up).
use crate::phys::{self, PhysicalTestBuild};
use fabric_engine::{
    model_store::{physical, MODEL_FILE},
    verilog_resolution::ResolutionFailure,
};
use fabric_model::face_geometry::RackFacing;
use fabric_model::optical::ConstraintMode;
use fabric_model::Length;
use serde_json::{json, Value};
use std::{fs, path::Path};

const DST: &str = "DC/HALL/ROW_0/DST_RACK";
const MM: i128 = 1_000_000;

fn edit_json(path: &Path, edit: impl FnOnce(&mut Value)) {
    let mut value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    edit(&mut value);
    fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}

fn millimeters(value: u64) -> Value {
    json!({"value":{"literal":value},"unit":"millimeters"})
}

/// The panel-racks fixture with face geometry, the destination rack at (10000, 0, 0), the trunk
/// stock `stock` mm and `extra` appended to the constraints.
fn setup(stock: u64, extra: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/panel-racks");
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), dir.path().join(entry.file_name())).unwrap();
    }
    edit_json(&dir.path().join("devices.json"), |specs| {
        let ports = |face: &str, prefix: &str| {
            json!({"face": face,
                "terminals": (0..4).map(|i| format!("{prefix}{i}")).collect::<Vec<_>>(),
                "x_mm": "-45", "y_mm": "10", "x_pitch_mm": "30"})
        };
        for c in specs["components"].as_array_mut().unwrap() {
            match c["id"].as_str().unwrap() {
                "pr.src_rack.v1" | "pr.dst_rack.v1" => {
                    c["facts"]["width"] = millimeters(600);
                    c["facts"]["depth"] = millimeters(1000);
                    c["facts"]["height"] = millimeters(2000);
                    c["rack_geometry"] = json!({"u_pitch_mm": "44.45", "u_origin_mm": "100"});
                }
                "pr.trunk.v1" => c["facts"]["length"] = millimeters(stock),
                "pr.row.v1" => c["rack_facing"] = json!("+z"),
                "pr.panel.v1" => {
                    c["port_geometry"] = json!([ports("front", "f"), ports("rear", "b")]);
                }
                _ => {}
            }
        }
    });
    let path = dir.path().join("constraints.tcl");
    let script = fs::read_to_string(&path).unwrap().replace(
        "RT_POSITION_MM {1000 0 0} [get_cells $row/DST_RACK]",
        "RT_POSITION_MM {10000 0 0} [get_cells $row/DST_RACK]",
    );
    fs::write(path, format!("{script}{extra}")).unwrap();
    dir
}

/// The rack rows and units every script of this file keeps.
const MEMBERSHIP: &str = "set row DC/HALL/ROW_0\n\
    set_property RT_ROW [get_cells $row] [get_cells $row/SRC_RACK]\n\
    set_property RT_ROW [get_cells $row] [get_cells $row/DST_RACK]\n\
    set_property RT_RACK_U 1 [get_cells $row/SRC_RACK/sw]\n\
    set_property RT_RACK_U 3 [get_cells $row/SRC_RACK/pp1]\n\
    set_property RT_RACK_U 1 [get_cells $row/DST_RACK/node0]\n\
    set_property RT_RACK_U 3 [get_cells $row/DST_RACK/node1]\n\
    set_property RT_RACK_U 5 [get_cells $row/DST_RACK/pp1]\n";

/// The fixture with `script` as its whole constraint script (and `MEMBERSHIP`).
fn scripted(script: &str) -> tempfile::TempDir {
    let dir = setup(100_000, "");
    fs::write(
        dir.path().join("constraints.tcl"),
        format!("{MEMBERSHIP}{script}"),
    )
    .unwrap();
    dir
}

/// The exact straight-line span of trunk `i` in nanometers rounded up, from the hand-derived end
/// points: the source end (45 - 30 i, 198.9, -500) and the destination end of the destination
/// rack turned by `quarters` quarter turns at (10000, 0, 0).
fn span_nm(i: i128, quarters: u32) -> u128 {
    let src = [(45 - 30 * i) * MM, 198_900_000, -500 * MM];
    let right = -45 + 30 * i; // to the viewer's right on the front face
                              // Facing +z, the face plane is z = +500 and right is +x; each quarter turn takes
                              // (out, right) = ((0, 1), (1, 0)) to ((1, 0), (0, -1)), then ((0, -1), (-1, 0)), ...
    let (out, side) = match quarters % 4 {
        0 => ((0, 1), (1, 0)),
        1 => ((1, 0), (0, -1)),
        2 => ((0, -1), (-1, 0)),
        _ => ((-1, 0), (0, 1)),
    };
    let dst = [
        10_000 * MM + out.0 * 500 * MM + side.0 * right * MM,
        287_800_000,
        out.1 * 500 * MM + side.1 * right * MM,
    ];
    let d: i128 = (0..3).map(|a| (dst[a] - src[a]).pow(2)).sum();
    let d = d as u128;
    let root = d.isqrt();
    if root * root == d {
        root
    } else {
        root + 1
    }
}

fn stock_for(span_nm: u128) -> u64 {
    (span_nm.div_ceil(10 * MM as u128) * 10) as u64
}

fn compile(dir: &tempfile::TempDir) -> anyhow::Result<PhysicalTestBuild> {
    phys::build(&dir.path().join("design.v"))
}

#[test]
fn a_quarter_turn_turns_the_facing_the_rotation_and_the_derived_connector_positions() {
    for quarters in [0u32, 1, 2, 3] {
        let degrees = [0, 90, 180, 270][quarters as usize];
        let far = (0..4).max_by_key(|&i| span_nm(i, quarters)).unwrap();
        // A half turn makes every trunk the same length, so only the length is unique.
        let unique = (0..4)
            .filter(|&i| i != far)
            .all(|i| span_nm(i, quarters) < span_nm(far, quarters));
        let enough = stock_for(span_nm(far, quarters));
        let almost = enough - 10;
        let turn = format!("set_property RT_ROTATION_DEG {degrees} [get_cells $row/DST_RACK]\n");
        let dir = setup(enough, &turn);
        let compiled = compile(&dir).unwrap_or_else(|e| panic!("{degrees}: {e:#}"));
        let rack = compiled.fabric.racks.iter().find(|r| r.id == DST).unwrap();
        // The turn, the facing (the row's +z, turned) and the position; the envelope is the
        // rack's own and does not turn.
        assert_eq!(
            rack.rotation_udeg,
            (degrees != 0).then_some(degrees * 1_000_000),
            "{degrees}"
        );
        let facing = compiled.fabric.rack_face_geometry[DST].facing;
        let want = [
            RackFacing::PlusZ,
            RackFacing::PlusX,
            RackFacing::MinusZ,
            RackFacing::MinusX,
        ][quarters as usize];
        assert_eq!(facing, want, "{degrees}");
        let position = rack.position_3d.unwrap();
        assert_eq!((position.x, position.y, position.z), (10.0, 0.0, 0.0));
        let envelope = rack.envelope_mm.unwrap();
        assert_eq!(
            (envelope.width_mm.get(), envelope.depth_mm.get()),
            (600, 1000)
        );
        // The source rack has no turn and keeps its facing.
        assert_eq!(
            compiled.fabric.rack_face_geometry["DC/HALL/ROW_0/SRC_RACK"].facing,
            RackFacing::PlusZ
        );
        // The derived connector positions are the turned ones: the exact stock separates the trunks.
        let (_, reload) = compiled.reopen().unwrap();
        assert_eq!(
            reload.fabric.rack_face_geometry,
            compiled.fabric.rack_face_geometry
        );
        let rejected = match compile(&setup(almost, &turn)) {
            Ok(_) => panic!("{degrees}: stock below the turned span must reject"),
            Err(error) => error,
        };
        assert!(
            matches!(
                rejected.downcast_ref::<ResolutionFailure>(),
                Some(ResolutionFailure::Infeasible(_))
            ),
            "{degrees}: {rejected:#}"
        );
        let message = format!("{rejected:#}");
        if unique {
            assert!(
                message.contains(&format!("trunks[{far}]")),
                "{degrees}: {message}"
            );
        }
        let span = Length::from_nm(span_nm(far, quarters) as u64).to_string();
        assert!(message.contains(&span), "{degrees}: {span} in {message}");
    }
}

#[test]
fn the_turn_of_a_rack_is_part_of_the_persisted_claim() {
    let dir = setup(
        stock_for(span_nm(3, 1)),
        "set_property RT_ROTATION_DEG 90 [get_cells $row/DST_RACK]\n",
    );
    let entry = dir.path().join("design.v");
    let compiled = compile(&dir).unwrap();
    compiled.assert_round_trip();
    for mutation in ["rotation", "facing", "no_rotation"] {
        let copy = compiled.clone_archive();
        {
            let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            let changed = match mutation {
                "rotation" => db
                    .execute(
                        "UPDATE physical_fact SET value = replace(value, '90000000', '180000000') WHERE collection = 'placement_frames' AND value LIKE '%90000000%'",
                        [],
                    )
                    .unwrap(),
                "facing" => db
                    .execute(
                        "UPDATE physical_fact SET value = json_set(value, '$.facing', '-z') WHERE collection = 'rack_face_geometry'",
                        [],
                    )
                    .unwrap(),
                _ => db
                    .execute(
                        "DELETE FROM physical_fact WHERE collection = 'placement_frames' AND value LIKE '%90000000%'",
                        [],
                    )
                    .unwrap(),
            };
            assert!(changed > 0, "{mutation} matched 0 SQLite rows");
        }
        assert!(
            physical::open_archive(copy.path()).is_err(),
            "unresealed {mutation} was accepted"
        );
        let forged_seal = phys::reseal(copy.path());
        let loaded = physical::open_archive(copy.path())
            .and_then(|(_, db)| physical::load_for_graph(&db))
            .and_then(|s| s.flat_view());
        if loaded.is_ok() {
            let replay = tempfile::tempdir().unwrap();
            assert!(
                physical::rebuild_matching(
                    &entry,
                    replay.path(),
                    ConstraintMode::Strict,
                    &forged_seal
                )
                .is_err(),
                "resealed {mutation} was accepted"
            );
        }
    }
}

#[test]
fn a_rotation_alone_places_a_rack_at_its_frame_origin() {
    // A rack that is turned and given no position is placed at the origin of its block: the
    // offset of its frame is zero.
    let dir = scripted("set_property RT_ROTATION_DEG -90 [get_cells $row/SRC_RACK]\n");
    let compiled = compile(&dir).unwrap();
    let src = compiled
        .fabric
        .racks
        .iter()
        .find(|r| r.id.ends_with("SRC_RACK"))
        .unwrap();
    assert_eq!(src.rotation_udeg, Some(270_000_000));
    let position = src.position_3d.unwrap();
    assert_eq!((position.x, position.y, position.z), (0.0, 0.0, 0.0));
    assert_eq!(
        compiled.fabric.rack_face_geometry[&src.id].facing,
        RackFacing::MinusX
    );
    // The other rack has no frame: no position, no turn.
    let dst = compiled.fabric.racks.iter().find(|r| r.id == DST).unwrap();
    assert!(dst.position_3d.is_none() && dst.rotation_udeg.is_none());
}

#[test]
fn an_arbitrary_angle_turns_positions_but_not_authored_face_geometry() {
    // 30 degrees on a frame above positioned racks with no facing: allowed; the positions are
    // the closed forms, rounded once.
    let dir = setup(100_000, "");
    // Remove the facing so no face geometry is authored, and turn the row by 30 degrees.
    edit_json(&dir.path().join("devices.json"), |specs| {
        for c in specs["components"].as_array_mut().unwrap() {
            if c["id"] == "pr.row.v1" {
                c.as_object_mut().unwrap().remove("rack_facing");
            }
        }
    });
    let script = format!(
        "{MEMBERSHIP}\
         set_property RT_POSITION_MM {{1000 0 2000}} [get_cells $row]\n\
         set_property RT_ROTATION_DEG 30 [get_cells $row]\n\
         current_block pr_row {{\n\
             set_property RT_POSITION_MM {{1001 5 0}} [get_cells DST_RACK]\n\
             set_property RT_POSITION_MM {{0 0 0}} [get_cells SRC_RACK]\n\
         }}\n"
    );
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    let compiled = compile(&dir).unwrap();
    let rack = |name: &str| {
        compiled
            .fabric
            .racks
            .iter()
            .find(|r| r.id.ends_with(name))
            .unwrap()
    };
    // DST: row at (1000, 0, 2000) turned 30; the rack at (1001, 5, 0) in the row's frame:
    // x = 1000 + 1001 cos 30 = 1000 + 866.88 = 1866.88 -> 1867 (not a tie);
    // z = 2000 - 1001 sin 30 = 2000 - 500.5 = 1499.5 -> 1500 (a tie, away from zero).
    let dst = rack("DST_RACK").position_3d.unwrap();
    assert_eq!((dst.x, dst.y, dst.z), (1.867, 0.005, 1.5));
    assert_eq!(rack("DST_RACK").rotation_udeg, Some(30_000_000));
    let src = rack("SRC_RACK").position_3d.unwrap();
    assert_eq!((src.x, src.y, src.z), (1.0, 0.0, 2.0));
    // The persisted claim reloads.
    compiled.assert_round_trip();
}

fn refusal(script: &str) -> String {
    match compile(&scripted(script)) {
        Ok(_) => panic!("the turn was accepted: {script}"),
        Err(error) => format!("{error:#}"),
    }
}

#[test]
fn an_arbitrary_angle_above_authored_face_geometry_is_refused() {
    let message = refusal(
        "set_property RT_POSITION_MM {0 0 0} [get_cells $row/DST_RACK]\n\
         set_property RT_ROTATION_DEG 30 [get_cells $row/DST_RACK]\n",
    );
    for needle in [
        "only quarter turns are supported above authored face geometry",
        DST,
        "30",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
    // A frame above the rack, written in a block, is the frame the message names.
    let message = refusal(
        "set_property RT_ROTATION_DEG 45 [get_cells DC/HALL]\n\
         current_block pr_row { set_property RT_POSITION_MM {1000 0 0} [get_cells DST_RACK] }\n",
    );
    for needle in [
        "only quarter turns are supported above authored face geometry",
        "frame DC/HALL",
        DST,
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
}

#[test]
fn two_blocks_rotating_one_cell_and_bad_angles_are_refused() {
    let message = refusal(
        "current_block pr_row { set_property RT_ROTATION_DEG 90 [get_cells DST_RACK] }\n\
         current_block pr_hall { set_property RT_ROTATION_DEG 90 [get_cells ROW_0/DST_RACK] }\n",
    );
    assert!(message.contains("RT_ROTATION_DEG"), "{message}");
    assert!(message.to_lowercase().contains("conflict"), "{message}");
    let message = refusal(
        "set_property RT_ROTATION_DEG 90 [get_cells $row/DST_RACK]\n\
         set_property RT_ROTATION_DEG 180 [get_cells $row/DST_RACK]\n",
    );
    assert!(message.to_lowercase().contains("conflict"), "{message}");
    let message = refusal("set_property RT_ROTATION_DEG 90.0000001 [get_cells $row/DST_RACK]\n");
    assert!(message.contains("micro-degree"), "{message}");
    let message = refusal("set_property RT_ROTATION_DEG 361 [get_cells $row/DST_RACK]\n");
    assert!(message.contains("-360..360"), "{message}");
}

/// The `direct` fixture wrapped in a datacenter site, with authored connector positions.
fn site(script: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let path = dir.path().join("design.v");
    let design = fs::read_to_string(&path).unwrap().replace(
        "module design;",
        "(* rt_spec = \"example.site.v1\" *) module site;",
    );
    fs::write(
        path,
        format!("{design}\nmodule design; site site(); endmodule\n"),
    )
    .unwrap();
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    specs["components"][1]["facts"]["length"]["value"]["literal"] = json!(100_000);
    specs["components"].as_array_mut().unwrap().push(json!({
        "id":"example.site.v1","revision":"1","kind":"datacenter",
        "source":{"title":"Explicit configured geometry","reference":"fixture","revision":"1"},
        "physical_context":{
            "facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,10,10]}}]},
            "pathways":[],
            "route_policies":[]
        }
    }));
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let path = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    dir
}

#[test]
fn an_arbitrary_angle_above_an_authored_connector_position_is_refused() {
    let pins = "set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/left/uplink]\n\
                set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/right/uplink]\n";
    // A rotation of a pin is refused: it is no cell.
    let error = phys::build(
        &site(&format!(
            "{pins}set_property RT_ROTATION_DEG 90 [get_pins site/left/uplink]\n"
        ))
        .path()
        .join("design.v"),
    )
    .err()
    .unwrap();
    assert!(
        format!("{error:#}").contains("does not apply to pin"),
        "{error:#}"
    );
    // A quarter turn is admitted (authored connector positions are absolute and stay put); any
    // other angle on a frame above them is refused.
    phys::build(
        &site(&format!(
            "{pins}set_property RT_ROTATION_DEG 90 [get_cells site/left]\n"
        ))
        .path()
        .join("design.v"),
    )
    .unwrap();
    let error = phys::build(
        &site(&format!(
            "{pins}set_property RT_ROTATION_DEG 30 [get_cells site/left]\n"
        ))
        .path()
        .join("design.v"),
    )
    .err()
    .unwrap();
    let message = format!("{error:#}");
    for needle in [
        "only quarter turns are supported above authored face geometry",
        "site/left",
        "site/left/uplink",
    ] {
        assert!(message.contains(needle), "{needle}: {message}");
    }
}
