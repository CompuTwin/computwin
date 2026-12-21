#![cfg(feature = "verilog")]
//! Inventory fixtures do not claim missing physical NVL72 cable realizations.
use fabric_engine::{graph_lowering_cardinality, lower_fabric_to_graph};
use fabric_graph::{
    EdgeSink, FabricGraph, GraphBuilder, NodeType, ReachabilityScopeContract, TopologyMetadata,
};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::component_bindings;
const _: fn(&Value, &Value) -> String = component_bindings::binding_id;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn compile_stored(
    entry: &Path,
) -> anyhow::Result<(
    fabric_engine::model_store::Seal,
    fabric_engine::model_store::StoredModel,
)> {
    use fabric_engine::model_store::{physical, Seal, StoredModel};
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir()?;
    match physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false) {
        Ok(built) => {
            let (_, db) = physical::open_archive(archive.path())?;
            let stored = physical::load_primary(&db)?;
            Ok((built.seal, stored))
        }
        Err(err) => {
            if let Some(failed) = err.downcast_ref::<physical::FailedChecks>() {
                let only_empty_or_reach = failed
                    .violations
                    .iter()
                    .all(|v| v.invariant == "E7:NonEmptyOutput")
                    && failed
                        .checks
                        .report
                        .checks()
                        .iter()
                        .filter(|r| {
                            !r.passed && r.severity == fabric_validate::CheckSeverity::Error
                        })
                        .all(|r| {
                            matches!(
                                r.check_name(),
                                "E7:NonEmptyOutput"
                                    | "graph.full_mesh_reachability"
                                    | "graph.fabric_only_reachability"
                                    | "graph.no_partitions"
                            )
                        });
                if only_empty_or_reach {
                    let project = fabric_verilog::project::Project::load(entry)?;
                    let (registry, _) = fabric_engine::verilog::read_specifications(&project)?;
                    let mut frontend = fabric_verilog::elaborate::Elaborator::default();
                    frontend.omit_index_copies = true;
                    let mut design = frontend.elaborate_blocks(&project, &Default::default())?;
                    design.order_term_cells()?;
                    let authored = fabric_engine::build::scoped::evaluate(&project, &design)?;
                    let cx = fabric_engine::build::BuildCx::for_compilation(&design, &registry)?
                        .with_scoped(&authored);
                    let model = fabric_engine::build::term_build::portable_cells(
                        &project.root,
                        fabric_engine::build::term_lower(&cx)?,
                    )?;
                    let mut stored = StoredModel::new(model)?;
                    stored.bindings = fabric_engine::build::term_build::term_bindings(&cx)?;
                    let rel = fabric_engine::build::term_build::relative_evidence(
                        &project.root,
                        &design.evidence,
                    )?;
                    stored.sources =
                        fabric_engine::build::term_build::sources(&project, &design.evidence, &rel);
                    let dummy_seal = Seal {
                        model_format: fabric_model::format_id::SystemModelFormat::Physical,
                        sha256: "0".repeat(64),
                        model_id: format!("sha256:{}", "0".repeat(64)),
                        evidence_level: "diagnostic_only".into(),
                        graph: None,
                    };
                    return Ok((dummy_seal, stored));
                }
            }
            Err(err)
        }
    }
}
fn project(product: &str, optional: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::copy(
        root().join("libraries/devices/nvidia_nvl72.v"),
        dir.path().join("devices.v"),
    )
    .unwrap();
    let mut specifications: Value =
        serde_json::from_slice(&fs::read(root().join("specifications/nvidia/nvl72.json")).unwrap())
            .unwrap();
    if optional {
        for c in specifications["components"].as_array_mut().unwrap() {
            if let Some(interfaces) = c.get_mut("interfaces").and_then(Value::as_object_mut) {
                for i in interfaces.values_mut() {
                    i["required"] = Value::Bool(false);
                }
            }
        }
    }
    fs::write(
        dir.path().join("specifications.json"),
        serde_json::to_vec(&specifications).unwrap(),
    )
    .unwrap();
    fs::write(dir.path().join("design.v"), format!("module design; wire [71:0] gpu_links; wire [143:0] switch_links; rt_{product}_compute_tray compute(.nvlink(gpu_links)); rt_{product}_switch_tray switching(.nvlink(switch_links)); endmodule\n")).unwrap();
    fs::write(dir.path().join("design.json"), serde_json::to_vec(&serde_json::json!({"format":"computwin.design.v1","top":"design","sources":["design.v","devices.v"],"specifications":["specifications.json"]})).unwrap()).unwrap();
    dir
}

