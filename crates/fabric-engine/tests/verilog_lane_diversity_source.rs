#![cfg(feature = "verilog")]
//! The lane-diversity designs, verified by analysis (RT-ARCH-809): wiring, cable chains,
//! reachability domains and installed optics are formulas of each design's dimensions
//! (`support/lane_analysis.rs`) checked against the product's analyses, and every wrong design in
//! `lane::mutations_are_rejected` must be flagged. No saved expansion is read.
use std::{fs, path::PathBuf};

include!("support/topology_analysis.rs");
include!("support/lane_analysis.rs");

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

struct LaneModel {
    entry: PathBuf,
    seal: fabric_engine::model_store::Seal,
    fabric: fabric_model::FabricDef,
}

impl std::fmt::Debug for LaneModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaneModel")
            .field("entry", &self.entry)
            .finish()
    }
}

impl lane::HasFabric for LaneModel {
    fn as_fabric(&self) -> &fabric_model::FabricDef {
        &self.fabric
    }
}

fn build_lane(entry: &std::path::Path) -> anyhow::Result<LaneModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir()?;
    let built = physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false)?;
    let (_, db) = physical::open_archive(archive.path())?;
    let fabric = physical::load_primary(&db)?.fabric()?;
    Ok(LaneModel {
        entry: entry.to_path_buf(),
        seal: built.seal,
        fabric,
    })
}

fn compile_example(name: &str) -> LaneModel {
    let project = root().join(format!("examples/designs/lane-diversity-{name}/design.v"));
    assert!(
        project.is_file(),
        "missing complete native lane-diversity project for {name}"
    );
    build_lane(&project).unwrap()
}

/// The shared checks of one design: the analyses hold, and the persisted archive rebuilds
/// deterministically with identical fabric.
fn check(native: &LaneModel, kind: &lane::Kind) {
    assert_eq!(
        lane::violations(native, kind),
        Vec::<String>::new(),
        "{kind:?}"
    );
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = fabric_engine::model_store::physical::rebuild_matching(
        &native.entry,
        replay_dir.path(),
        fabric_model::optical::ConstraintMode::Strict,
        &native.seal,
    )
    .unwrap();
    assert_eq!(replayed.model_id, native.seal.model_id);
    assert_eq!(replayed.sha256, native.seal.sha256);
    let (_, db) = fabric_engine::model_store::physical::open_archive(replay_dir.path()).unwrap();
    let restored = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    assert_eq!(
        serde_json::to_value(&restored).unwrap(),
        serde_json::to_value(&native.fabric).unwrap()
    );
}

/// One 800G optic per computer, with the connector faces the design names.
fn check_800g(native: &LaneModel, name: &str, kind: &lane::Kind) {
    let fabric = &native.fabric;
    assert_eq!(fabric.computes.len(), 1);
    assert!(fabric.computes.iter().all(|c| c.num_nics == 8));
    let installed: Vec<_> = fabric
        .transceivers
        .iter()
        .filter(|t| t.device_path.as_deref() == Some(fabric.computes[0].path.as_str()))
        .collect();
    assert_eq!(
        installed.len(),
        1,
        "one physical 800G optic, not eight NICs"
    );
    let faces = if name.contains("1xmpo16") {
        vec!["Mpo16"]
    } else if name.contains("2xmpo8") {
        vec!["Mpo8", "Mpo8"]
    } else {
        vec!["LcDuplex"; 8]
    };
    assert_eq!(installed[0].connector_types, faces);
    assert_eq!(installed[0].capacity_bps, 800_000_000_000);
    assert_eq!(installed[0].standard_lane_count().unwrap(), 8);
    check(native, kind);
    if name.contains("1xmpo16") {
        assert_face_cuts_fail_exact_lanes(fabric, 8);
    } else if name.contains("2xmpo8") {
        assert_face_cuts_fail_exact_lanes(fabric, 4);
    }
}

#[test]
fn lane800_1xmpo16_satisfies_its_parameter_derived_structure() {
    let native = compile_example("800g-1xmpo16");
    check_800g(
        &native,
        "800g_1xmpo16",
        &lane::Kind::Lane800 {
            leaf_rows: 1,
            faces: 1,
        },
    );
}

#[test]
fn lane800_2xmpo8_satisfies_its_parameter_derived_structure() {
    let native = compile_example("800g-2xmpo8");
    check_800g(
        &native,
        "800g_2xmpo8",
        &lane::Kind::Lane800 {
            leaf_rows: 1,
            faces: 2,
        },
    );
}

