#![cfg(feature = "verilog")]
//! RT-ARCH-807: authored rack and device face geometry derives connector
//! positions, so cable reach is assessed exactly (RT-ARCH-754 box 1).
//!
//! Oracle: coordinates computed by hand from the authored parameters, in
//! whole nanometers. The panel-racks fixture has two racks side by side along
//! x, both 600 x 1000 x 2000 mm, in a row whose racks face +z. A rack
//! position is the floor-level center of its footprint, so the front face
//! plane of a rack at (x, 0, 0) is z = +500 mm and its rear plane z = -500 mm.
//! Looking at a front face from outside (toward -z) +x is to the right, so a
//! front port offset x_mm moves the world x by +x_mm; on the rear face the
//! viewer looks toward +z and right is -x.
//!
//! Rack U geometry: u_pitch 44.45 mm, u_origin 100 mm (the bottom of U1 above
//! the floor). The source panel pp1 sits at U3 and the destination panel at U5,
//! so their port rows are 100 + 2 * 44.45 + 10 = 198.9 mm and
//! 100 + 4 * 44.45 + 10 = 287.8 mm high, where 10 mm is the authored port y.
//!
//! Trunk i joins source panel rear port b_i to destination panel front port
//! f_i; the ports sit at x = -45 + 30 i mm from the face center. So with the
//! destination rack at X mm,
//!   source end      (45 - 30 i, 198.9, -500)
//!   destination end (X - 45 + 30 i, 287.8, 500)
//! and the straight-line span of trunk i grows with i.
use fabric_engine::{
    model_store::physical, verilog_constraints::ConstraintRejection,
    verilog_resolution::ResolutionFailure,
};
use fabric_model::{optical::ConstraintMode, FabricDef, Length};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn edit_json(path: &Path, edit: impl FnOnce(&mut Value)) {
    let mut value: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    edit(&mut value);
    fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}

fn millimeters(value: u64) -> Value {
    json!({"value":{"literal":value},"unit":"millimeters"})
}

struct Setup {
    /// Destination rack x in mm.
    x: u64,
    /// Trunk stock in mm.
    stock: u64,
    facing: Option<&'static str>,
    rack_geometry: bool,
}

fn setup(s: Setup) -> tempfile::TempDir {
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
                    if s.rack_geometry {
                        c["rack_geometry"] = json!({"u_pitch_mm": "44.45", "u_origin_mm": "100"});
                    }
                }
                "pr.trunk.v1" => c["facts"]["length"] = millimeters(s.stock),
                "pr.row.v1" => {
                    if let Some(facing) = s.facing {
                        c["rack_facing"] = json!(facing);
                    }
                }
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
        &format!("RT_POSITION_MM {{{} 0 0}} [get_cells $row/DST_RACK]", s.x),
    );
    fs::write(path, script).unwrap();
    dir
}

const MM: i128 = 1_000_000;

/// Exact straight-line span of trunk `i` in nanometers rounded up, from the
/// hand-derived end points above (`mirrored` for racks facing -z).
fn span_nm(i: i128, x: i128, mirrored: bool) -> u128 {
    let (sx, dx) = if mirrored {
        (-45 + 30 * i, x + 45 - 30 * i)
    } else {
        (45 - 30 * i, x - 45 + 30 * i)
    };
    let (dz, dy) = (1000 * MM, 287_800_000 - 198_900_000);
    let dxn = (dx - sx) * MM;
    let d = (dxn * dxn + dy * dy + dz * dz) as u128;
    let root = d.isqrt();
    if root * root == d {
        root
    } else {
        root + 1
    }
}

/// Whole centimeters, rounded up, as millimeters.
fn stock_for(span_nm: u128) -> u64 {
    (span_nm.div_ceil(10 * MM as u128) * 10) as u64
}

fn compile_fabric(dir: &tempfile::TempDir) -> anyhow::Result<FabricDef> {
    let archive = tempfile::tempdir()?;
    physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    physical::load_primary(&db)?.fabric()
}

fn rejection(dir: &tempfile::TempDir) -> String {
    let error = match compile_fabric(dir) {
        Ok(_) => panic!("stock below the derived span must reject"),
        Err(error) => error,
    };
    assert!(
        matches!(
            error.downcast_ref::<ResolutionFailure>(),
            Some(ResolutionFailure::Infeasible(_))
        ) || error.downcast_ref::<ConstraintRejection>().is_some(),
        "a known geometric contradiction is a hard rejection: {error:#}"
    );
    format!("{error:#}")
}

