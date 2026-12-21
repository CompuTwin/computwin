#![cfg(feature = "verilog")]
//! Canonical configured NVL examples, verified by analysis of their parameters (RT-ARCH-809): a
//! rack is 18 compute trays with eight NICs over four planes and nine NVLink switch trays; each
//! plane has six leaves with `18 * racks * 2 / 6` host and uplink ports and eight spines.
use crate::nvl_pod_analysis::{self as pods, Pod};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn canonical_nvl_projects_preserve_configured_source_populations_and_relations() {
    for (project, racks) in [("nvl72-one-rack", 1usize), ("nvl72-two-racks", 2)] {
        let entry = root().join(format!("examples/designs/{project}/design.v"));
        let archive = tempfile::tempdir().unwrap();
        let built = fabric_engine::model_store::physical::build_archive(
            &entry,
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap_or_else(|error| panic!("canonical {project} must compile: {error:#}"));
        let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
        let fabric_val = stored.fabric().unwrap();
        let fabric = &fabric_val;
        assert_eq!(fabric.racks.len(), racks + 8);
        assert_eq!(fabric.computes.len(), racks * 18);
        assert_eq!(fabric.switches.len(), racks * 9 + 56);
        assert_eq!(fabric.panels.len(), 8);
        assert_eq!(
            fabric
                .internal_topology
                .as_ref()
                .unwrap()
                .logical_links
                .len(),
            racks * 1296
        );
        let view = fabric_engine::materialization::materialize(fabric, Default::default()).unwrap();
        assert_eq!(view.cables.len(), racks * 576);
        assert_pod(fabric, &view, racks);
        assert_owned_incidence_and_planes(fabric, racks);
        assert!(fabric_trust::validate_materialized(fabric, &view).is_empty());
        assert_native_graph(fabric, racks);
        assert!(stored.disclosures().unwrap().isolation_findings.is_empty());
        assert_eq!(
            stored
                .constraint_declarations()
                .unwrap()
                .unwrap()
                .obligations
                .iter()
                .filter(|c| c.property.name() == "RT_PLANE_FROM_DOMAIN")
                .count(),
            4
        );

        for cable in &view.cables {
            assert_eq!(cable.strand_count, 8);
        }
        let rebuild = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::rebuild_matching(
            &entry,
            rebuild.path(),
            Default::default(),
            &built.seal,
        )
        .unwrap();
        let (_, rebuilt_db) =
            fabric_engine::model_store::physical::open_archive(rebuild.path()).unwrap();
        let restored = fabric_engine::model_store::physical::load_primary(&rebuilt_db)
            .unwrap()
            .fabric()
            .unwrap();
        assert_eq!(port_roles(&restored), port_roles(fabric));
        for bank in ["ports", "nvlink_ports"] {
            let mut changed = restored.clone();
            let compute = &mut changed.computes[0];
            if bank == "ports" {
                compute.ports[0].direction = fabric_model::PortDirection::Fabric;
            } else {
                compute.nvlink_ports[0].direction = fabric_model::PortDirection::Up;
            }
            assert_ne!(port_roles(&changed), port_roles(fabric));
        }
    }
}

fn pod(racks: usize) -> Pod {
    Pod {
        computes: racks * 18,
        nic_group: 2,
        nics: 8,
        planes: 4,
        leaf_tier: "leaf",
        leaves_per_plane: 6,
        leaf_uplinks: racks * 36 / 6,
        uplink_mm: None,
        upper_tier: "spine",
        rotating: true,
        uplink_deal: None,
        uppers_per_plane: 8,
        nvlink_racks: racks,
        trays_per_rack: 18,
        nvlink_trays_per_rack: 9,
        asics_per_tray: 2,
        gpus_per_compute: 4,
        links_per_gpu: 18,
    }
}

/// Parameter-derived structure (`support/nvl_pod_analysis.rs`), the authored panel faces and the
/// graph distances, then the deliberately wrong pods that each analysis must reject.
fn assert_pod(
    fabric: &fabric_model::FabricDef,
    view: &fabric_model::materialized::MaterializedView,
    racks: usize,
) {
    let pod = pod(racks);
    assert_eq!(pods::all_violations(fabric, &pod), Vec::<String>::new());
    assert_eq!(pods::graph_violations(fabric, &pod), Vec::<String>::new());
    // Eight identical passive panels (two per plane), each in its leaf rack at U48.
    for panel in &view.panels {
        assert_eq!(panel.positions, view.panels[0].positions, "uniform panels");
        assert_eq!(
            panel.row_layout,
            Some(fabric_model::PanelRowLayout {
                positions_per_row: 128,
                row_height_u: 1
            })
        );
        assert!(
            panel.geometry.is_none(),
            "unsourced width/depth/connector offsets must remain absent"
        );
        assert_eq!(fabric.device_rack_placements[&panel.id].start_u, 48);
    }
    // The NVLink copper links are all 300 mm, rack-owned, and exactly 72 GPUs x 18 ASICs a rack.
    let links = &fabric.internal_topology.as_ref().unwrap().logical_links;
    assert_eq!(links.len(), racks * 72 * 18);
    pods::assert_wrong_pods_rejected(fabric, &pod, racks == 1);
}

fn port_roles(
    fabric: &fabric_model::FabricDef,
) -> std::collections::BTreeMap<String, fabric_model::PortDirection> {
    let mut roles = std::collections::BTreeMap::new();
    for port in fabric
        .computes
        .iter()
        .flat_map(|device| device.ports.iter().chain(&device.nvlink_ports))
        .chain(fabric.switches.iter().flat_map(|device| &device.ports))
    {
        let path = port.path.clone();
        assert!(roles.insert(path, port.direction.clone()).is_none());
    }
    roles
}

fn assert_owned_incidence_and_planes(fabric: &fabric_model::FabricDef, racks: usize) {
    use fabric_model::internal_topology::ComponentKind;
    use std::collections::{BTreeMap, BTreeSet};
    let components: Vec<_> = fabric
        .internal_topology
        .as_ref()
        .unwrap()
        .instances
        .iter()
        .flat_map(|i| &i.topology.components)
        .collect();
    for (kind, count) in [
        (ComponentKind::GpuPackage, 72),
        (ComponentKind::CpuPackage, 36),
        (ComponentKind::NetworkAsic, 18),
        (ComponentKind::Nic, 72),
    ] {
        assert_eq!(
            components.iter().filter(|c| c.kind == kind).count(),
            count * racks
        );
    }
    assert!(components.iter().all(|c| c.capacity_bytes.is_none()));
    assert!(components
        .iter()
        .all(|c| c.kind != ComponentKind::NicController));
    let projection = fabric.nvlink_projection().unwrap();
    let mut incidence = BTreeMap::<String, BTreeSet<(String, String)>>::new();
    for link in &fabric.internal_topology.as_ref().unwrap().logical_links {
        assert_eq!(
            link.physical_realization,
            fabric_model::internal_topology::InternalPhysicalRealization::Unknown
        );
        assert_eq!(link.physical_intent.unwrap().cable_length_mm, 300);
        let a = &projection.ports[link.from_port.as_cow().as_ref()];
        let b = &projection.ports[link.to_port.as_cow().as_ref()];
        let (gpu, asic) = if a.kind == fabric_model::schema::NodeKind::Gpu {
            (a, b)
        } else {
            (b, a)
        };
        assert_eq!(gpu.kind, fabric_model::schema::NodeKind::Gpu);
        assert_eq!(asic.kind, fabric_model::schema::NodeKind::NvSwitch);
        assert!(incidence
            .entry(link.owner_path.to_owned())
            .or_default()
            .insert((gpu.path.clone(), asic.path.clone())));
    }
    assert_eq!(incidence.len(), racks);
    for rack in 0..racks {
        let owner = format!("DC/HALL/ROW_0/RACK_{rack}");
        let actual = &incidence[&owner];
        let mut expected = BTreeSet::new();
        for tray in 0..18 {
            let (section, ordinal) = if tray < 8 { (0, tray) } else { (2, tray - 8) };
            for gpu in 0..4 {
                for switch in 0..9 {
                    for asic in 0..2 {
                        expected.insert((
                            format!("{owner}/gb200_tray_s{section}_{ordinal}/gpus[{gpu}]/chip"),
                            format!("{owner}/nvswitch_tray_s1_{switch}/asics[{asic}]/chip"),
                        ));
                    }
                }
            }
        }
        assert_eq!(actual, &expected);
    }
    assert_eq!(fabric.required_reachability_domains.len(), 4);
    for plane in 0..4 {
        let actual: BTreeSet<_> = fabric.required_reachability_domains
            [&format!("domain:plane{plane}")]
            .iter()
            .cloned()
            .collect();
        let expected: BTreeSet<_> = fabric
            .computes
            .iter()
            .flat_map(|c| {
                [
                    format!("{}/nic{}", c.path, plane * 2),
                    format!("{}/nic{}", c.path, plane * 2 + 1),
                ]
            })
            .collect();
        assert_eq!(actual, expected);
    }
    for compute in &fabric.computes {
        let facts = &fabric.device_hardware_facts[&compute.path];
        assert_eq!(facts.configured_gpu_count, Some(4));
        assert!(facts.capacity_bytes.is_none());
        assert_eq!(facts.port_capacity_partitions.len(), 4);
    }
    for switch in fabric.switches.iter().filter(|s| s.tier != "nvlink") {
        let facts = &fabric.device_hardware_facts[&switch.path];
        assert_eq!(facts.port_capacity_partitions.len(), 64);
    }
    for partition in fabric
        .device_hardware_facts
        .values()
        .flat_map(|f| &f.port_capacity_partitions)
    {
        assert_eq!(partition.capacity_bps, 800_000_000_000);
        assert_eq!(partition.slices.len(), 2);
        assert!(partition
            .slices
            .iter()
            .all(|s| s.capacity_bps == 400_000_000_000));
        assert!(!partition.lane_mapping_unknown.is_empty());
    }
    let violations = fabric_verify::invariants::check_all_fabricdef_invariants(
        fabric,
        &fabric_model::breakout::default_connector_catalog(),
    );
    assert!(violations.is_empty(), "{violations:?}");
    let mut missing_plane = fabric.clone();
    missing_plane
        .required_reachability_domains
        .remove("domain:plane0");
    assert!(missing_plane
        .validate_required_reachability_domains()
        .is_err());
}

fn assert_native_graph(fabric: &fabric_model::FabricDef, racks: usize) {
    use fabric_graph::EdgeSink;
    let count = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    // Registry rows include 144 composite route failure domains per rack;
    // only the 576 authored physical segments are public removable cables.
    assert_eq!(count.num_cables, (racks * 720) as u64);
    let output = tempfile::tempdir().unwrap();
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        output.path(),
        fabric_graph::TopologyMetadata {
            name: "canonical-nvl-oracle".into(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(
        fabric,
        fabric_engine::native_reachability_scope_contract(fabric).unwrap(),
        &mut builder,
    )
    .unwrap();
    builder.finish().unwrap();
    let graph = fabric_graph::FabricGraph::open(output.path()).unwrap();
    assert_eq!(graph.cable_ids().len(), racks * 576);
    for segment in fabric.connections.iter().flat_map(|c| &c.segment_cable_ids) {
        assert_eq!(graph.fail_cable_by_name(segment).unwrap().edges.len(), 8);
    }
    for link in &fabric.internal_topology.as_ref().unwrap().logical_links {
        assert!(graph.fail_cable_by_name(&link.id.as_cow()).is_err());
    }
    let logical: Vec<_> = graph
        .edges()
        .filter(|edge| {
            matches!(
                edge.relation(),
                fabric_graph::EdgeRelation::InternalLink { .. }
            )
        })
        .collect();
    assert_eq!(logical.len(), racks * 1296);
    assert!(logical.iter().all(|edge| edge.attrs().is_none()));
    let source = fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::NativeCompilation,
        &crate::verilog_canonical_nvl72::checked_connector_catalog(),
        fabric_model::Unverified::new(
            fabric.clone(),
            fabric_model::Provenance::with_source("test", "canonical-nvl"),
        ),
    )
    .unwrap();
    fabric_trust::validate_lower_graph(
        &source,
        fabric_model::Unverified::new(
            graph,
            fabric_model::Provenance::with_source("test", "canonical-nvl"),
        ),
    )
    .unwrap();
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