#[test]
fn lane800_2xmpo8_two_leaf_rows_satisfies_its_parameter_derived_structure() {
    let native = compile_example("800g-2xmpo8-two-leaf-rows");
    let kind = lane::Kind::Lane800 {
        leaf_rows: 2,
        faces: 2,
    };
    check_800g(&native, "800g_2xmpo8_two_leaf_rows", &kind);
    lane::mutations_are_rejected(&native, &kind);
}

#[test]
fn lane800_8xlc_satisfies_its_parameter_derived_structure() {
    let native = compile_example("800g-8xlc");
    let kind = lane::Kind::Lane800 {
        leaf_rows: 1,
        faces: 8,
    };
    check_800g(&native, "800g_8xlc", &kind);
    lane::mutations_are_rejected(&native, &kind);
}

#[test]
fn breakout_2xmpo8_satisfies_its_parameter_derived_structure() {
    let native = compile_example("breakout-2xmpo8");
    let kind = lane::Kind::Breakout { racks: 4 };
    assert_eq!(native.fabric.computes.len(), 64);
    check(&native, &kind);
    lane::mutations_are_rejected(&native, &kind);
}

#[test]
fn cross_row_diversity_satisfies_its_parameter_derived_structure() {
    let native = compile_example("cross-row-diversity");
    let kind = lane::Kind::Fanout {
        nics: 8,
        rows: 2,
        spines: 2,
        uplink_mm: 24000,
        positions: 8,
    };
    assert_eq!(native.fabric.computes.len(), 128);
    check(&native, &kind);
    lane::mutations_are_rejected(&native, &kind);
}

#[test]
fn lane_per_connector_satisfies_its_parameter_derived_structure() {
    let native = compile_example("lane-per-connector");
    let kind = lane::Kind::Fanout {
        nics: 16,
        rows: 1,
        spines: 1,
        uplink_mm: 12000,
        positions: 2,
    };
    assert_eq!(native.fabric.computes.len(), 64);
    check(&native, &kind);
}

#[test]
fn single_trunk_satisfies_its_parameter_derived_structure() {
    let native = compile_example("single-trunk");
    let kind = lane::Kind::Single { racks: 4 };
    assert_eq!(native.fabric.computes.len(), 64);
    check(&native, &kind);
    lane::mutations_are_rejected(&native, &kind);
}

#[test]
fn single_trunk_generated_populations_satisfy_their_parameter_derived_structure() {
    for racks in [1, 2, 3] {
        let dir = copy_lane_project(racks, "single_trunk");
        let native = build_lane(&dir.path().join("design.v")).unwrap();
        assert_eq!(native.fabric.computes.len(), racks * 16);
        check(&native, &lane::Kind::Single { racks });
    }
}

#[test]
fn switch_breakout_generated_populations_satisfy_their_parameter_derived_structure() {
    for racks in [1, 2, 3] {
        let dir = copy_lane_project(racks, "breakout_2xmpo8");
        let native = build_lane(&dir.path().join("design.v")).unwrap();
        assert_eq!(native.fabric.computes.len(), racks * 16);
        check(&native, &lane::Kind::Breakout { racks });
    }
}

fn copy_lane_project(racks: usize, name: &str) -> tempfile::TempDir {
    let (project_name, library_name) = match name {
        "single_trunk" => ("lane-diversity-single-trunk", "lane_diversity.v"),
        "breakout_2xmpo8" => (
            "lane-diversity-breakout-2xmpo8",
            "lane_diversity_breakout.v",
        ),
        _ => panic!("unsupported lane project"),
    };
    let temp = tempfile::tempdir().unwrap();
    let project = root().join("examples/designs").join(project_name);
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(project.join(file), temp.path().join(file)).unwrap();
    }
    for directory in ["devices", "topologies"] {
        fs::create_dir(temp.path().join(directory)).unwrap();
    }
    for file in [
        format!("devices/{library_name}"),
        format!("topologies/{library_name}"),
        "topologies/rotating_tier.v".to_owned(),
        "topologies/edge_enterprise.v".to_owned(),
    ] {
        fs::copy(root().join("libraries").join(&file), temp.path().join(file)).unwrap();
    }
    fs::copy(
        root().join(format!("specifications/configured/{project_name}.json")),
        temp.path().join("spec.json"),
    )
    .unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    manifest["parameters"]["COMPUTE_RACKS"] = racks.into();
    manifest["library_dirs"] = serde_json::json!(["devices", "topologies"]);
    manifest["specifications"] = serde_json::json!(["spec.json"]);
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    temp
}
#[test]
fn single_trunk_rejects_population_beyond_original_row() {
    let source = copy_lane_project(5, "single_trunk");
    let error = build_lane(&source.path().join("design.v")).unwrap_err();
    assert!(
        format!("{error:#}").contains("rt_error_single_trunk_racks_must_fit_original_row"),
        "{error:#}"
    );
}

