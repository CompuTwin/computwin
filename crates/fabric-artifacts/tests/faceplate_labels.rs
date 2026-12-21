//! RT-ARCH-813 prerequisite: field artifacts print the vendor faceplate label beside the
//! zero-based position and the model's port, where the specification numbers the port, and
//! nothing where it does not.
//!
//! Oracle: the design is `tests/fixtures/verilog/faceplate-numbering`, a panel-racks copy. Its
//! chains are hand-derived from `design.v`: patch i joins switch port p_i to front port f_i of
//! the source panel, trunk i joins that panel's back b_i to the destination panel's front f_i,
//! and the destination panel's back b_i joins a NIC (b0 and b1 to node0's nic0 and nic1). The
//! authored labels are the switch `Ethernet1/1`, `Ethernet1/2`, `Ethernet1/3/1`,
//! `Ethernet1/3/2`, each computer `LAN` and `MGMT`, and each panel `F1..F4` front and `B1..B4`
//! back.

use std::collections::BTreeMap;

use fabric_engine::materialization::materialize;
use fabric_model::{FabricDef, Provenance, Unverified};

use crate::support;

const SWITCH: &str = "DC/HALL/ROW_0/SRC_RACK/sw";
const SRC_PANEL: &str = "DC/HALL/ROW_0/SRC_RACK/pp1";
const DST_PANEL: &str = "DC/HALL/ROW_0/DST_RACK/pp1";
const NODE0: &str = "DC/HALL/ROW_0/DST_RACK/node0";

fn fixture_fabric(numbered: bool) -> FabricDef {
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/faceplate-numbering");
    let dir = tempfile::tempdir().unwrap();
    for entry in std::fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        std::fs::copy(entry.path(), dir.path().join(entry.file_name())).unwrap();
    }
    if !numbered {
        let path = dir.path().join("devices.json");
        let mut specs: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        for component in specs["components"].as_array_mut().unwrap() {
            component
                .as_object_mut()
                .unwrap()
                .remove("faceplate_numbering");
        }
        std::fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
    }
    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .unwrap_or_else(|error| panic!("fixture compile: {error:#}"));
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap()
}

fn mint(mut fabric: FabricDef) -> fabric_artifacts::ValidatedMaterializedView {
    let view = materialize(&fabric, Default::default()).expect("materialize");
    fabric_model::cable_naming::stamp_cable_names(&mut fabric, &view).expect("stamp cable names");
    let provenance = |source: &str| Provenance::with_source("rt813-faceplate", source);
    let trusted = fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin().unwrap(),
        Unverified::new(fabric, provenance("fabric")),
    )
    .expect("FabricDef root");
    fabric_trust::validate_materialized_view(&trusted, Unverified::new(view, provenance("view")))
        .expect("materialized witness")
}

/// Each schedule row's two ends as `(port, faceplate)` pairs.
fn schedule_ends(numbered: bool) -> (Vec<String>, Vec<[(String, String); 2]>) {
    let witness = mint(fixture_fabric(numbered));
    let dir = tempfile::tempdir().unwrap();
    let path = fabric_artifacts::generate_validated_cable_schedule(&witness, dir.path()).unwrap();
    let header = support::csv_header(&path);
    let rows = support::csv_maps(&path)
        .into_iter()
        .map(|row| {
            [
                (row["a_port"].clone(), row["a_faceplate"].clone()),
                (row["b_port"].clone(), row["b_faceplate"].clone()),
            ]
        })
        .collect();
    (header, rows)
}

