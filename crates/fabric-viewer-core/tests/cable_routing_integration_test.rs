//! Integration test: ai_pod_960kw pipeline cable routing.
//!
//! Expands the ai_pod_960kw intent through the full pipeline, builds packed
//! cables, and verifies that cable_segment_type and cable_cross_x are
//! populated correctly.
//!
//! Cross-row routing is verified against the symmetric row-extent contract,
//! including endpoint-reversal parity.

use crate::common;

use std::collections::HashMap;

use fabric_viewer_core::cable_routing::compute_cross_connect_x;
use fabric_viewer_core::packed::{
    build_packed_base, build_packed_cables, encode_packed_cables_binary,
};
use fabric_viewer_core::packed_soa::{build_connector_columns, encode_packed_cables_from_columns};

#[test]
fn ai_pod_cables_have_routing_params() {
    // Step 1: compile the native project that exercises patches, trunks,
    // typed direct cables and cross-row routes (the original used the
    // "complex AI training" example).
    let mut fabric = common::compile("examples/designs/onboarding-ai-training/design.v");

    // Step 2: Materialize, then supply explicit test coordinates: native
    // sources never author connector coordinates (see common::place_connectors).
    let mut mv = common::materialize(&fabric);
    common::place_connectors(&mut fabric, &mut mv);

    // Step 3: Build packed cables using the three-argument signature.
    let (base, maps) = build_packed_base(&mv).expect("valid exact packed base");
    let packed =
        build_packed_cables(&fabric.connectors, &mv, &maps).expect("valid exact public cable IDs");
    let columns = build_connector_columns(&fabric.connectors, &mv, &maps)
        .expect("strict column construction");
    assert_eq!(
        encode_packed_cables_from_columns(&columns).expect("valid exact columnar cable IDs"),
        encode_packed_cables_binary(&packed).expect("encode row reference"),
        "the column encoding must match the row reference byte for byte"
    );

    // ── Routing arrays are present and length-matched ────────────────────────
    assert_eq!(
        packed.cable_segment_type.len(),
        packed.cables.len(),
        "cable_segment_type length must equal cables length"
    );
    assert_eq!(
        packed.cable_cross_x.len(),
        packed.cables.len(),
        "cable_cross_x length must equal cables length"
    );

    assert!(
        !packed.cables.is_empty(),
        "should have at least one cable after packing"
    );

    // ── Structured trunks, patches, and typed direct cables are present ──────
    let trunks = packed
        .cable_segment_type
        .iter()
        .filter(|&&t| t == 1)
        .count();
    let patches = packed
        .cable_segment_type
        .iter()
        .filter(|&&t| t == 0 || t == 2)
        .count();
    let directs = packed
        .cable_segment_type
        .iter()
        .filter(|&&t| t == 3)
        .count();

    assert!(
        trunks > 0,
        "should have trunk cables (segment_type == 1), got 0 out of {}",
        packed.cables.len()
    );
    assert!(
        patches > 0,
        "should have patch cables (segment_type == 0 or 2), got 0 out of {}",
        packed.cables.len()
    );
    assert!(
        directs > 0,
        "should have typed direct device-to-device cables (segment_type == 3)"
    );

    // ── Cross-row trunk/direct cables have finite cross_x ────────────────────
    let cross_row_tray_indices: Vec<usize> = (0..packed.cables.len())
        .filter(|&i| {
            matches!(packed.cable_segment_type[i], 1 | 3)
                && packed.cable_cross_x[i].is_some_and(f32::is_finite)
        })
        .collect();

    assert!(
        !cross_row_tray_indices.is_empty(),
        "should have cross-row trunk/direct cables with finite cross_x \
         (got {} structured trunks total)",
        trunks
    );

    // ── Cross-row routing is symmetric and derives from exact row extents ───
    let mut row_extents: HashMap<usize, (f32, f32)> = HashMap::new();
    for rack in &base.racks {
        let row_index = rack[5];
        if row_index < 0.0 {
            continue;
        }
        assert_eq!(row_index.fract(), 0.0, "row identity must be integral");
        let row_index = row_index as usize;
        let x = rack[0] as f32;
        row_extents
            .entry(row_index)
            .and_modify(|extent| {
                extent.0 = extent.0.min(x);
                extent.1 = extent.1.max(x);
            })
            .or_insert((x, x));
    }

    for &i in &cross_row_tray_indices {
        let cable = &packed.cables[i];
        let ai = cable[0] as usize;
        let bi = cable[1] as usize;

        let rack_a = packed.connectors[ai][3] as usize;
        let rack_b = packed.connectors[bi][3] as usize;
        let row_a = base.racks[rack_a][5] as usize;
        let row_b = base.racks[rack_b][5] as usize;
        assert_ne!(
            row_a, row_b,
            "present cross_x must represent different rows"
        );
        let row_a_name = &base.string_tables.rows[row_a];
        let row_b_name = &base.string_tables.rows[row_b];
        let (min_a, max_a) = row_extents[&row_a];
        let (min_b, max_b) = row_extents[&row_b];
        let expected = compute_cross_connect_x(
            Some(row_a_name),
            min_a,
            max_a,
            Some(row_b_name),
            min_b,
            max_b,
        );
        let reversed = compute_cross_connect_x(
            Some(row_b_name),
            min_b,
            max_b,
            Some(row_a_name),
            min_a,
            max_a,
        );
        let cross_x = packed.cable_cross_x[i].expect("cross-row cable has exact cross_x");
        assert!((cross_x - expected).abs() < 0.001);
        assert!((cross_x - reversed).abs() < 0.001);
    }
}