#[test]
fn switch_breakout_rejects_population_beyond_original_row() {
    let source = copy_lane_project(5, "breakout_2xmpo8");
    let error = build_lane(&source.path().join("design.v")).unwrap_err();
    assert!(
        format!("{error:#}").contains("rt_error_breakout_racks_must_fit_original_row"),
        "{error:#}"
    );
}

/// One MPO patch carries every lane of its optic face: cutting it fails exactly
/// those lane routes, while a lane's private LC trunk fails only that lane.
fn assert_face_cuts_fail_exact_lanes(fabric: &fabric_model::FabricDef, lanes: usize) {
    let dir = tempfile::tempdir().unwrap();
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        fabric_graph::TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    let scope = fabric_engine::native_reachability_scope_contract(fabric).unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
    fabric_graph::EdgeSink::finish(&mut builder).unwrap();
    let graph = fabric_graph::FabricGraph::open(dir.path()).unwrap();
    let mut routes: std::collections::BTreeMap<&str, Vec<&fabric_model::ConnectionDef>> =
        Default::default();
    for connection in &fabric.connections {
        for segment in &connection.segment_cable_ids {
            routes.entry(segment).or_default().push(connection);
        }
    }
    let cut = |segment: &str| {
        let failed = graph.fail_cable_by_name(segment).unwrap();
        failed
            .edges
            .iter()
            .map(|edge| {
                let (a, b) = graph.edge(edge).unwrap().endpoints().unwrap();
                let mut ends = [a.id(), b.id()];
                ends.sort();
                ends
            })
            .collect::<std::collections::BTreeSet<_>>()
    };
    let expected = |connections: &[&fabric_model::ConnectionDef]| {
        connections
            .iter()
            .map(|c| {
                let mut ends = [
                    fabric_graph::VertexId::from_path(&c.src_path),
                    fabric_graph::VertexId::from_path(&c.dst_path),
                ];
                ends.sort();
                ends
            })
            .collect::<std::collections::BTreeSet<_>>()
    };
    let patches: Vec<_> = routes
        .iter()
        .filter(|(segment, _)| segment.contains("/patches["))
        .collect();
    assert_eq!(patches.len(), 8 / lanes);
    for (patch, connections) in patches {
        assert_eq!(connections.len(), lanes, "{patch}");
        assert_eq!(cut(patch), expected(connections), "{patch}");
    }
    let trunks: Vec<_> = routes
        .iter()
        .filter(|(segment, _)| segment.contains("/trunk"))
        .collect();
    assert_eq!(trunks.len(), 8);
    for (trunk, connections) in trunks {
        assert_eq!(connections.len(), 1, "{trunk}");
        assert_eq!(cut(trunk), expected(connections), "{trunk}");
    }
}

/// Copy the 2x MPO8 project with library text and specification mutations.
fn mutated_mpo_project(
    library: impl Fn(String) -> String,
    spec: impl Fn(&mut serde_json::Value),
) -> tempfile::TempDir {
    mutated_800g_project("lane-diversity-800g-2xmpo8", |d| d, library, spec)
}

/// Copy one 800G original project into a temporary directory with the maintained
/// `lane_diversity_800g.v` libraries and its configured specification, applying
/// the given rewrites to the design, the library text and the specification.
fn mutated_800g_project(
    project_name: &str,
    design: impl Fn(String) -> String,
    library: impl Fn(String) -> String,
    spec: impl Fn(&mut serde_json::Value),
) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let project = root().join("examples/designs").join(project_name);
    fs::copy(
        project.join("constraints.tcl"),
        temp.path().join("constraints.tcl"),
    )
    .unwrap();
    fs::write(
        temp.path().join("design.v"),
        design(fs::read_to_string(project.join("design.v")).unwrap()),
    )
    .unwrap();
    for directory in ["devices", "topologies"] {
        fs::create_dir(temp.path().join(directory)).unwrap();
        let file = format!("{directory}/lane_diversity_800g.v");
        let text = fs::read_to_string(root().join("libraries").join(&file)).unwrap();
        fs::write(temp.path().join(file), library(text)).unwrap();
    }
    let mut specs: serde_json::Value = serde_json::from_slice(
        &fs::read(root().join(format!("specifications/configured/{project_name}.json"))).unwrap(),
    )
    .unwrap();
    spec(&mut specs);
    fs::write(temp.path().join("spec.json"), specs.to_string()).unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = serde_json::json!(["devices", "topologies"]);
    manifest["specifications"] = serde_json::json!(["spec.json"]);
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    temp
}