#[test]
fn native_hop_admissions_preserve_model_bytes_and_recheck_topology() {
    // The existing Ethernet-only hop fixture has no internal topology. Add
    // that same small network to the native chip inventory so both graph
    // preparation paths must check real topology during persistence admission.
    let dir = project("gb200", true);
    fs::copy(
        root().join("libraries/devices/fabric.v"),
        dir.path().join("fabric.v"),
    )
    .unwrap();
    fs::copy(
        root().join("specifications/illustrative.json"),
        dir.path().join("network.json"),
    )
    .unwrap();
    let design = fs::read_to_string(dir.path().join("design.v")).unwrap();
    fs::write(
        dir.path().join("design.v"),
        design.replace(
            "module design;",
            r#"
module network;
wire [15:0] p;
wire a,b;
rt_leaf16 leaf(.p(p));
rt_server left(.uplink(a)); rt_server right(.uplink(b));
rt_fiber #(.LENGTH_MM(1000)) ca(.a(a),.b(p[0]));
rt_fiber #(.LENGTH_MM(1000)) cb(.a(b),.b(p[1]));
endmodule
module design; network net();
"#,
        ),
    )
    .unwrap();
    fs::write(dir.path().join("constraints.tcl"), "set_property RT_REACHABILITY_TERMINALS [concat [get_pins net/left/uplink] [get_pins net/right/uplink]] [get_cells net]\nset_property RT_MAX_HOP_COUNT 4 [get_cells net]\n").unwrap();
    let manifest_path = dir.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    manifest["sources"]
        .as_array_mut()
        .unwrap()
        .push("fabric.v".into());
    manifest["specifications"]
        .as_array_mut()
        .unwrap()
        .push("network.json".into());
    manifest["constraints"] = serde_json::json!(["constraints.tcl"]);
    fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();

    let entry = dir.path().join("design.v");
    let (seal, stored) = compile_stored(&entry).unwrap();
    let mut fabric = stored.fabric().unwrap();
    assert!(fabric.internal_topology.is_some());
    assert!(!fabric.required_reachability_domains.is_empty());
    let model_bytes = serde_json::to_vec(&fabric).unwrap();
    for _ in 0..2 {
        let rebuild = tempfile::tempdir().unwrap();
        let rebuilt_seal = fabric_engine::model_store::physical::rebuild_matching(
            &entry,
            rebuild.path(),
            Default::default(),
            &seal,
        )
        .unwrap();
        assert_eq!(rebuilt_seal, seal);
        let (_, db) = fabric_engine::model_store::physical::open_archive(rebuild.path()).unwrap();
        let reopened = fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        assert_eq!(serde_json::to_vec(&reopened).unwrap(), model_bytes);
    }
    let original_template =
        std::mem::take(&mut fabric.internal_topology.as_mut().unwrap().instances[0].template);
    let error = fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::NativeCompilation,
        &crate::verilog_nvlink_ownership::checked_connector_catalog(),
        fabric_model::Unverified::new(
            fabric.clone(),
            fabric_model::Provenance::with_source("test", "empty template"),
        ),
    )
    .unwrap_err();
    assert!(
        format!("{error:#}").contains("empty template provenance")
            || format!("{error:#}").contains("template"),
        "{error:#}"
    );
    fabric.internal_topology.as_mut().unwrap().instances[0].template = original_template;
    assert_eq!(serde_json::to_vec(&fabric).unwrap(), model_bytes);
}

