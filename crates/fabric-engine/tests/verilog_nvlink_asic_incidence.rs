#![cfg(feature = "verilog")]
//! RT-ARCH-119: exact NVL72 tray/ASIC/link incidence at 1/2/4/8 racks, one-fact
//! mutation rejection, distinct ASIC/tray/link failure effects, and the 0.3 m
//! configured-length boundary. Only typed chip ownership is consulted; paths and
//! lane ordinals never assign ASIC identity.
use fabric_engine::nvlink_asic_incidence::{
    validate_nvl72_asic_incidence, Nvl72AsicProfile, GB200_NVL72, GB300_NVL72,
};
use fabric_engine::{graph_lowering_cardinality, lower_fabric_to_graph};
use fabric_graph::{
    EdgeSink, FabricGraph, GraphBuilder, ReachabilityScopeContract, TopologyMetadata,
};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::{fs, path::Path, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const LOGICAL_RACK: &str = "libraries/topologies/nvidia_nvl72_logical.v";
const DEVICES: &str = "libraries/devices/nvidia_nvl72.v";

/// A project of `racks` illustrative logical racks over the vendor-sourced
/// tray/ASIC inventory. `rack` and `devices` let a test change one authored fact.
fn project(product: u32, racks: usize, rack: &str, devices: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (source, target) in [
        ("specifications/nvidia/nvl72.json", "vendor.json"),
        (
            "specifications/illustrative/nvl72-logical.json",
            "logical.json",
        ),
    ] {
        fs::copy(root().join(source), dir.path().join(target)).unwrap();
    }
    fs::write(dir.path().join("rack.v"), rack).unwrap();
    fs::write(dir.path().join("devices.v"), devices).unwrap();
    let body: String = (0..racks)
        .map(|r| format!("    rt_nvl72_logical_rack #(.PRODUCT({product})) rack{r}();\n"))
        .collect();
    fs::write(
        dir.path().join("design.v"),
        format!("module design;\n{body}endmodule\n"),
    )
    .unwrap();
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&serde_json::json!({
            "format":"computwin.design.v1","top":"design",
            "sources":["design.v","devices.v","rack.v"],
            "specifications":["vendor.json","logical.json"]
        }))
        .unwrap(),
    )
    .unwrap();
    dir
}

fn library(path: &str) -> String {
    fs::read_to_string(root().join(path)).unwrap()
}

fn compile(dir: &Path) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    crate::phys::build(&dir.join("design.v"))
}

fn profile(product: u32) -> &'static Nvl72AsicProfile {
    if product == 200 {
        &GB200_NVL72
    } else {
        &GB300_NVL72
    }
}

