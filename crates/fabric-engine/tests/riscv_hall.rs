#![cfg(feature = "verilog")]
use fabric_verilog::specification::ComponentKind;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

#[derive(Debug)]
struct HallModel {
    archive: tempfile::TempDir,
    fabric: fabric_model::FabricDef,
    components: BTreeMap<String, std::sync::Arc<fabric_verilog::specification::BoundSpecification>>,
}

fn hall_from_stored(
    archive: tempfile::TempDir,
    stored: &fabric_engine::model_store::StoredModel,
) -> anyhow::Result<HallModel> {
    let tables = stored.component_tables()?;
    let mut bindings = BTreeMap::new();
    for id in tables.component_bindings.keys() {
        let bound = fabric_engine::verilog_persistence::bound_from_tables(
            &tables.component_specifications,
            &tables.component_bindings,
            id,
        )?;
        bindings.insert(id.clone(), std::sync::Arc::new(bound));
    }
    let mut components = BTreeMap::new();
    for (path, id) in tables.components {
        components.insert(path, bindings[&id].clone());
    }
    Ok(HallModel {
        archive,
        fabric: stored.fabric()?,
        components,
    })
}

fn build_hall(entry: &std::path::Path) -> anyhow::Result<HallModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let archive = tempfile::tempdir()?;
    physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false)?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    hall_from_stored(archive, &stored)
}

// Independent population oracle: four rows of eight racks, two trays, two boards,
// two complete 128-core chips. A hidden ToR or reduced chip must fail this test.
#[test]
#[ignore = "full 256-chip hall qualification; run serially with --ignored"]
fn full_hall_has_four_rows_and_32768_real_cores() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/riscv-hall/design.v");
    assert!(path.is_file(), "missing runnable RISC-V hall design");
    let model = build_hall(&path).unwrap_or_else(|e| panic!("{e:#}"));
    check_hall(&model, 4, 2, 2, 32, 64, 256);
}