/// RT-ARCH-763: the NVLink envelope is the tray whose typed auxiliary kind is
/// NvSwitch, whatever its tier label. Lowering and the graph-count oracle both
/// skip its crossbar, so relabelling the tier changes no count.
#[test]
fn relabelled_nvswitch_tray_keeps_envelope_counts() {
    let dir = project("gb200", true);
    let (_, stored) = compile_stored(&dir.path().join("design.v")).unwrap();
    let mut fabric = stored.fabric().unwrap();
    let tray = fabric.switches[0].path.clone();
    assert_eq!(fabric.switches[0].tier, "nvlink");
    assert_eq!(
        fabric.auxiliary_switch_kinds.get(&tray),
        Some(&fabric_model::schema::NodeKind::NvSwitch)
    );
    fabric.switches[0].tier = "tray".into();
    let count = graph_lowering_cardinality(&fabric).unwrap();
    assert_eq!(
        (count.num_vertices, count.num_edges, count.num_cables),
        (218, 144, 0)
    );
    assert_eq!(
        fabric_verify::invariants::expected_graph_vertex_count(&fabric),
        218
    );
    assert_eq!(
        fabric_verify::invariants::expected_graph_edge_count(&fabric),
        Ok(144)
    );
    let graph_dir = tempfile::tempdir().unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        graph_dir.path(),
        TopologyMetadata {
            name: "relabelled-nvlink-tray".into(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    lower_fabric_to_graph(&fabric, ReachabilityScopeContract::Global, &mut builder).unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(graph_dir.path()).unwrap();
    assert_eq!(graph.num_vertices(), 218);
}

#[test]
fn native_nvl_ports_keep_gpu_and_asic_owners_without_tray_forwarding() {
    for product in ["gb200", "gb300"] {
        let dir = project(product, true);
        let entry = dir.path().join("design.v");
        let (seal, stored) = compile_stored(&entry).unwrap();
        let fabric_val = stored.fabric().unwrap();
        let fabric = &fabric_val;
        assert_eq!(fabric.computes.len(), 1);
        assert_eq!(fabric.computes[0].num_nics, 0);
        assert!(fabric.computes[0].ports.is_empty());
        assert_eq!(fabric.computes[0].num_nvlink_ports, 72);
        assert_eq!(fabric.computes[0].nvlink_ports.len(), 72);
        assert_eq!(fabric.switches[0].num_ports, 144);
        assert!(fabric.connections.is_empty());
        assert!(fabric.connectors.is_empty());
        fabric
            .internal_topology
            .as_ref()
            .unwrap()
            .validate_fabric(fabric)
            .unwrap();
        let count = graph_lowering_cardinality(fabric).unwrap();
        assert_eq!(
            fabric_verify::invariants::expected_graph_vertex_count(fabric),
            218
        );
        assert_eq!(
            fabric_verify::invariants::expected_graph_edge_count(fabric),
            Ok(144)
        );
        assert_eq!(
            (count.num_vertices, count.num_edges, count.num_cables),
            (218, 144, 0)
        );
        let graph_dir = tempfile::tempdir().unwrap();
        let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
            graph_dir.path(),
            TopologyMetadata {
                name: "nvlink-ownership".into(),
                num_vertices: count.num_vertices,
                estimated_edges: count.num_edges,
            },
            count.num_cables,
        )
        .unwrap();
        lower_fabric_to_graph(fabric, ReachabilityScopeContract::Global, &mut builder).unwrap();
        builder.finish().unwrap();
        let graph = FabricGraph::open(graph_dir.path()).unwrap();
        assert!(graph.vertex_by_path("compute#crossbar").is_none());
        assert!(graph.vertex_by_path("switching#crossbar").is_none());
        for g in 0..4 {
            let owner = format!("compute/gpus[{g}]/chip");
            assert!(graph.vertex_by_path(&format!("{owner}#crossbar")).is_none());
            for p in 0..18 {
                let v = graph
                    .vertex_by_path(&format!("compute/nvlink{}", g * 18 + p))
                    .unwrap();
                assert_eq!(v.node_type(), NodeType::GenericPort);
                assert_eq!(
                    v.parent_device().unwrap().id(),
                    fabric_graph::HierarchyNodeId::from_stable_name(&owner)
                );
            }
        }
        for a in 0..2 {
            let owner = format!("switching/asics[{a}]/chip");
            assert_eq!(
                graph
                    .vertex_by_path(&format!("{owner}#crossbar"))
                    .unwrap()
                    .node_type(),
                NodeType::CrossbarPort
            );
            for p in 0..72 {
                let v = graph
                    .vertex_by_path(&format!("switching/nvlink{}", a * 72 + p))
                    .unwrap();
                assert_eq!(v.node_type(), NodeType::NvSwitchPort);
                assert_eq!(
                    v.parent_device().unwrap().id(),
                    fabric_graph::HierarchyNodeId::from_stable_name(&owner)
                );
            }
        }
        let trusted = fabric_trust::validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::NativeCompilation,
            &crate::verilog_nvlink_ownership::checked_connector_catalog(),
            fabric_model::Unverified::new(
                fabric.clone(),
                fabric_model::Provenance::with_source("test", "nvlink ownership"),
            ),
        )
        .unwrap();
        fabric_trust::validate_lower_graph(
            &trusted,
            fabric_model::Unverified::new(
                graph,
                fabric_model::Provenance::with_source("test", "nvlink ownership"),
            ),
        )
        .unwrap();
        // Swap two GPU exports without changing any graph counts: trust must
        // compare exact chip ownership, not merely accept a tray population.
        let mut swapped = fabric.clone();
        let instance = swapped
            .internal_topology
            .as_mut()
            .unwrap()
            .instances
            .iter_mut()
            .find(|i| i.owner_path == "compute")
            .unwrap();
        let a = instance
            .bindings
            .iter()
            .position(|b| b.fabric_port_path == "compute/nvlink0")
            .unwrap();
        let b = instance
            .bindings
            .iter()
            .position(|b| b.fabric_port_path == "compute/nvlink18")
            .unwrap();
        let endpoint_a = instance.bindings[a].endpoint.clone();
        instance.bindings[a].endpoint = instance.bindings[b].endpoint.clone();
        instance.bindings[b].endpoint = endpoint_a;
        let trusted = fabric_trust::validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::NativeCompilation,
            &crate::verilog_nvlink_ownership::checked_connector_catalog(),
            fabric_model::Unverified::new(
                swapped,
                fabric_model::Provenance::with_source("test", "wrong GPU owner"),
            ),
        )
        .unwrap();
        assert!(fabric_trust::validate_lower_graph(
            &trusted,
            fabric_model::Unverified::new(
                FabricGraph::open(graph_dir.path()).unwrap(),
                fabric_model::Provenance::with_source("test", "original graph")
            )
        )
        .is_err());
        let mut no_forwarding = fabric.clone();
        for instance in &mut no_forwarding.internal_topology.as_mut().unwrap().instances {
            for component in &mut instance.topology.components {
                component.forwarding = None;
            }
        }
        let trusted = fabric_trust::validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::NativeCompilation,
            &crate::verilog_nvlink_ownership::checked_connector_catalog(),
            fabric_model::Unverified::new(
                no_forwarding,
                fabric_model::Provenance::with_source("test", "no forwarding"),
            ),
        )
        .unwrap();
        assert!(fabric_trust::validate_lower_graph(
            &trusted,
            fabric_model::Unverified::new(
                FabricGraph::open(graph_dir.path()).unwrap(),
                fabric_model::Provenance::with_source("test", "original graph")
            )
        )
        .is_err());
        let (_, rebuilt) = compile_stored(&entry).unwrap();
        let decoded = rebuilt.fabric().unwrap();
        assert_eq!(
            serde_json::to_value(&decoded).unwrap(),
            serde_json::to_value(fabric).unwrap()
        );
    }
}

#[test]
fn vendor_required_nvlink_interfaces_cannot_be_silently_left_unconnected() {
    let dir = project("gb200", false);
    let error = compile_stored(&dir.path().join("design.v")).unwrap_err();
    assert!(
        format!("{error:#}").contains("required physical endpoint"),
        "{error:#}"
    );
}

#[test]
fn missing_native_chip_bindings_reject_persisted_and_trust_admission() {
    let dir = project("gb200", true);
    let (_, stored) = compile_stored(&dir.path().join("design.v")).unwrap();
    let mut fabric = stored.fabric().unwrap();
    fabric
        .internal_topology
        .as_mut()
        .unwrap()
        .instances
        .iter_mut()
        .find(|i| i.owner_path == "compute")
        .unwrap()
        .bindings
        .pop();
    assert!(
        fabric_trust::validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::NativeCompilation,
            &crate::verilog_nvlink_ownership::checked_connector_catalog(),
            fabric_model::Unverified::new(
                fabric,
                fabric_model::Provenance::with_source("test", "nvlink ownership")
            )
        )
        .is_err(),
        "trust root accepted an unowned GPU port"
    );
}

#[test]
fn asic_identity_does_not_imply_forwarding() {
    let dir = project("gb200", true);
    let path = dir.path().join("specifications.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    for component in specs["components"].as_array_mut().unwrap() {
        component.as_object_mut().unwrap().remove("forwarding");
    }
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let (_, stored) = compile_stored(&dir.path().join("design.v")).unwrap();
    let fabric = stored.fabric().unwrap();
    let count = graph_lowering_cardinality(&fabric).unwrap();
    assert_eq!(
        (count.num_vertices, count.num_edges, count.num_cables),
        (216, 0, 0)
    );
}