/// Ticket table: per-SU (one NVL72 rack) exact populations.
#[test]
fn nvl72_tray_asic_link_totals_scale_exactly_at_one_two_four_and_eight_racks() {
    for product in [200, 300] {
        for racks in [1usize, 2, 4, 8] {
            let dir = project(product, racks, &library(LOGICAL_RACK), &library(DEVICES));
            let model = compile(dir.path()).unwrap();
            let fabric = &model.fabric;
            let summary = validate_nvl72_asic_incidence(fabric, profile(product))
                .unwrap_or_else(|e| panic!("GB{product} x{racks}: {e:#}"));
            assert_eq!(summary.len(), racks, "GB{product} x{racks}");
            let n = racks as u64;
            let total =
                |f: fn(&fabric_engine::nvlink_asic_incidence::Nvl72RackIncidence) -> u64| {
                    summary.iter().map(f).sum::<u64>()
                };
            assert_eq!(
                (
                    total(|r| r.compute_trays),
                    total(|r| r.switch_trays),
                    total(|r| r.asics),
                    total(|r| r.gpus),
                    total(|r| r.links),
                    total(|r| r.gpu_terminations),
                    total(|r| r.switch_terminations),
                ),
                (18 * n, 9 * n, 18 * n, 72 * n, 1296 * n, 1296 * n, 1296 * n),
                "GB{product} x{racks}"
            );
            for rack in &summary {
                assert_eq!(rack.switch_terminations_per_tray, BTreeSet::from([144]));
                assert_eq!(rack.gpu_terminations_per_compute_tray, BTreeSet::from([72]));
            }
            // Independent recount from the FabricDef rather than the validator.
            assert_eq!(fabric.computes.len() as u64, 18 * n);
            assert_eq!(fabric.switches.len() as u64, 9 * n);
            let view = fabric.internal_topology.as_ref().unwrap();
            assert_eq!(view.logical_links.len() as u64, 1296 * n);
            let ends: BTreeSet<_> = view
                .logical_links
                .iter()
                .flat_map(|l| [l.from_port, l.to_port])
                .collect();
            assert_eq!(ends.len() as u64, 2592 * n, "binary link terminations");
            assert_eq!(view.required_nvlink_ports.len() as u64, 2592 * n);
            let kinds: BTreeMap<_, _> = fabric
                .graph_hierarchy
                .iter()
                .map(|h| (h.path.as_str(), (&h.kind, h.parent_path.as_deref())))
                .collect();
            let nvswitch = fabric_model::schema::NodeKind::NvSwitch;
            // Trays are NvSwitch enclosures; ASICs are NvSwitch chips inside them.
            let asic_parents: BTreeMap<_, _> = kinds
                .iter()
                .filter_map(|(path, (kind, parent))| {
                    let parent = (*parent)?;
                    (**kind == nvswitch && *kinds.get(parent)?.0 == nvswitch)
                        .then_some((*path, parent))
                })
                .collect();
            assert_eq!(
                asic_parents.len() as u64,
                18 * n,
                "unique typed ASIC hierarchy nodes"
            );
            let trays: BTreeSet<_> = asic_parents.values().collect();
            assert_eq!(trays.len() as u64, 9 * n, "ASIC-bearing typed trays");
            // Assembly packaging stays unknown: no connector, cable or length is invented.
            assert!(fabric.connections.is_empty() && fabric.connectors.is_empty());
            assert!(view.logical_links.iter().all(|l| {
                l.physical_intent.is_none()
                    && l.physical_realization
                        == fabric_model::internal_topology::InternalPhysicalRealization::Unknown
            }));
            let count = graph_lowering_cardinality(fabric).unwrap();
            assert_eq!(
                (count.num_vertices, count.num_edges, count.num_cables),
                (2610 * n, 2592 * n, 0),
                "GB{product} x{racks}"
            );
        }
    }
}

fn rejects_compile(rack: &str, devices: &str, what: &str) -> String {
    let dir = project(300, 1, rack, devices);
    let error = compile(dir.path())
        .err()
        .unwrap_or_else(|| panic!("{what} must not compile"));
    format!("{error:#}")
}

#[test]
fn one_fact_hdl_mutations_reject_exactly() {
    let rack = library(LOGICAL_RACK);
    let devices = library(DEVICES);
    let incidence = "rt_nvl72_incidence incidence(";
    assert_eq!(rack.matches(incidence).count(), 1);
    // One link per GPU-to-tray pair (the half-population count).
    let half = rack.replace(incidence, &format!("if (a % 2 == 0) {incidence}"));
    let error = rejects_compile(&half, &devices, "one link per GPU-tray pair");
    assert!(error.contains("required physical endpoint"), "{error}");
    // Omit exactly one termination.
    let omitted = rack.replace(incidence, &format!("if (g != 5 || a != 7) {incidence}"));
    let error = rejects_compile(&omitted, &devices, "one omitted termination");
    assert!(error.contains("required physical endpoint"), "{error}");
    // One or three ASICs in the GB300 switch tray.
    let tray = "generate for (a=0; a<2; a=a+1) begin: asics\n        rt_gb300_nvswitch";
    assert_eq!(devices.matches(tray).count(), 1);
    for asics in [1, 3] {
        let changed = devices.replace(
            tray,
            &format!(
                "generate for (a=0; a<{asics}; a=a+1) begin: asics\n        rt_gb300_nvswitch"
            ),
        );
        let error = rejects_compile(&rack, &changed, &format!("{asics} ASICs per tray"));
        let expected = if asics == 1 {
            "missing or ambiguous component reference rack0/switches[0]/gb300/tray/asics[1]/chip"
        } else {
            "constant on attachment rt_gb300_switch_tray/asics[2].chip/nvlink"
        };
        assert!(error.contains(expected), "{asics} ASICs per tray: {error}");
    }
}