fn assessed_counts(dir: &tempfile::TempDir) -> (u64, u64) {
    let fabric = compile_fabric(dir).unwrap_or_else(|error| panic!("{error:#}"));
    let result =
        fabric_verify::structure_cable_diagnostics::diagnose_structure_cable_length_feasibility(
            &fabric,
        );
    let details = result.details.expect("diagnostic counts");
    (
        details["assessed_cable_count"].as_u64().unwrap(),
        details["unassessed_cable_count"].as_u64().unwrap(),
    )
}

#[test]
fn derived_connector_positions_assess_trunk_reach_exactly() {
    let x = 10_000;
    for mirrored in [false, true] {
        let facing = if mirrored { "-z" } else { "+z" };
        // The farthest trunk is i = 3 facing +z and i = 0 facing -z. Stock that
        // covers every other trunk but not that one rejects exactly it.
        let (far, next) = if mirrored { (0, 1) } else { (3, 2) };
        let far_span = span_nm(far, x as i128, mirrored);
        let enough = stock_for(far_span);
        let almost = stock_for(span_nm(next, x as i128, mirrored));
        assert!(almost < enough, "the oracle must separate the trunks");

        let build = |stock| {
            setup(Setup {
                x,
                stock,
                facing: Some(facing),
                rack_geometry: true,
            })
        };
        let dir = build(enough);
        let fabric = compile_fabric(&dir).unwrap_or_else(|error| panic!("{facing}: {error:#}"));
        // No connector position is authored; the derivation lives apart.
        assert!(fabric.connectors.iter().all(|c| c.position.is_none()));
        let (assessed, _) = assessed_counts(&dir);
        assert_eq!(assessed, 4, "{facing}: the four trunks are exact spans");

        let message = rejection(&build(almost));
        let needle = format!("trunks[{far}]");
        assert!(message.contains(&needle), "{needle}: {message}");
        let span = Length::from_nm(far_span as u64).to_string();
        assert!(message.contains(&span), "{span}: {message}");
        assert!(message.contains("derived"), "{message}");
    }
}

#[test]
fn unauthored_facing_or_u_geometry_leaves_reach_unassessed() {
    let x = 10_000;
    let stock = stock_for(span_nm(3, x as i128, false));
    for (facing, rack_geometry) in [(None, true), (Some("+z"), false)] {
        let dir = setup(Setup {
            x,
            stock,
            facing,
            rack_geometry,
        });
        let fabric = compile_fabric(&dir).unwrap_or_else(|error| panic!("{error:#}"));
        assert!(fabric.rack_face_geometry.is_empty());
        let (assessed, unassessed) = assessed_counts(&dir);
        assert_eq!(assessed, 0, "facing {facing:?} u geometry {rack_geometry}");
        assert!(unassessed > 0);
    }
}

#[test]
fn persisted_face_geometry_is_rederived_on_reopen() {
    let x = 10_000;
    let dir = setup(Setup {
        x,
        stock: stock_for(span_nm(3, x as i128, false)),
        facing: Some("+z"),
        rack_geometry: true,
    });
    let entry = dir.path().join("design.v");
    let archive = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false).unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = physical::rebuild_matching(
        &entry,
        replay_dir.path(),
        ConstraintMode::Strict,
        &built.seal,
    )
    .unwrap();
    assert_eq!(replayed.model_id, built.seal.model_id);
    assert_eq!(replayed.sha256, built.seal.sha256);

    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let fabric = stored.fabric().unwrap();
    assert_eq!(fabric.rack_face_geometry.len(), 2);
    let saved = serde_json::to_value(&fabric).unwrap();
    // The persisted rack frame is the authored one, in nanometers.
    let rack = &saved["rack_face_geometry"]["DC/HALL/ROW_0/SRC_RACK"];
    assert_eq!(rack["facing"], "+z");
    assert_eq!(rack["u_pitch_nm"], 44_450_000);
    assert_eq!(rack["u_origin_nm"], 100_000_000);
    let port = &saved["port_faces"]["DC/HALL/ROW_0/SRC_RACK/pp1/b1"];
    assert_eq!(port["face"], "rear");
    assert_eq!(port["x_nm"], -15_000_000);
    assert_eq!(port["y_nm"], 10_000_000);
    let _proof =
        fabric_engine::model_store::SavedReportModel::from_physical(std::sync::Arc::new(stored))
            .unwrap();

    // Tampering with the saved specification table breaks the archive seal, and altering
    // authored face geometry in devices.json fails rebuild_matching against the sealed model.
    let sqlite_path = archive.path().join("model.sqlite");
    let tamper_db = rusqlite::Connection::open(&sqlite_path).unwrap();
    tamper_db
        .execute(
            "update component_specification set value = replace(value, '44.45', '44.00')",
            [],
        )
        .unwrap();
    drop(tamper_db);
    assert!(
        physical::open_sealed(&sqlite_path, &built.seal).is_err(),
        "forged SQLite face geometry reopened"
    );

    edit_json(&dir.path().join("devices.json"), |specs| {
        for c in specs["components"].as_array_mut().unwrap() {
            if c["id"] == "pr.row.v1" {
                c["rack_facing"] = json!("-z");
            }
        }
    });
    let mismatch_dir = tempfile::tempdir().unwrap();
    assert!(
        physical::rebuild_matching(
            &entry,
            mismatch_dir.path(),
            ConstraintMode::Strict,
            &built.seal,
        )
        .is_err(),
        "forged facing matched original seal"
    );
}