fn check_hall(
    model: &HallModel,
    rows: usize,
    leaves: usize,
    spines: usize,
    boards_per_row: usize,
    trays: usize,
    chips: usize,
) {
    for (kind, expected) in [
        (ComponentKind::Core, chips * 128),
        (ComponentKind::MemoryChip, chips * 128),
        (ComponentKind::CpuPackage, chips),
        (ComponentKind::Board, rows * boards_per_row),
        (ComponentKind::Computer, rows * boards_per_row),
        (ComponentKind::Tray, trays),
        (ComponentKind::Rack, rows * (8 + leaves) + spines),
    ] {
        assert_eq!(
            model
                .components
                .values()
                .filter(|c| c.specification.kind == kind)
                .count(),
            expected,
            "{kind:?}"
        );
    }
    let internal = model.fabric.internal_topology.as_ref().unwrap();
    internal.validate_fabric(&model.fabric).unwrap();
    let hierarchy = serde_json::to_value(&internal.hierarchy).unwrap();
    let nodes: BTreeMap<&str, &serde_json::Value> = hierarchy
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["path"].as_str().unwrap(), n))
        .collect();
    assert_eq!(
        nodes.len(),
        hierarchy.as_array().unwrap().len(),
        "unique hierarchy identities"
    );
    let mut row_boards = BTreeMap::<String, usize>::new();
    let mut row_racks = BTreeMap::<String, BTreeSet<String>>::new();
    let mut board_rows = BTreeMap::new();
    for compute in &model.fabric.computes {
        let tray = nodes[nodes[compute.path.as_str()]["parent_path"]
            .as_str()
            .unwrap()];
        let rack = nodes[tray["parent_path"].as_str().unwrap()];
        let row = nodes[rack["parent_path"].as_str().unwrap()];
        let hall = nodes[row["parent_path"].as_str().unwrap()];
        assert_eq!(tray["kind"], "tray");
        assert_eq!(rack["kind"], "rack");
        assert_eq!(row["kind"], "row");
        assert_eq!(hall["kind"], "hall");
        let row_path = row["path"].as_str().unwrap().to_owned();
        *row_boards.entry(row_path.clone()).or_default() += 1;
        row_racks
            .entry(row_path.clone())
            .or_default()
            .insert(rack["path"].as_str().unwrap().into());
        board_rows.insert(compute.path.as_str(), row_path);
    }
    assert_eq!(row_boards.len(), rows);
    assert!(row_boards.values().all(|&n| n == boards_per_row));
    assert!(row_racks.values().all(|r| r.len() == 8));
    assert_eq!(
        model.fabric.switches.len(),
        rows * leaves + spines,
        "eight row leaves and two hall spines; no ToR"
    );
    let mut owners = BTreeMap::new();
    for compute in &model.fabric.computes {
        assert_eq!(compute.ports.len(), 1, "one board NIC endpoint");
        for p in &compute.ports {
            owners.insert(p.path.as_str(), compute.path.as_str());
        }
    }
    let mut switch_rows = BTreeMap::new();
    for switch in &model.fabric.switches {
        let rack = nodes[nodes[switch.path.as_str()]["parent_path"].as_str().unwrap()];
        let row = nodes[rack["parent_path"].as_str().unwrap()];
        switch_rows.insert(switch.path.as_str(), row["path"].as_str().unwrap());
        for p in &switch.ports {
            owners.insert(p.path.as_str(), switch.path.as_str());
        }
    }
    // Enumerate the exact expected endpoint pairs independently from source nets.
    // Physical coordinates identify row/leaf/spine ordinals without source-name parsing.
    assert_eq!(
        model.fabric.racks.len(),
        rows * (8 + leaves) + spines,
        "complete physical rack population"
    );
    let racks: BTreeMap<_, _> = model
        .fabric
        .racks
        .iter()
        .map(|r| (r.id.as_str(), r))
        .collect();
    let fact = |path: &str, name: &str| {
        model.components[path].facts[name]
            .value
            .expect("known authored geometry fact")
    };
    let mut envelopes = Vec::new();
    let mut positions = BTreeSet::new();
    for rack in &model.fabric.racks {
        assert_eq!(
            rack.row.as_deref(),
            nodes[rack.id.as_str()]["parent_path"].as_str()
        );
        for (name, want) in [
            ("width", 600),
            ("depth", 1000),
            ("height", 2000),
            ("rack_units", 42),
        ] {
            assert_eq!(fact(&rack.id, name), want, "admitted rack {name}");
        }
        // RT-ARCH-754: the native envelope is exactly the authored dimensions.
        let envelope = rack.envelope_mm.expect("authored rack envelope");
        assert_eq!(
            (
                envelope.width_mm.get(),
                envelope.depth_mm.get(),
                envelope.height_mm.get()
            ),
            (600, 1000, 2000),
            "native rack envelope"
        );
        let p = rack.position_3d.as_ref().expect("authored rack position");
        envelopes.push((
            p.x,
            p.z,
            fact(&rack.id, "width") as f64 / 1000.0,
            fact(&rack.id, "depth") as f64 / 1000.0,
        ));
        assert_eq!(p.y, 0.0);
        assert!(
            positions.insert(((p.x * 1000.0).round() as i64, (p.z * 1000.0).round() as i64)),
            "overlapping rack envelopes"
        );
    }
    for (i, a) in envelopes.iter().enumerate() {
        for b in &envelopes[i + 1..] {
            assert!(
                (a.0 - b.0).abs() >= (a.2 + b.2) / 2.0 || (a.1 - b.1).abs() >= (a.3 + b.3) / 2.0,
                "overlapping admitted rack envelopes"
            );
        }
    }
    assert_eq!(
        model.fabric.device_rack_placements.len(),
        model.fabric.computes.len() + model.fabric.switches.len(),
        "complete equipment U placements"
    );
    let mut leaf_ports = BTreeMap::new();
    let mut spine_ports = BTreeMap::new();
    for switch in &model.fabric.switches {
        let rack_path = nodes[switch.path.as_str()]["parent_path"].as_str().unwrap();
        let p = racks[rack_path].position_3d.as_ref().unwrap();
        let placement = &model.fabric.device_rack_placements[&switch.path];
        assert_eq!(placement.rack_path, rack_path);
        assert_eq!(
            (placement.start_u, placement.height_u),
            (1, 1),
            "switch at U1 with height1U"
        );
        assert_eq!(fact(&switch.path, "rack_units"), 1);
        let leaf = row_boards.contains_key(switch_rows[switch.path.as_str()]);
        if leaf {
            let r = (p.z / 3.0).round() as usize;
            let l = ((p.x - 6.4) / 0.8).round() as usize;
            assert!(r < rows && l < leaves);
            assert!(
                (p.x - (800 * (8 + l)) as f64 / 1000.0).abs() < 1e-9,
                "exact leaf rack X"
            );
            assert_eq!(p.z, (3000 * r) as f64 / 1000.0, "exact leaf rack Z");
            leaf_ports.insert((r, l), &switch.ports);
        } else {
            assert_eq!(p.z, rows as f64 * 3.0, "spines at authored hall end");
            let n = (p.x / 0.8).round() as usize;
            assert!(n < spines);
            assert!(
                (p.x - (800 * n) as f64 / 1000.0).abs() < 1e-9,
                "exact spine rack X"
            );
            spine_ports.insert(n, &switch.ports);
        }
    }
    assert_eq!(leaf_ports.len(), rows * leaves);
    assert_eq!(spine_ports.len(), spines);
    fn pair(a: &str, b: &str) -> (String, String) {
        if a < b {
            (a.into(), b.into())
        } else {
            (b.into(), a.into())
        }
    }
    let mut expected = BTreeSet::new();
    for (r, (row, _)) in row_boards.iter().enumerate() {
        let mut computers: Vec<_> = model
            .fabric
            .computes
            .iter()
            .filter(|c| board_rows[c.path.as_str()] == *row)
            .collect();
        computers.sort_by_key(|c| &c.path);
        let rack_path = nodes[nodes[computers[0].path.as_str()]["parent_path"]
            .as_str()
            .unwrap()]["parent_path"]
            .as_str()
            .unwrap();
        assert_eq!(
            racks[rack_path].position_3d.as_ref().unwrap().z,
            r as f64 * 3.0
        );
        for (q, c) in computers.iter().enumerate() {
            let tray = nodes[nodes[c.path.as_str()]["parent_path"].as_str().unwrap()];
            let rack = tray["parent_path"].as_str().unwrap();
            let p = racks[rack].position_3d.as_ref().unwrap();
            assert!((p.x - (q / (boards_per_row / 8)) as f64 * 0.8).abs() < 1e-9);
            assert_eq!(p.z, r as f64 * 3.0);
            let placement = &model.fabric.device_rack_placements[&c.path];
            assert_eq!(placement.rack_path, rack);
            assert_eq!(
                (placement.start_u, placement.height_u),
                (1 + 2 * (q % (boards_per_row / 8)) as u32, 2),
                "computer U and height"
            );
            assert_eq!(fact(&c.path, "rack_units"), 2);
            assert!(
                u64::from(placement.start_u + placement.height_u - 1) <= fact(rack, "rack_units")
            );

            expected.insert(pair(
                &c.ports[0].path,
                &leaf_ports[&(r, q % leaves)][q / leaves].path,
            ));
        }
    }
    for r in 0..rows {
        for l in 0..leaves {
            for n in 0..spines {
                expected.insert(pair(
                    &leaf_ports[&(r, l)][32 + n].path,
                    &spine_ports[&n][r * leaves + l].path,
                ));
            }
        }
    }
    let actual: BTreeSet<_> = model
        .fabric
        .connections
        .iter()
        .map(|e| pair(&e.src_path, &e.dst_path))
        .collect();
    assert_eq!(
        actual, expected,
        "exact board round-robin and reserved leaf-spine endpoint policy"
    );
    let mut used = BTreeSet::new();
    let mut degree = BTreeMap::<&str, usize>::new();
    let mut compute_edges = 0;
    let mut switch_edges = 0;
    for edge in &model.fabric.connections {
        assert!(
            used.insert(edge.src_path.as_str()),
            "multiply bound source port"
        );
        assert!(
            used.insert(edge.dst_path.as_str()),
            "multiply bound destination port"
        );
        let a = owners[edge.src_path.as_str()];
        let b = owners[edge.dst_path.as_str()];
        *degree.entry(a).or_default() += 1;
        *degree.entry(b).or_default() += 1;
        if let Some(row) = board_rows.get(a).or_else(|| board_rows.get(b)) {
            let switch = if board_rows.contains_key(a) { b } else { a };
            assert_eq!(
                switch_rows[switch], row,
                "board must attach to its physical row"
            );
            compute_edges += 1;
        } else {
            // Leaf-leaf cross-row bypasses and spine-spine links are forbidden.
            assert_ne!(switch_rows[a], switch_rows[b]);
            let a_compute_row = row_boards.contains_key(switch_rows[a]);
            let b_compute_row = row_boards.contains_key(switch_rows[b]);
            assert_ne!(
                a_compute_row, b_compute_row,
                "every switch link is leaf-spine"
            );
            switch_edges += 1;
        }
    }
    assert_eq!(compute_edges, rows * boards_per_row);
    assert_eq!(switch_edges, rows * leaves * spines);
    for compute in &model.fabric.computes {
        assert_eq!(degree[compute.path.as_str()], 1);
    }
    for switch in &model.fabric.switches {
        let leaf = row_boards.contains_key(switch_rows[switch.path.as_str()]);
        assert_eq!(
            degree[switch.path.as_str()],
            if leaf {
                boards_per_row / leaves + spines
            } else {
                rows * leaves
            }
        );
        assert_eq!(switch.ports.len(), if leaf { 36 } else { 16 });
    }
}