#[test]
fn typed_spine_rows_preserve_geometry_and_leave_only_uncabled_infrastructure_rowless() {
    struct FixtureExpectation {
        project: &'static str,
        /// racks, panels, devices, connectors, cables
        counts: (usize, usize, usize, usize, usize),
        /// Authored rack coordinates in millimetres (RT_POSITION_MM).
        rack_positions_mm: Vec<(i32, i32, i32)>,
    }

    let grid = |columns: i32, rows_z: &[i32]| -> Vec<(i32, i32, i32)> {
        rows_z
            .iter()
            .flat_map(|&z| (0..columns).map(move |x| (x * 600, 0, z)))
            .collect()
    };
    // Legacy structure fixtures were replaced by the native projects below;
    // counts and geometry are the native sources' authored values.
    let enterprise = {
        let mut positions = grid(12, &[0, 2400]);
        positions.extend(grid(2, &[4800]));
        positions
    };
    let ai_pod = {
        let mut positions = grid(9, &[0, 2400]);
        positions.extend([4800, 7200, 9600, 12000].map(|z| (0, 0, z)));
        positions
    };

    for mut expected in [
        FixtureExpectation {
            project: "examples/designs/enterprise-240kw",
            counts: (26, 24, 86, 640, 320),
            rack_positions_mm: enterprise,
        },
        FixtureExpectation {
            project: "examples/designs/gb200-ai-pod-960kw",
            counts: (22, 18, 426, 16128, 8064),
            rack_positions_mm: ai_pod,
        },
    ] {
        let structure_path = expected.project;
        let mut fabric = common::compile(&format!("{structure_path}/design.v"));
        let mut mv = common::materialize(&fabric);
        assert_eq!(
            (
                mv.racks.len(),
                mv.panels.len(),
                mv.devices.len(),
                mv.connectors.len(),
                mv.cables.len(),
            ),
            expected.counts,
            "{structure_path} physical counts changed while adding typed row authority"
        );
        // Test coordinates for equipment and connectors (not authored natively).
        common::place_connectors(&mut fabric, &mut mv);

        let millimeters = |value: f64| (value * 1000.0).round() as i32;
        let mut actual_rack_positions = mv
            .racks
            .iter()
            .map(|rack| {
                let position = rack.position_3d.as_ref().unwrap_or_else(|| {
                    panic!("{structure_path} rack '{}' has no position", rack.id)
                });
                (
                    millimeters(position.x),
                    millimeters(position.y),
                    millimeters(position.z),
                )
            })
            .collect::<Vec<_>>();
        actual_rack_positions.sort_unstable();
        expected.rack_positions_mm.sort_unstable();
        assert_eq!(
            actual_rack_positions, expected.rack_positions_mm,
            "{structure_path} absolute rack geometry changed while adding typed row authority"
        );

        // Every native rack carries its typed row; spine racks sit in a
        // `spine_row` scope (the legacy fixtures also had rowless racks).
        let is_spine_row = |row: &str| row.rsplit('/').next() == Some("spine_row");
        assert!(
            mv.racks
                .iter()
                .any(|rack| rack.row.as_deref().is_some_and(is_spine_row)),
            "{structure_path} has no typed spine-row rack"
        );

        // Independent oracle: per-row X extents straight from rack coordinates.
        let mut extents: HashMap<String, (f64, f64)> = HashMap::new();
        for rack in &mv.racks {
            let (Some(row), Some(p)) = (&rack.row, &rack.position_3d) else {
                continue;
            };
            let e = extents.entry(row.clone()).or_insert((p.x, p.x));
            e.0 = e.0.min(p.x);
            e.1 = e.1.max(p.x);
        }
        let expected_crossing = |a: &str, b: &str| -> f64 {
            let (a, b) = (extents[a], extents[b]);
            let (lo, hi) = (a.0.max(b.0), a.1.min(b.1));
            if lo <= hi {
                lo + (hi - lo) / 2.0
            } else if a.1 < b.0 {
                a.1 + (b.0 - a.1) / 2.0
            } else {
                b.1 + (a.0 - b.1) / 2.0
            }
        };

        let (base, maps) = build_packed_base(&mv).unwrap_or_else(|error| {
            panic!("failed to build packed base for {structure_path}: {error}")
        });
        let packed = build_packed_cables(&fabric.connectors, &mv, &maps).unwrap_or_else(|error| {
            panic!("failed to build exact packed cables for {structure_path}: {error}")
        });
        let rowless_rack_indices: std::collections::HashSet<usize> = base
            .racks
            .iter()
            .enumerate()
            .filter_map(|(index, rack)| (rack[5] < 0.0).then_some(index))
            .collect();

        let mut cross_row_cable_count = 0usize;
        let mut spine_cross_row_cable_count = 0usize;
        for (cable_index, cable) in packed.cables.iter().enumerate() {
            if !matches!(packed.cable_segment_type[cable_index], 1 | 3) {
                continue;
            }
            let connector_a = cable[0] as usize;
            let connector_b = cable[1] as usize;
            let rack_a = packed.connectors[connector_a][3] as usize;
            let rack_b = packed.connectors[connector_b][3] as usize;
            assert!(
                !rowless_rack_indices.contains(&rack_a) && !rowless_rack_indices.contains(&rack_b),
                "{structure_path} tray cable {} touches an untyped rowless rack",
                packed.cable_ids[cable_index]
            );

            let row_a = base.racks[rack_a][5];
            let row_b = base.racks[rack_b][5];
            if row_a == row_b {
                assert_eq!(
                    packed.cable_cross_x[cable_index], None,
                    "{structure_path} same-row tray cable {} has a cross-row coordinate",
                    packed.cable_ids[cable_index]
                );
            } else {
                cross_row_cable_count += 1;
                let cross_x = packed.cable_cross_x[cable_index].unwrap_or_else(|| {
                    panic!(
                        "{structure_path} cross-row tray cable {} lacks an exact crossing",
                        packed.cable_ids[cable_index]
                    )
                });
                assert!(
                    cross_x.is_finite(),
                    "{structure_path} cross-row tray cable {} has non-finite crossing {cross_x}",
                    packed.cable_ids[cable_index],
                );
                let row_a_name = &base.string_tables.rows[row_a as usize];
                let row_b_name = &base.string_tables.rows[row_b as usize];
                if is_spine_row(row_a_name) || is_spine_row(row_b_name) {
                    spine_cross_row_cable_count += 1;
                    let expected_x = expected_crossing(row_a_name, row_b_name);
                    assert!(
                        (f64::from(cross_x) - expected_x).abs() < 1.0e-6,
                        "{structure_path} spine-row tray cable {} has crossing {cross_x}, expected {expected_x}",
                        packed.cable_ids[cable_index],
                    );
                }
            }
        }
        assert!(
            cross_row_cable_count > 0,
            "{structure_path} must exercise exact cross-row tray routing"
        );
        assert!(
            spine_cross_row_cable_count > 0,
            "{structure_path} must exercise exact leaf-row to spine-row tray routing"
        );
    }
}