/// The faceplate label printed for `port` on its row, and the label printed at the other end.
fn row_of<'a>(rows: &'a [[(String, String); 2]], port: &str) -> (&'a str, &'a str) {
    let matches: Vec<_> = rows
        .iter()
        .filter_map(|ends| match ends {
            [(a, label), (_, other)] if a == port => Some((label.as_str(), other.as_str())),
            [(_, other), (b, label)] if b == port => Some((label.as_str(), other.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        matches.len(),
        1,
        "exactly one cable ends on {port}: {rows:?}"
    );
    matches[0]
}

#[test]
fn cable_schedule_prints_the_faceplate_label_of_each_end_where_numbered() {
    let (header, rows) = schedule_ends(true);
    let tail: Vec<&str> = header
        .iter()
        .rev()
        .take(2)
        .rev()
        .map(String::as_str)
        .collect();
    assert_eq!(tail, ["a_faceplate", "b_faceplate"], "{header:?}");
    assert_eq!(
        rows.len(),
        4 + 4 + 4,
        "four patches, four trunks, four NIC patches"
    );

    // Switch port to source panel front: the plain ports, then the two lanes of port 3.
    for (terminal, switch_label, panel_label) in [
        ("p0", "Ethernet1/1", "F1"),
        ("p1", "Ethernet1/2", "F2"),
        ("p2", "Ethernet1/3/1", "F3"),
        ("p3", "Ethernet1/3/2", "F4"),
    ] {
        assert_eq!(
            row_of(&rows, &format!("{SWITCH}/{terminal}")),
            (switch_label, panel_label)
        );
    }
    // Trunks: source panel back to destination panel front.
    for i in 0..4 {
        assert_eq!(
            row_of(&rows, &format!("{SRC_PANEL}/b{i}")),
            (
                format!("B{}", i + 1).as_str(),
                format!("F{}", i + 1).as_str()
            )
        );
    }
    // The explicit-list faceplate: node0's NICs, wired to the destination panel's back.
    assert_eq!(row_of(&rows, &format!("{NODE0}/nic0")), ("LAN", "B1"));
    assert_eq!(row_of(&rows, &format!("{NODE0}/nic1")), ("MGMT", "B2"));
    assert_eq!(row_of(&rows, &format!("{DST_PANEL}/b2")).0, "B3");
}

#[test]
fn cable_schedule_leaves_the_label_empty_where_the_specification_does_not_number() {
    let (header, rows) = schedule_ends(false);
    assert!(header.contains(&"a_faceplate".to_owned()), "{header:?}");
    assert_eq!(rows.len(), 12);
    for ends in &rows {
        for (port, label) in ends {
            assert_eq!(label, "", "{port} has no numbering, so no label is printed");
        }
    }
}

fn face_sheets(numbered: bool) -> BTreeMap<String, Vec<BTreeMap<String, String>>> {
    let witness = mint(fixture_fabric(numbered));
    let dir = tempfile::tempdir().unwrap();
    let written = fabric_artifacts::generate_artifacts(
        &witness,
        None,
        dir.path(),
        &fabric_artifacts::ArtifactOptions {
            cable_schedule: false,
            bom: false,
            labels: false,
            face_sheets: true,
            work_orders: false,
        },
    )
    .expect("face sheets");
    let mut sheets = BTreeMap::new();
    for path in written {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !name.starts_with("panel-id-v1-sha256-") || !name.ends_with(".csv") {
            continue;
        }
        let rows = support::csv_maps(&path);
        sheets.insert(rows[0]["panel"].clone(), rows);
    }
    sheets
}

#[test]
fn face_sheets_print_the_faceplate_label_beside_the_zero_based_position() {
    let sheets = face_sheets(true);
    assert_eq!(
        sheets.keys().map(String::as_str).collect::<Vec<_>>(),
        [DST_PANEL, SRC_PANEL]
    );
    for rows in sheets.values() {
        assert_eq!(rows.len(), 4);
        for (position, row) in rows.iter().enumerate() {
            assert_eq!(row["zero_based_position"], position.to_string());
            assert_eq!(row["front_faceplate"], format!("F{}", position + 1));
            assert_eq!(row["back_faceplate"], format!("B{}", position + 1));
        }
    }
    // The label is beside the authored terminal, not instead of it.
    let src = &sheets[SRC_PANEL];
    assert_eq!(src[2]["front_terminal"], format!("{SRC_PANEL}/f2"));
    assert_eq!(src[2]["front_faceplate"], "F3");
}

#[test]
fn face_sheets_print_no_label_for_a_panel_without_numbering() {
    for rows in face_sheets(false).values() {
        for row in rows {
            assert_eq!(row["front_faceplate"], "");
            assert_eq!(row["back_faceplate"], "");
        }
    }
}