fn developer_project() -> tempfile::TempDir {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = tempfile::tempdir().unwrap();
    let mut manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("examples/designs/riscv-hall/design.json")).unwrap(),
    )
    .unwrap();
    for field in ["sources", "specifications", "constraints"] {
        for (i, value) in manifest[field]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            let source = root
                .join("examples/designs/riscv-hall")
                .join(value.as_str().unwrap());
            let name = format!(
                "{field}-{i}.{}",
                source.extension().unwrap().to_str().unwrap()
            );
            std::fs::copy(&source, dir.path().join(&name)).unwrap();
            *value = serde_json::Value::String(name);
        }
    }
    manifest["parameters"] =
        serde_json::json!({"ROWS":2,"LEAVES":1,"SPINES":1,"TRAYS":1,"BOARDS":1,"CHIPS":1});
    std::fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    dir
}
#[test]
fn developer_hall_keeps_sixteen_complete_128_core_chips() {
    use fabric_engine::model_store::physical;
    let dir = developer_project();
    let model = build_hall(&dir.path().join("sources-0.v")).unwrap_or_else(|e| panic!("{e:#}"));
    check_hall(&model, 2, 1, 1, 8, 16, 16);
    let archive = model.archive;
    drop(dir); // Reopen with every authored source unavailable.
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let reopened = hall_from_stored(archive, &stored).unwrap();
    check_hall(&reopened, 2, 1, 1, 8, 16, 16);
}