#[test]
fn external_nvlink_cable_requires_endpoint_mechanical_evidence() {
    let dir = project("gb200", true);
    let path = dir.path().join("specifications.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let direct: Value = serde_json::from_slice(
        &fs::read(root().join("tests/fixtures/verilog/direct/devices.json")).unwrap(),
    )
    .unwrap();
    let mut cable = direct["components"][1].clone();
    cable["modes"][0]["protocol"] = Value::String("nvlink".into());
    cable["modes"][0]
        .as_object_mut()
        .unwrap()
        .remove("rate_bps");
    cable["modes"][0].as_object_mut().unwrap().remove("lanes");
    // The trays' NVLink terminals are generation 5; the cable's mode is the same, so the modes
    // agree and the faces' missing connector is the one refusal.
    cable["modes"][0]["generation"] = serde_json::json!(5);
    specs["components"].as_array_mut().unwrap().push(cable);
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    fs::write(
        dir.path().join("design.v"),
        r#"
(* blackbox, rt_spec="example.fiber.v1" *) module test_cable(inout wire a,b); endmodule
module design;
wire [71:0] gpu_links; wire [143:0] switch_links;
rt_gb200_compute_tray compute(.nvlink(gpu_links));
rt_gb200_switch_tray switching(.nvlink(switch_links));
test_cable cable(.a(gpu_links[0]), .b(switch_links[0]));
endmodule
"#,
    )
    .unwrap();
    // A cable whose ends meet a face that declares no connector fails the mating rule over the
    // built model (`MK7:ConnectorMating`), whatever the protocol.
    let error = match compile_stored(&dir.path().join("design.v")) {
        Ok((_, stored)) => {
            fabric_verify::conductor_checks::conductor_checks(&stored.fabric().unwrap())
                .into_iter()
                .filter(|row| !row.passed)
                .map(|row| format!("{}: {}", row.check_name(), row.message))
                .collect::<Vec<_>>()
                .join("; ")
        }
        Err(error) => format!("{error:#}"),
    };
    assert!(
        error.contains("MK7:ConnectorMating")
            && error.contains("incompatible or missing connector"),
        "{error}"
    );
}

#[test]
fn asic_forwarding_is_not_a_physical_cable_failure_domain() {
    let dir = project("gb200", true);
    let (_, stored) = compile_stored(&dir.path().join("design.v")).unwrap();
    let fabric_val = stored.fabric().unwrap();
    let fabric = &fabric_val;
    let count = graph_lowering_cardinality(fabric).unwrap();
    let output = tempfile::tempdir().unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        output.path(),
        TopologyMetadata {
            name: "logical-forwarding".into(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    lower_fabric_to_graph(fabric, ReachabilityScopeContract::Global, &mut builder).unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(output.path()).unwrap();
    assert!(
        graph.cable_ids().is_empty(),
        "logical ASIC forwarding was exposed as removable physical cable"
    );
    assert_eq!(graph.num_edges(), 144);
    assert_eq!(
        graph
            .neighbors(
                graph
                    .vertex_by_path("switching/asics[0]/chip#crossbar")
                    .unwrap()
                    .index()
            )
            .len(),
        72
    );
}

#[test]
fn logical_forwarding_trace_preserves_unknown_length_and_no_cable_identity() {
    let dir = project("gb200", true);
    let (_, stored) = compile_stored(&dir.path().join("design.v")).unwrap();
    let fabric_val = stored.fabric().unwrap();
    let fabric = &fabric_val;
    let count = graph_lowering_cardinality(fabric).unwrap();
    let output = tempfile::tempdir().unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        output.path(),
        TopologyMetadata {
            name: "trace".into(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    lower_fabric_to_graph(fabric, ReachabilityScopeContract::Global, &mut builder).unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(output.path()).unwrap();
    let trace = fabric_analysis::trace_between_paths(
        &graph,
        "switching/nvlink0",
        "switching/nvlink1",
        &fabric_graph::FailureSet::new(),
    )
    .unwrap();
    assert_eq!(trace.segments.len(), 2);
    // Internal links carry no mechanical length: no cable segments, no cable
    // length (RT-ARCH-772; this used to report the whole length unknown).
    assert_eq!(trace.cable_segment_count(), 0);
    assert_eq!(trace.cable_length_nm, Some(0));
    for segment in trace.segments {
        assert!(segment.cable_id.is_none());
        assert!(segment.length_nm.is_none());
        assert!(segment.strand_index.is_none());
        assert!(segment.public_cable_ids.is_empty());
    }
    assert!(fabric_analysis::trace_between_paths(
        &graph,
        "switching/nvlink0",
        "switching/nvlink72",
        &fabric_graph::FailureSet::new()
    )
    .is_err());
}

fn rack_link_project() -> tempfile::TempDir {
    let dir = project("gb200", true);
    let path = dir.path().join("specifications.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mode = specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["kind"] == "gpu_package")
        .unwrap()["modes"][0]
        .clone();
    let mode_id = mode["id"].clone();
    let source = serde_json::json!({"title":"Authored logical incidence fixture","reference":"fixture","revision":"1"});
    specs["components"].as_array_mut().unwrap().extend([
        serde_json::json!({"id":"fixture.rack","revision":"1","kind":"rack","source":source}),
        serde_json::json!({"id":"fixture.nvlink.incidence","revision":"1","kind":"internal_link","source":source,
            "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]},"required":true},"b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]},"required":true}},
            "terminals":[{"id":"a","modes":[mode_id]},{"id":"b","modes":[mode_id]}],"modes":[mode],
            "internal_link":{"scope":"rack","protocol":"nvlink","mode":mode_id,"topology":"point_to_point","bidirectional":true}})
    ]);
    fs::write(path, serde_json::to_vec(&specs).unwrap()).unwrap();
    fs::write(
        dir.path().join("design.v"),
        r#"
(* blackbox, rt_spec="fixture.nvlink.incidence" *) module link(inout wire a,b); endmodule
(* rt_spec="fixture.rack" *) module rack;
wire [71:0] gpu_links; wire [143:0] switch_links;
rt_gb200_compute_tray compute(.nvlink(gpu_links));
rt_gb200_switch_tray switching(.nvlink(switch_links));
link incidence(.a(gpu_links[0]),.b(switch_links[0]));
endmodule
module design; rack rack(); endmodule
"#,
    )
    .unwrap();
    dir
}

#[test]
fn linked_device_terminals_prove_the_same_domain_through_either_export() {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let dir = rack_link_project();
    let entry = dir.path().join("design.v");
    let source = fs::read_to_string(&entry).unwrap().replace(
        "rt_gb200_switch_tray switching",
        r#"wire [71:0] peer_links;
rt_gb200_compute_tray peer(.nvlink(peer_links));
link second(.a(peer_links[0]),.b(switch_links[1]));
rt_gb200_switch_tray switching"#,
    );
    fs::write(&entry, &source).unwrap();
    let manifest = entry.with_file_name("design.json");
    let mut project: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    project["constraints"] = serde_json::json!(["constraints.tcl"]);
    fs::write(manifest, project.to_string()).unwrap();
    let check = |left: &str, right: &str, limit: u32| -> anyhow::Result<()> {
        let constraints = format!(
            "set d [create_network_domain pair]\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins {{rack/{left}}}] [get_pins {{rack/{right}}}]] $d\n\
             set_property RT_MAX_HOP_COUNT {limit} $d\n"
        );
        fs::write(entry.with_file_name("constraints.tcl"), constraints)?;
        let out = tempfile::tempdir()?;
        physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)?;
        let (_, db) = physical::open_archive(out.path())?;
        let fabric = physical::load_primary(&db)?.fabric()?;
        assert!(fabric.connections.is_empty());
        assert_eq!(
            fabric
                .internal_topology
                .as_ref()
                .unwrap()
                .logical_links
                .len(),
            2
        );
        let allowed = fabric
            .reachability_terminal_paths()
            .map_err(anyhow::Error::msg)?;
        let expected = ["rack/compute/nvlink0", "rack/peer/nvlink0"];
        assert!(expected.iter().all(|&port| allowed.contains(port)));
        assert!(!allowed.contains("rack/compute/nvlink1"));
        assert_eq!(fabric.required_reachability_domains.len(), 1);
        assert_eq!(
            fabric.required_reachability_domains["domain:pair"],
            expected
        );
        fabric
            .validate_required_reachability_domains()
            .map_err(anyhow::Error::msg)?;
        Ok(())
    };
    let left = "compute/nvlink[0]";
    let right = "peer/nvlink[0]";
    let chip = "compute/gpus[0]/chip/nvlink[0]";
    check(left, right, 4).unwrap();
    check(chip, "peer/gpus[0]/chip/nvlink[0]", 4).unwrap();
    check(chip, right, 4).unwrap();
    let too_short = check(left, right, 3).unwrap_err();
    let duplicate = check(left, chip, 4).unwrap_err();
    fs::write(
        &entry,
        source.replace("switch_links[1]", "switch_links[72]"),
    )
    .unwrap();
    let isolated = check(left, right, 4).unwrap_err();
    fs::write(
        &entry,
        source.replace("link second(.a(peer_links[0]),.b(switch_links[1]));", ""),
    )
    .unwrap();
    let missing = check(left, right, 4).unwrap_err();
    for (err, words) in [
        (too_short, "4 graph-edge hops, exceeding 3"),
        (
            duplicate,
            "duplicate physical terminal through aliased pin selectors",
        ),
        (
            isolated,
            "rack/compute/nvlink0 -> rack/peer/nvlink0 are unreachable",
        ),
        (
            missing,
            "pin rack/peer/nvlink[0] does not identify a lowered terminal",
        ),
    ] {
        assert!(format!("{err:#}").contains(words), "{err:#}");
    }
}

