#![cfg(feature = "verilog")]
use fabric_engine::model_store::{physical, Seal, StoredModel};
use fabric_model::{optical::ConstraintMode, FabricDef};
use std::path::{Path, PathBuf};

struct RackModel {
    archive: tempfile::TempDir,
    seal: Seal,
    stored: StoredModel,
    fabric: FabricDef,
    hierarchy_context: fabric_engine::verilog_placement::HierarchyContext,
}

impl std::fmt::Debug for RackModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RackModel").finish()
    }
}

fn build_rack(entry: &Path) -> anyhow::Result<RackModel> {
    let archive = tempfile::tempdir()?;
    let built = physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false)?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    let fabric = stored.fabric()?;
    let hierarchy_context = fabric_engine::term_graph::producer_fact(&stored, "hierarchy_context")?
        .map(|v| serde_json::from_value(v).unwrap())
        .unwrap_or_default();
    Ok(RackModel {
        archive,
        seal: built.seal,
        stored,
        fabric,
        hierarchy_context,
    })
}

#[test]
fn rack_unit_context_reuses_modeled_identities_without_losing_authority() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/rack-to-chip/design.v");
    let model = build_rack(&path).unwrap();
    assert!(!model.fabric.device_rack_placements.is_empty());
    for target in model.fabric.device_rack_placements.keys() {
        assert!(model
            .hierarchy_context
            .modeled_scopes
            .iter()
            .any(|s| s.path.canonical() == *target));
        assert!(
            !model.hierarchy_context.hierarchy.contains_key(target),
            "rack-unit context duplicates the existing typed identity for {target}"
        );
    }
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = physical::rebuild_matching(
        &path,
        replay_dir.path(),
        ConstraintMode::Strict,
        &model.seal,
    )
    .unwrap();
    assert_eq!(replayed.model_id, model.seal.model_id);
    assert_eq!(replayed.sha256, model.seal.sha256);
    let (_, db) = physical::open_archive(replay_dir.path()).unwrap();
    let restored = physical::load_primary(&db).unwrap();
    assert_eq!(
        fabric_engine::term_graph::producer_fact(&restored, "hierarchy_context").unwrap(),
        fabric_engine::term_graph::producer_fact(&model.stored, "hierarchy_context").unwrap()
    );
}

#[test]
fn native_persistence_binds_each_rack_unit_record_to_its_authored_placement() {
    let dir = fixture();
    let path = dir.path().join("design.v");
    let model = build_rack(&path).unwrap();
    let (_, db) = physical::open_archive(model.archive.path()).unwrap();
    let restored = physical::load_primary(&db).unwrap().fabric().unwrap();
    assert_eq!(
        restored.device_rack_placements,
        model.fabric.device_rack_placements
    );
    // Altering an authored rack-unit placement in constraints.tcl breaks rebuild_matching
    // against the sealed installation, and tampering with model.sqlite breaks open_sealed.
    let tcl_path = dir.path().join("constraints.tcl");
    let original_tcl = std::fs::read_to_string(&tcl_path).unwrap();
    std::fs::write(
        &tcl_path,
        format!("{original_tcl}\nset_property RT_RACK_U 37 [get_cells {{rack/servers[0]/host}}]\n"),
    )
    .unwrap();
    let mismatch_dir = tempfile::tempdir().unwrap();
    assert!(
        physical::rebuild_matching(
            &path,
            mismatch_dir.path(),
            ConstraintMode::Strict,
            &model.seal,
        )
        .is_err(),
        "accepted altered RT_RACK_U on rebuild_matching"
    );
    let sqlite_path = model.archive.path().join("model.sqlite");
    let tamper_db = rusqlite::Connection::open(&sqlite_path).unwrap();
    tamper_db
        .execute(
            "update assessment set result = '{}' where name = 'resolution'",
            [],
        )
        .unwrap();
    drop(tamper_db);
    assert!(
        physical::open_sealed(&sqlite_path, &model.seal).is_err(),
        "accepted tampered model.sqlite"
    );
}

