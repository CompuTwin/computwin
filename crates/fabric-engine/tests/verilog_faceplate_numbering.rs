#![cfg(feature = "verilog")]
//! RT-ARCH-813 prerequisite: vendor faceplate numbering in specifications.
//!
//! Oracle: the labels are hand-derived from the authored numbering of
//! `tests/fixtures/verilog/faceplate-numbering`, a copy of the panel-racks design:
//!
//! - the switch numbers p0 and p1 as plain ports `Ethernet1/1` and `Ethernet1/2` (first 1) and
//!   p2 and p3 as the two lanes of port 3, `Ethernet1/3/1` and `Ethernet1/3/2` (lane_first 1);
//! - each computer lists its NICs explicitly, `LAN` and `MGMT`;
//! - each panel numbers the front f0..f3 as `F1..F4` and the back b0..b3 as `B1..B4`.
//!
//! The terminal's own name never decides a label: a design whose specifications author no
//! numbering has none.
use fabric_engine::model_store::{physical, Seal};
use fabric_model::faceplate_numbering::FaceplateLabelError;
use fabric_model::optical::ConstraintMode;
use serde_json::{json, Value};
use std::{fs, path::Path};

const SWITCH: &str = "DC/HALL/ROW_0/SRC_RACK/sw";
const NODE0: &str = "DC/HALL/ROW_0/DST_RACK/node0";
const SRC_PANEL: &str = "DC/HALL/ROW_0/SRC_RACK/pp1";

fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/faceplate-numbering");
    for entry in fs::read_dir(source).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), dir.path().join(entry.file_name())).unwrap();
    }
    dir
}

fn edit_specs(dir: &Path, edit: impl Fn(&mut Value)) {
    let path = dir.join("devices.json");
    let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for component in value["components"].as_array_mut().unwrap() {
        edit(component);
    }
    fs::write(path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
}

struct CompiledFaceplates {
    archive: tempfile::TempDir,
    seal: Seal,
    fabric: fabric_model::FabricDef,
}

fn compile_entry(entry: &Path) -> anyhow::Result<CompiledFaceplates> {
    let archive = tempfile::tempdir()?;
    let built = physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false)?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    let fabric = stored.fabric()?;
    Ok(CompiledFaceplates {
        archive,
        seal: built.seal,
        fabric,
    })
}

fn compile(dir: &Path) -> anyhow::Result<CompiledFaceplates> {
    compile_entry(&dir.join("design.v"))
}

fn expected_labels() -> Vec<(String, &'static str)> {
    let mut labels = vec![
        (format!("{SWITCH}/p0"), "Ethernet1/1"),
        (format!("{SWITCH}/p1"), "Ethernet1/2"),
        (format!("{SWITCH}/p2"), "Ethernet1/3/1"),
        (format!("{SWITCH}/p3"), "Ethernet1/3/2"),
    ];
    for node in ["node0", "node1"] {
        labels.push((format!("DC/HALL/ROW_0/DST_RACK/{node}/nic0"), "LAN"));
        labels.push((format!("DC/HALL/ROW_0/DST_RACK/{node}/nic1"), "MGMT"));
    }
    for panel in [SRC_PANEL, "DC/HALL/ROW_0/DST_RACK/pp1"] {
        for i in 0..4 {
            labels.push((format!("{panel}/f{i}"), ["F1", "F2", "F3", "F4"][i]));
            labels.push((format!("{panel}/b{i}"), ["B1", "B2", "B3", "B4"][i]));
        }
    }
    labels
}