#[test]
fn rack_scoped_nvlink_incidence_is_native_logical_connectivity_without_cable_facts() {
    let dir = rack_link_project();
    let (_, stored) = compile_stored(&dir.path().join("design.v"))
        .expect("explicit rack-scoped logical link must lower without invented physical cable");
    let fabric = stored.fabric().unwrap();
    assert!(fabric.connections.is_empty());
    assert!(fabric.connectors.is_empty());
    let view = serde_json::to_value(fabric.internal_topology.as_ref().unwrap()).unwrap();
    assert_eq!(view["logical_links"].as_array().unwrap().len(), 1);
    assert_eq!(view["logical_links"][0]["id"], "rack/incidence");
    assert_eq!(view["logical_links"][0]["owner_path"], "rack");
    assert_eq!(view["logical_links"][0]["physical_realization"], "unknown");
    let count = graph_lowering_cardinality(&fabric).unwrap();
    assert_eq!(
        (count.num_vertices, count.num_edges, count.num_cables),
        (218, 145, 0)
    );
}

#[test]
fn a_logical_link_owned_by_a_placement_below_its_rack_keeps_its_diagnostic() {
    let dir = rack_link_project();
    let source = dir.path().join("design.v");
    let original = fs::read_to_string(&source).unwrap();
    let authored = original
        .replace(
            r#"(* rt_spec="fixture.rack" *) module rack;"#,
            "module inner;",
        )
        .replace(
            "module design; rack rack(); endmodule",
            r#"(* rt_spec="fixture.rack" *) module rack; inner below(); endmodule
module design; rack rack(); endmodule"#,
        );
    fs::write(&source, authored).unwrap();

    let error = compile_stored(&source).unwrap_err();
    let words = format!("{error:#}");
    assert!(
        words.contains(
            "rack logical link rack/below/incidence is owned by a placement below its rack (not composed yet)"
        ),
        "{words}"
    );
}

