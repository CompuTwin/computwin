//! RT-ARCH-138: an NVLink-bearing native project must reach artifact egress.
//!
//! `PortDef.index` is the 0-based ordinal within its own bank (`ports` or
//! `nvlink_ports`). Native lowering must not number the NVLink bank after the
//! NICs, and `computwin artifacts` must succeed on the saved model.
use fabric_engine::{model_store, term_graph};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    process::{Command, Output},
};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}

fn ok(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

#[test]
fn native_nvl72_one_rack_emits_artifacts_with_bank_ordinal_nvlink_indices() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let design = root.join("examples/designs/nvl72-one-rack/design.v");
    let directory = tempfile::tempdir().unwrap();
    let workspace = directory.path().join("workspace");
    ok(cli()
        .arg("design")
        .arg(&design)
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap());
    let desired = workspace.join("desired");
    let model_path = desired.join(model_store::MODEL_FILE);
    let seal_path = desired.join(model_store::SEAL_FILE);
    let model_bytes = fs::read(&model_path).unwrap();
    let seal_bytes = fs::read(&seal_path).unwrap();
    let (_, stored) = crate::common::verified_model(&desired);
    let saved = stored.flat_view().unwrap().fabric;

    let computes = &saved.computes;
    let mut nvlink_computes = 0;
    for compute in computes {
        for (name, bank) in [
            ("ports", &compute.ports),
            ("nvlink_ports", &compute.nvlink_ports),
        ] {
            for (ordinal, port) in bank.iter().enumerate() {
                assert_eq!(
                    port.index,
                    u32::try_from(ordinal).unwrap(),
                    "{} {name}",
                    compute.path
                );
            }
        }
        if compute.num_nvlink_ports > 0 {
            nvlink_computes += 1;
        }
    }
    assert_eq!(
        nvlink_computes, 18,
        "every NVL72 tray carries an NVLink bank"
    );

    let artifacts = directory.path().join("artifacts");
    ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("artifacts")
        .arg("-w")
        .arg(&workspace)
        .arg("-o")
        .arg(&artifacts)
        .output()
        .unwrap());
    assert_eq!(
        fs::read(model_path).unwrap(),
        model_bytes,
        "artifact export must not mutate the desired model"
    );
    assert_eq!(
        fs::read(seal_path).unwrap(),
        seal_bytes,
        "artifact export must not mutate the desired model seal"
    );

    // The schedule is exactly the saved configured physical cable inventory.
    let mut expected = BTreeMap::new();
    for class in term_graph::link_configurations(&stored).unwrap() {
        let nm = class.length_nm.unwrap();
        assert_eq!(nm % 1_000_000, 0, "{nm} nm is not whole mm");
        *expected.entry(nm / 1_000_000).or_insert(0usize) += usize::try_from(class.cables).unwrap();
    }
    assert_eq!(expected.values().sum::<usize>(), 576);
    let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    let mut lengths = BTreeMap::new();
    let mut ids = std::collections::BTreeSet::new();
    for row in schedule.lines().skip(1) {
        let cells: Vec<_> = row.split(',').collect();
        assert_eq!(cells.len(), 18, "{row}");
        assert!(ids.insert(cells[0].to_owned()), "duplicate cable id {row}");
        let length = (cells[8].parse::<f64>().unwrap() * 1000.).round() as u64;
        *lengths.entry(length).or_insert(0usize) += 1;
    }
    assert_eq!(lengths, expected);
}