#[test]
fn compiled_model_carries_the_authored_labels_and_resolves_each_kind_exactly() {
    let dir = fixture();
    let compiled = compile(dir.path()).unwrap_or_else(|error| panic!("{error:#}"));
    let fabric = &compiled.fabric;
    let mut expected = expected_labels();
    expected.sort();
    let actual: Vec<(String, &str)> = fabric
        .port_faceplate_labels
        .iter()
        .map(|(path, label)| (path.clone(), label.as_str()))
        .collect();
    assert_eq!(actual, expected);

    // A plain port, a breakout lane and an explicit-list faceplate.
    assert_eq!(
        fabric
            .resolve_faceplate_label(SWITCH, "Ethernet1/2")
            .unwrap(),
        format!("{SWITCH}/p1")
    );
    assert_eq!(
        fabric
            .resolve_faceplate_label(SWITCH, "Ethernet1/3/2")
            .unwrap(),
        format!("{SWITCH}/p3")
    );
    assert_eq!(
        fabric.resolve_faceplate_label(NODE0, "MGMT").unwrap(),
        format!("{NODE0}/nic1")
    );
    // The same answers from the materialized view a consumer reads.
    let view = fabric_engine::materialization::materialize(fabric, Default::default()).unwrap();
    assert_eq!(view.faceplate_labels, fabric.port_faceplate_labels);
    assert_eq!(
        view.resolve_faceplate_label(SWITCH, "Ethernet1/3/1")
            .unwrap(),
        format!("{SWITCH}/p2")
    );

    // Matching is exact and never inferred: case, a whole-port label of a breakout, a plain
    // label of the other device and a bare number are all unknown.
    for label in ["ethernet1/1", "Ethernet1/3", "LAN", "1", "Ethernet1/1 "] {
        let error = fabric.resolve_faceplate_label(SWITCH, label).unwrap_err();
        assert_eq!(
            error,
            FaceplateLabelError::UnknownLabel {
                device: SWITCH.into(),
                label: label.into()
            }
        );
        assert!(
            error.to_string().contains(&format!("{label:?}")),
            "the message names the label: {error}"
        );
    }
}

#[test]
fn a_device_without_numbering_rejects_every_label() {
    let dir = fixture();
    edit_specs(dir.path(), |component| {
        if component["id"] == "pr.switch.v1" {
            component
                .as_object_mut()
                .unwrap()
                .remove("faceplate_numbering");
        }
    });
    let compiled = compile(dir.path()).unwrap();
    let error = compiled
        .fabric
        .resolve_faceplate_label(SWITCH, "Ethernet1/1")
        .unwrap_err();
    assert_eq!(
        error,
        FaceplateLabelError::NoNumbering {
            device: SWITCH.into(),
            label: "Ethernet1/1".into()
        }
    );
    assert!(
        error.to_string().contains("has no faceplate numbering"),
        "{error}"
    );
    // The other devices keep theirs; nothing is borrowed across devices.
    assert!(compiled
        .fabric
        .resolve_faceplate_label(NODE0, "LAN")
        .is_ok());
    assert!(!compiled
        .fabric
        .port_faceplate_labels
        .keys()
        .any(|path| path.starts_with(&format!("{SWITCH}/"))));
}

#[test]
fn persisted_labels_are_rederived_from_the_specifications() {
    let dir = fixture();
    let compiled = compile(dir.path()).unwrap();
    assert_eq!(
        compiled.fabric.port_faceplate_labels[&format!("{SWITCH}/p2")],
        "Ethernet1/3/1"
    );
    let (_, db) = physical::open_archive(compiled.archive.path()).unwrap();
    let restored = physical::load_primary(&db).unwrap().fabric().unwrap();
    assert_eq!(
        restored.port_faceplate_labels,
        compiled.fabric.port_faceplate_labels
    );
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = physical::rebuild_matching(
        &dir.path().join("design.v"),
        replay_dir.path(),
        ConstraintMode::Strict,
        &compiled.seal,
    )
    .unwrap();
    assert_eq!(replayed.model_id, compiled.seal.model_id);
    assert_eq!(replayed.sha256, compiled.seal.sha256);

    // A tampered SQLite specification breaks the archive seal, and altering specification
    // numbering breaks rebuild_matching against the sealed installation.
    let sqlite_path = compiled.archive.path().join("model.sqlite");
    let tamper_db = rusqlite::Connection::open(&sqlite_path).unwrap();
    tamper_db
        .execute(
            "update component_specification set value = replace(value, 'Ethernet1/', 'Ethernet9/')",
            [],
        )
        .unwrap();
    drop(tamper_db);
    assert!(
        physical::open_sealed(&sqlite_path, &compiled.seal).is_err(),
        "accepted tampered specification table"
    );

    edit_specs(dir.path(), |component| {
        if component["id"] == "pr.switch.v1" {
            component
                .as_object_mut()
                .unwrap()
                .remove("faceplate_numbering");
        }
    });
    let mismatch_dir = tempfile::tempdir().unwrap();
    assert!(
        physical::rebuild_matching(
            &dir.path().join("design.v"),
            mismatch_dir.path(),
            ConstraintMode::Strict,
            &compiled.seal,
        )
        .is_err(),
        "accepted dropped numbering on rebuild_matching"
    );
}