#[test]
fn illustrative_nvl72_racks_have_exact_complete_gpu_asic_incidence() {
    use std::collections::{BTreeMap, BTreeSet};
    for (project, racks) in [("nvl72-gb200", 1), ("nvl72-gb300-two-racks", 2)] {
        let entry = root().join(format!("examples/designs/{project}/design.v"));
        let (seal, stored) = compile_stored(&entry).unwrap();
        let fabric_val = stored.fabric().unwrap();
        let fabric = &fabric_val;
        let view = fabric.internal_topology.as_ref().unwrap();
        assert_eq!(fabric.computes.len(), 18 * racks);
        assert_eq!(fabric.switches.len(), 9 * racks);
        assert_eq!(view.logical_links.len(), 1296 * racks);
        if racks > 1 {
            let assert_shared = |links: &fabric_model::internal_topology::LogicalLinks| {
                let first = links.first().unwrap();
                let first_id = first.id.to_string();
                let prefix = format!("{}/", first.owner_path);
                let local_id = first_id.strip_prefix(&prefix).unwrap();
                let peer = links
                    .iter()
                    .find(|link| {
                        link.owner_path != first.owner_path
                            && link.id == format!("{}/{local_id}", link.owner_path)
                    })
                    .expect("another rack has the same authored local incidence row");
                assert!(
                    std::ptr::eq(first.mode, peer.mode),
                    "native repeated rack segments must share retained local rows"
                );
            };
            assert_shared(&view.logical_links);
            let bytes = serde_json::to_vec(&view.logical_links).unwrap();
            let expanded: Vec<_> = view
                .logical_links
                .iter()
                .map(|row| row.to_owned())
                .collect();
            assert_eq!(bytes, serde_json::to_vec(&expanded).unwrap());
            let decoded: fabric_model::internal_topology::LogicalLinks =
                serde_json::from_slice(&bytes).unwrap();
            assert_shared(&decoded);
            assert_eq!(serde_json::to_vec(&decoded).unwrap(), bytes);
        }
        let projection = fabric.nvlink_projection().unwrap();
        let mut by_rack = BTreeMap::<_, BTreeSet<_>>::new();
        for link in &view.logical_links {
            let a = &projection.ports[link.from_port.as_cow().as_ref()];
            let b = &projection.ports[link.to_port.as_cow().as_ref()];
            let (gpu, asic) = if a.kind == fabric_model::schema::NodeKind::Gpu {
                (a, b)
            } else {
                (b, a)
            };
            assert_eq!(gpu.kind, fabric_model::schema::NodeKind::Gpu);
            assert_eq!(asic.kind, fabric_model::schema::NodeKind::NvSwitch);
            assert!(by_rack
                .entry(link.owner_path)
                .or_default()
                .insert((gpu.path.clone(), asic.path.clone())));
        }
        assert_eq!(by_rack.len(), racks);
        for pairs in by_rack.values() {
            let gpus: BTreeSet<_> = pairs.iter().map(|(g, _)| g).collect();
            let asics: BTreeSet<_> = pairs.iter().map(|(_, a)| a).collect();
            assert_eq!((gpus.len(), asics.len(), pairs.len()), (72, 18, 1296));
            for gpu in gpus {
                for asic in &asics {
                    assert!(pairs.contains(&(gpu.clone(), (*asic).clone())));
                }
            }
        }
        let violations =
            fabric_verify::invariants::check_all_fabricdef_invariants(fabric, &BTreeMap::new());
        assert!(violations.is_empty(), "{violations:?}");
        let count = graph_lowering_cardinality(fabric).unwrap();
        assert_eq!(
            (count.num_vertices, count.num_edges, count.num_cables),
            (2610 * racks as u64, 2592 * racks as u64, 0)
        );
        let output = tempfile::tempdir().unwrap();
        let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
            output.path(),
            TopologyMetadata {
                name: project.into(),
                num_vertices: count.num_vertices,
                estimated_edges: count.num_edges,
            },
            count.num_cables,
        )
        .unwrap();
        lower_fabric_to_graph(fabric, ReachabilityScopeContract::Global, &mut builder).unwrap();
        builder.finish().unwrap();
        let graph = FabricGraph::open(output.path()).unwrap();
        assert!(graph.cable_ids().is_empty());
        assert_eq!(
            graph
                .edges()
                .filter(|e| matches!(
                    e.relation(),
                    fabric_graph::EdgeRelation::InternalLink { .. }
                ))
                .count(),
            1296 * racks
        );
        assert!(graph.edges().all(|e| e.attrs().is_none()));
        let trusted = fabric_trust::validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::NativeCompilation,
            &crate::verilog_nvlink_ownership::checked_connector_catalog(),
            fabric_model::Unverified::new(
                fabric.clone(),
                fabric_model::Provenance::with_source("test", project),
            ),
        )
        .unwrap();
        fabric_trust::validate_lower_graph(
            &trusted,
            fabric_model::Unverified::new(
                graph,
                fabric_model::Provenance::with_source("test", project),
            ),
        )
        .unwrap();
        let rebuild = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::rebuild_matching(
            &entry,
            rebuild.path(),
            Default::default(),
            &seal,
        )
        .unwrap();
        let (_, db) = fabric_engine::model_store::physical::open_archive(rebuild.path()).unwrap();
        let restored = fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        assert_eq!(
            serde_json::to_value(&restored.internal_topology).unwrap(),
            serde_json::to_value(&fabric.internal_topology).unwrap()
        );
    }
}

#[test]
fn malformed_logical_incidence_rejects_native_admission() {
    let dir = rack_link_project();
    let (_, stored) = compile_stored(&dir.path().join("design.v")).unwrap();
    let base_fabric = stored.fabric().unwrap();
    for mutation in 0..5 {
        let mut changed = base_fabric.clone();
        let links = &mut changed.internal_topology.as_mut().unwrap().logical_links;
        match mutation {
            0 => links.get_mut(0).unwrap().owner_path = "rack/compute".into(),
            1 => links.get_mut(0).unwrap().to_port = "rack/compute/nvlink1".into(),
            2 => links.get_mut(0).unwrap().mode.generation = Some(99),
            3 => {
                let mut duplicate = links.get(0).unwrap().to_owned();
                duplicate.id = "rack/duplicate".into();
                links.push(duplicate);
            }
            _ => links.get_mut(0).unwrap().from_port = "missing/nvlink0".into(),
        }
        assert!(fabric_trust::validate_fabricdef_root(
            fabric_trust::FabricDefRootSource::NativeCompilation,
            &crate::verilog_nvlink_ownership::checked_connector_catalog(),
            fabric_model::Unverified::new(
                changed,
                fabric_model::Provenance::with_source("test", "mutated logical link")
            )
        )
        .is_err());
    }
}

