//! Actual full-sized named-200MW hyperscale authoring, then source-free saved-model
//! inspection, validation and artifact workflows (RT-ARCH-833 piece R5b).
//!
//! `computwin build` builds each of these designs as a term project (RT-ARCH-833 piece R5a): a
//! directory with `model.sqlite`, its seal `trust/model.sqlite.json` and, because the design is
//! within the expansion bound its model records, the graph; and no `system-model.json`. Modules
//! are repeated structurally, so the journey asks each fact ONCE PER TERM (class) with its
//! multiplicity, never per instance, and every number comes from a formula of the design's
//! dimensions (`Dimensions`): nothing is copied from an output. The one place that lists every
//! instance is the cable schedule and the segments of the connections, which both list every
//! cable by nature.
//!
//! Plain tests, no size lane. The structure and planar journeys are in their own test binaries
//! (`verilog_hyperscale_structure_source`, `verilog_hyperscale_planar_source`): the three take
//! about 15 minutes in one binary and about 6 side by side.

include!("support/hyperscale_200mw.rs");

#[test]
fn hyperscale_200mw_full_project_builds_and_reopens_without_sources() {
    project_builds_and_reopens_without_sources(Expected {
        project: "hyperscale-200mw",
        dimensions: FULL,
        optic: "osfp_400g_mpo12",
    });
}

#[test]
fn hyperscale_200mw_info_from_the_seal_matches_the_authored_dimensions() {
    let directory = tempfile::tempdir().unwrap();
    let source = stage(directory.path(), "hyperscale-200mw", None);
    let workspace = directory.path().join("workspace");
    term_journey::timed(
        "design_for_info",
        term_journey::cli()
            .arg("design")
            .arg(source.join("design.v"))
            .arg("--workspace")
            .arg(&workspace),
    );
    fs::remove_dir_all(source).unwrap();
    let desired = workspace.join("desired");
    assert!(desired.join("model.sqlite").is_file());
    assert!(!desired.join("meta.json").exists());
    let info = String::from_utf8(term_journey::timed(
        "info_from_seal",
        term_journey::cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("info")
            .arg(&desired),
    ))
    .unwrap();

    // Each tray has 576 NVLink incidences and the same number of switch-side
    // forwarding edges. The Ethernet switches also forward each of their ports.
    let nvlink = FULL.computers() * u128::from(NVLINK_PORTS);
    let leaf_ports = FULL.leaf_racks() * LEAF_PORTS;
    let spine_ports = FULL.spine_racks() * SPINE_PORTS;
    let crossbars = FULL.computers() + FULL.leaf_racks() + FULL.spine_racks();
    let endpoints = FULL.computers() * FULL.nics;
    let vertices = 2 * nvlink + leaf_ports + spine_ports + crossbars + endpoints;
    let strands = 12; // Configured MPO12 fiber specification for this project.
    let edges = 2 * nvlink + leaf_ports + spine_ports + strands * FULL.connections();
    for line in [
        format!("  Vertices: {vertices}"),
        format!("  Edges: {edges}"),
        format!(
            "Reachability: domains {}, compute endpoints {endpoints}",
            FULL.nics
        ),
        "Degree statistics (exact):".to_owned(),
        "  Min degree: 1".to_owned(),
        format!("  Max degree: {NVLINK_PORTS}"),
        format!("  Avg degree: {:.2}", 2.0 * edges as f64 / vertices as f64),
    ] {
        assert!(
            info.lines().any(|actual| actual == line),
            "missing {line:?}\n{info}"
        );
    }
}

/// The formulas of the dimensions hold for the class facts and the inventory of the same design
/// at other dimensions, in process: they are the formulas the three journeys hold the full-size
/// models to.
#[test]
fn the_journey_formulas_hold_at_other_dimensions() {
    for (project, nics, optic, rows, racks, leaf_racks, spines) in [
        (
            "hyperscale-200mw",
            2u128,
            "osfp_400g_mpo12",
            2u128,
            3u128,
            2u128,
            4u128,
        ),
        ("hyperscale-200mw", 2, "osfp_400g_mpo12", 1, 2, 1, 2),
        ("hyperscale-200mw-planar", 4, "osfp_400g_mpo8", 2, 3, 2, 4),
    ] {
        let d = Dimensions {
            rows,
            racks,
            leaf_racks,
            spines,
            ..FULL.with_nics(nics)
        };
        let directory = tempfile::tempdir().unwrap();
        let source = stage(
            directory.path(),
            project,
            Some(
                json!({"ROWS": rows, "RACKS": racks, "LEAF_RACKS": leaf_racks,
                "UPLINKS": d.uplinks, "SPINES": spines}),
            ),
        );
        let archive = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            &source.join("design.v"),
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap();
        let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
        assert_eq!(
            stored.instances,
            d.instances(),
            "{rows}x{racks}x{leaf_racks}x{spines}"
        );
        check_classes(&stored.model, &d, optic);
        assert_eq!(cables_by_class(&stored.model), d.cables_by_length());
        let inventory = fabric_engine::model_inventory::inventory(&stored.model);
        let counts: BTreeMap<String, Option<u128>> = inventory
            .counts
            .iter()
            .map(|(table, n)| (table.name().to_owned(), *n))
            .collect();
        check_inventory(&counts, &d);
    }
}

/// RT-ARCH-891: the journey on the minimal copy of the design (every repeated module placed at
/// least twice) with its connections and segments compared with the flat view: the full-size
/// journey does not expand the design flat.
#[test]
fn hyperscale_200mw_minimal_copy_journey_equals_the_flat_view() {
    minimal_copy_journey_equals_the_flat_view(Expected {
        project: "hyperscale-200mw",
        dimensions: FULL,
        optic: "osfp_400g_mpo12",
    });
}