/// A count-preserving cross-connection: GPU0's ASIC0 link lands on ASIC1 and
/// GPU1's ASIC1 link lands on ASIC0. Every port still terminates exactly one
/// link, so aggregate counts and native admission cannot see it.
#[test]
fn count_preserving_cross_connected_gpu_is_rejected_by_the_asic_profile() {
    let rack = library(LOGICAL_RACK);
    let target = ".b(asic_ports[(a/2)*144+(a%2)*72+g]));";
    assert_eq!(rack.matches(target).count(), 1);
    let crossed = rack.replace(
        target,
        ".b(asic_ports[(g==0 && a==0) ? 73 : (g==1 && a==1) ? 0 : (a/2)*144+(a%2)*72+g]));",
    );
    let dir = project(300, 1, &crossed, &library(DEVICES));
    let model = compile(dir.path()).expect("legal HDL; only the product profile is violated");
    let fabric = &model.fabric;
    assert_eq!(
        fabric
            .internal_topology
            .as_ref()
            .unwrap()
            .logical_links
            .len(),
        1296
    );
    // Native admission accepts it: the defect is invisible to aggregate counts.
    fabric_trust::validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::NativeCompilation,
        &crate::verilog_nvlink_asic_incidence::checked_connector_catalog(),
        fabric_model::Unverified::new(
            fabric.clone(),
            fabric_model::Provenance::with_source("test", "cross-connected"),
        ),
    )
    .unwrap();
    let error = format!(
        "{:#}",
        validate_nvl72_asic_incidence(fabric, &GB300_NVL72).unwrap_err()
    );
    assert!(error.contains("links to ASIC"), "{error}");
}

fn base(product: u32) -> crate::phys::PhysicalTestBuild {
    let dir = project(product, 1, &library(LOGICAL_RACK), &library(DEVICES));
    compile(dir.path()).unwrap()
}

/// RT-ARCH-764: a tray whose parent is its own chip makes the rack walk
/// cyclic; incidence must fail with the cycle named instead of looping.
#[test]
fn nvl72_incidence_rejects_a_cyclic_hierarchy_instead_of_hanging() {
    const TRAY: &str = "rack0/switches[0]/gb300/tray";
    let mut changed = base(300).fabric;
    let child = changed
        .graph_hierarchy
        .iter()
        .find(|row| row.parent_path.as_deref() == Some(TRAY))
        .expect("tray has a child row")
        .path
        .clone();
    changed
        .graph_hierarchy
        .iter_mut()
        .find(|row| row.path == TRAY)
        .expect("tray row")
        .parent_path = Some(child);
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(
            validate_nvl72_asic_incidence(&changed, &GB300_NVL72)
                .map(|_| ())
                .map_err(|error| format!("{error:#}")),
        );
    });
    let error = receiver
        .recv_timeout(std::time::Duration::from_secs(60))
        .expect("NVL72 incidence must answer, not walk a parent cycle")
        .expect_err("cyclic hierarchy must be rejected");
    assert!(error.contains("parent cycle"), "{error}");
}

#[test]
fn one_fact_fabric_mutations_reject_exactly() {
    let model = base(300);
    validate_nvl72_asic_incidence(&model.fabric, &GB300_NVL72).unwrap();
    // The GB300 product profile is not silently satisfied by the wrong product.
    let gb200 = base(200);
    validate_nvl72_asic_incidence(&gb200.fabric, &GB200_NVL72).unwrap();
    let error = format!(
        "{:#}",
        validate_nvl72_asic_incidence(&gb200.fabric, &GB300_NVL72).unwrap_err()
    );
    assert!(error.contains("specification"), "{error}");

    let tray_instance = |f: &mut fabric_model::FabricDef| -> usize {
        f.internal_topology
            .as_ref()
            .unwrap()
            .instances
            .iter()
            .position(|i| i.owner_path == "rack0/switches[0]/gb300/tray")
            .expect("switch tray instance")
    };
    let cases: Vec<(&str, Box<dyn Fn(&mut fabric_model::FabricDef)>, &str)> = vec![
        (
            "omitted link",
            Box::new(|f| {
                f.internal_topology
                    .as_mut()
                    .unwrap()
                    .logical_links
                    .remove(0);
            }),
            "has no exact physical connector or authored logical link",
        ),
        (
            "duplicated ASIC identity",
            Box::new(move |f| {
                let i = tray_instance(f);
                let instance = &mut f.internal_topology.as_mut().unwrap().instances[i];
                for binding in &mut instance.bindings {
                    if binding.endpoint.component == "asics[1]/chip" {
                        binding.endpoint.component = "asics[0]/chip".into();
                    }
                }
            }),
            "internal topology ambiguous binding",
        ),
        (
            "cross-connected GPU",
            Box::new(|f| {
                let links = &mut f.internal_topology.as_mut().unwrap().logical_links;
                let a = links
                    .iter()
                    .position(|l| l.id == "rack0/gpus[0]/asics[0]/incidence")
                    .unwrap();
                let b = links
                    .iter()
                    .position(|l| l.id == "rack0/gpus[1]/asics[1]/incidence")
                    .unwrap();
                let first = links.get(a).unwrap().to_port.to_string();
                let second = links.get(b).unwrap().to_port.to_string();
                links.get_mut(a).unwrap().to_port = second;
                links.get_mut(b).unwrap().to_port = first;
            }),
            "links to ASIC",
        ),
    ];
    for (what, mutate, needle) in cases {
        let mut changed = model.fabric.clone();
        mutate(&mut changed);
        let error = validate_nvl72_asic_incidence(&changed, &GB300_NVL72)
            .err()
            .unwrap_or_else(|| panic!("{what} must reject"));
        let error = format!("{error:#}");
        assert!(error.contains(needle), "{what}: {error}");
        eprintln!("{what}: {error}");
    }
}