#[test]
fn illustrative_rack_missing_one_required_incidence_rejects() {
    let dir = tempfile::tempdir().unwrap();
    for (source, target) in [
        ("specifications/nvidia/nvl72.json", "vendor.json"),
        (
            "specifications/illustrative/nvl72-logical.json",
            "logical.json",
        ),
        ("libraries/devices/nvidia_nvl72.v", "devices.v"),
    ] {
        fs::copy(root().join(source), dir.path().join(target)).unwrap();
    }
    let library = fs::read_to_string(root().join("libraries/topologies/nvidia_nvl72_logical.v"))
        .unwrap()
        .replace(
            "rt_nvl72_incidence incidence(",
            "if (g != 0 || a != 0) rt_nvl72_incidence incidence(",
        );
    fs::write(dir.path().join("rack.v"), library).unwrap();
    fs::write(
        dir.path().join("design.v"),
        "module design; rt_nvl72_logical_rack rack(); endmodule",
    )
    .unwrap();
    fs::write(dir.path().join("design.json"),serde_json::to_vec(&serde_json::json!({"format":"computwin.design.v1","top":"design","sources":["design.v","devices.v","rack.v"],"specifications":["vendor.json","logical.json"]})).unwrap()).unwrap();
    let error = compile_stored(&dir.path().join("design.v")).unwrap_err();
    assert!(
        format!("{error:#}").contains("required physical endpoint"),
        "{error:#}"
    );
}

#[test]
fn rack_link_preserves_authored_length_intent_without_physical_realization() {
    let dir = rack_link_project();
    let path = dir.path().join("specifications.json");
    let mut specifications: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let link = specifications["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["id"] == "fixture.nvlink.incidence")
        .unwrap();
    link["facts"] = serde_json::json!({"length":{"value":{"literal":1000},"unit":"millimeters"}});
    fs::write(&path, specifications.to_string()).unwrap();
    let entry = dir.path().join("design.v");
    let (seal, stored) = compile_stored(&entry).unwrap();
    let fabric_val = stored.fabric().unwrap();
    let topology = fabric_val.internal_topology.as_ref().unwrap();
    let serialized = serde_json::to_value(topology).unwrap();
    assert_eq!(
        serialized["logical_links"][0]["physical_intent"],
        serde_json::json!({"cable_length_mm":1000})
    );
    assert_eq!(
        serialized["logical_links"][0]["physical_realization"],
        "unknown"
    );
    assert!(fabric_val.connections.is_empty());
    assert!(fabric_val.connectors.is_empty());
    let fabric = &fabric_val;
    let counts = graph_lowering_cardinality(fabric).unwrap();
    assert_eq!(
        (counts.num_vertices, counts.num_edges, counts.num_cables),
        (218, 145, 0)
    );
    let rebuild = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::rebuild_matching(
        &entry,
        rebuild.path(),
        Default::default(),
        &seal,
    )
    .unwrap();
    let materialized =
        fabric_engine::materialization::materialize(fabric, Default::default()).unwrap();
    assert!(fabric_trust::validate_materialized(fabric, &materialized).is_empty());
    let mut changed = materialized.clone();
    changed
        .internal_topology
        .as_mut()
        .unwrap()
        .logical_links
        .get_mut(0)
        .unwrap()
        .physical_intent
        .as_mut()
        .unwrap()
        .cable_length_mm = 2000;
    assert!(!fabric_trust::validate_materialized(fabric, &changed).is_empty());
    let before = fabric_trust::fabric_def_identity(fabric).unwrap();
    let mut changed = fabric.clone();
    changed
        .internal_topology
        .as_mut()
        .unwrap()
        .logical_links
        .get_mut(0)
        .unwrap()
        .physical_intent
        .as_mut()
        .unwrap()
        .cable_length_mm = 2000;
    assert_ne!(before, fabric_trust::fabric_def_identity(&changed).unwrap());
    let graph_dir = tempfile::tempdir().unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        graph_dir.path(),
        TopologyMetadata {
            name: "length-intent".into(),
            num_vertices: counts.num_vertices,
            estimated_edges: counts.num_edges,
        },
        counts.num_cables,
    )
    .unwrap();
    lower_fabric_to_graph(fabric, ReachabilityScopeContract::Global, &mut builder).unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(graph_dir.path()).unwrap();
    assert!(graph.cable_ids().is_empty());
    assert!(graph.edges().all(|edge| edge.attrs().is_none()));
}