#[test]
fn packed_base_carries_physical_constraint_overlay_fields() {
    // Native facility project: the obstacles, pathways and route policy come
    // from its constraints. It authors no blocked-by relation and no power
    // domain, so those two overlay inputs are supplied on the view itself and
    // must be carried through unchanged.
    let fabric = common::compile("examples/designs/facility-constraints/design.v");
    let mut mv = fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
    let obstacle = mv.facility.as_ref().unwrap().obstacles[0].id.clone();
    mv.pathways[0].segments[0].blocked = true;
    mv.pathways[0].segments[0].blocked_by = vec![obstacle.clone()];
    mv.power_domains
        .push(fabric_model::materialized::MvPowerDomain {
            id: "pdu-a".into(),
            name: None,
            max_kw: 120.0,
            selector: None,
            members: vec![],
            used_kw: None,
            utilization: None,
            violations: vec![],
        });

    let (base, _maps) = build_packed_base(&mv).expect("valid exact packed base");

    assert_eq!(base.facility.as_ref().unwrap().obstacles[0].id, obstacle);
    assert_eq!(base.pathways[0].segments[0].blocked_by, vec![obstacle]);
    assert_eq!(base.power_domains[0].id, "pdu-a");
    assert_eq!(base.route_policies[0].id, mv.route_policies[0].id);
    assert_eq!(base.route_policies[0].id, "avoid-columns");
}