fn physical_row(
    src: &str,
    dst: &str,
    medium: fabric_model::CableMedium,
) -> fabric_model::ConnectionDef {
    fabric_model::ConnectionDef {
        src_path: src.into(),
        dst_path: dst.into(),
        positions: 1,
        length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
        length_unknown: None,
        cable_name: None,
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium,
        mate_key: None,
        polarity: None,
    }
}

/// The profile carries NVLink only as logical links, so a physical row is
/// rejected because it ends on an NVLink terminal, never because it is copper.
#[test]
fn physical_rows_are_rejected_by_nvlink_terminal_not_medium() {
    let model = base(300);
    let mut network = model.fabric.clone();
    network.connections.push(physical_row(
        "rack0/mgmt/p0",
        "rack0/tor/p0",
        fabric_model::CableMedium::Copper,
    ));
    validate_nvl72_asic_incidence(&network, &GB300_NVL72)
        .expect("a copper network row is outside the NVLink role");

    let terminal = model
        .fabric
        .computes
        .iter()
        .chain(model.fabric.groups.iter().flat_map(|g| &g.computes))
        .flat_map(|c| c.nvlink_ports.iter().map(|p| p.path.clone()))
        .min()
        .expect("NVL72 computes declare NVLink ports");
    for medium in [
        fabric_model::CableMedium::Fiber,
        fabric_model::CableMedium::Copper,
    ] {
        let mut changed = model.fabric.clone();
        changed
            .connections
            .push(physical_row(&terminal, "rack0/tor/p1", medium));
        let error = format!(
            "{:#}",
            validate_nvl72_asic_incidence(&changed, &GB300_NVL72)
                .err()
                .unwrap_or_else(|| panic!("{medium:?} row on {terminal} must reject"))
        );
        assert!(error.contains("NVLink terminal"), "{medium:?}: {error}");
    }
}