#[test]
fn rack_logical_link_unknown_length_stays_unknown_and_invalid_quantities_reject() {
    for (quantity, valid) in [
        (
            serde_json::json!({"value":{"unknown":"generic source supplies no length"},"unit":"millimeters"}),
            true,
        ),
        (
            serde_json::json!({"value":{"literal":0},"unit":"millimeters"}),
            false,
        ),
        (
            serde_json::json!({"value":{"literal":1000},"unit":"bytes"}),
            false,
        ),
    ] {
        let dir = rack_link_project();
        let path = dir.path().join("specifications.json");
        let mut specifications: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let link = specifications["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|s| s["id"] == "fixture.nvlink.incidence")
            .unwrap();
        link["facts"] = serde_json::json!({"length": quantity});
        fs::write(path, specifications.to_string()).unwrap();
        let result = compile_stored(&dir.path().join("design.v"));
        if valid {
            let (_, stored) = result.unwrap();
            assert!(stored
                .fabric()
                .unwrap()
                .internal_topology
                .as_ref()
                .unwrap()
                .logical_links
                .get(0)
                .unwrap()
                .physical_intent
                .is_none());
        } else {
            assert!(result.is_err());
        }
    }
}

fn device_forwarding_project() -> tempfile::TempDir {
    let dir = rack_link_project();
    let path = dir.path().join("specifications.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let tray = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["id"] == "nvidia.gb200.switch_tray.v1")
        .unwrap();
    tray["id"] = serde_json::json!("fixture.logical-tray.v1");
    tray["source"] = serde_json::json!({"title":"Authored device-level logical forwarding fixture", "reference":"fixture", "revision":"1"});
    tray["forwarding"] = serde_json::json!("all_ports");
    for terminal in tray["terminals"].as_array_mut().unwrap() {
        terminal.as_object_mut().unwrap().remove("export");
    }
    fs::write(path, specs.to_string()).unwrap();
    let path = dir.path().join("design.v");
    let text = fs::read_to_string(&path)
        .unwrap()
        .replace("rt_gb200_switch_tray switching", "logical_tray switching");
    fs::write(path, format!("{text}\n(* blackbox, rt_spec=\"fixture.logical-tray.v1\" *) module logical_tray(inout wire [143:0] nvlink); endmodule\n")).unwrap();
    dir
}

#[test]
fn explicit_tray_forwarding_preserves_unknown_asic_population() {
    let dir = device_forwarding_project();
    let entry = dir.path().join("design.v");
    let (seal, stored) = compile_stored(&entry).unwrap();
    let fabric_val = stored.fabric().unwrap();
    let topology = fabric_val.internal_topology.as_ref().unwrap();
    assert!(topology
        .instances
        .iter()
        .all(|i| i.owner_path != "rack/switching"));
    assert!(fabric_val
        .graph_hierarchy
        .iter()
        .all(|n| !n.path.starts_with("rack/switching/")));
    assert_eq!(topology.logical_links.len(), 1);
    assert!(fabric_val.connections.is_empty());
    assert!(fabric_val.connectors.is_empty());
    let projection = fabric_val.nvlink_projection().unwrap();
    assert_eq!(projection.forwarding["rack/switching"].len(), 144);
    assert_eq!(
        projection.ports["rack/switching/nvlink0"].path,
        "rack/switching"
    );
    let rebuild = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::rebuild_matching(
        &entry,
        rebuild.path(),
        Default::default(),
        &seal,
    )
    .unwrap();
    let view = fabric_engine::materialization::materialize_base_only(&fabric_val).unwrap();
    assert!(fabric_trust::validate_materialized(&fabric_val, &view).is_empty());
    let fabric = &fabric_val;
    let count = graph_lowering_cardinality(fabric).unwrap();
    assert_eq!(
        (count.num_vertices, count.num_edges, count.num_cables),
        (217, 145, 0)
    );
    for mutation in [
        "missing",
        "duplicate",
        "owner",
        "missing_port",
        "extra_port",
    ] {
        let mut mutated = fabric.clone();
        let rows = &mut mutated
            .internal_topology
            .as_mut()
            .unwrap()
            .device_forwarding;
        match mutation {
            "missing" => rows.clear(),
            "duplicate" => {
                let row = rows[0].clone();
                rows.push(row);
            }
            "owner" => rows[0].owner_path = "rack/compute".into(),
            "missing_port" => {
                rows[0].port_modes.remove("rack/switching/nvlink0");
            }
            "extra_port" => {
                let modes = rows[0].port_modes["rack/switching/nvlink0"].clone();
                rows[0]
                    .port_modes
                    .insert("rack/compute/nvlink0".into(), modes);
            }
            _ => unreachable!(),
        }
        assert!(
            fabric_trust::validate_fabricdef_root(
                fabric_trust::FabricDefRootSource::NativeCompilation,
                &crate::verilog_nvlink_ownership::checked_connector_catalog(),
                fabric_model::Unverified::new(
                    mutated,
                    fabric_model::Provenance::with_source("test", mutation),
                ),
            )
            .is_err(),
            "{mutation} must fail trust validation"
        );
    }
    let mut changed = view.clone();
    changed
        .internal_topology
        .as_mut()
        .unwrap()
        .device_forwarding[0]
        .port_modes
        .values_mut()
        .next()
        .unwrap()[0]
        .generation = Some(9);
    assert!(!fabric_trust::validate_materialized(fabric, &changed).is_empty());
    let graph_dir = tempfile::tempdir().unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        graph_dir.path(),
        TopologyMetadata {
            name: "device-forwarding".into(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    lower_fabric_to_graph(fabric, ReachabilityScopeContract::Global, &mut builder).unwrap();
    builder.finish().unwrap();
    let graph = FabricGraph::open(graph_dir.path()).unwrap();
    assert!(graph.cable_ids().is_empty());
    assert!(graph.edges().all(|edge| edge.attrs().is_none()));
}

#[test]
fn device_forwarding_rejects_ambiguous_chip_exports_and_non_nvlink_roles() {
    for mutation in ["export", "role", "protocol", "missing_forwarding"] {
        let dir = device_forwarding_project();
        let path = dir.path().join("specifications.json");
        let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let tray = specs["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|s| s["id"] == "fixture.logical-tray.v1")
            .unwrap();
        match mutation {
            "export" => {
                tray["terminals"][0]["export"] =
                    serde_json::json!({"instance":["chip"],"interface":"nvlink","bit":0})
            }
            "role" => tray["switch_tier"] = serde_json::json!("leaf"),
            "protocol" => tray["modes"][0]["protocol"] = serde_json::json!("ethernet"),
            "missing_forwarding" => {
                tray.as_object_mut().unwrap().remove("forwarding");
            }
            _ => unreachable!(),
        }
        fs::write(path, specs.to_string()).unwrap();
        let error = compile_stored(&dir.path().join("design.v")).unwrap_err();
        assert!(!format!("{error:#}").is_empty(), "{mutation}");
    }
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