#[test]
fn a_view_with_a_forged_label_is_an_unmet_obligation() {
    let dir = fixture();
    let compiled = compile(dir.path()).unwrap();
    let view =
        fabric_engine::materialization::materialize(&compiled.fabric, Default::default()).unwrap();
    assert!(fabric_trust::validate_materialized(&compiled.fabric, &view).is_empty());
    let mut forged = view.clone();
    forged
        .faceplate_labels
        .insert(format!("{SWITCH}/p0"), "Ethernet1/7".into());
    let unmet = fabric_trust::validate_materialized(&compiled.fabric, &forged);
    assert!(
        unmet.iter().any(|item| matches!(
            item,
            fabric_trust::MaterializedUnmet::FaceplateLabelsMismatch { .. }
        )),
        "{unmet:?}"
    );
    let mut dropped = view;
    dropped.faceplate_labels.clear();
    assert!(!fabric_trust::validate_materialized(&compiled.fabric, &dropped).is_empty());
}

#[test]
fn malformed_faceplate_numbering_is_rejected() {
    let source = json!({"title": "t", "reference": "r", "revision": "1"});
    let group = |value: Value| json!([value]);
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "a template without {n}",
            group(
                json!({"source": source, "terminals": ["p0", "p1"], "first": 1,
                "label": "Ethernet1/1"}),
            ),
            "has no {n}",
        ),
        (
            "duplicate explicit labels",
            group(json!({"source": source, "terminals": ["p0", "p1"],
                "labels": ["Ethernet1/1", "Ethernet1/1"]})),
            "more than one terminal",
        ),
        (
            "a list shorter than the terminals",
            group(
                json!({"source": source, "terminals": ["p0", "p1", "p2", "p3"],
                "labels": ["a", "b", "c"]}),
            ),
            "3 labels for 4 terminals",
        ),
        (
            "a list longer than the terminals",
            group(json!({"source": source, "terminals": ["p0", "p1"],
                "labels": ["a", "b", "c"]})),
            "3 labels for 2 terminals",
        ),
        (
            "a terminal the specification does not declare",
            group(
                json!({"source": source, "terminals": ["p0", "p9"], "first": 1,
                "label": "e{n}"}),
            ),
            "does not declare",
        ),
        (
            "one terminal in two groups",
            json!([
                {"source": source, "terminals": ["p0", "p1"], "first": 1, "label": "a{n}"},
                {"source": source, "terminals": ["p1", "p2"], "first": 1, "label": "b{n}"}
            ]),
            "more than one group",
        ),
        (
            "two groups with the same label",
            json!([
                {"source": source, "terminals": ["p0"], "first": 1, "label": "e{n}"},
                {"source": source, "terminals": ["p1"], "first": 1, "label": "e{n}"}
            ]),
            "more than one terminal",
        ),
        (
            "a missing first",
            group(json!({"source": source, "terminals": ["p0", "p1"], "label": "e{n}"})),
            "needs first",
        ),
        (
            "an unknown field",
            group(
                json!({"source": source, "terminals": ["p0"], "first": 1, "label": "e{n}",
                "prefix": "x"}),
            ),
            "prefix",
        ),
    ];
    for (name, numbering, reason) in cases {
        let dir = fixture();
        edit_specs(dir.path(), |component| {
            if component["id"] == "pr.switch.v1" {
                component["faceplate_numbering"] = numbering.clone();
            }
        });
        let message = match compile(dir.path()) {
            Ok(_) => panic!("{name}: accepted"),
            Err(error) => format!("{error:#}"),
        };
        assert!(message.contains(reason), "{name}: {message}");
    }

    // Numbering belongs on a device or panel, not a rack.
    let dir = fixture();
    edit_specs(dir.path(), |component| {
        if component["id"] == "pr.src_rack.v1" {
            component["faceplate_numbering"] =
                group(json!({"source": source, "terminals": ["p0"], "first": 1, "label": "e{n}"}));
        }
    });
    let message = format!("{:#}", compile(dir.path()).err().expect("rack numbering"));
    assert!(message.contains("requires a device or panel"), "{message}");
}