#[test]
fn malformed_face_geometry_is_rejected() {
    let x = 10_000;
    let base = || Setup {
        x,
        stock: 20_000,
        facing: Some("+z"),
        rack_geometry: true,
    };
    let cases: Vec<(&str, Box<dyn Fn(&mut Value)>, &str)> = vec![
        (
            "unknown facing",
            Box::new(|c| {
                if c["id"] == "pr.row.v1" {
                    c["rack_facing"] = json!("up");
                }
            }),
            "unknown variant `up`",
        ),
        (
            "zero pitch",
            Box::new(|c| {
                if c["id"] == "pr.src_rack.v1" {
                    c["rack_geometry"]["u_pitch_mm"] = json!("0");
                }
            }),
            "u_pitch_mm",
        ),
        (
            "not a decimal",
            Box::new(|c| {
                if c["id"] == "pr.src_rack.v1" {
                    c["rack_geometry"]["u_origin_mm"] = json!("1e2");
                }
            }),
            "u_origin_mm",
        ),
        (
            "rack geometry on a switch",
            Box::new(|c| {
                if c["id"] == "pr.switch.v1" {
                    c["rack_geometry"] = json!({"u_pitch_mm": "44.45", "u_origin_mm": "0"});
                }
            }),
            "rack_geometry",
        ),
        (
            "facing on a rack",
            Box::new(|c| {
                if c["id"] == "pr.src_rack.v1" {
                    c["rack_facing"] = json!("+x");
                }
            }),
            "rack_facing",
        ),
        (
            "unknown face",
            Box::new(|c| {
                if c["id"] == "pr.panel.v1" {
                    c["port_geometry"][0]["face"] = json!("top");
                }
            }),
            "unknown variant `top`",
        ),
        (
            "unknown terminal",
            Box::new(|c| {
                if c["id"] == "pr.panel.v1" {
                    c["port_geometry"][0]["terminals"][0] = json!("zz");
                }
            }),
            "zz",
        ),
        (
            "terminal placed twice",
            Box::new(|c| {
                if c["id"] == "pr.panel.v1" {
                    c["port_geometry"][1]["terminals"][0] = json!("f0");
                }
            }),
            "f0",
        ),
        (
            "several terminals at one point",
            Box::new(|c| {
                if c["id"] == "pr.panel.v1" {
                    c["port_geometry"][0]
                        .as_object_mut()
                        .unwrap()
                        .remove("x_pitch_mm");
                }
            }),
            "pitch",
        ),
        (
            "port outside the rack width",
            Box::new(|c| {
                if c["id"] == "pr.panel.v1" {
                    c["port_geometry"][0]["x_mm"] = json!("-400");
                }
            }),
            "outside",
        ),
        (
            "equipment above the rack",
            Box::new(|c| {
                if c["id"] == "pr.src_rack.v1" {
                    c["rack_geometry"]["u_origin_mm"] = json!("1990");
                }
            }),
            "outside",
        ),
    ];
    for (name, edit, needle) in cases {
        let dir = setup(base());
        edit_json(&dir.path().join("devices.json"), |specs| {
            for c in specs["components"].as_array_mut().unwrap() {
                edit(c);
            }
        });
        let error = match compile_fabric(&dir) {
            Ok(_) => panic!("{name}: malformed geometry compiled"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains(needle), "{name}: {needle}: {error}");
    }
}