/// RT-ARCH-125 parameter boundary: `PRODUCT` selects one of four configured
/// 800G optics (0-3). The `rt_spec` selectors fall through to the two-leaf-row
/// product for any other value, so without a guard `PRODUCT=4` would silently
/// build the two-leaf-row hardware under an unauthored product number. The
/// library must reject it by name; the authored value must still build.
#[test]
fn lane800_rejects_product_outside_the_authored_range() {
    let project = "lane-diversity-800g-2xmpo8-two-leaf-rows";
    let control = mutated_800g_project(project, |d| d, |l| l, |_| {});
    build_lane(&control.path().join("design.v")).expect("authored PRODUCT 3 builds");
    for product in ["4", "-1", "7"] {
        let bad = mutated_800g_project(
            project,
            |design| {
                assert_eq!(design.matches(".PRODUCT(3)").count(), 1);
                design.replace(".PRODUCT(3)", &format!(".PRODUCT({product})"))
            },
            |l| l,
            |_| {},
        );
        let error = match build_lane(&bad.path().join("design.v")) {
            Ok(_) => panic!("PRODUCT {product} was accepted as a configured 800G optic"),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            error.contains("rt_error_lane800_product_must_be_0_to_3"),
            "PRODUCT {product}: {error}"
        );
    }
}

fn component<'a>(specs: &'a mut serde_json::Value, id: &str) -> &'a mut serde_json::Value {
    specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap()
}

#[test]
fn lane_faces_reject_reordered_partial_and_noncontiguous_mappings() {
    let patch = ".b(front[f*LANES+:LANES])";
    let reject = |dir: tempfile::TempDir, expected: &str| {
        let error = match build_lane(&dir.path().join("design.v")) {
            Ok(_) => panic!("lane mutation compiled; expected {expected}"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains(expected), "{error}");
    };
    // Control: the unmutated copy compiles.
    let control = mutated_mpo_project(|text| text, |_| {});
    build_lane(&control.path().join("design.v")).unwrap();
    // Lane order reversed inside one face.
    reject(
        mutated_mpo_project(
            |text| {
                // Only the device library holds the patch; a missed edit compiles and fails.
                text.replace(
                    patch,
                    ".b({front[f*LANES],front[f*LANES+1],front[f*LANES+2],front[f*LANES+3]})",
                )
            },
            |_| {},
        ),
        "must mate the same lane of one whole face",
    );
    // A patch end straddling two optic faces.
    reject(
        mutated_mpo_project(
            |text| {
                text.replace(
                    patch,
                    ".b({front[(f*4+5)%8],front[(f*4+4)%8],front[(f*4+3)%8],front[(f*4+2)%8]})",
                )
            },
            |_| {},
        ),
        "must mate the same lane of one whole face",
    );
    // Panel face whose declared lane order disagrees with its terminal order.
    reject(
        mutated_mpo_project(
            |text| text,
            |specs| {
                let panel = component(specs, "lane.800g_2xmpo8.compute_panel.v1");
                panel["lane_groups"][0]["terminals"] =
                    serde_json::json!(["f0_1", "f0_0", "f0_2", "f0_3"]);
            },
        ),
        "not one contiguous ordered panel face",
    );
    // A fan-out cassette cannot claim a non-sequential lane permutation.
    reject(
        mutated_mpo_project(
            |text| text,
            |specs| {
                let panel = component(specs, "lane.800g_2xmpo8.compute_panel.v1");
                panel["panel"]["wiring"] = serde_json::json!("reverse");
            },
        ),
        "breakout requires straight-through lanes",
    );
    // Optic faces must carry exactly the connector's active Tx/Rx pairs.
    reject(
        mutated_mpo_project(
            |text| text,
            |specs| {
                let computer = component(specs, "lane.800g_2xmpo8.computer.v1");
                computer["lane_groups"] = serde_json::json!([
                    {"id": "face0", "terminals": ["nic0", "nic1", "nic2"]},
                    {"id": "face1", "terminals": ["nic3", "nic4", "nic5", "nic6", "nic7"]}
                ]);
                computer["terminals"][3]["lane_group"] = "face1".into();
            },
        ),
        "has 3 lanes but connector Mpo8 carries 4",
    );
}
