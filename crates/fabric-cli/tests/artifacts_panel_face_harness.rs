//! RT-ARCH-1006: `artifacts` exports a harness whose common end mates a multi-lane panel face.
//!
//! The fixture `spine-lead-panel` is the XIAO shape in two lanes (the engine test
//! `verilog_authored_copper::the_spine_lead_fixture_matches_the_case` keeps it equal to the
//! engine's case): a leaf header, a straight trunk to a panel face with a lane transpose, a
//! spine lead (one plug in the panel's back face, one leg per lane) to two tray ports.
use crate::common;
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

fn computwin() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn export(dir: &Path) -> std::path::PathBuf {
    let design = common::workspace_root().join("tests/fixtures/verilog/spine-lead-panel/design.v");
    let (ws, out) = (dir.join("ws"), dir.join("artifacts"));
    let saved = computwin()
        .arg("design")
        .arg(&design)
        .arg("-w")
        .arg(&ws)
        .output()
        .unwrap();
    assert!(
        saved.status.success(),
        "{}",
        String::from_utf8_lossy(&saved.stderr)
    );
    let exported = computwin()
        .args(["artifacts", "--all", "-w"])
        .arg(&ws)
        .arg("-o")
        .arg(&out)
        .output()
        .unwrap();
    assert!(
        exported.status.success(),
        "artifacts --all failed: {}",
        String::from_utf8_lossy(&exported.stderr)
    );
    out
}

fn columns(rows: &[BTreeMap<String, String>], keys: &[&str]) -> Vec<Vec<String>> {
    rows.iter()
        .map(|row| keys.iter().map(|key| row[*key].clone()).collect())
        .collect()
}

fn texts(rows: &[&[&str]]) -> Vec<Vec<String>> {
    rows.iter()
        .map(|row| row.iter().map(|cell| (*cell).to_owned()).collect())
        .collect()
}

#[test]
fn a_harness_on_a_multi_lane_panel_face_is_exported_with_its_legs_and_one_bom_assembly() {
    let tmp = tempfile::tempdir().unwrap();
    let out = export(tmp.path());

    // The cable schedule: the trunk is one cable from the leaf to the panel's front face; the
    // lead's two legs (lane 0 and lane 1 of the plug, the pair in the id) start at the one
    // back face and end on the two tray ports the panel's transpose reaches.
    let cables = common::csv_maps(&out.join("cable_schedule.csv"));
    assert_eq!(
        columns(&cables, &["cable_id", "a_port", "b_port", "strands"]),
        texts(&[
            &["h/t", "h/leaf/l0", "h/sh/F0", "6"],
            &["h/lead#a.0-b.0", "h/sh/B0", "h/spine0/l0", "3"],
            &["h/lead#a.1-c.0", "h/sh/B0", "h/spine1/l0", "3"],
        ])
    );

    // The assembly schedule agrees on the face: the common terminal is the same port.
    let assembly = common::csv_maps(&out.join("cable_assembly_schedule.csv"));
    assert_eq!(
        columns(&assembly, &["terminal", "device", "port"]),
        texts(&[
            &["a", "h/sh", "h/sh/B0"],
            &["b", "h/spine0", "h/spine0/l0"],
            &["c", "h/spine1", "h/spine1/l0"],
        ])
    );

    // The BOM: the trunk is one cable, the lead one assembly with no cable rows of its own.
    let bom = common::csv_maps(&out.join("bom.csv"));
    assert_eq!(common::category_quantity(&bom, "cable"), 1);
    assert_eq!(common::category_quantity(&bom, "cable_assembly"), 1);
}