#[test]
fn independent_hall_oracle_rejects_broken_adjacency_and_placement() {
    let dir = developer_project();
    let mut model = build_hall(&dir.path().join("sources-0.v")).unwrap_or_else(|e| panic!("{e:#}"));
    check_hall(&model, 2, 1, 1, 8, 16, 16);
    let rejects = |m: &HallModel| {
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check_hall(
                m, 2, 1, 1, 8, 16, 16
            )))
            .is_err(),
            "deliberately broken hall passed independent oracle"
        );
    };
    let edge = model.fabric.connections.pop().unwrap();
    rejects(&model); // Missing required uplink/attachment.
    model.fabric.connections.push(edge.clone());
    model.fabric.connections.push(edge);
    rejects(&model); // Duplicate cable / multiply bound port.
    model.fabric.connections.pop();
    let board_ports: BTreeSet<_> = model
        .fabric
        .computes
        .iter()
        .map(|c| c.ports[0].path.clone())
        .collect();
    let index = model
        .fabric
        .connections
        .iter()
        .position(|e| board_ports.contains(&e.src_path) || board_ports.contains(&e.dst_path))
        .unwrap();
    let original = model.fabric.connections[index].clone();
    let switch_port = if board_ports.contains(&original.src_path) {
        &original.dst_path
    } else {
        &original.src_path
    };
    let other_leaf = model
        .fabric
        .switches
        .iter()
        .find(|s| s.ports.len() == 36 && !s.ports.iter().any(|p| p.path == *switch_port))
        .unwrap();
    if board_ports.contains(&original.src_path) {
        model.fabric.connections[index].dst_path = other_leaf.ports[31].path.clone();
    } else {
        model.fabric.connections[index].src_path = other_leaf.ports[31].path.clone();
    }
    rejects(&model); // Board attached to a valid but wrong-row leaf port.
    model.fabric.connections[index] = original;
    let index = model
        .fabric
        .connections
        .iter()
        .position(|e| !board_ports.contains(&e.src_path) && !board_ports.contains(&e.dst_path))
        .unwrap();
    let original = model.fabric.connections[index].clone();
    let leaf = model
        .fabric
        .switches
        .iter()
        .find(|s| {
            s.ports
                .iter()
                .any(|p| p.path == original.src_path || p.path == original.dst_path)
                && s.ports.len() == 36
        })
        .unwrap();
    let other_leaf = model
        .fabric
        .switches
        .iter()
        .find(|s| s.ports.len() == 36 && s.path != leaf.path)
        .unwrap();
    if leaf.ports.iter().any(|p| p.path == original.src_path) {
        model.fabric.connections[index].dst_path = other_leaf.ports[31].path.clone();
    } else {
        model.fabric.connections[index].src_path = other_leaf.ports[31].path.clone();
    }
    rejects(&model); // A cross-row leaf-leaf cable bypasses the spine tier.
    model.fabric.connections[index] = original;
    let row = model.fabric.racks[0].row.clone();
    model.fabric.racks[0].row = Some("wrong-row".into());
    rejects(&model);
    model.fabric.racks[0].row = row;
    let position = model.fabric.racks[0].position_3d.clone();
    model.fabric.racks[0].position_3d = model.fabric.racks[1].position_3d.clone();
    model.fabric.racks[0].position_3d.as_mut().unwrap().x += 0.1;
    rejects(&model); // Distinct positions still have overlapping configured envelopes.
    model.fabric.racks[0].position_3d = position;
    let rack = model.fabric.racks.pop().unwrap();
    rejects(&model); // Missing physical rack.
    model.fabric.racks.push(rack);
    check_hall(&model, 2, 1, 1, 8, 16, 16);
}