const LEAF: &str = "DC/HALL/ROW_0/LEAF_RACK_0/leaf";

/// The vendor-sourced specifications that state their faceplate naming: the SN5600 manual
/// (section 6.7.2.1: `swp<N>`, a 2x400G port's lanes `swp<N>s0` and `swp<N>s1`, example
/// `swp64s1`) and the QM9700 manual (ASIC/Cage/Port, cage numbers 1-32, ports 1 and 2 of a
/// cage). The model's 128 (64) terminals are two per cage, in cage order.
#[test]
fn vendor_switch_specifications_resolve_the_labels_their_manuals_state() {
    let compile_product = |name: &str| {
        let design = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("../../examples/designs/hardware-{name}/design.v"));
        compile_entry(&design)
            .unwrap_or_else(|error| panic!("{name}: {error:#}"))
            .fabric
    };
    let port = |terminal: &str| format!("{LEAF}/{terminal}");

    let sn5600 = compile_product("nvidia-sn5600");
    for (terminal, label) in [
        ("p0", "swp1s0"),
        ("p1", "swp1s1"),
        ("p2", "swp2s0"),
        ("p127", "swp64s1"),
    ] {
        assert_eq!(
            sn5600.resolve_faceplate_label(LEAF, label).unwrap(),
            port(terminal),
            "{label}"
        );
    }
    // 64 ports of two lanes: no swp0, no swp65, and the whole 800G port names no terminal.
    for label in ["swp1", "swp0s0", "swp65s0", "swp1s2", "Ethernet1/1"] {
        assert!(
            sn5600.resolve_faceplate_label(LEAF, label).is_err(),
            "{label} is not a SN5600 lane"
        );
    }
    assert_eq!(
        sn5600
            .port_faceplate_labels
            .keys()
            .filter(|path| path.starts_with(&format!("{LEAF}/")))
            .count(),
        128
    );

    let qm9700 = compile_product("nvidia-qm9700");
    for (terminal, label) in [
        ("p0", "1/1/1"),
        ("p1", "1/1/2"),
        ("p2", "1/2/1"),
        ("p63", "1/32/2"),
    ] {
        assert_eq!(
            qm9700.resolve_faceplate_label(LEAF, label).unwrap(),
            port(terminal),
            "{label}"
        );
    }
    for label in ["1/33/1", "1/0/1", "1/1/3", "1/1"] {
        assert!(
            qm9700.resolve_faceplate_label(LEAF, label).is_err(),
            "{label} is not a QM9700 port"
        );
    }

    // The Arista and Cisco data sheets state no port naming, so those models have none.
    for name in ["arista-7060x6-64pe", "cisco-n9364e-sg2-o"] {
        let fabric = compile_product(name);
        assert!(fabric.port_faceplate_labels.is_empty(), "{name}");
        assert!(matches!(
            fabric.resolve_faceplate_label(LEAF, "Ethernet1/1"),
            Err(FaceplateLabelError::NoNumbering { .. })
        ));
    }
}