#[test]
fn rack_hdl_produces_native_chip_inventory_and_external_cables() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/rack-to-chip/design.v");
    let model = build_rack(&path).expect("rack-to-chip HDL must lower through production engine");
    assert_eq!(model.fabric.computes.len(), 8);
    assert_eq!(model.fabric.switches.len(), 4);
    assert_eq!(model.fabric.connections.len(), 24);
    let internal = model
        .fabric
        .internal_topology
        .as_ref()
        .expect("native chip model");
    assert_eq!(internal.instances.len(), 12);
    internal.validate_fabric(&model.fabric).unwrap();
}

#[test]
fn device_known_zero_gpu_count_survives_native_materialization() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/rack-to-chip/design.v");
    let model = build_rack(&path).unwrap();
    let view = fabric_engine::materialization::materialize_base_only(&model.fabric).unwrap();
    let cpu = view
        .devices
        .iter()
        .find(|d| d.path == "rack/servers[0]/host")
        .unwrap();
    let gpu = view
        .devices
        .iter()
        .find(|d| d.path == "rack/servers[4]/host")
        .unwrap();
    assert_eq!(
        cpu.hardware_facts.as_ref().unwrap().configured_gpu_count,
        Some(0)
    );
    assert_eq!(
        gpu.hardware_facts.as_ref().unwrap().configured_gpu_count,
        Some(2)
    );
}

#[test]
fn native_rack_preserves_each_chip_owner_capacity_mode_and_numa_membership() {
    use fabric_model::internal_topology::ComponentKind as K;
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/rack-to-chip/design.v");
    let model = build_rack(&path).unwrap();
    let internal = model.fabric.internal_topology.as_ref().unwrap();
    let mut total_memory = 0;
    for server in 0..8 {
        let owner = format!("rack/servers[{server}]/host");
        let instance = internal
            .instances
            .iter()
            .find(|i| i.owner_path == owner)
            .unwrap();
        let components: std::collections::BTreeMap<_, _> = instance
            .topology
            .components
            .iter()
            .map(|c| (c.id.as_str(), c))
            .collect();
        let numa = instance.topology.configured_numa.as_ref().unwrap();
        assert_eq!(numa.domains.len(), 2);
        for socket in 0..2 {
            let base = format!("hardware/sockets[{socket}]/socket");
            assert_eq!(components[base.as_str()].kind, K::Socket);
            assert_eq!(
                components[format!("{base}/cpu").as_str()].kind,
                K::CpuPackage
            );
            assert_eq!(
                components[format!("{base}/cpu/die").as_str()]
                    .parent_component
                    .as_deref(),
                Some(format!("{base}/cpu").as_str())
            );
            for core in 0..8 {
                let c = components[format!("{base}/cpu/die/cores[{core}]/core").as_str()];
                assert_eq!(c.kind, K::Core);
                assert_eq!(
                    c.parent_component.as_deref(),
                    Some(format!("{base}/cpu/die").as_str())
                );
            }
            for d in 0..4 {
                let dimm = format!("{base}/dimms[{d}]/dimm");
                let c = components[dimm.as_str()];
                assert_eq!(c.kind, K::MemoryModule);
                assert_eq!(c.capacity_bytes, Some(8 * 1024_u64 * 1024 * 1024));
                total_memory += c.capacity_bytes.unwrap();
                let bus = components[format!("{dimm}/bus").as_str()];
                assert_eq!(bus.kind, K::SharedBus);
                assert_eq!(bus.ports.len(), 9);
                assert_eq!(
                    instance
                        .topology
                        .links
                        .iter()
                        .filter(|l| l.from.component == bus.id)
                        .count(),
                    9
                );
                for chip in 0..8 {
                    let c = components[format!("{dimm}/packages[{chip}]/dram").as_str()];
                    assert_eq!(c.kind, K::MemoryChip);
                    assert_eq!(c.capacity_bytes, None);
                    assert_eq!(c.parent_component.as_deref(), Some(dimm.as_str()));
                }
            }
            for (link, lanes, destination, port) in [
                ("upstream", 16, "cpu/die", "pcie"),
                ("nic_link", 8, "pcie_switch", "nic"),
                ("nvme_link", 4, "pcie_switch", "nvme"),
            ] {
                let id = format!("{base}/{link}");
                let c = components[id.as_str()];
                assert_eq!(c.pcie.as_ref().unwrap().generation, Some(4));
                assert_eq!(c.pcie.as_ref().unwrap().lanes, Some(lanes));
                let attached = instance
                    .topology
                    .links
                    .iter()
                    .find(|l| l.id == format!("{id}/attachment/a"))
                    .unwrap();
                assert_eq!(attached.to.component, format!("{base}/{destination}"));
                assert_eq!(attached.to.port.as_deref(), Some(port));
            }
            let domain = numa
                .domains
                .iter()
                .find(|d| d.id == format!("domain{socket}"))
                .unwrap();
            assert_eq!(domain.socket_component.as_deref(), Some(base.as_str()));
            assert_eq!(
                domain.cpu_components,
                (0..8)
                    .map(|c| format!("{base}/cpu/die/cores[{c}]/core"))
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                domain.memory_components,
                (0..4)
                    .map(|d| format!("{base}/dimms[{d}]/dimm"))
                    .collect::<Vec<_>>()
            );
            assert_eq!(
                domain.device_components.len(),
                if server < 4 { 2 } else { 3 }
            );
            let binding = instance
                .bindings
                .iter()
                .find(|b| b.fabric_port_path == format!("{owner}/nic{socket}"))
                .unwrap();
            assert_eq!(binding.endpoint.component, format!("{base}/nic"));
            assert_eq!(binding.endpoint.port.as_deref(), Some("nic0"));
        }
    }
    assert_eq!(total_memory, 512 * 1024_u64 * 1024 * 1024);
    assert_eq!(
        model
            .fabric
            .device_rack_placements
            .values()
            .map(|p| p.height_u)
            .sum::<u32>(),
        18
    );
    for server in 0..8 {
        let p = &model.fabric.device_rack_placements[&format!("rack/servers[{server}]/host")];
        assert_eq!(p.start_u, 1 + 2 * server);
    }
    assert_eq!(
        model
            .fabric
            .connections
            .iter()
            .filter(|c| c.cable_name.as_ref().unwrap().starts_with("rack/"))
            .count(),
        16
    );
    assert_eq!(
        model
            .fabric
            .connections
            .iter()
            .filter(|c| c.cable_name.as_ref().unwrap().starts_with("fabric/"))
            .count(),
        8
    );
    assert_eq!(
        model
            .fabric
            .internal_topology
            .as_ref()
            .unwrap()
            .instances
            .iter()
            .filter(|i| i.owner_path.starts_with("spine_"))
            .count(),
        2
    );
}

fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}
fn fixture() -> tempfile::TempDir {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&root.join("examples/designs/rack-to-chip"), dir.path());
    copy_tree(&root.join("libraries"), &dir.path().join("libraries"));
    copy_tree(
        &root.join("specifications"),
        &dir.path().join("specifications"),
    );
    let p = dir.path().join("design.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    v["library_dirs"] = serde_json::json!(["libraries/devices", "libraries/topologies"]);
    v["specifications"] = serde_json::json!(["specifications/illustrative.json"]);
    std::fs::write(p, serde_json::to_vec(&v).unwrap()).unwrap();
    dir
}
fn change_specs(dir: &tempfile::TempDir, change: impl FnOnce(&mut serde_json::Value)) {
    let p = dir.path().join("specifications/illustrative.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    change(&mut v);
    std::fs::write(p, serde_json::to_vec(&v).unwrap()).unwrap();
}
fn rejected(dir: &tempfile::TempDir, expected: &str) {
    let e = build_rack(&dir.path().join("design.v")).unwrap_err();
    let message = format!("{e:#}");
    assert!(
        message.contains(expected),
        "expected {expected}, got {message}"
    );
}

#[test]
fn rack_rejects_wrong_socket_bad_lane_missing_chip_and_false_export() {
    let dir = fixture();
    change_specs(&dir, |v| {
        let c = v["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "illustrative.computer.v1")
            .unwrap();
        c["numa"]["domains"][0]["socket_id"] = serde_json::json!("socket1");
    });
    rejected(&dir, "outside physical socket");
    let dir = fixture();
    change_specs(&dir, |v| {
        let c = v["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "illustrative.nic.v1")
            .unwrap();
        c["modes"][0]["lanes"]["literal"] = serde_json::json!(4);
    });
    rejected(&dir, "incompatible internal protocol/lane mode");
    let dir = fixture();
    let p = dir.path().join("libraries/devices/rack_components.v");
    let source = std::fs::read_to_string(&p)
        .unwrap()
        .replace("c<8;c=c+1", "c<7;c=c+1");
    std::fs::write(p, source).unwrap();
    rejected(&dir, "cores[7]/core");
    let dir = fixture();
    change_specs(&dir, |v| {
        let c = v["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "illustrative.computer.v1")
            .unwrap();
        c["terminals"][0]["export"]["instance"][1] = serde_json::json!("sockets[1]");
        c["terminals"][1]["export"]["instance"][1] = serde_json::json!("sockets[0]");
    });
    rejected(&dir, "disagrees with HDL wiring");
}

#[test]
fn rack_rejects_duplicate_ports_impossible_slots_conflicts_and_missing_targets() {
    let dir = fixture();
    let p = dir.path().join("libraries/devices/rack_components.v");
    let source=std::fs::read_to_string(&p).unwrap().replace("rt_pcie_x8 nic_link(.a(switch_nic),.b(nic_pcie));","rt_pcie_x8 nic_link(.a(switch_nic),.b(nic_pcie));\n rt_pcie_x8 duplicate(.a(switch_nic),.b(nic_pcie));");
    std::fs::write(p, source).unwrap();
    rejected(&dir, "duplicate internal physical port use");
    for (script,expected) in [("set_property RT_RACK_U 42 [get_cells {rack/servers[0]/host}]","rack"),("set_property RT_RACK_U 1 [get_cells {rack/servers[0]/host}]\nset_property RT_RACK_U 2 [get_cells {rack/servers[0]/host}]","conflicting"),("set_property RT_RACK_U 1 [get_cells {rack/servers[99]/host}]","target")] {
        let dir=fixture();std::fs::write(dir.path().join("constraints.tcl"),script).unwrap();rejected(&dir,expected);
    }
}

#[test]
fn smaller_rack_variant_and_unknown_memory_are_not_fabricated() {
    let dir = fixture();
    let p = dir.path().join("design.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    v["parameters"] = serde_json::json!({"SERVER_COUNT":2,"GPU_SERVER_COUNT":1});
    std::fs::write(p, serde_json::to_vec(&v).unwrap()).unwrap();
    let p = dir.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&p)
        .unwrap()
        .replace("$i < 8", "$i < 2");
    std::fs::write(p, script).unwrap();
    change_specs(&dir, |v| {
        let c = v["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "illustrative.dimm.v1")
            .unwrap();
        c["facts"]["capacity"]["value"] =
            serde_json::json!({"unknown":"capacity withheld in this variant"});
    });
    let model = build_rack(&dir.path().join("design.v")).unwrap();
    assert_eq!(model.fabric.computes.len(), 2);
    assert_eq!(model.fabric.connections.len(), 12);
    assert_eq!(
        model.fabric.device_hardware_facts["rack/servers[0]/host"].configured_gpu_count,
        Some(0)
    );
    assert_eq!(
        model.fabric.device_hardware_facts["rack/servers[1]/host"].configured_gpu_count,
        Some(2)
    );
    for instance in &model.fabric.internal_topology.unwrap().instances {
        for component in &instance.topology.components {
            if component.kind == fabric_model::internal_topology::ComponentKind::MemoryModule {
                assert_eq!(component.capacity_bytes, None);
            }
        }
    }
}

const GIB: u64 = 1024 * 1024 * 1024;

/// Test-local illustrative variant: each GPU package receives an explicitly
/// authored capacity and configured execution ordinal through HDL parameters.
/// The baseline library and specification remain unchanged (capacity unknown).
fn gpu_identity_fixture(bytes: [u64; 2], ordinals: [&str; 2]) -> tempfile::TempDir {
    let dir = fixture();
    change_specs(&dir, |v| {
        let gpu = v["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "illustrative.gpu.v1")
            .unwrap();
        gpu["id"] = serde_json::json!("illustrative.gpu.identity-variant.v1");
        gpu["source"]["title"] = serde_json::json!(
            "Explicit illustrative per-GPU identity test variant, not vendor hardware"
        );
        gpu["facts"]["capacity"]["value"] = serde_json::json!({"parameter":"CAPACITY_BYTES"});
        gpu["facts"]["cuda_ordinal"] =
            serde_json::json!({"value":{"parameter":"ORDINAL"},"unit":"ordinal"});
    });
    let p = dir.path().join("libraries/devices/rack_components.v");
    let hdl = std::fs::read_to_string(&p)
        .unwrap()
        .replace(
            "rt_spec=\"illustrative.gpu.v1\" *) module rt_gpu(inout",
            "rt_spec=\"illustrative.gpu.identity-variant.v1\" *) module rt_gpu #(parameter CAPACITY_BYTES=64'd1, ORDINAL=0)(inout",
        )
        .replace(
            "module rt_socket #(parameter GPU_COUNT=0)",
            "module rt_socket #(parameter GPU_COUNT=0, GPU_BYTES=64'd1, GPU_ORDINAL=0)",
        )
        .replace(
            "rt_gpu gpu(",
            "rt_gpu #(.CAPACITY_BYTES(GPU_BYTES),.ORDINAL(GPU_ORDINAL)) gpu(",
        )
        .replace(
            "rt_socket #(.GPU_COUNT(GPU_COUNT/2))",
            &format!(
                "rt_socket #(.GPU_COUNT(GPU_COUNT/2),.GPU_BYTES(s==0 ? 64'd{} : 64'd{}),.GPU_ORDINAL(s==0 ? {} : {}))",
                bytes[0], bytes[1], ordinals[0], ordinals[1]
            ),
        );
    assert!(hdl.contains("identity-variant") && hdl.contains("GPU_ORDINAL(s==0"));
    std::fs::write(p, hdl).unwrap();
    dir
}

/// Read through the serialized native record, the representation clients receive.
fn ordinal(component: &fabric_model::internal_topology::TopologyComponent) -> Option<u64> {
    let value = serde_json::to_value(component).unwrap();
    value
        .get("configured_cuda_ordinal")
        .map(|v| v.as_u64().unwrap())
}

/// Independent oracle: owner, component path, parent, socket and authored facts.
fn gpu_records(
    model: &RackModel,
) -> std::collections::BTreeMap<(String, String), (Option<u64>, Option<u64>)> {
    use fabric_model::internal_topology::ComponentKind as K;
    let mut records = std::collections::BTreeMap::new();
    for instance in &model.fabric.internal_topology.as_ref().unwrap().instances {
        for c in &instance.topology.components {
            if matches!(c.kind, K::GpuPackage | K::Gpu) {
                let socket = c.parent_component.clone().unwrap();
                assert_eq!(c.id, format!("{socket}/with_gpu/gpu"));
                records.insert(
                    (instance.owner_path.clone(), c.id.clone()),
                    (c.capacity_bytes, ordinal(c)),
                );
            } else {
                assert_eq!(ordinal(c), None, "{}", c.id);
            }
        }
    }
    records
}

fn expected_gpu_records(
    facts: impl Fn(usize) -> (Option<u64>, Option<u64>),
) -> std::collections::BTreeMap<(String, String), (Option<u64>, Option<u64>)> {
    (4..8)
        .flat_map(|server| {
            let facts = &facts;
            (0..2).map(move |socket| {
                (
                    (
                        format!("rack/servers[{server}]/host"),
                        format!("hardware/sockets[{socket}]/socket/with_gpu/gpu"),
                    ),
                    facts(socket),
                )
            })
        })
        .collect()
}

#[test]
fn authored_per_gpu_capacity_and_execution_ordinal_reach_each_exact_gpu() {
    let baseline = build_rack(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/rack-to-chip/design.v"),
    )
    .unwrap();
    // Baseline: eight exact GPUs, capacity and execution identity unknown.
    assert_eq!(
        gpu_records(&baseline),
        expected_gpu_records(|_| (None, None))
    );
    let dir = gpu_identity_fixture([40 * GIB, 80 * GIB], ["0", "1"]);
    let model = build_rack(&dir.path().join("design.v")).unwrap();
    assert_eq!(
        gpu_records(&model),
        expected_gpu_records(|s| (Some([40, 80][s] * GIB), Some(s as u64)))
    );
    // Known zero and two stay device-level counts; no device ordinal is created.
    for server in 0..8 {
        let facts = &model.fabric.device_hardware_facts[&format!("rack/servers[{server}]/host")];
        assert_eq!(
            facts.configured_gpu_count,
            Some(if server < 4 { 0 } else { 2 })
        );
    }
    // A changed authored value changes a fresh compile without touching cables.
    let changed_dir = gpu_identity_fixture([40 * GIB, 96 * GIB], ["1", "0"]);
    let changed = build_rack(&changed_dir.path().join("design.v")).unwrap();
    assert_eq!(
        gpu_records(&changed),
        expected_gpu_records(|s| (Some([40, 96][s] * GIB), Some(1 - s as u64)))
    );
    let cables = |m: &RackModel| serde_json::to_value(&m.fabric.connections).unwrap();
    assert_eq!(cables(&baseline), cables(&model));
    assert_eq!(cables(&model), cables(&changed));
    // Persisted archive round-trips the authored identity facts exactly.
    let (_, db) = physical::open_archive(model.archive.path()).unwrap();
    let restored_stored = physical::load_primary(&db).unwrap();
    let restored = RackModel {
        archive: tempfile::tempdir().unwrap(),
        seal: model.seal.clone(),
        fabric: restored_stored.fabric().unwrap(),
        stored: restored_stored,
        hierarchy_context: Default::default(),
    };
    assert_eq!(gpu_records(&restored), gpu_records(&model));
}

#[test]
fn unknown_execution_ordinal_stays_unknown_and_contradictions_are_rejected() {
    // An explicitly unknown ordinal is preserved as unknown, not numbered.
    let dir = gpu_identity_fixture([40 * GIB, 80 * GIB], ["0", "1"]);
    change_specs(&dir, |v| {
        let gpu = v["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "illustrative.gpu.identity-variant.v1")
            .unwrap();
        gpu["facts"]["cuda_ordinal"]["value"] =
            serde_json::json!({"unknown":"execution identity not configured"});
    });
    let model = build_rack(&dir.path().join("design.v")).unwrap();
    assert_eq!(
        gpu_records(&model),
        expected_gpu_records(|s| (Some([40, 80][s] * GIB), None))
    );
    // Two GPUs in one computer cannot share one configured execution ordinal.
    let dir = gpu_identity_fixture([40 * GIB, 80 * GIB], ["0", "0"]);
    rejected(
        &dir,
        "duplicate configured GPU execution ordinal 0 at rack/servers[4]/host",
    );
    // A device-level ordinal cannot manufacture per-chip identities.
    let dir = fixture();
    change_specs(&dir, |v| {
        let c = v["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "illustrative.computer.v1")
            .unwrap();
        c["facts"]["cuda_ordinal"] = serde_json::json!({"value":{"literal":0},"unit":"ordinal"});
    });
    rejected(&dir, "cuda_ordinal requires a gpu_package specification");
    // An ordinal is not a count, capacity or other unit.
    let dir = gpu_identity_fixture([40 * GIB, 80 * GIB], ["0", "1"]);
    change_specs(&dir, |v| {
        let gpu = v["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "illustrative.gpu.identity-variant.v1")
            .unwrap();
        gpu["facts"]["cuda_ordinal"]["unit"] = serde_json::json!("count");
    });
    rejected(&dir, "fact cuda_ordinal requires unit Ordinal");
}

#[test]
fn persisted_gpu_identity_and_capacity_cannot_contradict_captured_specifications() {
    let dir = gpu_identity_fixture([40 * GIB, 80 * GIB], ["0", "1"]);
    let entry = dir.path().join("design.v");
    let model = build_rack(&entry).unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = physical::rebuild_matching(
        &entry,
        replay_dir.path(),
        ConstraintMode::Strict,
        &model.seal,
    )
    .unwrap();
    assert_eq!(replayed.model_id, model.seal.model_id);
    assert_eq!(replayed.sha256, model.seal.sha256);

    // Tampering with the saved specification or binding parameters in SQLite breaks open_sealed.
    let sqlite_path = model.archive.path().join("model.sqlite");
    let tamper_db = rusqlite::Connection::open(&sqlite_path).unwrap();
    tamper_db
        .execute(
            "update component_binding set value = replace(value, '85899345920', '42949672960')",
            [],
        )
        .unwrap();
    drop(tamper_db);
    assert!(
        physical::open_sealed(&sqlite_path, &model.seal).is_err(),
        "accepted tampered GPU capacity binding"
    );

    // Changing authored GPU ordinal/capacity breaks rebuild_matching against the original seal.
    let altered = gpu_identity_fixture([40 * GIB, 40 * GIB], ["0", "7"]);
    let mismatch_dir = tempfile::tempdir().unwrap();
    assert!(
        physical::rebuild_matching(
            &altered.path().join("design.v"),
            mismatch_dir.path(),
            ConstraintMode::Strict,
            &model.seal,
        )
        .is_err(),
        "accepted contradictory GPU capacity/ordinal against sealed model"
    );
}

#[test]
fn rack_output_is_deterministic_and_medium_variant_changes_only_population() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/rack-to-chip/design.v");
    let first = build_rack(&path).unwrap();
    let second = build_rack(&path).unwrap();
    assert_eq!(
        (&first.seal.model_id, &first.seal.sha256),
        (&second.seal.model_id, &second.seal.sha256),
        "identical inputs must produce identical sealed output"
    );
    assert_eq!(
        serde_json::to_value(&first.fabric).unwrap(),
        serde_json::to_value(&second.fabric).unwrap(),
        "identical inputs must produce identical fabric"
    );
    let dir = fixture();
    let p = dir.path().join("design.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
    v["parameters"] = serde_json::json!({"SERVER_COUNT":4,"GPU_SERVER_COUNT":2});
    std::fs::write(p, serde_json::to_vec(&v).unwrap()).unwrap();
    let p = dir.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&p)
        .unwrap()
        .replace("$i < 8", "$i < 4");
    std::fs::write(p, script).unwrap();
    let model = build_rack(&dir.path().join("design.v")).unwrap();
    assert_eq!(model.fabric.computes.len(), 4);
    // Four servers x two NICs plus the unchanged eight ToR-to-spine segments.
    assert_eq!(model.fabric.connections.len(), 16);
    for server in 0..4 {
        assert_eq!(
            model.fabric.device_hardware_facts[&format!("rack/servers[{server}]/host")]
                .configured_gpu_count,
            Some(if server < 2 { 0 } else { 2 })
        );
    }
    assert_eq!(
        gpu_records(&model).len(),
        4,
        "two GPU servers with two exact GPUs"
    );
}

#[test]
fn instance_specific_port_binding_is_enforced_not_advisory() {
    // The shipped binding pins servers[0] uplink[0] to nic0. Rebinding the same
    // pin to the other NIC terminal contradicts the HDL export and must fail.
    let dir = fixture();
    let p = dir.path().join("constraints.tcl");
    let original = std::fs::read_to_string(&p).unwrap();
    let binding = "RT_PHYSICAL_PORT nic0 [get_pins {servers[0]/host/uplink[0]}]";
    let lines: Vec<_> = original
        .lines()
        .enumerate()
        .filter_map(|(index, text)| text.contains(binding).then_some(index + 1))
        .collect();
    assert_eq!(lines.len(), 1, "expected one authored binding");
    let script = original.replace(binding, &binding.replace("nic0", "nic1"));
    std::fs::write(p, script).unwrap();
    let e = build_rack(&dir.path().join("design.v")).unwrap_err();
    let message = format!("{e:#}");
    assert!(
        message.contains(&format!("constraints.tcl:{}:", lines[0]))
            && message.contains("rack/servers[0]/host/uplink[0] binds to nic0, not nic1"),
        "{message}"
    );
}

#[test]
fn omitted_dimm_capacity_is_not_replaced_with_a_guess() {
    let dir = fixture();
    change_specs(&dir, |v| {
        let c = v["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "illustrative.dimm.v1")
            .unwrap();
        c["facts"].as_object_mut().unwrap().remove("capacity");
    });
    // Omission is not a default: either an exact rejection naming the fact or
    // every DIMM keeps an unknown capacity. No value is substituted.
    match build_rack(&dir.path().join("design.v")) {
        Err(e) => assert!(format!("{e:#}").contains("capacity"), "{e:#}"),
        Ok(model) => {
            let mut dimms = 0;
            for instance in &model.fabric.internal_topology.unwrap().instances {
                for c in &instance.topology.components {
                    if c.kind == fabric_model::internal_topology::ComponentKind::MemoryModule {
                        assert_eq!(c.capacity_bytes, None);
                        dimms += 1;
                    }
                }
            }
            assert_eq!(dimms, 64);
        }
    }
}