fn graph(fabric: &fabric_model::FabricDef, dir: &Path) -> FabricGraph {
    let count = graph_lowering_cardinality(fabric).unwrap();
    let mut builder = GraphBuilder::new_with_exact_lowering_capacity(
        dir,
        TopologyMetadata {
            name: "rt-arch-119".into(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    lower_fabric_to_graph(fabric, ReachabilityScopeContract::Global, &mut builder).unwrap();
    builder.finish().unwrap();
    FabricGraph::open(dir).unwrap()
}

#[test]
fn asic_tray_and_link_failures_have_distinct_exact_effects() {
    let model = base(300);
    let fabric = &model.fabric;
    let projection = fabric.nvlink_projection().unwrap();
    let output = tempfile::tempdir().unwrap();
    let graph = graph(fabric, output.path());
    let simulator = fabric_analysis::FailureSimulator::new(&graph).unwrap();
    // Typed GPU port -> ASIC owner incidence, from logical links and chip bindings.
    let view = fabric.internal_topology.as_ref().unwrap();
    let mut gpu_ports_by_asic = BTreeMap::<String, BTreeSet<String>>::new();
    let mut asics_by_tray = BTreeMap::<String, BTreeSet<String>>::new();
    for link in &view.logical_links {
        let (gpu, asic) = {
            let a = &projection.ports[link.from_port.as_cow().as_ref()];
            if a.kind == fabric_model::schema::NodeKind::Gpu {
                (link.from_port.to_string(), link.to_port.to_string())
            } else {
                (link.to_port.to_string(), link.from_port.to_string())
            }
        };
        let owner = &projection.ports[&asic];
        gpu_ports_by_asic
            .entry(owner.path.clone())
            .or_default()
            .insert(gpu);
        asics_by_tray
            .entry(owner.envelope.clone())
            .or_default()
            .insert(owner.path.clone());
    }
    let gpu_port_vertices: BTreeSet<u32> = projection
        .ports
        .iter()
        .filter(|(_, o)| o.kind == fabric_model::schema::NodeKind::Gpu)
        .map(|(p, _)| graph.vertex_by_path(p).unwrap().index())
        .collect();
    let isolated_gpu_ports = |failure: &fabric_graph::FailureSet| -> BTreeSet<u32> {
        simulator
            .analyze_failure(failure)
            .isolated_vertex_set
            .iter()
            .filter(|v| gpu_port_vertices.contains(v))
            .collect()
    };
    let indices = |ports: &BTreeSet<String>| -> BTreeSet<u32> {
        ports
            .iter()
            .map(|p| graph.vertex_by_path(p).unwrap().index())
            .collect()
    };
    let asic_vertices = |asic: &str| -> Vec<fabric_graph::VertexId> {
        let mut out = vec![graph
            .vertex_by_path(&format!("{asic}#crossbar"))
            .unwrap()
            .id()];
        out.extend(
            projection
                .ports
                .iter()
                .filter(|(_, o)| o.path == asic)
                .map(|(p, _)| graph.vertex_by_path(p).unwrap().id()),
        );
        out
    };
    let (tray, asics) = asics_by_tray.iter().next().unwrap();
    assert_eq!(asics.len(), 2);
    let asic = asics.iter().next().unwrap();
    // One link: exactly the GPU port it terminates.
    let link = view
        .logical_links
        .iter()
        .find(|l| {
            projection.ports[l.to_port.as_cow().as_ref()].path == *asic
                || projection.ports[l.from_port.as_cow().as_ref()].path == *asic
        })
        .unwrap();
    let edges: Vec<_> = graph
        .edges()
        .filter(|e| {
            let (a, b) = e.endpoints().unwrap();
            let ends = [a.path().to_string(), b.path().to_string()];
            ends.iter().any(|end| link.from_port == end.as_str())
                && ends.iter().any(|end| link.to_port == end.as_str())
        })
        .map(|e| e.id())
        .collect();
    assert!(!edges.is_empty());
    let link_effect = isolated_gpu_ports(&graph.fail_edges(edges));
    let gpu_end = if projection.ports[link.from_port.as_cow().as_ref()].kind
        == fabric_model::schema::NodeKind::Gpu
    {
        &link.from_port
    } else {
        &link.to_port
    };
    assert_eq!(link_effect, indices(&BTreeSet::from([gpu_end.to_string()])));
    // One ASIC: exactly its 72 GPU-side terminations.
    let asic_effect = isolated_gpu_ports(&graph.fail_vertices(asic_vertices(asic)));
    assert_eq!(asic_effect, indices(&gpu_ports_by_asic[asic]));
    assert_eq!(asic_effect.len(), 72);
    // One tray: both ASICs, exactly 144 GPU-side terminations.
    let tray_vertices: Vec<_> = asics.iter().flat_map(|a| asic_vertices(a)).collect();
    let tray_effect = isolated_gpu_ports(&graph.fail_vertices(tray_vertices));
    let expected: BTreeSet<String> = asics
        .iter()
        .flat_map(|a| gpu_ports_by_asic[a].iter().cloned())
        .collect();
    assert_eq!(tray_effect, indices(&expected), "{tray}");
    assert_eq!(tray_effect.len(), 144);
    assert!(link_effect.is_subset(&asic_effect) && asic_effect.is_subset(&tray_effect));
    assert!(link_effect != asic_effect && asic_effect != tray_effect);
    // Logical NVLink incidence carries no removable cable identity.
    assert!(graph.cable_ids().is_empty());
}

/// The GB300 factory translation's 0.3 m NVLink length is a configured
/// assumption from the original intent: changing only it leaves incidence
/// unchanged, and vendor catalogs never supply length or assembly facts.
#[test]
fn configured_nvlink_length_is_an_assumption_independent_of_incidence() {
    let vendor: Value =
        serde_json::from_slice(&fs::read(root().join("specifications/nvidia/nvl72.json")).unwrap())
            .unwrap();
    for c in vendor["components"].as_array().unwrap() {
        assert!(c["facts"].get("length").is_none(), "{}", c["id"]);
        assert_ne!(c["kind"], "internal_link", "{}", c["id"]);
        assert_ne!(c["kind"], "cable_assembly", "{}", c["id"]);
    }
    let evidence: Value = serde_json::from_slice(
        &fs::read(root().join("specifications/nvidia/nvl72.sources.json")).unwrap(),
    )
    .unwrap();
    for (id, record) in evidence["components"].as_object().unwrap() {
        if id.contains("nvswitch") || id.contains("switch_tray") || id.contains(".gpu.") {
            assert!(
                record["unknowns"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|u| u == "Internal link length and cable-cartridge terminal membership"),
                "{id}"
            );
            let supported = record["supported_facts"].to_string().to_lowercase();
            assert!(!supported.contains("cartridge"), "{id}: {supported}");
        }
    }

    // Mirror the 2-SU project so its relative library paths still resolve.
    let mirror = tempfile::tempdir().unwrap();
    let design = "examples/designs/nvidia-gb300-ai-factory-2su";
    let spec = "specifications/configured/nvidia-gb300-ai-factory.json";
    for file in [
        format!("{design}/design.v"),
        format!("{design}/design.json"),
        format!("{design}/constraints.tcl"),
        "libraries/devices/nvidia_gb300_factory.v".into(),
        "libraries/devices/nvidia_nvl72.v".into(),
        "libraries/topologies/nvidia_gb300_factory_fabric.v".into(),
        "libraries/topologies/rotating_tier.v".into(),
        "specifications/nvidia/nvl72.json".into(),
        spec.into(),
    ] {
        let target = mirror.path().join(&file);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::copy(root().join(&file), target).unwrap();
    }
    let compile_with = |length: Option<u64>| {
        let path = mirror.path().join(spec);
        let mut specs: Value =
            serde_json::from_slice(&fs::read(root().join(spec)).unwrap()).unwrap();
        let link = specs["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "nvidia_gb300_factory.nvlink_incidence.v1")
            .unwrap();
        let title = link["source"]["title"].as_str().unwrap();
        assert!(
            title.starts_with("Configured translation")
                && title.contains("not an NVIDIA-certified"),
            "{title}"
        );
        assert_eq!(link["facts"]["length"]["value"]["literal"], 300);
        if let Some(length) = length {
            link["facts"]["length"]["value"]["literal"] = length.into();
        }
        fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
        compile(&mirror.path().join(design)).unwrap()
    };
    let incidence = |model: &crate::phys::PhysicalTestBuild| {
        let view = model.fabric.internal_topology.as_ref().unwrap();
        let lengths: BTreeSet<_> = view
            .logical_links
            .iter()
            .map(|l| {
                assert_eq!(
                    l.physical_realization,
                    fabric_model::internal_topology::InternalPhysicalRealization::Unknown
                );
                l.physical_intent.unwrap().cable_length_mm
            })
            .collect();
        let ends: BTreeSet<_> = view
            .logical_links
            .iter()
            .map(|l| {
                (
                    l.owner_path.to_owned(),
                    l.from_port.to_string(),
                    l.to_port.to_string(),
                )
            })
            .collect();
        assert!(model
            .fabric
            .connections
            .iter()
            .all(|c| c.medium == fabric_model::CableMedium::Fiber));
        let nvlink = model.fabric.nvlink_port_paths();
        assert!(!model
            .fabric
            .connections
            .iter()
            .any(|c| nvlink.contains(c.src_path.as_str()) || nvlink.contains(c.dst_path.as_str())));
        (ends, lengths)
    };
    let configured = compile_with(None);
    // The configured translation's trays wrap two bound GB300 NVSwitch ASICs, so
    // the source-bound profile holds for both SUs, independent of the length.
    let mutated = compile_with(Some(450));
    for model in [&configured, &mutated] {
        let racks = validate_nvl72_asic_incidence(&model.fabric, &GB300_NVL72).unwrap();
        assert_eq!(racks.len(), 2);
        assert!(racks.iter().all(|r| (r.asics, r.links) == (18, 1296)));
    }
    let (ends, lengths) = incidence(&configured);
    let (mutated_ends, mutated_lengths) = incidence(&mutated);
    assert_eq!(ends.len(), 2 * 1296);
    assert_eq!(ends, mutated_ends, "length change must not alter incidence");
    assert_eq!(lengths, BTreeSet::from([300]));
    assert_eq!(mutated_lengths, BTreeSet::from([450]));
    assert_ne!(
        fabric_trust::fabric_def_identity(&configured.fabric).unwrap(),
        fabric_trust::fabric_def_identity(&mutated.fabric).unwrap()
    );
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
