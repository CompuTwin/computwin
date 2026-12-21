use super::*;
use crate::verilog_bandwidth::within;
use std::{fs, path::Path};

#[test]
fn narrowing_a_shared_cable_changes_only_its_own_terminal_permissions() {
    let cable: BoundSpecification = serde_json::from_value(serde_json::json!({
        "specification": {
            "id": "test.cable", "revision": "test", "kind": "cable",
            "source": {"title": "test", "reference": "test", "revision": "test"},
            "terminals": [{"id": "a", "modes": ["slow", "fast"]},
                          {"id": "b", "modes": ["fast"]}]
        },
        "facts": {},
        "modes": {"slow": {"protocol": "ethernet", "rate_bps": 100},
                  "fast": {"protocol": "ethernet", "rate_bps": 200}}
    }))
    .unwrap();
    let cable = Arc::new(cable);
    let mut modes = LinkModes {
        specs: Specs {
            specs: vec![Some(Arc::clone(&cable)), Some(cable)],
            cables: vec![None, None],
        },
    };
    assert_eq!(modes.terminal_classes(TermKey(0)), [0, 1]);
    modes.narrow_type_mode(TermKey(0), "fast").unwrap();
    assert_eq!(modes.single_mode(TermKey(0)).unwrap().0, "fast");
    assert_eq!(modes.terminal_classes(TermKey(0)), [0, 0]);
    assert_eq!(modes.terminal_classes(TermKey(1)), [0, 1]);
}

#[test]
fn aggregate_ratio_and_mode_phase_selection_stay_pure_and_zero_listed() {
    reset_listed();
    let before_flat = crate::model_store::flat_expansions_on_this_thread();
    assert!(within([100u64, 100].into_iter(), [100u64].into_iter(), 2, 1).unwrap());
    assert!(!within([100u64, 100, 100].into_iter(), [100u64].into_iter(), 2, 1).unwrap());

    let runs = vec![
        CableRun {
            count: 4,
            down: true,
            rates: vec![50_000_000_000, 100_000_000_000],
        },
        CableRun {
            count: 2,
            down: false,
            rates: vec![100_000_000_000, 200_000_000_000],
        },
    ];
    // Max oversubscription 1:1 (4*100G <= 2*200G feasible; default 4*50G <= 2*100G also feasible).
    let phases = mode_phases(&runs, &[(1, 1)]).expect("feasible bound");
    assert_eq!(phases.len(), 2);
    // Strict impossible bound (4*min=200G vs 2*max=400G; require down/up <= 1/4) fails.
    assert!(mode_phases(&runs, &[(1, 4)]).is_none());
    assert_eq!(placements_listed(), 0);
    assert_eq!(placements_enumerated(), 0);
    assert_eq!(
        crate::model_store::flat_expansions_on_this_thread(),
        before_flat
    );
}

#[test]
fn reduced_authentic_2gw_uses_bounded_fixed_member_bandwidth_fold() {
    SOURCE_MEMBER_TRACES.set(0);
    SOURCE_FIXED_MEMBER_SUMMARIES.with(|summaries| summaries.borrow_mut().clear());
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/hyperscale-2gw");
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "design.v",
        "components.v",
        "specifications.json",
        "constraints.tcl",
    ] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = serde_json::json!({
        "HALLS": 2,
        "FLOORS": 2,
        "SPINE_HALLS": 2,
        "ROWS_PER_HALL": 2,
        "RACKS_PER_ROW": 2,
        "FLOOR_SCOPE": 0,
        "SPINE_FACES": 128
    });
    manifest["resource_budgets"] = serde_json::json!({
        "constraint_seconds": 180,
        "constraint_commands": 5_000_000,
        "constraint_memory_bytes": 4 * 1024 * 1024 * 1024u64
    });
    let entry = dir.path().join("design.json");
    fs::write(&entry, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();

    let archive = tempfile::tempdir().unwrap();
    crate::model_store::physical::build_archive(
        &entry,
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .expect("reduced authentic 2GW source builds");
    let (_, db) = crate::model_store::physical::open_archive(archive.path()).unwrap();
    let stored = crate::model_store::physical::load_for_graph(&db).unwrap();
    let saved_usage = crate::build::paths::prove_plain_cable_path_usage(&stored)
        .unwrap()
        .expect("saved path classes prove every cable face in reduced authentic 2GW");
    assert!(!saved_usage.classes().is_empty());

    let summaries = SOURCE_FIXED_MEMBER_SUMMARIES.with(|summaries| summaries.borrow().clone());
    // Each hs_group has four constrained leaves. In this reduced source each has
    // D = RACKS_PER_ROW * 9 / 2 = 9 down and 9 up faces, four 100G lane pins per
    // face. Each group is placed in both groups of four leaf racks per row, across
    // both rows in each of the two halls (one hall per floor).
    let floors = 2usize;
    let halls = 2usize;
    let rows_per_hall = 2usize;
    let racks_per_row = 2usize;
    let leaf_racks_per_row = 4usize;
    let groups_per_leaf_rack = 2usize;
    let leaf_targets_per_group = 4usize;
    let faces_per_side = racks_per_row * 9 / 2;
    let pins_per_side = faces_per_side * 4;
    let expected_side_bps = (pins_per_side as u128) * 100_000_000_000;
    let halls_per_floor = halls / floors;
    let group_placements =
        floors * halls_per_floor * rows_per_hall * leaf_racks_per_row * groups_per_leaf_rack;
    assert_eq!(
        summaries,
        vec![
            (
                expected_side_bps,
                expected_side_bps,
                group_placements as u128
            );
            leaf_targets_per_group
        ]
    );
    assert_eq!(
        SOURCE_MEMBER_TRACES.get(),
        0,
        "bandwidth fell back to per-member route tracing"
    );
}