#[test]
fn hall_rejects_out_of_contract_population_before_publication() {
    let dir = developer_project();
    let manifest = dir.path().join("design.json");
    let original: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    for (key, value) in [
        ("ROWS", 1),
        ("ROWS", 5),
        ("LEAVES", 3),
        ("SPINES", 3),
        ("TRAYS", 0),
        ("BOARDS", 3),
        ("CHIPS", 0),
    ] {
        let mut changed = original.clone();
        changed["parameters"][key] = value.into();
        std::fs::write(&manifest, serde_json::to_vec(&changed).unwrap()).unwrap();
        let result = build_hall(&dir.path().join("sources-0.v"));
        assert!(result.is_err(), "admitted {key}={value}");
        assert!(format!("{:#}", result.err().unwrap())
            .contains("rt_error_riscv_hall_population_out_of_range"));
    }
}

#[test]
fn independent_geometry_oracle_rejects_small_switch_displacements() {
    let dir = developer_project();
    let mut model = build_hall(&dir.path().join("sources-0.v")).unwrap();
    for radix in [36, 16] {
        let switch = model
            .fabric
            .switches
            .iter()
            .find(|s| s.ports.len() == radix)
            .unwrap();
        let placement = &model.fabric.device_rack_placements[&switch.path];
        let index = model
            .fabric
            .racks
            .iter()
            .position(|r| r.id == placement.rack_path)
            .unwrap();
        let original = model.fabric.racks[index].position_3d.clone();
        model.fabric.racks[index].position_3d.as_mut().unwrap().x += 0.1;
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check_hall(
                &model, 2, 1, 1, 8, 16, 16
            )))
            .is_err(),
            "100mm switch rack shift passed oracle"
        );
        model.fabric.racks[index].position_3d = original;
    }
}

#[test]
fn independent_geometry_oracle_rejects_dimensions_and_equipment_u_mutations() {
    let dir = developer_project();
    let mut model = build_hall(&dir.path().join("sources-0.v")).unwrap();
    let rejects = |model: &HallModel| {
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check_hall(
                model, 2, 1, 1, 8, 16, 16
            )))
            .is_err(),
            "broken dimensions/U passed oracle"
        )
    };
    let rack = model.fabric.racks[0].id.clone();
    let envelope = model.fabric.racks[0].envelope_mm;
    model.fabric.racks[0].envelope_mm.as_mut().unwrap().width_mm =
        std::num::NonZeroU64::new(601).unwrap();
    rejects(&model);
    model.fabric.racks[0].envelope_mm = envelope;
    for name in ["width", "depth", "height", "rack_units"] {
        let original = model.components[&rack].clone();
        std::sync::Arc::make_mut(model.components.get_mut(&rack).unwrap())
            .facts
            .get_mut(name)
            .unwrap()
            .value = Some(9999);
        rejects(&model);
        model.components.insert(rack.clone(), original);
    }
    for owner in [
        model.fabric.computes[0].path.clone(),
        model.fabric.switches[0].path.clone(),
    ] {
        let original = model.fabric.device_rack_placements[&owner].clone();
        model
            .fabric
            .device_rack_placements
            .get_mut(&owner)
            .unwrap()
            .start_u += 1;
        rejects(&model);
        model
            .fabric
            .device_rack_placements
            .insert(owner.clone(), original.clone());
        model
            .fabric
            .device_rack_placements
            .get_mut(&owner)
            .unwrap()
            .height_u += 1;
        rejects(&model);
        model.fabric.device_rack_placements.remove(&owner);
        rejects(&model);
        model.fabric.device_rack_placements.insert(owner, original);
    }
    check_hall(&model, 2, 1, 1, 8, 16, 16);
}
