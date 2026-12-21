//! CLI and SDK transport over the shared native target session.
use crate::target_error;
use anyhow::{ensure, Context, Result};
use clap::Subcommand;
use fabric_dev_context::generated::RtCommonErrorResultErrorCode as ErrorCode;
use fabric_dev_context::{
    input::CaptureLimits, resolve::ResolveOptions, service::Cancellation,
    target_session::TargetSession,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, Read, Write},
    path::{Path, PathBuf},
};

/// One role of the hall execution profile: the specification that fills it,
/// the component kind it has and the role it sits in.
struct HallRole {
    specification_id: String,
    kind: fabric_model::internal_topology::ComponentKind,
    parent: Option<String>,
}

/// The roles, hall devices and sizes the hall execution profile states. The
/// validators name roles, never a design's specification ids.
struct HallRoles {
    roles: std::collections::BTreeMap<String, HallRole>,
    devices: std::collections::BTreeMap<String, (String, fabric_model::schema::NodeKind)>,
    cores: usize,
    bank_bytes: u64,
}

impl HallRoles {
    fn packaged() -> Result<Self> {
        let profile: Value =
            serde_json::from_slice(include_bytes!("../runtime/hall_execution_profile.json"))?;
        Self::from_profile(&profile)
    }

    fn from_profile(profile: &Value) -> Result<Self> {
        let mut roles = std::collections::BTreeMap::new();
        let stated = profile["roles"]
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("hall execution profile states no roles"))?;
        for (name, role) in stated {
            let specification_id = role["specification_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("role {name} has no specification id"))?
                .to_string();
            let kind = serde_json::from_value(role["kind"].clone())
                .with_context(|| format!("role {name} has no known kind"))?;
            let parent = match &role["parent"] {
                Value::Null => None,
                Value::String(parent) => Some(parent.clone()),
                _ => anyhow::bail!("role {name} has an invalid parent"),
            };
            ensure!(
                roles
                    .insert(
                        name.clone(),
                        HallRole {
                            specification_id,
                            kind,
                            parent
                        }
                    )
                    .is_none(),
                "duplicate role {name}"
            );
        }
        let distinct: std::collections::BTreeSet<_> = roles
            .values()
            .map(|r| r.specification_id.as_str())
            .collect();
        ensure!(
            distinct.len() == roles.len(),
            "two roles share one specification id"
        );
        for (name, role) in &roles {
            let Some(parent) = &role.parent else {
                continue;
            };
            let parent = roles.get(parent).ok_or_else(|| {
                anyhow::anyhow!("role {name} has an unknown parent role {parent}")
            })?;
            // The specification's own containment rules decide whether the
            // kind may sit in that parent.
            let allowed = &profile["specifications"][&role.specification_id]["definition"]
                ["containment"]["allowed_parents"];
            if let Some(allowed) = allowed.as_array().filter(|a| !a.is_empty()) {
                ensure!(
                    allowed.contains(&serde_json::to_value(&parent.kind)?),
                    "role {name} sits in a parent its specification does not allow"
                );
            }
        }
        let mut devices = std::collections::BTreeMap::new();
        for (name, device) in profile["hall_devices"]
            .as_object()
            .ok_or_else(|| anyhow::anyhow!("hall execution profile states no hall devices"))?
        {
            let id = device["specification_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("hall device {name} has no specification id"))?;
            let kind = serde_json::from_value(device["node_kind"].clone())
                .with_context(|| format!("hall device {name} has no known node kind"))?;
            devices.insert(name.clone(), (id.to_string(), kind));
        }
        Ok(Self {
            roles,
            devices,
            cores: profile["shape"]["cores"]
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("profile states no core count"))?
                as usize,
            bank_bytes: profile["bank_bytes"]
                .as_u64()
                .ok_or_else(|| anyhow::anyhow!("profile states no bank size"))?,
        })
    }

    fn role(&self, name: &str) -> &HallRole {
        self.roles
            .get(name)
            .unwrap_or_else(|| panic!("hall execution profile lacks role {name}"))
    }

    /// The specification id that fills a role.
    fn spec(&self, name: &str) -> &str {
        &self.role(name).specification_id
    }

    /// Whether a component fills a role: its specification and kind.
    fn fills(
        &self,
        name: &str,
        component: &fabric_model::internal_topology::TopologyComponent,
    ) -> bool {
        let role = self.role(name);
        component.specification_id.as_deref() == Some(role.specification_id.as_str())
            && component.kind == role.kind
    }

    /// The role a specification id fills, if any.
    fn role_of_spec(&self, id: Option<&str>) -> Option<(&str, &HallRole)> {
        let id = id?;
        self.roles
            .iter()
            .find(|(_, r)| r.specification_id == id)
            .map(|(n, r)| (n.as_str(), r))
    }

    /// The hall device role a specification id fills, with its node kind.
    fn device_role(&self, id: Option<&str>) -> Option<(&str, fabric_model::schema::NodeKind)> {
        let id = id?;
        self.devices
            .iter()
            .find(|(_, (spec, _))| spec == id)
            .map(|(n, (_, kind))| (n.as_str(), kind.clone()))
    }

    fn device_spec(&self, name: &str) -> &str {
        &self.devices[name].0
    }
}

#[derive(Clone)]
#[allow(dead_code)]
struct HallPlacement {
    owner: String,
    role: String,
    datacenter: String,
    hall: String,
    row: String,
    rack: String,
    tray: Option<String>,
}

#[cfg(test)]
mod runtime_profile_tests {
    use super::*;

    #[test]
    fn chip_contract_requires_pinned_bytes_and_consistent_profile() {
        let profile: Value =
            serde_json::from_slice(include_bytes!("../runtime/hall_execution_profile.json"))
                .unwrap();
        let bytes = include_bytes!("../runtime/mesh128-contract.json");
        let contract = validate_runtime_chip_contract(&profile, bytes).unwrap();
        assert_eq!(contract["cpu"]["isa"], "rv32i");
        assert_eq!(contract["memory"]["host_bank_access"], "stopped_only");
        let mut corrupted = bytes.to_vec();
        corrupted.push(b' ');
        assert!(validate_runtime_chip_contract(&profile, &corrupted).is_err());
        let mut wrong_profile = profile.clone();
        wrong_profile["shape"]["cores"] = json!(2);
        assert!(validate_runtime_chip_contract(&wrong_profile, bytes).is_err());
        wrong_profile = profile;
        wrong_profile["source_revision"] = json!("untrusted");
        assert!(validate_runtime_chip_contract(&wrong_profile, bytes).is_err());
    }

    #[test]
    fn chip_contract_v1_is_read_and_any_other_format_or_version_is_rejected() {
        assert_eq!(CHIP_CONTRACT_FORMAT, "computwin-riscv-chip-contract");
        assert_eq!(CHIP_CONTRACT_VERSION, 1);
        let profile: Value =
            serde_json::from_slice(include_bytes!("../runtime/hall_execution_profile.json"))
                .unwrap();
        let bytes = include_bytes!("../runtime/mesh128-contract.json");
        let contract = validate_runtime_chip_contract(&profile, bytes).expect("v1 contract");
        assert_eq!(contract["format"], CHIP_CONTRACT_FORMAT);
        assert_eq!(contract["version"], CHIP_CONTRACT_VERSION);
        let original = std::str::from_utf8(bytes).unwrap();
        let format_token = format!("\"format\": \"{CHIP_CONTRACT_FORMAT}\"");
        assert_eq!(original.matches(&format_token).count(), 1, "{original}");
        let version_token = format!("\"version\": {CHIP_CONTRACT_VERSION}");
        assert_eq!(original.matches(&version_token).count(), 1, "{original}");
        let reject = |tampered: String| {
            let tampered_bytes = tampered.as_bytes();
            let mut tampered_profile = profile.clone();
            tampered_profile["chip_contract_sha256"] =
                json!(format!("sha256:{:x}", Sha256::digest(tampered_bytes)));
            validate_runtime_chip_contract(&tampered_profile, tampered_bytes)
                .expect_err("another format or version must be rejected")
                .to_string()
        };
        for other in [
            "racktwin-riscv-chip-contract",
            "computwin-riscv-chip-contract.v2",
            "",
        ] {
            assert_eq!(
                reject(original.replace(&format_token, &format!("\"format\": \"{other}\""))),
                format!(
                    "unsupported chip contract format: found {other} version 1, accepted \
                     {CHIP_CONTRACT_FORMAT} version 1"
                )
            );
        }
        for other in [0, 2] {
            assert_eq!(
                reject(original.replace(&version_token, &format!("\"version\": {other}"))),
                format!(
                    "unsupported chip contract format: found {CHIP_CONTRACT_FORMAT} version \
                     {other}, accepted {CHIP_CONTRACT_FORMAT} version 1"
                )
            );
        }
    }

    #[test]
    fn riscv_guidance_uses_contract_facts_and_labels_demo_transport() {
        let profile: Value =
            serde_json::from_slice(include_bytes!("../runtime/hall_execution_profile.json"))
                .unwrap();
        let contract = validate_runtime_chip_contract(
            &profile,
            include_bytes!("../runtime/mesh128-contract.json"),
        )
        .unwrap();
        let guide = riscv_runtime_guidance(&profile, &contract, None);
        assert_eq!(guide["execution"]["isa"], contract["cpu"]["isa"]);
        assert_eq!(guide["execution"]["abi"], contract["cpu"]["abi"]);
        assert_eq!(guide["memory"]["host_bank_access"], "stopped_only");
        assert_eq!(guide["memory"]["host_coherent"], false);
        assert_eq!(
            guide["provenance"]["chip_contract_sha256"],
            profile["chip_contract_sha256"]
        );
        assert_eq!(
            guide["execution"]["backend"],
            "computwin-rv32-functional-v1"
        );
        for (index, bank) in contract["banks"].as_array().unwrap().iter().enumerate() {
            let base = index as u64 * contract["memory"]["bank_bytes"].as_u64().unwrap();
            assert_eq!(bank["core"], index);
            assert_eq!(bank["base"], base);
            assert_eq!(bank["reset_pc"], base);
            assert_eq!(
                bank["stack_top"],
                base + contract["memory"]["bank_bytes"].as_u64().unwrap()
            );
        }
        assert!(guide["commands"]["build_firmware"]
            .as_str()
            .unwrap()
            .contains("build_firmware.py"));
        assert!(guide["commands"]["run"]
            .as_str()
            .unwrap()
            .contains("run.py"));
        assert!(guide["commands"]["generic_run"]
            .as_str()
            .unwrap()
            .contains("run_generic.py"));
        for key in ["generic_run", "capture"] {
            let command = guide["commands"][key].as_str().unwrap();
            assert!(
                command.contains("--computwin COMPUTWIN"),
                "{key}: {command}"
            );
            assert!(!command.contains("--racktwin"));
        }
        assert!(guide["commands"]["generic_guide"]
            .as_str()
            .unwrap()
            .contains("GENERIC.md"));
        assert!(guide["limitations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v.as_str().unwrap().contains("timing")));
    }

    #[test]
    fn cut_guidance_passes_the_declared_cut_file_to_life() {
        let profile: Value =
            serde_json::from_slice(include_bytes!("../runtime/hall_execution_profile.json"))
                .unwrap();
        let contract = validate_runtime_chip_contract(
            &profile,
            include_bytes!("../runtime/mesh128-contract.json"),
        )
        .unwrap();
        let cut = riscv_runtime_guidance(&profile, &contract, Some("sha256:example"));
        assert!(cut["commands"]["run"]
            .as_str()
            .unwrap()
            .contains("--declared-cuts CUTS_FILE"));
        assert!(cut["commands"]["generic_run"]
            .as_str()
            .unwrap()
            .contains("--declared-cuts CUTS_FILE"));
        assert_eq!(cut["provenance"]["declared_cuts_sha256"], "sha256:example");
        let uncut = riscv_runtime_guidance(&profile, &contract, None);
        assert!(!uncut["commands"]["run"]
            .as_str()
            .unwrap()
            .contains("--declared-cuts"));
        assert!(!uncut["commands"]["generic_run"]
            .as_str()
            .unwrap()
            .contains("--declared-cuts"));
    }

    #[test]
    fn nic_binding_must_be_the_compute_leaf_endpoint() {
        let bindings = std::collections::BTreeMap::from([("compute", "port-a")]);
        let good = [(("compute", "port-a"), ("leaf", "port-l"))];
        assert!(validate_compute_binding_incidence(&bindings, &good).is_ok());
        let wrong = [(("compute", "port-b"), ("leaf", "port-l"))];
        assert!(validate_compute_binding_incidence(&bindings, &wrong).is_err());
        assert!(validate_compute_binding_incidence(&bindings, &[]).is_err());
        let duplicate = [good[0], good[0]];
        assert!(validate_compute_binding_incidence(&bindings, &duplicate).is_err());
    }

    fn assert_saved_hall_cables_consistent(native: &TargetSession) {
        use std::collections::BTreeMap;
        let mut composed = BTreeMap::new();
        assert!(native
            .visit_owned_term_cables(Cancellation::default(), |copies, scope, cable, links| {
                let (id, ports) = saved_hall_cable_pair(scope, cable, links)?;
                let mut wrong = links.to_vec();
                wrong[0].from_port = "wrong/endpoint".to_owned();
                assert!(saved_hall_cable_pair(scope, cable, &wrong)
                    .unwrap_err()
                    .to_string()
                    .contains("physical and logical hall cable"));
                match copies {
                    1 => {
                        assert!(composed
                            .insert(id.to_owned(), ports.map(str::to_owned))
                            .is_none());
                    }
                    2 => {
                        let row = "DC/hall/rows[0]/row";
                        assert_eq!(scope, row);
                        for prefix in [row, "DC/hall/rows[1]/row"] {
                            let rebase =
                                |path: &str| format!("{prefix}{}", path.strip_prefix(row).unwrap());
                            let mut ports = ports.map(rebase);
                            ports.sort_unstable();
                            assert!(composed.insert(rebase(id), ports).is_none());
                        }
                    }
                    _ => panic!("unexpected cable multiplicity {copies}"),
                }
                Ok(())
            },)
            .unwrap());
        assert_eq!(composed.len(), 18);
    }

    enum ReducedHallWiring {
        Standard,
        CrossRows,
        SkipLeafDownlink,
        MisplaceLeafUplink,
        SkipSpineDownlink,
        MissingUplink,
        NoSharedSpine,
        MissingComputeRack,
        TwoBoardsPerRack,
        UnequalRowLeaves,
        TwoSpines,
        SplitSpineRows,
        UnequalRackFactors,
        OneComputeRow,
        SharedSpineRack,
        FabricTransit,
    }

    fn reduced_hall_fixture(output: &Path, wiring: ReducedHallWiring) -> PathBuf {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .unwrap();
        let authoring = tempfile::tempdir().unwrap();
        let source = repo.join("examples/designs/riscv-hall/design.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&source).unwrap()).unwrap();
        for table in ["sources", "specifications", "constraints"] {
            for path in manifest[table].as_array().unwrap() {
                let original = source
                    .parent()
                    .unwrap()
                    .join(path.as_str().unwrap())
                    .canonicalize()
                    .unwrap();
                let copy = authoring.path().join(original.strip_prefix(&repo).unwrap());
                std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
                std::fs::copy(original, copy).unwrap();
            }
        }
        manifest["parameters"] =
            json!({"ROWS": 2, "LEAVES": 1, "SPINES": 1, "TRAYS": 1, "BOARDS": 1, "CHIPS": 1});
        if matches!(wiring, ReducedHallWiring::CrossRows) {
            let topology = authoring.path().join("libraries/topologies/riscv_hall.v");
            let mut text = std::fs::read_to_string(&topology).unwrap();
            for (old, new) in [
                ("(inout wire [LEAVES*SPINES-1:0] uplinks);",
                 "(inout wire [LEAVES*SPINES-1:0] uplinks, inout wire cross_board, cross_leaf);\n    assign cross_board=boards[0];\n    assign cross_leaf=leaf_ports[0];"),
                ("q=q+1) begin:attachments\n        rt_",
                 "q=q+1) begin:attachments\n        if(q!=0) rt_"),
                ("wire [SPINES*16-1:0] spine_ports;",
                 "wire [SPINES*16-1:0] spine_ports;\n    wire [ROWS-1:0] cross_board, cross_leaf;\n    rt_riscv_demo_cable #(.LENGTH_MM(20000)) cross0(.a(cross_board[0]),.b(cross_leaf[1]));\n    rt_riscv_demo_cable #(.LENGTH_MM(20000)) cross1(.a(cross_board[1]),.b(cross_leaf[0]));"),
                ("SPINES+:LEAVES*SPINES]));",
                 "SPINES+:LEAVES*SPINES]),.cross_board(cross_board[r]),.cross_leaf(cross_leaf[r]));"),
            ] {
                assert_eq!(text.matches(old).count(), 1, "{old}");
                text = text.replacen(old, new, 1);
            }
            std::fs::write(topology, text).unwrap();
        }
        if matches!(wiring, ReducedHallWiring::SkipLeafDownlink) {
            let topology = authoring.path().join("libraries/topologies/riscv_hall.v");
            let text = std::fs::read_to_string(&topology).unwrap();
            let original = "leaf_ports[(q%LEAVES)*36+q/LEAVES]";
            assert_eq!(text.matches(original).count(), 1);
            let changed = "leaf_ports[(q%LEAVES)*36+((q==0)?9:q/LEAVES)]";
            std::fs::write(topology, text.replacen(original, changed, 1)).unwrap();
        }
        if matches!(wiring, ReducedHallWiring::MisplaceLeafUplink) {
            let topology = authoring.path().join("libraries/topologies/riscv_hall.v");
            let text = std::fs::read_to_string(&topology).unwrap();
            let original = "leaf_ports[l*36+32+s]";
            assert_eq!(text.matches(original).count(), 1);
            std::fs::write(
                topology,
                text.replacen(original, "leaf_ports[l*36+31+s]", 1),
            )
            .unwrap();
        }
        if matches!(wiring, ReducedHallWiring::SkipSpineDownlink) {
            let topology = authoring.path().join("libraries/topologies/riscv_hall.v");
            let text = std::fs::read_to_string(&topology).unwrap();
            let original = "spine_ports[s*16+r*LEAVES+l]";
            assert_eq!(text.matches(original).count(), 1);
            let changed = "spine_ports[s*16+((r==0)?9:r*LEAVES+l)]";
            std::fs::write(topology, text.replacen(original, changed, 1)).unwrap();
        }
        if matches!(
            wiring,
            ReducedHallWiring::MissingUplink | ReducedHallWiring::NoSharedSpine
        ) {
            manifest["parameters"]["SPINES"] = 2.into();
            if matches!(wiring, ReducedHallWiring::NoSharedSpine) {
                manifest["parameters"]["ROWS"] = 3.into();
            }
            let topology = authoring.path().join("libraries/topologies/riscv_hall.v");
            let text = std::fs::read_to_string(&topology).unwrap();
            let original = "rt_riscv_demo_cable #(.LENGTH_MM(20000)) cable(.a(uplinks[";
            assert_eq!(text.matches(original).count(), 1);
            let live = if matches!(wiring, ReducedHallWiring::NoSharedSpine) {
                "(r!=0 || s!=1) && (r!=2 || s!=0)"
            } else {
                "r!=0 || s!=0"
            };
            let changed = format!("if({live}) {original}");
            std::fs::write(topology, text.replacen(original, &changed, 1)).unwrap();
        }
        if matches!(wiring, ReducedHallWiring::MissingComputeRack) {
            let topology = authoring.path().join("libraries/topologies/riscv_hall.v");
            let mut text = std::fs::read_to_string(&topology).unwrap();
            for (old, new) in [
                (
                    "rt_riscv_hall_compute_row #(parameter LEAVES",
                    "rt_riscv_hall_compute_row #(parameter RACKS=8,LEAVES",
                ),
                (
                    "wire [8*TRAYS*BOARDS-1:0] boards",
                    "wire [RACKS*TRAYS*BOARDS-1:0] boards",
                ),
                ("k<8;k=k+1", "k<RACKS;k=k+1"),
                ("q<8*TRAYS*BOARDS", "q<RACKS*TRAYS*BOARDS"),
                (
                    "rt_riscv_hall_compute_row #(.LEAVES",
                    "rt_riscv_hall_compute_row #(.RACKS(r==0?7:8),.LEAVES",
                ),
            ] {
                assert_eq!(text.matches(old).count(), 1, "{old}");
                text = text.replacen(old, new, 1);
            }
            std::fs::write(topology, text).unwrap();
        }
        if matches!(wiring, ReducedHallWiring::TwoBoardsPerRack) {
            manifest["parameters"]["BOARDS"] = 2.into();
        }
        if matches!(wiring, ReducedHallWiring::UnequalRowLeaves) {
            manifest["parameters"]["LEAVES"] = 2.into();
            let topology = authoring.path().join("libraries/topologies/riscv_hall.v");
            let mut text = std::fs::read_to_string(&topology).unwrap();
            for (old, new) in [
                (
                    "rt_riscv_hall_compute_row #(.LEAVES(LEAVES)",
                    "rt_riscv_hall_compute_row #(.LEAVES(r==0?1:LEAVES)",
                ),
                (
                    "SPINES+:LEAVES*SPINES]));",
                    "SPINES+:(r==0?1:LEAVES)*SPINES]));",
                ),
                (
                    "rt_riscv_demo_cable #(.LENGTH_MM(20000)) cable(.a(uplinks[",
                    "if(r!=0 || l==0) rt_riscv_demo_cable #(.LENGTH_MM(20000)) cable(.a(uplinks[",
                ),
            ] {
                assert_eq!(text.matches(old).count(), 1, "{old}");
                text = text.replacen(old, new, 1);
            }
            text = text.replacen(
                "spine_ports[s*16+r*LEAVES+l]",
                "spine_ports[s*16+((r==0)?0:1+l)]",
                1,
            );
            std::fs::write(topology, text).unwrap();
        }
        if matches!(
            wiring,
            ReducedHallWiring::TwoSpines | ReducedHallWiring::SplitSpineRows
        ) {
            manifest["parameters"]["SPINES"] = 2.into();
        }
        if matches!(wiring, ReducedHallWiring::SplitSpineRows) {
            let topology = authoring.path().join("libraries/topologies/riscv_hall.v");
            let text = std::fs::read_to_string(&topology).unwrap();
            let original =
                "rt_riscv_hall_network_row #(.SPINES(SPINES)) network_row(.network(spine_ports));";
            assert_eq!(text.matches(original).count(), 1);
            let changed = concat!(
                "rt_riscv_hall_network_row #(.SPINES(1)) network_row(.network(spine_ports[15:0]));\n",
                "    rt_riscv_hall_network_row #(.SPINES(1)) network_row_alt(.network(spine_ports[31:16]));"
            );
            std::fs::write(topology, text.replacen(original, changed, 1)).unwrap();

            let constraints = authoring
                .path()
                .join("examples/designs/riscv-hall/constraints.tcl");
            let text = std::fs::read_to_string(&constraints).unwrap();
            let origin = "    set_property RT_POSITION_MM [list 0 0 [expr {$row_count*3000}]] [get_cells network_row]\n";
            let alternate = "    set_property RT_POSITION_MM [list 800 0 [expr {$row_count*3000}]] [get_cells network_row_alt]\n";
            assert_eq!(text.matches(origin).count(), 1);
            std::fs::write(
                constraints,
                text.replacen(origin, &format!("{origin}{alternate}"), 1),
            )
            .unwrap();
        }
        if matches!(wiring, ReducedHallWiring::UnequalRackFactors) {
            let topology = authoring.path().join("libraries/topologies/riscv_hall.v");
            let text = std::fs::read_to_string(&topology).unwrap();
            let original = ".SPINES(SPINES),.TRAYS(TRAYS),.BOARDS(BOARDS),.CHIPS(CHIPS)) row(";
            assert_eq!(text.matches(original).count(), 1);
            let changed = ".SPINES(SPINES),.TRAYS(TRAYS),.BOARDS(r==0?1:2),.CHIPS(CHIPS)) row(";
            std::fs::write(topology, text.replacen(original, changed, 1)).unwrap();
        }
        if matches!(wiring, ReducedHallWiring::OneComputeRow) {
            manifest["parameters"]["ROWS"] = 1.into();
            let topology = authoring.path().join("libraries/topologies/riscv_hall.v");
            let text = std::fs::read_to_string(&topology).unwrap();
            let original = "if(ROWS<2 || ROWS>4";
            assert_eq!(text.matches(original).count(), 1);
            std::fs::write(topology, text.replacen(original, "if(ROWS<1 || ROWS>4", 1)).unwrap();
        }
        if matches!(wiring, ReducedHallWiring::SharedSpineRack) {
            manifest["parameters"]["SPINES"] = 2.into();
            let topology = authoring.path().join("libraries/topologies/riscv_hall.v");
            let text = std::fs::read_to_string(&topology).unwrap();
            let original = "for(s=0;s<SPINES;s=s+1) begin:spines\n        rt_riscv_hall_spine_rack rack(.network(network[s*16+:16]));";
            assert_eq!(text.matches(original).count(), 1);
            let changed = "for(s=0;s<1;s=s+1) begin:spines\n        rt_riscv_hall_spine_rack rack(.network(network));";
            std::fs::write(topology, text.replacen(original, changed, 1)).unwrap();
            let devices = authoring.path().join("libraries/devices/riscv_hall.v");
            let text = std::fs::read_to_string(&devices).unwrap();
            let original = "module rt_riscv_hall_spine_rack(inout wire [15:0] network);\n    rt_riscv_hall_spine network_switch(.network(network));";
            assert_eq!(text.matches(original).count(), 1);
            let changed = concat!(
                "module rt_riscv_hall_spine_rack(inout wire [31:0] network);\n",
                "    rt_riscv_hall_spine network_switch(.network(network[15:0]));\n",
                "    rt_riscv_hall_spine network_switch_alt(.network(network[31:16]));"
            );
            std::fs::write(devices, text.replacen(original, changed, 1)).unwrap();
            let constraints = authoring
                .path()
                .join("examples/designs/riscv-hall/constraints.tcl");
            let mut text = std::fs::read_to_string(&constraints).unwrap();
            text.push_str(
                r"
set_property RT_RACK_U 2 [get_cells -regexp {^DC/hall/network_row/spines\[0\]/rack/network_switch_alt$}]
",
            );
            std::fs::write(constraints, text).unwrap();
        }
        if matches!(wiring, ReducedHallWiring::FabricTransit) {
            let topology = authoring.path().join("libraries/topologies/riscv_hall.v");
            let text = std::fs::read_to_string(&topology).unwrap();
            let ports = "    wire [SPINES*16-1:0] spine_ports;";
            assert_eq!(text.matches(ports).count(), 1);
            let module = r#"(* blackbox, rt_spec = "configured.riscv-hall.test-transit.v1" *)
module rt_test_hall_transit(inout wire a, b); endmodule
"#;
            let instance = format!(
                "{ports}\n    rt_test_hall_transit extra_spine_transit(.a(spine_ports[0]),.b(spine_ports[1]));"
            );
            std::fs::write(
                topology,
                format!("{module}{}", text.replacen(ports, &instance, 1)),
            )
            .unwrap();

            let spec = authoring
                .path()
                .join("examples/designs/riscv-hall/specifications.json");
            let mut specs: Value = serde_json::from_slice(&std::fs::read(&spec).unwrap()).unwrap();
            let components = specs["components"].as_array_mut().unwrap();
            let hall = components
                .iter_mut()
                .find(|value| value["id"] == "configured.riscv-hall.hall.v1")
                .unwrap();
            hall["containment"]["allowed_children"]
                .as_array_mut()
                .unwrap()
                .push(json!("service_link"));
            let services: Value = serde_json::from_slice(
                &std::fs::read(repo.join("examples/designs/c-layout-machine/specifications.json"))
                    .unwrap(),
            )
            .unwrap();
            let mut transit = services["components"]
                .as_array()
                .unwrap()
                .iter()
                .find(|value| value["id"] == "configured.c-layout-machine.fabric_transit.v1")
                .unwrap()
                .clone();
            transit["id"] = json!("configured.riscv-hall.test-transit.v1");
            transit["source"] = json!({
                "title": "Abstract service relation for the Hall runtime guide test",
                "reference": "crates/fabric-cli/src/target.rs", "revision": "1",
            });
            transit["service_link"]["id"] = json!("extra-spine-transit");
            transit["service_link"]["resources"] = json!([]);
            components.push(transit);
            std::fs::write(spec, serde_json::to_vec(&specs).unwrap()).unwrap();
        }
        let source = authoring.path().join(source.strip_prefix(&repo).unwrap());
        std::fs::write(&source, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let native = output.join("term.graph");
        crate::cmd::cmd_build(
            &source,
            &native,
            false,
            crate::cmd::AuthorityPolicy::DiagnosticReview,
            Default::default(),
        )
        .unwrap();
        assert!(native.join("model.sqlite").is_file());
        use fabric_engine::model_store::{MODEL_FILE, SEAL_FILE};
        let sealed = output.join("sealed.graph");
        std::fs::create_dir_all(sealed.join("trust")).unwrap();
        for name in [MODEL_FILE, SEAL_FILE] {
            std::fs::copy(native.join(name), sealed.join(name)).unwrap();
        }
        authoring.close().unwrap();

        sealed
    }

    #[test]
    fn saved_hall_rejects_two_spines_in_one_rack() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::SharedSpineRack);
        let session = open(&sealed, false).unwrap();
        let error = programming_guide(&session, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("switches share a rack"), "{error}");
    }

    #[test]
    fn saved_hall_rejects_a_hall_with_one_compute_row() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::OneComputeRow);
        let session = open(&sealed, false).unwrap();
        let error = programming_guide(&session, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("invalid hall scope"), "{error}");
    }

    #[test]
    fn saved_hall_rejects_different_rack_factors_between_rows() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::UnequalRackFactors);
        let session = open(&sealed, false).unwrap();
        let error = programming_guide(&session, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("inconsistent rack population"), "{error}");
    }

    #[test]
    fn saved_hall_rejects_spines_in_two_rows() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::SplitSpineRows);
        let sealed = open(&sealed, false).unwrap();
        let error = programming_guide(&sealed, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert_eq!(error, "invalid spine row");

        let colocated = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(colocated.path(), ReducedHallWiring::TwoSpines);
        let session = open(&sealed, false).unwrap();
        let guide = programming_guide(&session, Some("riscv-hall-life-v1"), None, None).unwrap();
        assert_eq!(guide["runtime"]["state"], "model_validated");
    }

    #[test]
    fn frozen_session_guide_with_matching_contract_skips_disk_recheck_until_verify() {
        let colocated = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(colocated.path(), ReducedHallWiring::TwoSpines);
        let session = open(&sealed, true).unwrap();
        let db_path = sealed.join(fabric_engine::model_store::MODEL_FILE);
        let mut bytes = std::fs::read(&db_path).unwrap();
        bytes[5] ^= 1;
        std::fs::write(&db_path, bytes).unwrap();

        let guide = programming_guide(&session, Some("riscv-hall-life-v1"), None, None).unwrap();
        assert_eq!(guide["runtime"]["state"], "model_validated");
        assert!(session.describe(Cancellation::default()).is_ok());

        let err = session.verify_current(Cancellation::default()).unwrap_err();
        assert!(
            format!("{err:#}").contains("changed") || format!("{err:#}").contains("INPUT_CHANGED"),
            "{err:#}"
        );
        assert!(session.describe(Cancellation::default()).is_err());
    }

    #[test]
    fn saved_hall_rejects_unequal_leaf_populations() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::UnequalRowLeaves);
        let session = open(&sealed, false).unwrap();
        let error = programming_guide(&session, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("inconsistent row leaves"), "{error}");
    }

    #[test]
    fn saved_hall_counts_a_rack_once_with_two_boards() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::TwoBoardsPerRack);
        let sealed = open(&sealed, false).unwrap();
        let guide = programming_guide(&sealed, Some("riscv-hall-life-v1"), None, None).unwrap();
        assert_eq!(guide["runtime"]["state"], "model_validated");
        let profile =
            serde_json::from_slice(include_bytes!("../runtime/hall_execution_profile.json"))
                .unwrap();
        let roles = HallRoles::packaged().unwrap();
        assert_eq!(
            validate_saved_hall_cables(&sealed, &roles, &profile, 32, 2, 1, &[]).unwrap(),
            (34, 32)
        );
    }

    #[test]
    fn saved_hall_rejects_a_row_with_seven_compute_racks() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::MissingComputeRack);
        let session = open(&sealed, false).unwrap();
        let error = programming_guide(&session, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("invalid compute row rack population"),
            "{error}"
        );
    }

    #[test]
    fn saved_hall_rejects_leaves_that_are_connected_without_a_shared_spine() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::NoSharedSpine);
        let cut_file = output.path().join("cuts.json");
        let cut = |row, spine| {
            let leaf = format!("DC/hall/rows[{row}]/row/leaves[0]/rack/network_switch");
            let spine_device = format!("DC/hall/network_row/spines[{spine}]/rack/network_switch");
            json!([
                [
                    "fabric",
                    leaf,
                    "ports",
                    format!("{leaf}/network{}", 32 + spine)
                ],
                [
                    "fabric",
                    spine_device,
                    "ports",
                    format!("{spine_device}/network{row}")
                ],
            ])
        };
        std::fs::write(
            &cut_file,
            serde_json::to_vec(&[cut(0, 1), cut(2, 0)]).unwrap(),
        )
        .unwrap();
        let session = open(&sealed, false).unwrap();
        let error = programming_guide(&session, Some("riscv-hall-life-v1"), Some(&cut_file), None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("leaves lack a surviving shared spine"),
            "{error}"
        );
    }

    #[test]
    fn saved_hall_proves_reserved_uplinks_with_an_authored_cut() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::MissingUplink);
        let sealed = open(&sealed, false).unwrap();
        let error = programming_guide(&sealed, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("incomplete leaf-spine incidence"), "{error}");
        let leaf = "DC/hall/rows[0]/row/leaves[0]/rack/network_switch";
        let spine = "DC/hall/network_row/spines[0]/rack/network_switch";
        let cut_bytes = serde_json::to_vec(&json!([[
            ["fabric", leaf, "ports", format!("{leaf}/network32")],
            ["fabric", spine, "ports", format!("{spine}/network0")],
        ]]))
        .unwrap();
        let cuts = parse_declared_cuts(&cut_bytes).unwrap();
        let cut_file = output.path().join("cuts.json");
        std::fs::write(&cut_file, cut_bytes).unwrap();
        let profile: Value =
            serde_json::from_slice(include_bytes!("../runtime/hall_execution_profile.json"))
                .unwrap();
        let roles = HallRoles::packaged().unwrap();
        assert_eq!(
            validate_saved_hall_cables(&sealed, &roles, &profile, 16, 2, 2, &cuts).unwrap(),
            (19, 16)
        );
        let saved_guide =
            programming_guide(&sealed, Some("riscv-hall-life-v1"), Some(&cut_file), None).unwrap();
        assert_eq!(saved_guide["runtime"]["state"], "model_validated");
    }

    #[test]
    fn saved_hall_rejects_a_gap_in_spine_port_reservations() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::SkipSpineDownlink);
        let session = open(&sealed, false).unwrap();
        let error = programming_guide(&session, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("incomplete spine port reservations"),
            "{error}"
        );
    }

    #[test]
    fn saved_hall_rejects_a_leaf_uplink_on_a_downlink_terminal() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::MisplaceLeafUplink);
        let session = open(&sealed, false).unwrap();
        let error = programming_guide(&session, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("invalid leaf-spine reservation"), "{error}");
    }

    #[test]
    fn saved_hall_rejects_a_gap_in_leaf_downlink_reservations() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::SkipLeafDownlink);
        let session = open(&sealed, false).unwrap();
        let error = programming_guide(&session, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("incomplete leaf downlink reservations"),
            "{error}"
        );
    }

    #[test]
    fn saved_hall_rejects_cross_row_compute_attachments() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::CrossRows);
        let session = open(&sealed, false).unwrap();
        let error = programming_guide(&session, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("compute attachment crosses rows"), "{error}");
    }

    #[test]
    fn hall_runtime_guide_rejects_an_authored_fabric_transit_on_saved_model() {
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::FabricTransit);
        let session = open(&sealed, false).unwrap();
        let error = programming_guide(&session, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert_eq!(
            error,
            "unsupported runtime connection semantics: fabric_transit"
        );
    }

    #[test]
    fn saved_hall_runtime_guide_validates_without_sources() {
        use fabric_engine::model_store::{physical, MODEL_FILE, SEAL_FILE};
        let output = tempfile::tempdir().unwrap();
        let sealed = reduced_hall_fixture(output.path(), ReducedHallWiring::Standard);
        let session = open(&sealed, false).unwrap();
        let roles = HallRoles::packaged().unwrap();
        let expected = (16u128, 16u128);
        assert_eq!(
            validate_saved_hall_population(&roles, &session).unwrap(),
            Some(expected)
        );
        let words = |session: &TargetSession| {
            let brief = session.programming_brief(Cancellation::default()).unwrap();
            let groups = brief["hardware_groups"].as_array().unwrap();
            ["chip", "core"].map(|role| {
                groups
                    .iter()
                    .filter(|group| group["specification"]["id"] == roles.spec(role))
                    .map(|group| group["count"].as_u64().unwrap())
                    .sum::<u64>()
            })
        };
        assert_eq!(words(&session), [16, 2048]);
        let guide = programming_guide(&session, None, None, None).unwrap();
        assert_eq!(guide["runtime"]["state"], "unknown");
        let saved_guide =
            programming_guide(&session, Some("riscv-hall-life-v1"), None, None).unwrap();
        assert_eq!(saved_guide["runtime"]["state"], "model_validated");
        let profile: Value =
            serde_json::from_slice(include_bytes!("../runtime/hall_execution_profile.json"))
                .unwrap();
        let role_counts = std::collections::BTreeMap::from([
            ("compute", (16u128, 16u128)),
            ("leaf", (2u128, 72u128)),
            ("spine", (1u128, 16u128)),
        ]);
        assert_eq!(
            validate_saved_hall_device_roles(&roles, &profile, &session).unwrap(),
            role_counts
        );
        assert_eq!(
            validate_saved_hall_cables(&session, &roles, &profile, expected.1, 2, 1, &[]).unwrap(),
            (18, 16)
        );
        assert_saved_hall_cables_consistent(&session);
        assert_eq!(
            session
                .read_term_model(Cancellation::default(), validate_saved_hall_ancestry)
                .unwrap(),
            Some(19)
        );
        let leaf = "DC/hall/rows[0]/row/leaves[0]/rack/network_switch";
        let spine = "DC/hall/network_row/spines[0]/rack/network_switch";
        let connections = |owner: &str, bank: &str, terminal: &str| {
            let arguments = json!({
                "entity": {"kind": "fabric_port", "device_path": owner,
                    "bank": bank, "path": format!("{spine}/{terminal}")},
                "direction": "both",
            });
            one_shot_query(&session, "connections", &arguments.to_string())
        };
        assert_eq!(
            connections(spine, "ports", "network0").unwrap()["returned_count"],
            2
        );
        assert_eq!(
            connections(spine, "ports", "network2").unwrap()["returned_count"],
            0
        );
        for (owner, bank) in [(leaf, "ports"), (spine, "nvlink_ports")] {
            let error = connections(owner, bank, "network0")
                .expect_err("a contradictory fabric port reference was accepted");
            assert_eq!(target_error::code(&error), ErrorCode::EntityNotFound);
        }
        let cut_file = output.path().join("declared-cuts.json");
        for (claimed_owner, spine_port, expected_err) in [
            (spine, "network9000", "declared cut port ownership mismatch"),
            (leaf, "network0", "declared cut port ownership mismatch"),
            (spine, "network0", "duplicate hall port attachment"),
        ] {
            let cut = json!([[
                ["fabric", leaf, "ports", format!("{leaf}/network32")],
                [
                    "fabric",
                    claimed_owner,
                    "ports",
                    format!("{spine}/{spine_port}")
                ]
            ]]);
            std::fs::write(&cut_file, serde_json::to_vec(&cut).unwrap()).unwrap();
            let error =
                programming_guide(&session, Some("riscv-hall-life-v1"), Some(&cut_file), None)
                    .unwrap_err()
                    .to_string();
            assert!(error.contains(expected_err), "{error}");
        }
        let free_cut = json!([[
            ["fabric", leaf, "ports", format!("{leaf}/network33")],
            ["fabric", spine, "ports", format!("{spine}/network2")]
        ]]);
        let free_cut = serde_json::to_vec(&free_cut).unwrap();
        validate_saved_hall_cut_ports(&session, &parse_declared_cuts(&free_cut).unwrap()).unwrap();
        std::fs::write(&cut_file, free_cut).unwrap();
        let error = programming_guide(&session, Some("riscv-hall-life-v1"), Some(&cut_file), None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("duplicate leaf-spine pair"), "{error}");

        use fabric_model::normalized::{RowKey, TermKey};
        let (_, database) = physical::open_archive(&sealed).unwrap();
        let model = physical::read_normalized(&database).unwrap();
        let reseal = |name: &str, key: &RowKey<TermKey>, value: &Value| {
            let graph = output.path().join(name);
            std::fs::create_dir_all(graph.join("trust")).unwrap();
            let path = graph.join(MODEL_FILE);
            std::fs::copy(sealed.join(MODEL_FILE), &path).unwrap();
            let db = rusqlite::Connection::open(&path).unwrap();
            db.execute(
                "insert into physical_fact values(?,?,?,?) on conflict(term,collection,key) do update set value=excluded.value",
                rusqlite::params![key.term.0, key.table.name(), key.key, value.to_string()],
            )
            .unwrap();
            db.execute(
                "insert into collection(name,present) values(?,1) on conflict(name) do update set present=1",
                [key.table.name()],
            )
            .unwrap();
            drop(db);
            let seal = physical::seal(&path).unwrap();
            std::fs::write(graph.join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
            open(&graph, false).unwrap()
        };
        let transit = fabric_model::internal_topology::FabricTransit {
            id: "extra-spine-transit".into(),
            from_port: format!("{spine}/network0"),
            to_port: format!("{spine}/network1"),
            bidirectional: true,
            resources: Vec::new(),
        };
        let table = fabric_model::normalized::Table::TopoFabricServiceTransits;
        let transit_key = fabric_model::normalized::RowKey {
            term: model.root,
            table,
            key: "0000000000".into(),
        };
        assert!(!model.rows.contains_key(&transit_key));
        let saved_with_transit = reseal(
            "saved-with-transit.graph",
            &transit_key,
            &serde_json::to_value(transit).unwrap(),
        );
        let error = programming_guide(&saved_with_transit, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("unsupported runtime connection semantics: fabric_transit"),
            "{error}"
        );
        let (hall_key, hall) = model
            .rows
            .iter()
            .find(|(key, row)| {
                key.table == fabric_model::normalized::Table::GraphHierarchy
                    && row["kind"] == "hall"
            })
            .unwrap();
        let mut hall = hall.clone();
        hall["kind"] = json!("floor");
        let wrong_ancestry = reseal("wrong-ancestry.graph", hall_key, &hall);
        let error = programming_guide(&wrong_ancestry, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(error.contains("unsupported hall ancestry order"), "{error}");

        let (switch_key, switch) = model
            .rows
            .iter()
            .find(|(key, _)| key.table == fabric_model::normalized::Table::Switches)
            .unwrap();
        let mut switch = switch.clone();
        switch["ports"][0]["index"] = json!(9000);
        let wrong_session = reseal("wrong-switch.graph", switch_key, &switch);
        let error = programming_guide(&wrong_session, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("switch terminal index does not match specification"),
            "{error}"
        );

        let (key, instance) = model
            .rows
            .iter()
            .find(|(key, value)| {
                key.table == fabric_model::normalized::Table::TopoInstances
                    && value["bindings"]
                        .as_array()
                        .is_some_and(|rows| !rows.is_empty())
            })
            .unwrap();
        let mut instance = instance.clone();
        instance["bindings"] = json!([]);
        let broken_session = reseal("broken.graph", key, &instance);
        let error = programming_guide(&broken_session, Some("riscv-hall-life-v1"), None, None)
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("invalid or unowned NIC fabric binding"),
            "{error}"
        );
    }

    #[test]
    #[ignore = "builds and validates a full RISC-V hall model"]
    fn real_hall_guide_uses_the_validated_nic_port_and_cut_contract() {
        let owned = tempfile::tempdir().unwrap();
        let (model, chips) = match std::env::var_os("COMPUTWIN_TEST_HALL_MODEL") {
            Some(model) => (
                PathBuf::from(model),
                std::env::var("COMPUTWIN_TEST_HALL_CHIPS")
                    .expect("set COMPUTWIN_TEST_HALL_CHIPS")
                    .parse::<u64>()
                    .unwrap(),
            ),
            None => {
                assert!(std::env::var_os("COMPUTWIN_TEST_HALL_CUTS").is_none());
                let design = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                    .join("../../examples/designs/riscv-hall/design.v");
                let graph = owned.path().join("hall.graph");
                crate::cmd::cmd_build(
                    &design,
                    &graph,
                    false,
                    crate::cmd::AuthorityPolicy::DiagnosticReview,
                    Default::default(),
                )
                .expect("build a sealed full-hall model");
                (graph, 256)
            }
        };
        let cuts = std::env::var_os("COMPUTWIN_TEST_HALL_CUTS").map(PathBuf::from);
        let session = open(&model, false).unwrap();
        let guide =
            programming_guide(&session, Some("riscv-hall-life-v1"), cuts.as_deref(), None).unwrap();
        assert_eq!(guide["runtime"]["state"], "model_validated");
        // A caller claim of another ISA is reported and the validated model fact stands.
        let claim =
            serde_json::from_str(r#"{"format":"computwin.caller-context.v1","isa":"x86_64"}"#)
                .unwrap();
        let with_claim = programming_guide(
            &session,
            Some("riscv-hall-life-v1"),
            cuts.as_deref(),
            Some(&claim),
        )
        .unwrap();
        assert_eq!(with_claim["runtime"], guide["runtime"]);
        assert_eq!(
            with_claim["caller_context"]["contradictions"][0]["model_value"],
            "rv32i"
        );
        let groups = guide["hardware_groups"].as_array().unwrap();
        let count = |id: &str| {
            groups
                .iter()
                .filter(|g| g["specification"]["id"] == id)
                .map(|g| g["count"].as_u64().unwrap())
                .sum::<u64>()
        };
        assert_eq!(count("riscv.mesh128.chip.v1"), chips);
        assert_eq!(count("riscv.mesh128.core.v1"), chips * 128);
        let run = guide["runtime"]["commands"]["run"].as_str().unwrap();
        assert_eq!(run.contains("--declared-cuts CUTS_FILE"), cuts.is_some());
        if let Some(cuts) = cuts {
            let digest = format!("sha256:{:x}", Sha256::digest(std::fs::read(cuts).unwrap()));
            assert_eq!(
                guide["runtime"]["provenance"]["declared_cuts_sha256"],
                digest
            );
        }
    }

    #[test]
    fn hall_profile_rejects_changed_specification_identity() {
        let profile: Value =
            serde_json::from_str(include_str!("../runtime/hall_execution_profile.json")).unwrap();
        let groups = ["riscv.mesh128.chip.v1", "configured.riscv-hall.leaf.v1"]
            .into_iter()
            .map(|id| {
                json!({"specification":{"state":"known", "id":id,
                    "sha256":profile["specifications"][id]["sha256"],
                    "definition":profile["specifications"][id]["definition"]},"count":1})
            })
            .collect::<Vec<_>>();
        assert!(validate_hall_profile_groups(&groups).is_ok());
        let mut changed = groups.clone();
        changed[0]["specification"]["definition"]["revision"] = json!("untrusted");
        assert!(validate_hall_profile_groups(&changed).is_err());
        let mut changed_digest = groups.clone();
        changed_digest[0]["specification"]["sha256"] = json!("sha256:bad");
        assert!(validate_hall_profile_groups(&changed_digest).is_err());
        let mut stand_in = groups.clone();
        stand_in[0]["specification"]["state"] = json!("stand_in");
        let error = validate_hall_profile_groups(&stand_in).unwrap_err();
        assert!(
            error.to_string().contains("is \"stand_in\", not known"),
            "{error}"
        );
        let mut unknown = groups;
        unknown[0]["specification"]["state"] = json!("unknown");
        assert!(validate_hall_profile_groups(&unknown).is_err());
    }

    #[test]
    fn chip_validation_requires_exact_bank_mapping_and_rectangular_mesh() {
        let mut components = vec![json!({"id":"chip","kind":"cpu_package","core_count":128,
            "specification_id":"riscv.mesh128.chip.v1"})];
        let mut links = Vec::new();
        for y in 0..8 {
            for x in 0..16 {
                let core = format!("core-{x}-{y}");
                let bank = format!("bank-{x}-{y}");
                components.push(json!({"id":core,"kind":"core","parent_component":"chip",
                    "specification_id":"riscv.mesh128.core.v1"}));
                components.push(
                    json!({"id":bank,"kind":"memory_chip","parent_component":"chip",
                    "capacity_bytes":32768,"specification_id":"riscv.mesh128.bank.v1"}),
                );
                let mut add_link = |name: String, spec: &str, a: (&str, &str), b: (&str, &str)| {
                    components.push(
                        json!({"id":name,"kind":"internal_link","parent_component":"chip",
                        "specification_id":spec}),
                    );
                    for (port, endpoint) in [("a", a), ("b", b)] {
                        links.push(json!({"id":format!("{name}-{port}"),"medium":"internal",
                            "bidirectional":true,"from":{"component":name,"port":port},
                            "to":{"component":endpoint.0,"port":endpoint.1}}));
                    }
                };
                add_link(
                    format!("bank-link-{x}-{y}"),
                    "riscv.mesh128.bank-link.v1",
                    (&core, "memory"),
                    (&bank, "memory"),
                );
                if x < 15 {
                    add_link(
                        format!("east-{x}-{y}"),
                        "riscv.mesh128.mesh-link.v1",
                        (&core, "east"),
                        (&format!("core-{}-{y}", x + 1), "west"),
                    );
                }
                if y < 7 {
                    add_link(
                        format!("north-{x}-{y}"),
                        "riscv.mesh128.mesh-link.v1",
                        (&core, "north"),
                        (&format!("core-{x}-{}", y + 1), "south"),
                    );
                }
            }
        }
        components.push(json!({"id":"host-link","kind":"internal_link",
            "specification_id":"configured.riscv-demo.host-link.v1"}));
        links.push(
            json!({"id":"export-ingress","medium":"interface_export","bidirectional":true,
            "from":{"component":"chip","port":"ingress"},
            "to":{"component":"core-0-0","port":"ingress"}}),
        );
        links.push(
            json!({"id":"host-anchor","medium":"internal","bidirectional":true,
            "from":{"component":"host-link","port":"b"},
            "to":{"component":"core-0-0","port":"ingress"}}),
        );
        let topology: fabric_model::internal_topology::TopologyTemplate =
            serde_json::from_value(json!({"components":components,"links":links})).unwrap();
        assert_eq!(
            validate_riscv_chip_anchor(&HallRoles::packaged().unwrap(), &topology, "chip").unwrap(),
            "core-0-0"
        );
        let mut missing_anchor = topology.clone();
        missing_anchor
            .links
            .retain(|link| link.id != "export-ingress");
        assert!(validate_riscv_chip_anchor(
            &HallRoles::packaged().unwrap(),
            &missing_anchor,
            "chip"
        )
        .is_err());
        let mut missing_host = topology.clone();
        missing_host.links.retain(|link| link.id != "host-anchor");
        assert!(
            validate_riscv_chip_anchor(&HallRoles::packaged().unwrap(), &missing_host, "chip")
                .is_err()
        );
        let mut duplicate = topology.clone();
        duplicate.links.push(
            duplicate
                .links
                .iter()
                .find(|link| link.id == "export-ingress")
                .unwrap()
                .clone(),
        );
        assert!(
            validate_riscv_chip_anchor(&HallRoles::packaged().unwrap(), &duplicate, "chip")
                .is_err()
        );
        assert!(validate_riscv_chip_topology(
            &HallRoles::packaged().unwrap(),
            &topology,
            "chip",
            "core-0-0"
        )
        .is_ok());
        let mut missing_bank = topology.clone();
        missing_bank.components.retain(|c| c.id != "bank-1-1");
        assert!(validate_riscv_chip_topology(
            &HallRoles::packaged().unwrap(),
            &missing_bank,
            "chip",
            "core-0-0"
        )
        .is_err());
        for id in ["chip", "core-1-1", "bank-1-1", "bank-link-1-1", "east-1-1"] {
            let mut wrong_kind = topology.clone();
            wrong_kind
                .components
                .iter_mut()
                .find(|c| c.id == id)
                .unwrap()
                .kind = fabric_model::internal_topology::ComponentKind::Board;
            assert!(
                validate_riscv_chip_topology(
                    &HallRoles::packaged().unwrap(),
                    &wrong_kind,
                    "chip",
                    "core-0-0"
                )
                .is_err(),
                "{id}"
            );
        }
        let mut missing_edge = topology;
        missing_edge.links.retain(|link| link.id != "east-1-1-a");
        assert!(validate_riscv_chip_topology(
            &HallRoles::packaged().unwrap(),
            &missing_edge,
            "chip",
            "core-0-0"
        )
        .is_err());
    }

    #[test]
    fn board_adapters_require_explicit_same_board_attachments() {
        let components = json!([
            {"id":"board","kind":"board","specification_id":"configured.riscv-demo.board.v1"},
            {"id":"chip","kind":"cpu_package","parent_component":"board","specification_id":"riscv.mesh128.chip.v1"},
            {"id":"core","kind":"core","parent_component":"chip","specification_id":"riscv.mesh128.core.v1"},
            {"id":"bridge","kind":"pcie_bridge","parent_component":"board","specification_id":"configured.riscv-demo.bridge.v1"},
            {"id":"root","kind":"pcie_root_complex","parent_component":"board","specification_id":"configured.riscv-demo.root.v1"},
            {"id":"nic","kind":"nic","parent_component":"board","specification_id":"configured.riscv-demo.nic.v1"},
            {"id":"host","kind":"internal_link","parent_component":"board","specification_id":"configured.riscv-demo.host-link.v1"},
            {"id":"chip-pcie","kind":"internal_link","parent_component":"board","specification_id":"configured.riscv-demo.pcie-link.v1"},
            {"id":"nic-pcie","kind":"internal_link","parent_component":"board","specification_id":"configured.riscv-demo.pcie-link.v1"}
        ]);
        let attach = |id: &str, component: &str, port: &str, peer: &str, peer_port: &str| {
            json!({"id":id,"medium":"internal","bidirectional":true,
                "from":{"component":component,"port":port},
                "to":{"component":peer,"port":peer_port}})
        };
        let links = vec![
            attach("host-a", "host", "a", "bridge", "host"),
            attach("host-b", "host", "b", "core", "ingress"),
            attach("chip-a", "chip-pcie", "a", "root", "chip0"),
            attach("chip-b", "chip-pcie", "b", "bridge", "pcie"),
            attach("nic-a", "nic-pcie", "a", "root", "nic"),
            attach("nic-b", "nic-pcie", "b", "nic", "pcie"),
        ];
        let topology: fabric_model::internal_topology::TopologyTemplate =
            serde_json::from_value(json!({"components":components,"links":links})).unwrap();
        assert!(
            validate_riscv_board_adapters(&HallRoles::packaged().unwrap(), &topology, "board")
                .is_ok()
        );
        let mut wrong_port = topology.clone();
        wrong_port
            .links
            .iter_mut()
            .find(|l| l.id == "chip-a")
            .unwrap()
            .to
            .port = Some("nic".into());
        assert!(validate_riscv_board_adapters(
            &HallRoles::packaged().unwrap(),
            &wrong_port,
            "board"
        )
        .is_err());
        let mut wrong_owner = topology;
        wrong_owner
            .components
            .iter_mut()
            .find(|c| c.id == "bridge")
            .unwrap()
            .parent_component = Some("other-board".into());
        assert!(validate_riscv_board_adapters(
            &HallRoles::packaged().unwrap(),
            &wrong_owner,
            "board"
        )
        .is_err());
    }

    #[test]
    fn board_fabric_binding_requires_exported_nic_and_owned_port() {
        let topology: fabric_model::internal_topology::TopologyTemplate = serde_json::from_value(json!({
            "components":[
                {"id":"board","kind":"board","specification_id":"configured.riscv-demo.board.v1"},
                {"id":"nic","kind":"nic","parent_component":"board","specification_id":"configured.riscv-demo.nic.v1"}
            ],
            "links":[{"id":"export","medium":"interface_export","bidirectional":true,
                "from":{"component":"board","port":"network0"},"to":{"component":"nic","port":"network0"}}]
        })).unwrap();
        let bindings: Vec<fabric_model::internal_topology::FabricBinding> =
            serde_json::from_value(json!([
                {"endpoint":{"component":"nic","port":"network0"},"fabric_port_path":"device/port0"}
            ]))
            .unwrap();
        let ports = vec!["device/port0".to_string()];
        assert!(validate_riscv_fabric_binding(
            &HallRoles::packaged().unwrap(),
            &topology,
            &bindings,
            "board",
            &ports
        )
        .is_ok());
        let mut wrong_port = bindings.clone();
        wrong_port[0].fabric_port_path = "other/port0".into();
        assert!(validate_riscv_fabric_binding(
            &HallRoles::packaged().unwrap(),
            &topology,
            &wrong_port,
            "board",
            &ports
        )
        .is_err());
        assert!(validate_riscv_fabric_binding(
            &HallRoles::packaged().unwrap(),
            &topology,
            &[],
            "board",
            &ports
        )
        .is_err());
        let mut duplicate_binding = bindings.clone();
        duplicate_binding.push(bindings[0].clone());
        assert!(validate_riscv_fabric_binding(
            &HallRoles::packaged().unwrap(),
            &topology,
            &duplicate_binding,
            "board",
            &ports
        )
        .is_err());
        let mut missing_export = topology;
        missing_export.links.clear();
        assert!(validate_riscv_fabric_binding(
            &HallRoles::packaged().unwrap(),
            &missing_export,
            &bindings,
            "board",
            &ports
        )
        .is_err());
    }

    #[test]
    fn hall_incidence_requires_local_leaves_unique_ports_and_spine_connectivity() {
        use std::collections::BTreeMap;
        let locations = BTreeMap::from([
            ("compute-a", ("compute", "row-a")),
            ("compute-b", ("compute", "row-b")),
            ("leaf-a", ("leaf", "row-a")),
            ("leaf-b", ("leaf", "row-b")),
            ("spine", ("spine", "network-row")),
        ]);
        let edges = vec![
            (("compute-a", "nic"), ("leaf-a", "down")),
            (("compute-b", "nic"), ("leaf-b", "down")),
            (("leaf-a", "up"), ("spine", "a")),
            (("leaf-b", "up"), ("spine", "b")),
        ];
        assert!(validate_leaf_spine_incidence(&locations, &edges).is_ok());
        let mut cross_row = edges.clone();
        cross_row[0].1 .0 = "leaf-b";
        assert!(validate_leaf_spine_incidence(&locations, &cross_row).is_err());
        let mut duplicate_port = edges.clone();
        duplicate_port[3].1 .1 = "a";
        assert!(validate_leaf_spine_incidence(&locations, &duplicate_port).is_err());
        let mut missing_uplink = edges;
        missing_uplink.pop();
        assert!(validate_leaf_spine_incidence(&locations, &missing_uplink).is_err());
    }

    #[test]
    fn hall_cables_must_match_logical_endpoints_and_identities() {
        let logical = vec![("cable-0", (("a", "p"), ("b", "q")))];
        let physical = vec![("cable-0", (("b", "q"), ("a", "p")))];
        assert!(validate_hall_cables(&logical, &physical).is_ok());
        assert!(validate_hall_cables(&logical, &[]).is_err());
        assert!(validate_hall_cables(&logical, &[("different", physical[0].1)]).is_err());
        assert!(validate_hall_cables(&logical, &[("cable-0", (("a", "p"), ("c", "r")))]).is_err());
        assert!(validate_hall_cables(&logical, &[physical[0], physical[0]]).is_err());
    }

    #[test]
    fn hall_hierarchy_requires_eight_compute_racks_and_separate_switch_roles() {
        fn placement(
            owner: String,
            role: &str,
            row: &str,
            rack: String,
            tray: Option<String>,
        ) -> HallPlacement {
            HallPlacement {
                owner,
                role: role.into(),
                datacenter: "dc".into(),
                hall: "hall".into(),
                row: row.into(),
                rack,
                tray,
            }
        }
        let mut devices = Vec::new();
        for row in ["row-a", "row-b"] {
            for i in 0..8 {
                let rack = format!("{row}-rack-{i}");
                devices.push(placement(
                    format!("{rack}-board"),
                    "compute",
                    row,
                    rack.clone(),
                    Some(format!("{rack}-tray")),
                ));
            }
            devices.push(placement(
                format!("{row}-leaf"),
                "leaf",
                row,
                format!("{row}-leaf-rack"),
                None,
            ));
        }
        devices.push(placement(
            "spine".into(),
            "spine",
            "network-row",
            "spine-rack".into(),
            None,
        ));
        assert!(validate_hall_hierarchy(&devices).is_ok());
        for extra in [1, 3] {
            let mut supported_leaves = devices.clone();
            for row in ["row-a", "row-b"] {
                for i in 0..extra {
                    supported_leaves.push(placement(
                        format!("{row}-supported-leaf-{i}"),
                        "leaf",
                        row,
                        format!("{row}-supported-leaf-rack-{i}"),
                        None,
                    ));
                }
            }
            assert!(validate_hall_hierarchy(&supported_leaves).is_ok());
        }
        for extra in [1, 3] {
            let mut supported_spines = devices.clone();
            for i in 0..extra {
                supported_spines.push(placement(
                    format!("spine-extra-{i}"),
                    "spine",
                    "network-row",
                    format!("spine-extra-rack-{i}"),
                    None,
                ));
            }
            assert!(validate_hall_hierarchy(&supported_spines).is_ok());
        }
        for (trays, boards) in [(1, 2), (2, 1), (2, 2)] {
            let mut expanded: Vec<_> = devices
                .iter()
                .filter(|device| device.role != "compute")
                .cloned()
                .collect();
            for device in devices.iter().filter(|device| device.role == "compute") {
                for tray in 0..trays {
                    for board in 0..boards {
                        let mut copy = device.clone();
                        copy.owner = format!("{}-t{tray}-b{board}", device.owner);
                        copy.tray = Some(format!("{}-tray-{tray}", device.rack));
                        expanded.push(copy);
                    }
                }
            }
            assert!(validate_hall_hierarchy(&expanded).is_ok());
        }
        let mut unsupported_leaves = devices.clone();
        for row in ["row-a", "row-b"] {
            for i in 0..2 {
                unsupported_leaves.push(placement(
                    format!("{row}-extra-leaf-{i}"),
                    "leaf",
                    row,
                    format!("{row}-extra-leaf-rack-{i}"),
                    None,
                ));
            }
        }
        assert!(validate_hall_hierarchy(&unsupported_leaves).is_err());
        let removed = devices.remove(0);
        assert!(validate_hall_hierarchy(&devices).is_err());
        devices.insert(0, removed);
        let original = devices[8].rack.clone();
        devices[8].rack = devices[0].rack.clone();
        assert!(validate_hall_hierarchy(&devices).is_err());
        devices[8].rack = original;
        devices.last_mut().unwrap().row = "row-a".into();
        assert!(validate_hall_hierarchy(&devices).is_err());
    }

    #[test]
    fn hall_switch_ports_follow_reserved_leaf_and_spine_roles() {
        use std::collections::BTreeMap;
        let locations = BTreeMap::from([
            ("compute-a", ("compute", "row-a")),
            ("compute-b", ("compute", "row-b")),
            ("leaf-a", ("leaf", "row-a")),
            ("leaf-b", ("leaf", "row-b")),
            ("spine", ("spine", "network-row")),
        ]);
        let edges = vec![
            (("compute-a", 0), ("leaf-a", 0)),
            (("compute-b", 0), ("leaf-b", 0)),
            (("leaf-a", 32), ("spine", 0)),
            (("leaf-b", 32), ("spine", 1)),
        ];
        assert!(validate_hall_switch_ports(&locations, &edges).is_ok());
        let mut invalid_down = edges.clone();
        invalid_down[0].1 .1 = 32;
        assert!(validate_hall_switch_ports(&locations, &invalid_down).is_err());
        let mut invalid_up = edges.clone();
        invalid_up[2].0 .1 = 31;
        assert!(validate_hall_switch_ports(&locations, &invalid_up).is_err());
        let mut invalid_spine = edges.clone();
        invalid_spine[3].1 .1 = 16;
        assert!(validate_hall_switch_ports(&locations, &invalid_spine).is_err());
        let mut unbalanced = edges;
        unbalanced[3].0 .1 = 33;
        assert!(validate_hall_switch_ports(&locations, &unbalanced).is_err());
    }

    #[test]
    fn hall_switch_indices_match_pinned_terminal_definitions() {
        let profile: Value =
            serde_json::from_str(include_str!("../runtime/hall_execution_profile.json")).unwrap();
        let leaf = &profile["specifications"]["configured.riscv-hall.leaf.v1"]["definition"];
        assert!(validate_switch_terminal_index(leaf, "switch", "switch/network32", 32).is_ok());
        assert!(validate_switch_terminal_index(leaf, "switch", "switch/network32", 31).is_err());
        assert!(validate_switch_terminal_index(leaf, "switch", "other/network32", 32).is_err());
        let mut duplicate = leaf.clone();
        let terminal = duplicate["terminals"][32].clone();
        duplicate["terminals"]
            .as_array_mut()
            .unwrap()
            .push(terminal);
        assert!(
            validate_switch_terminal_index(&duplicate, "switch", "switch/network32", 32).is_err()
        );
    }

    #[test]
    fn hall_ancestry_requires_exact_parent_kinds_and_termination() {
        use fabric_model::{schema::NodeKind, GraphHierarchyIndex, GraphHierarchyNodeDef};
        let node = |path: &str, parent: Option<&str>, kind| GraphHierarchyNodeDef {
            local_id: path.into(),
            path: path.into(),
            parent_path: parent.map(str::to_string),
            kind,
            logical_plane_ordinal: None,
            sibling_order: 0,
            traversal_order: 0,
        };
        let nodes = vec![
            node("board", Some("tray"), NodeKind::Compute),
            node("tray", Some("rack"), NodeKind::Tray),
            node("rack", Some("row"), NodeKind::Rack),
            node("row", Some("hall"), NodeKind::Row),
            node("hall", Some("dc"), NodeKind::Hall),
            node("dc", None, NodeKind::Datacenter),
        ];
        let index = GraphHierarchyIndex::build(&nodes).unwrap();
        assert!(validate_hall_ancestry(&index, "board", "compute").is_ok());
        let mut skipped = nodes.clone();
        skipped[0].parent_path = Some("rack".into());
        let index = GraphHierarchyIndex::build(&skipped).unwrap();
        assert!(validate_hall_ancestry(&index, "board", "compute").is_err());
        // RT-ARCH-764: a dc -> hall cycle no longer reaches this check; the
        // index rejects it at build.
        let mut cyclic = nodes.clone();
        cyclic[5].parent_path = Some("hall".into());
        let error = GraphHierarchyIndex::build(&cyclic).unwrap_err();
        assert!(error.contains("parent cycle"), "{error}");
        // An acyclic root above the datacenter still extends hall ancestry.
        let mut extra = nodes;
        extra[5].parent_path = Some("campus".into());
        extra.push(node("campus", None, NodeKind::Campus));
        let index = GraphHierarchyIndex::build(&extra).unwrap();
        let error = validate_hall_ancestry(&index, "board", "compute").unwrap_err();
        assert!(
            error.to_string().contains("extends beyond datacenter"),
            "{error:#}"
        );
    }

    #[test]
    fn every_compute_owner_requires_exactly_one_validated_board() {
        let computes = ["compute-a", "compute-b"];
        assert!(validate_compute_board_coverage(&computes, &["compute-a", "compute-b"]).is_ok());
        assert!(validate_compute_board_coverage(&computes, &["compute-a"]).is_err());
        assert!(validate_compute_board_coverage(
            &computes,
            &["compute-a", "compute-a", "compute-b"]
        )
        .is_err());
        assert!(
            validate_compute_board_coverage(&computes, &["compute-a", "compute-b", "foreign"])
                .is_err()
        );
    }

    #[test]
    fn execution_components_require_exact_supported_containment() {
        let topology: fabric_model::internal_topology::TopologyTemplate = serde_json::from_value(json!({
            "components":[
                {"id":"board","kind":"board","specification_id":"configured.riscv-demo.board.v1"},
                {"id":"chip","kind":"cpu_package","parent_component":"board","specification_id":"riscv.mesh128.chip.v1"},
                {"id":"core","kind":"core","parent_component":"chip","specification_id":"riscv.mesh128.core.v1"},
                {"id":"bank","kind":"memory_chip","parent_component":"chip","specification_id":"riscv.mesh128.bank.v1"},
                {"id":"bridge","kind":"pcie_bridge","parent_component":"board","specification_id":"configured.riscv-demo.bridge.v1"}
            ], "links":[]
        })).unwrap();
        assert!(validate_execution_component_containment(
            &HallRoles::packaged().unwrap(),
            &topology
        )
        .is_ok());
        let mut bad_core = topology.clone();
        bad_core
            .components
            .iter_mut()
            .find(|c| c.id == "core")
            .unwrap()
            .parent_component = Some("board".into());
        assert!(validate_execution_component_containment(
            &HallRoles::packaged().unwrap(),
            &bad_core
        )
        .is_err());
        let mut orphan = topology.clone();
        orphan
            .components
            .iter_mut()
            .find(|c| c.id == "bridge")
            .unwrap()
            .parent_component = None;
        assert!(
            validate_execution_component_containment(&HallRoles::packaged().unwrap(), &orphan)
                .is_err()
        );
        let mut wrong_kind = topology;
        wrong_kind
            .components
            .iter_mut()
            .find(|c| c.id == "bank")
            .unwrap()
            .kind = fabric_model::internal_topology::ComponentKind::Board;
        assert!(validate_execution_component_containment(
            &HallRoles::packaged().unwrap(),
            &wrong_kind
        )
        .is_err());
    }

    #[test]
    fn a_second_design_with_other_specification_ids_passes_without_a_code_change() {
        let profile: Value =
            serde_json::from_str(include_str!("../runtime/hall_execution_profile.json")).unwrap();
        let rename = |text: String| {
            text.replace("riscv.mesh128.chip.v1", "other.chip.v7")
                .replace("configured.riscv-demo.board.v1", "other.board.v2")
        };
        let profile: Value = serde_json::from_str(&rename(profile.to_string())).unwrap();
        let roles = HallRoles::from_profile(&profile).unwrap();
        let topology: fabric_model::internal_topology::TopologyTemplate = serde_json::from_str(
            &rename(
                json!({"components":[
                {"id":"board","kind":"board","specification_id":"configured.riscv-demo.board.v1"},
                {"id":"chip","kind":"cpu_package","parent_component":"board","specification_id":"riscv.mesh128.chip.v1"},
                {"id":"core","kind":"core","parent_component":"chip","specification_id":"riscv.mesh128.core.v1"},
                {"id":"bank","kind":"memory_chip","parent_component":"chip","specification_id":"riscv.mesh128.bank.v1"}
            ], "links":[]})
                .to_string(),
            ),
        )
        .unwrap();
        validate_execution_component_containment(&roles, &topology).unwrap();
        // The original design's chip id is foreign to this profile.
        let original: fabric_model::internal_topology::TopologyTemplate =
            serde_json::from_value(json!({"components":[
                {"id":"board","kind":"board","specification_id":"other.board.v2"},
                {"id":"chip","kind":"cpu_package","parent_component":"board","specification_id":"riscv.mesh128.chip.v1"}
            ], "links":[]}))
            .unwrap();
        assert!(validate_execution_component_containment(&roles, &original).is_err());
    }

    #[test]
    fn a_profile_with_inconsistent_roles_is_refused() {
        let profile: Value =
            serde_json::from_str(include_str!("../runtime/hall_execution_profile.json")).unwrap();
        assert!(HallRoles::from_profile(&profile).is_ok());
        let mut unknown_parent = profile.clone();
        unknown_parent["roles"]["core"]["parent"] = json!("missing");
        assert!(HallRoles::from_profile(&unknown_parent).is_err());
        let mut shared_id = profile.clone();
        let chip = shared_id["roles"]["chip"]["specification_id"].clone();
        shared_id["roles"]["core"]["specification_id"] = chip;
        assert!(HallRoles::from_profile(&shared_id).is_err());
        // The core's specification allows only a package as its parent.
        let mut disallowed = profile.clone();
        disallowed["roles"]["core"]["parent"] = json!("board");
        assert!(HallRoles::from_profile(&disallowed).is_err());
        let mut no_roles = profile;
        no_roles.as_object_mut().unwrap().remove("roles");
        assert!(HallRoles::from_profile(&no_roles).is_err());
    }

    #[test]
    fn execution_links_reject_unmodeled_forwarding_and_exports() {
        let topology: fabric_model::internal_topology::TopologyTemplate = serde_json::from_value(json!({
            "components":[
                {"id":"board","kind":"board","ports":["network0"],"specification_id":"configured.riscv-demo.board.v1"},
                {"id":"nic","kind":"nic","parent_component":"board","ports":["network0","pcie"],"specification_id":"configured.riscv-demo.nic.v1"},
                {"id":"root","kind":"pcie_root_complex","parent_component":"board","ports":["nic"],"specification_id":"configured.riscv-demo.root.v1"},
                {"id":"link","kind":"internal_link","parent_component":"board","ports":["a","b"],"specification_id":"configured.riscv-demo.pcie-link.v1"}
            ], "links":[
                {"id":"export","medium":"interface_export","bidirectional":true,"from":{"component":"board","port":"network0"},"to":{"component":"nic","port":"network0"}},
                {"id":"a","medium":"internal","bidirectional":true,"from":{"component":"link","port":"a"},"to":{"component":"root","port":"nic"}},
                {"id":"b","medium":"internal","bidirectional":true,"from":{"component":"link","port":"b"},"to":{"component":"nic","port":"pcie"}}
            ]
        })).unwrap();
        assert!(validate_execution_links(&HallRoles::packaged().unwrap(), &topology).is_ok());
        let mut bypass = topology.clone();
        bypass.links.push(
            serde_json::from_value(
                json!({"id":"bypass","medium":"internal","bidirectional":true,
            "from":{"component":"root","port":"nic"},"to":{"component":"nic","port":"pcie"}}),
            )
            .unwrap(),
        );
        assert!(validate_execution_links(&HallRoles::packaged().unwrap(), &bypass).is_err());
        let mut invalid_export = topology.clone();
        invalid_export.links[0].to.port = Some("pcie".into());
        assert!(
            validate_execution_links(&HallRoles::packaged().unwrap(), &invalid_export).is_err()
        );
        let mut reversed_export = topology.clone();
        let export = &mut reversed_export.links[0];
        std::mem::swap(&mut export.from, &mut export.to);
        assert!(
            validate_execution_links(&HallRoles::packaged().unwrap(), &reversed_export).is_err()
        );
        let mut unknown_port = topology.clone();
        unknown_port.links[1].to.port = Some("missing".into());
        assert!(validate_execution_links(&HallRoles::packaged().unwrap(), &unknown_port).is_err());
        let mut directed = topology.clone();
        directed.links[1].bidirectional = false;
        assert!(validate_execution_links(&HallRoles::packaged().unwrap(), &directed).is_err());
        let mut dangling = topology.clone();
        dangling.links.pop();
        assert!(validate_execution_links(&HallRoles::packaged().unwrap(), &dangling).is_err());
        let mut extra_attachment = topology;
        extra_attachment
            .links
            .push(extra_attachment.links[1].clone());
        assert!(
            validate_execution_links(&HallRoles::packaged().unwrap(), &extra_attachment).is_err()
        );
    }

    #[test]
    fn runtime_rejects_unsupported_connection_semantics() {
        for kind in [
            "internal_link",
            "fabric_binding",
            "fabric_link",
            "physical_cable",
            "cable_assembly",
        ] {
            assert!(validate_runtime_relation_kind(kind).is_ok());
        }
        for kind in ["fabric_transit", "logical_internal_link", "unknown"] {
            assert!(validate_runtime_relation_kind(kind).is_err());
        }
    }

    #[test]
    fn declared_spine_cut_requires_valid_endpoints_and_a_surviving_path() {
        use std::collections::BTreeMap;
        let locations = BTreeMap::from([
            ("compute-a", ("compute", "row-a")),
            ("compute-b", ("compute", "row-b")),
            ("leaf-a", ("leaf", "row-a")),
            ("leaf-b", ("leaf", "row-b")),
            ("spine-a", ("spine", "network-row")),
            ("spine-b", ("spine", "network-row")),
        ]);
        let edges = vec![
            (("compute-a", "nic"), ("leaf-a", "down")),
            (("compute-b", "nic"), ("leaf-b", "down")),
            (("leaf-a", "up-b"), ("spine-b", "a")),
            (("leaf-b", "up-a"), ("spine-a", "b")),
            (("leaf-b", "up-b"), ("spine-b", "b")),
        ];
        let cut = (("leaf-a", "up-a"), ("spine-a", "a"));
        assert!(validate_leaf_spine_incidence_with_cuts(&locations, &edges, &[cut]).is_ok());
        assert!(validate_leaf_spine_incidence_with_cuts(&locations, &edges, &[]).is_err());
        assert!(validate_leaf_spine_incidence_with_cuts(&locations, &edges, &[cut, cut]).is_err());
        assert!(validate_leaf_spine_incidence_with_cuts(
            &locations,
            &edges,
            &[(edges[0].0, edges[0].1)]
        )
        .is_err());
        let mut disconnected = edges;
        disconnected.retain(|edge| *edge != (("leaf-a", "up-b"), ("spine-b", "a")));
        assert!(validate_leaf_spine_incidence_with_cuts(
            &locations,
            &disconnected,
            &[cut, (("leaf-a", "up-b"), ("spine-b", "a"))]
        )
        .is_err());
    }

    #[test]
    fn declared_spine_cut_retains_reserved_switch_port_checks() {
        use std::collections::BTreeMap;
        let locations = BTreeMap::from([
            ("compute-a", ("compute", "row-a")),
            ("compute-b", ("compute", "row-b")),
            ("leaf-a", ("leaf", "row-a")),
            ("leaf-b", ("leaf", "row-b")),
            ("spine-a", ("spine", "network-row")),
            ("spine-b", ("spine", "network-row")),
        ]);
        let edges = vec![
            (("compute-a", 0), ("leaf-a", 0)),
            (("compute-b", 0), ("leaf-b", 0)),
            (("leaf-a", 33), ("spine-b", 0)),
            (("leaf-b", 32), ("spine-a", 1)),
            (("leaf-b", 33), ("spine-b", 1)),
        ];
        let cut = (("leaf-a", 32), ("spine-a", 0));
        assert!(validate_hall_switch_ports_with_cuts(&locations, &edges, &[cut]).is_ok());
        assert!(validate_hall_switch_ports_with_cuts(&locations, &edges, &[]).is_err());
        assert!(validate_hall_switch_ports_with_cuts(
            &locations,
            &edges,
            &[(("leaf-a", 31), ("spine-a", 0))]
        )
        .is_err());
        assert!(validate_hall_switch_ports_with_cuts(&locations, &edges, &[cut, cut]).is_err());
    }

    #[test]
    fn cut_declaration_parser_rejects_invalid_or_duplicate_endpoints() {
        let good =
            br#"[[["fabric","leaf","ports","leaf/p"],["fabric","spine","ports","spine/p"]]]"#;
        assert_eq!(parse_declared_cuts(good).unwrap().len(), 1);
        assert!(parse_declared_cuts(
            br#"[[["fabric","leaf","ports"],["fabric","spine","ports","spine/p"]]]"#
        )
        .is_err());
        assert!(parse_declared_cuts(
            br#"[[["internal","leaf","ports","leaf/p"],["fabric","spine","ports","spine/p"]]]"#
        )
        .is_err());
        assert!(parse_declared_cuts(br#"[[["fabric","leaf","ports","leaf/p"],["fabric","spine","ports","spine/p"]],[["fabric","spine","ports","spine/p"],["fabric","leaf","ports","leaf/p"]]]"#).is_err());
    }
}

#[derive(Subcommand)]
pub enum TargetAction {
    /// Show compact counts, model identity and diagnostic authority
    Describe {
        /// Built graph directory, or model.sqlite with its matching seal
        model: PathBuf,
        #[arg(long)]
        json: bool,
    },
    /// Inspect an exact EntityRef using this model's captured snapshot
    Inspect {
        /// Built graph directory, or model.sqlite with its matching seal
        model: PathBuf,
        /// Development-contract EntityRef JSON (entity-ref schema); identities are exact,
        /// not label/prefix matches
        #[arg(long)]
        entity: String,
        #[arg(long)]
        json: bool,
        /// Publish the materialized evidence at a new path and name it in every
        /// source reference, so the references outlive this command
        #[arg(long)]
        evidence_output: Option<PathBuf>,
    },
    /// Run one complete scoped query; use target session for cursor paging
    #[command(after_help = QUERY_HELP)]
    Query {
        /// Built graph directory, or model.sqlite with its matching seal
        model: PathBuf,
        #[arg(long, value_parser = ["list", "inspect", "connections", "dependencies", "validate"])]
        operation: String,
        /// Query arguments as one JSON object for the operation (see the list below);
        /// snapshot and contract_version are supplied by this command
        #[arg(long, default_value = "{}")]
        arguments: String,
        /// File with runtime facts you know, as one computwin.caller-context.v1 JSON document
        /// (see the context format below); answered under `caller_context`, unverified
        #[arg(long)]
        context: Option<PathBuf>,
        #[arg(long)]
        json: bool,
        /// Publish the materialized evidence at a new path and name it in every
        /// source reference, so the references outlive this command
        #[arg(long)]
        evidence_output: Option<PathBuf>,
    },
    /// Summarize repeated hardware and explicitly unknown runtime semantics
    Brief {
        /// Built graph directory, or model.sqlite with its matching seal
        model: PathBuf,
        #[arg(long)]
        json: bool,
        /// Preserve the exact evidence artifact at a new path
        #[arg(long)]
        evidence_output: Option<PathBuf>,
    },
    /// Show a task-facing guide with unverified runtime capabilities marked unknown
    Guide {
        /// Built graph directory, or model.sqlite with its matching seal
        model: PathBuf,
        #[arg(long)]
        json: bool,
        /// Requested named execution contract; admission requires model validation
        #[arg(long)]
        runtime_contract: Option<String>,
        /// File containing explicit absent leaf-to-spine endpoints
        #[arg(long)]
        declared_cuts: Option<PathBuf>,
        /// File with runtime facts you know, as one computwin.caller-context.v1 JSON document;
        /// shown under its own heading as caller-supplied and unverified, never as a model fact
        #[arg(long)]
        context: Option<PathBuf>,
    },
    /// Stream selected entity details to a durable JSON-lines file
    Export {
        /// Built graph directory, or model.sqlite with its matching seal
        model: PathBuf,
        /// Entity kind to include; repeat for additional kinds
        #[arg(long, required = true)]
        kind: Vec<String>,
        /// Output path; existing files are never overwritten
        #[arg(long)]
        output: PathBuf,
    },
    /// Keep one model loaded; exchange protocol version 1 JSON lines on stdin/stdout
    #[command(after_help = session_help())]
    Session {
        /// Built graph directory, or model.sqlite with its matching seal
        model: PathBuf,
        /// Read the captured snapshot until an explicit verification boundary
        #[arg(long)]
        frozen: bool,
    },
}

/// The operations a session request can name.
const SESSION_OPERATIONS: &str =
    "list, inspect, connections, dependencies, validate, describe, brief, guide, verify, evidence, export, close";

/// The request shape, appended to every malformed-request error (RT-ARCH-808 trial 4, finding 7).
fn session_request_shape() -> String {
    format!(
        "a request is one JSON object per line with the fields protocol_version (1, required), id \
         (a string or unsigned integer, required), operation (required, one of: {SESSION_OPERATIONS}) \
         and arguments (an object; optional for the operations that take none). For list, inspect, \
         connections, dependencies and validate, arguments also holds contract_version ({}) and snapshot, the \
         object at target.snapshot of the ready line, copied unchanged. See `computwin target \
         session --help`",
        fabric_dev_context::contract::CONTRACT_VERSION
    )
}

/// The arguments of a query with `contract_version` and `snapshot` filled in when omitted: the
/// current contract version and the session's own snapshot. Text that is not an object, and an
/// object that has both, is returned as written for the strict decoder.
fn with_session_defaults(arguments: &str, snapshot: &Value) -> String {
    use fabric_dev_context::wire_json::fields;
    let Ok(given) = fields(arguments) else {
        return arguments.to_owned();
    };
    let mut missing = Vec::new();
    if !given.contains_key("contract_version") {
        missing.push(format!(
            "\"contract_version\":{}",
            fabric_dev_context::contract::CONTRACT_VERSION
        ));
    }
    if !given.contains_key("snapshot") {
        missing.push(format!("\"snapshot\":{snapshot}"));
    }
    if missing.is_empty() {
        return arguments.to_owned();
    }
    let Some(open) = arguments.find('{') else {
        return arguments.to_owned();
    };
    let separator = if given.is_empty() { "" } else { "," };
    format!(
        "{}{}{separator}{}",
        &arguments[..=open],
        missing.join(","),
        &arguments[open + 1..]
    )
}

/// What the ready line says about using its snapshot.
fn session_usage() -> String {
    format!(
        "Send one JSON object per line: {{protocol_version, id, operation, arguments}}, for \
         example {{\"protocol_version\":1,\"id\":1,\"operation\":\"list\",\"arguments\":{{\"kinds\":[\"cable\"]}}}}. \
         A file of such lines works: list, inspect, connections, dependencies and validate use this session's \
         snapshot and contract version {} unless arguments gives them (copy target.snapshot of \
         this line, inside arguments, to pin one); describe, brief, verify and close take no arguments. computwin \
         target session --help shows complete requests.",
        fabric_dev_context::contract::CONTRACT_VERSION
    )
}

/// `target session --help`: protocol, one request that runs as printed and its reply.
fn session_help() -> String {
    format!(
        r#"Protocol: after opening the model the session prints one `ready` line, then answers each JSON
request line on stdin with one JSON reply line on stdout, in order, until `close` or the end of
stdin. Request fields (unknown fields are rejected):
  protocol_version  required, 1
  id                required, a string or unsigned integer; the reply repeats it
  operation         required, one of: {SESSION_OPERATIONS}
  arguments         object; the operation's arguments (see `computwin target query --help`)

Example that runs as printed (describe takes no arguments, so it needs no snapshot):
  echo '{{"protocol_version":1,"id":1,"operation":"describe"}}' | computwin target session MODEL

The reply (abbreviated; the ready line comes first, and `status` is "error" with an `error`
object holding `code` and `message` when the request fails):
  {{"id":1,"protocol_version":1,"result":{{"query_contract_version":{version},"summary":{{...}},...}},"status":"ok"}}

Simplest form, a pre-written file of requests (no ready line to read first):
  cat > requests.jsonl <<'EOF'
  {{"protocol_version":1,"id":1,"operation":"list","arguments":{{"kinds":["cable"]}}}}
  {{"protocol_version":1,"id":2,"operation":"describe"}}
  {{"protocol_version":1,"id":3,"operation":"validate","arguments":{{"policy":"diagnostic_review"}}}}
EOF
  computwin target session MODEL < requests.jsonl
list, inspect, connections, dependencies and validate use this session's own snapshot and the current
contract_version ({version}) when `arguments` omits them.

Strict form, to pin them: both go inside `arguments`, contract_version ({version}) and snapshot,
the object at target.snapshot in the ready line, copied unchanged (it names this session's
capture; a snapshot from another session is rejected). Complete queries, with the snapshot of
your ready line in place of the three values below:
  {{"protocol_version":1,"id":2,"operation":"list","arguments":{{"contract_version":{version},"snapshot":{{"fingerprint":"sha256:...","session_id":"target-...","snapshot_id":"snapshot-..."}},"kinds":["device"],"page_size":100}}}}
  {{"protocol_version":1,"id":3,"operation":"validate","arguments":{{"contract_version":{version},"snapshot":{{"fingerprint":"sha256:...","session_id":"target-...","snapshot_id":"snapshot-..."}},"policy":"diagnostic_review","page_size":1}}}}
Its reply carries `result.items` and `result.next_cursor`; send the cursor back in `arguments` as
"cursor" to read the next page. Unlike `target query`, a session pages and keeps the snapshot, so
it can read a list longer than one page. `--frozen` keeps reading the captured snapshot until a
`verify` request."#,
        version = fabric_dev_context::contract::CONTRACT_VERSION
    )
}

/// The arguments of each `target query` operation, with allowed values and one example that runs
/// as written on the model `computwin init` writes (RT-ARCH-808). Each example
/// line starts with `computwin target query`; replace `MODEL` with the graph directory.
const QUERY_HELP: &str = r#"Operations and their --arguments (one JSON object; unknown keys are rejected):

  list          Entities of the model, one page.
                kinds         optional array of: device, fabric_port, internal_component,
                              internal_port, cable, service_resource, panel, panel_port,
                              rack_equipment, rack, reachability_domain (default: device)
                owner_path    optional exact path of the owning device
                hierarchy_scope  optional exact facility or rack identity for device, panel,
                                 rack_equipment and rack. For internal_component and
                                 internal_port, provide the device's owner_path instead.
                no_connect    optional boolean: true lists only the terminals declared
                              intentionally unconnected (RT_NO_CONNECT), as internal_port
                              entities (kinds, if given, must be internal_port)
                include_properties  optional boolean: true adds to each item `properties`
                              and `evidence`: what `inspect` serves for it, so one
                              list replaces one inspect per entity (any kind). `evidence` holds
                              only the entries those properties reference, and each
                              evidence_index points into it (same record as inspect's). The full
                              `specification` text is left out unless `properties` names it
                properties    optional array of property names to keep (needs
                              include_properties); a name nothing serves is just absent
                page_size     optional integer >= 1
                Example:
                computwin target query MODEL --operation list --arguments '{"kinds":["device"],"page_size":100}'
                A board's declared no-connects in one request: --arguments '{"no_connect":true}'
                Its nets (declared reachability domains, each with name and member_count):
                --arguments '{"kinds":["reachability_domain"]}'; `inspect` of one lists its
                members: --arguments '{"entity":{"kind":"reachability_domain","name":NAME}}'
                Every part's specification id and placement in one request:
                --arguments '{"kinds":["internal_component"],"include_properties":true,"properties":["specification_id","footprint","placement_x_mm","placement_y_mm"]}'

  inspect       Every fact of one entity.
                entity        required entity identity (forms below)
                Example:
                computwin target query MODEL --operation inspect --arguments '{"entity":{"kind":"device","path":"hosts[0]/server"}}'

  connections   The cables and links at one entity. A device answers with the relations at
                its fabric ports; its internal ports and components need include_internal_ports.
                entity        required entity identity (forms below)
                direction     required, one of: incoming, outgoing, both
                include_internal_ports  optional boolean, for a device: also its internal ports
                page_size     optional integer >= 1
                Example:
                computwin target query MODEL --operation connections --arguments '{"entity":{"kind":"device","path":"hosts[0]/server"},"direction":"both"}'

  dependencies  The files the model was built from.
                page_size     optional integer >= 1
                Example:
                computwin target query MODEL --operation dependencies --arguments '{}'

  validate      The sealed design checks and their authority and verdict.
                policy        diagnostic_review or require_checked (required)
                page_size     optional integer >= 1
                The report's verdict gives the design outcome. If the report does not fit
                on one page, use target session to read its continuation.
                Example:
                computwin target query MODEL --operation validate --arguments '{"policy":"diagnostic_review"}'

Entity identities are exact, not labels or prefixes. A device is {"kind":"device","path":PATH}
with the path that `target describe` and `trace` print; a port of it is {"kind":"fabric_port",
"device_path":PATH,"bank":"ports","path":PORT_PATH}; a cable is {"kind":"cable","id":ID}; a
declared reachability domain is {"kind":"reachability_domain","name":NAME}, and `inspect` lists its
`members` (terminal paths). Take any other identity from the `entity` of a `list` result.

Context. --context FILE hands in what you know and the model does not, as one JSON document:
  {"format":"computwin.caller-context.v1","isa":"rv32i","os":"bare metal","toolchain":"clang 17",
   "memory_interface":"memory-mapped, 32-bit","communication":"message passing"}
Every field but format is optional and unknown fields are rejected. The answer returns it as
`caller_context`: supplied by the caller, unverified, with its sha256. It is never merged into
model facts; a claim that contradicts a model fact is listed and the model fact stands. In a
session, send it as "context" in the arguments.

A one-shot query returns one complete page and fails when more remain, saying how many it
held: raise page_size (at most 1000), narrow it with kinds, owner_path, hierarchy_scope or a
fabric_port entity, or use `target session` for cursor paging. When a request lacks
several required arguments, the error names all of them."#;

pub(crate) fn open(path: &Path, frozen: bool) -> Result<TargetSession> {
    // A directory resolves to the sealed model it holds: the flat model, or a term model.
    let source = if path.is_dir() {
        fabric_dev_context::native::ModelKind::model_in(path)
    } else {
        path.to_owned()
    };
    // RT-ARCH-771: name the model path the target looked for.
    let source = source
        .canonicalize()
        .with_context(|| format!("cannot open target model {}", source.display()))?;
    let mut executable = std::fs::File::open(std::env::current_exe()?)?;
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 65536];
    loop {
        let count = executable.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    tracing::debug!("target model_bytes={}", std::fs::metadata(&source)?.len());
    let options = ResolveOptions {
        roots: vec![source.parent().expect("canonical model parent").to_owned()],
        capture_limits: CaptureLimits::default(),
        // XIAO w2 (RT-ARCH-771): the same release version `--version` prints.
        engine: serde_json::from_value(json!({
            "version": crate::cli::VERSION,
            "build_id": format!("sha256:{:x}", digest.finalize()),
        }))?,
    };
    let session = if frozen {
        TargetSession::open_frozen(&source, &options)
    } else {
        TargetSession::open(&source, &options)
    }?;
    Ok(session)
}

/// One session protocol line, split by top-level field spans so that duplicate
/// envelope keys are rejected and `arguments` keeps its raw tokens for the
/// strict contract decoder.
struct Request<'a> {
    protocol_version: u32,
    id: Value,
    operation: String,
    arguments: &'a str,
}

impl<'a> Request<'a> {
    /// Malformed JSON, a non-object, duplicate or unknown keys and missing or
    /// mistyped envelope fields fail before the request has a trustworthy id.
    fn parse(line: &'a str) -> Result<Self> {
        use fabric_dev_context::wire_json::{fields, ObjectError};
        let fields = fields(line).map_err(|error| {
            target_error::invalid_argument(match error {
                ObjectError::Syntax => {
                    format!("request is not valid JSON; {}", session_request_shape())
                }
                ObjectError::Shape => format!(
                    "request must be one JSON object without duplicate keys; {}",
                    session_request_shape()
                ),
            })
        })?;
        if let Some(key) = fields.keys().find(|key| {
            !matches!(
                key.as_str(),
                "protocol_version" | "id" | "operation" | "arguments"
            )
        }) {
            return Err(target_error::invalid_argument(format!(
                "unknown request field `{key}`; {}",
                session_request_shape()
            )));
        }
        let field = |name: &str| -> Result<&'a str> {
            fields
                .get(name)
                .map(|span| &line[span.clone()])
                .ok_or_else(|| {
                    target_error::invalid_argument(format!(
                        "missing field `{name}`; {}",
                        session_request_shape()
                    ))
                })
        };
        Ok(Self {
            protocol_version: serde_json::from_str(field("protocol_version")?)
                .map_err(target_error::invalid_argument)?,
            id: serde_json::from_str(field("id")?).map_err(target_error::invalid_argument)?,
            operation: serde_json::from_str(field("operation")?)
                .map_err(target_error::invalid_argument)?,
            arguments: fields
                .get("arguments")
                .map_or("{}", |span| &line[span.clone()]),
        })
    }

    /// describe, brief, verify and close take exactly `{}`.
    fn no_arguments(&self) -> Result<()> {
        let empty = fabric_dev_context::wire_json::fields(self.arguments)
            .is_ok_and(|fields| fields.is_empty());
        target_error::ensure(
            empty,
            ErrorCode::InvalidArgument,
            &format!("{} takes no arguments", self.operation),
        )
    }

    /// Typed arguments; derived structs reject duplicate and unknown fields.
    fn arguments<T: serde::de::DeserializeOwned>(&self) -> Result<T> {
        serde_json::from_str(self.arguments).map_err(target_error::invalid_argument)
    }
}

fn write_reply(output: &mut impl Write, value: &Value) -> Result<()> {
    serde_json::to_writer(&mut *output, value)?;
    writeln!(output)?;
    output.flush()?;
    Ok(())
}

pub(crate) fn one_shot_query(
    session: &TargetSession,
    operation: &str,
    arguments: &str,
) -> Result<Value> {
    let parsed: Value = serde_json::from_str(arguments).map_err(target_error::invalid_argument)?;
    target_error::ensure(
        parsed.is_object(),
        ErrorCode::InvalidArgument,
        "query arguments must be an object",
    )?;
    target_error::ensure(parsed.get("snapshot").is_none() && parsed.get("contract_version").is_none(), ErrorCode::InvalidArgument,
            "one-shot arguments must not set snapshot or contract_version; the command binds its own capture")?;
    target_error::ensure(
        parsed.get("cursor").is_none(),
        ErrorCode::InvalidCursor,
        "cursors are session-bound; use target session for paging",
    )?;
    if !matches!(
        operation,
        "list" | "inspect" | "connections" | "dependencies" | "validate"
    ) {
        anyhow::bail!("unsupported target query: {operation}");
    }
    // The handle needs no freshness boundary; the query below is the one
    // strict boundary this command enters (RT-ARCH-761).
    let snapshot = serde_json::to_value(session.snapshot_handle()?)?;
    // Preserve raw tokens and duplicate keys until the shared strict contract
    // decoder (TargetSession::query) validates the complete request. Parsing
    // into Value alone would silently discard duplicate selectors or lose exact
    // numeric semantics.
    let raw = arguments.trim();
    let body = raw[1..raw.len() - 1].trim();
    let extra = if body.is_empty() {
        String::new()
    } else {
        format!(",{body}")
    };
    let request = format!(
        "{{\"contract_version\":{},\"snapshot\":{}{extra}}}",
        fabric_dev_context::contract::CONTRACT_VERSION,
        snapshot
    );
    let reply = session.query(operation, &request, Cancellation::default())?;
    if !reply
        .value()
        .get("next_cursor")
        .map_or(true, Value::is_null)
    {
        // Say what to do, not only that it failed (RT-ARCH-808 finding 30).
        let held = reply.value()["returned_count"].as_u64().unwrap_or(0);
        let of = reply.value()["total_count"]
            .as_u64()
            .map_or(String::new(), |total| format!(" of {total}"));
        let maximum = fabric_dev_context::target_session::MAX_PAGE_SIZE;
        let narrower = match operation {
            "connections" => {
                "name a fabric_port entity instead of its device, or (for a device) leave out \"include_internal_ports\""
            }
            "list" => "narrow with \"kinds\", \"owner_path\" or \"hierarchy_scope\"",
            "validate" => "",
            _ => "narrow the selection",
        };
        let narrower = if narrower.is_empty() {
            String::new()
        } else {
            format!("{narrower}, ")
        };
        return Err(target_error::reject(
            ErrorCode::CapabilityUnsupported,
            format!(
                "one-shot query has more than one page: the first page held {held}{of} items. Raise \"page_size\" in --arguments (at most {maximum}), {narrower}or use `computwin target session` for cursor paging (no partial result published)"
            ),
        ));
    }
    Ok(reply.value().clone())
}

/// With `--evidence-output`, the evidence is published there and the reply
/// names that copy. Without it, the session's private copy is removed when
/// this command exits, so materialized references cite the evidence by
/// digest alone and stderr says how to publish it (XIAO w3).
fn publish_one_shot_evidence(
    session: &TargetSession,
    reply: &mut Value,
    destination: Option<&Path>,
) -> Result<()> {
    match destination {
        Some(path) => {
            let receipt = session.publish_reply_evidence(reply, path, Cancellation::default())?;
            log_export_size("evidence", receipt.bytes);
        }
        None => detach_one_shot_evidence(session, reply, "--evidence-output PATH")?,
    }
    Ok(())
}

/// How `describe` and `guide`, which have no `--evidence-output`, publish
/// the same snapshot evidence.
const SAME_EVIDENCE: &str =
    "--evidence-output PATH to target brief, inspect or query (the same evidence)";

/// Cite unpublished materialized evidence by digest, never by the session
/// copy this command deletes as it exits, and say how to keep it.
fn detach_one_shot_evidence(
    session: &TargetSession,
    reply: &mut Value,
    publish: &str,
) -> Result<()> {
    session.detach_reply_evidence(reply)?;
    // Printed with --verbose, not on every command (RT-ARCH-808).
    tracing::info!(
        "target: materialized evidence is not published; its source references carry \"evidence\": \"materialized\" and its sha256 instead of a file; pass {publish} to publish it"
    );
    Ok(())
}

/// A value in one short line: scalars as they are, arrays and objects by their size.
fn short_value(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(items) => format!("{} entries", items.len()),
        Value::Object(fields) => format!("{} fields", fields.len()),
        other => other.to_string(),
    }
}

/// Group caches within one device specification. Keep different sizes and
/// sharing arrangements separate, including unknown and known line sizes.
fn cache_summary(specification: &Value) -> Vec<String> {
    let Some(caches) = specification["definition"]["numa"]["caches"].as_array() else {
        return Vec::new();
    };
    let mut counts = std::collections::BTreeMap::new();
    for cache in caches {
        let (Some(level), Some(kind)) = (cache["level"].as_u64(), cache["kind"].as_str()) else {
            continue;
        };
        let capacity = cache["capacity_bytes"].as_u64();
        let line = cache["line_bytes"].as_u64();
        let sharing = cache["cpu"].as_array().map(Vec::len).unwrap_or(0);
        *counts
            .entry((level, kind, capacity, line, sharing))
            .or_insert(0usize) += 1;
    }
    counts
        .into_iter()
        .map(|((level, kind, bytes, line, cpus), count)| {
            let size = match bytes {
                Some(b) if b % (1 << 20) == 0 => format!("{} MiB", b >> 20),
                Some(b) if b % 1024 == 0 => format!("{} KiB", b >> 10),
                Some(b) => format!("{b} bytes"),
                None => "capacity unknown".to_owned(),
            };
            let mut detail = format!("L{level} {kind}  {count} × {size}");
            if let Some(line) = line {
                detail.push_str(&format!(", {line}-byte lines"));
            }
            if cpus > 1 {
                detail.push_str(&format!(", {cpus} CPUs per cache"));
            }
            detail
        })
        .collect()
}

#[test]
fn compact_cache_summary_preserves_geometry_and_unknowns() {
    let data = json!({"level": 1, "kind": "data", "capacity_bytes": 65536, "line_bytes": 128});
    let spec = json!({"definition": {"numa": {"caches": [
        data, data, {"level":1, "kind":"data", "capacity_bytes":131072},
        {"level":2, "kind":"unified", "capacity_bytes":4194304, "cpu":[["a"],["b"]]},
        {"level":3, "kind":"unified", "line_bytes":64}
    ]}}});
    assert_eq!(
        cache_summary(&spec),
        [
            "L1 data  2 × 64 KiB, 128-byte lines",
            "L1 data  1 × 128 KiB",
            "L2 unified  1 × 4 MiB, 2 CPUs per cache",
            "L3 unified  1 × capacity unknown, 64-byte lines",
        ]
    );
    assert!(cache_summary(&Value::Null).is_empty());
}

/// The compact text of a programming brief or guide: what an agent needs to pick the next
/// command. Null facts, specifications and evidence references are in the `--json` document, which
/// holds the same content (RT-ARCH-808).
fn print_compact_programming(document: &Value, command: &str, model: &Path) -> Result<()> {
    println!(
        "Target {command}: {}",
        document["snapshot"]["fingerprint"]
            .as_str()
            .unwrap_or("unknown")
    );
    let runtime = &document["runtime"];
    match runtime["reason"].as_str() {
        Some(reason) => println!(
            "Runtime: {} ({reason})",
            runtime["state"].as_str().unwrap_or("unknown")
        ),
        None => println!(
            "Runtime: {}",
            runtime["state"].as_str().unwrap_or("unknown")
        ),
    }
    if let Some(fields) = runtime.as_object() {
        for (name, value) in fields {
            if matches!(name.as_str(), "state" | "reason") || value.is_null() {
                continue;
            }
            println!("  {name}: {}", short_value(value));
        }
    }
    print_description_substitutes(document)?;
    let groups = document["hardware_groups"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    println!("Hardware groups: {}", groups.len());
    for group in groups {
        let kind = group["entity_kind"].as_str().unwrap_or("entity");
        let specification = group["specification"]["id"]
            .as_str()
            .unwrap_or("unknown specification");
        let state = group["specification"]["state"]
            .as_str()
            .unwrap_or("unknown");
        let facts: Vec<String> = group["facts"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, value)| !value.is_null())
            .map(|(name, value)| format!("{name}={}", short_value(value)))
            .collect();
        let state = if state == "known" {
            String::new()
        } else {
            format!(" [{state}]")
        };
        print!("  {} {kind} ({specification}{state})", group["count"]);
        if !facts.is_empty() {
            print!(": {}", facts.join(", "));
        }
        match group["example"]["label"].as_str() {
            Some(label) => println!("; for example {label}"),
            None => println!(),
        }
        let caches = cache_summary(&group["specification"]);
        if !caches.is_empty() {
            println!("    Caches per device");
            for detail in caches {
                println!("      {detail}");
            }
        }
    }
    if let Some(context) = document["caller_context"].as_object() {
        println!(
            "Caller context (supplied by the caller, unverified; {}):",
            context["sha256"].as_str().unwrap_or("no digest")
        );
        for (name, value) in context["document"].as_object().into_iter().flatten() {
            if name != "format" {
                println!("  {name}: {}", short_value(value));
            }
        }
        for contradiction in context["contradictions"].as_array().into_iter().flatten() {
            println!(
                "  contradicts the model: {} claimed {}, the model says {} ({}); the model fact stands",
                contradiction["field"].as_str().unwrap_or("field"),
                short_value(&contradiction["caller_value"]),
                short_value(&contradiction["model_value"]),
                contradiction["model_fact"].as_str().unwrap_or("model")
            );
        }
    }
    if let Some(guidance) = document["guidance"].as_object() {
        for (name, text) in guidance {
            if let Some(text) = text.as_str() {
                println!("{} guidance: {text}", name[..1].to_uppercase() + &name[1..]);
            }
        }
    }
    println!(
        "Everything, with the full specifications and source references: computwin target {command} {} --json",
        model.display()
    );
    Ok(())
}

/// A one-shot reply: the complete JSON with `--json`, otherwise the compact human form
/// (RT-ARCH-808 trial 4, finding 11), like describe, brief and guide.
fn write_one_shot_reply(
    session: &TargetSession,
    operation: &str,
    reply: &Value,
    as_json: bool,
) -> Result<()> {
    let mut output = std::io::stdout().lock();
    if as_json {
        write_reply(&mut output, reply)
    } else {
        write!(output, "{}", compact_reply(session, operation, reply))?;
        output.flush()?;
        Ok(())
    }
}

/// Cables whose endpoints, medium and length a compact `list` looks up, one query pair each.
const COMPACT_CABLE_DETAIL_LIMIT: usize = 200;

const COMPACT_JSON_HINT: &str =
    "Add --json for the complete JSON reply (source references, evidence and snapshot).";

fn entity_label(entity: &Value) -> String {
    if let Some(label) = ["path", "id"]
        .iter()
        .find_map(|key| entity.get(key).and_then(Value::as_str))
    {
        return label.to_owned();
    }
    // A part inside a device (a board, a package, a die, a trace) and its terminals are named
    // by their owning device and their place in it, at every scale (RT-ARCH-799).
    match (
        entity.get("owner_path").and_then(Value::as_str),
        entity.get("component_id").and_then(Value::as_str),
    ) {
        (Some(owner), Some(component)) => {
            let part = format!("{owner}/{component}");
            match entity.get("port").and_then(Value::as_str) {
                Some(port) => format!("{part}:{port}"),
                None => part,
            }
        }
        _ => "?".to_owned(),
    }
}

fn port_label(port: &Value) -> String {
    if let (Some(component), Some(name)) = (
        port.get("component_id").and_then(Value::as_str),
        port.get("port").and_then(Value::as_str),
    ) {
        return format!("{component}:{name}");
    }
    port.get("path")
        .and_then(Value::as_str)
        .map_or_else(|| entity_label(port), str::to_owned)
}

/// A value on one line: a string as is, anything structured as JSON cut at 100 characters
/// (`--json` has all of it).
fn scalar(value: &Value) -> String {
    let text = match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    if text.chars().count() > 100 {
        format!(
            "{}... (see --json)",
            text.chars().take(100).collect::<String>()
        )
    } else {
        text
    }
}

/// A property of an inspected entity: `value unit`, or `unknown`.
fn property_text(property: &Value) -> String {
    if property.get("state").and_then(Value::as_str) != Some("known") {
        return "unknown".into();
    }
    let value = property.get("value").map_or(String::new(), scalar);
    match property.get("unit").and_then(Value::as_str) {
        Some(unit) => format!("{value} {unit}"),
        None => value,
    }
}

/// One relation of a `connections` answer, on one line.
fn relation_line(item: &Value) -> String {
    let kind = item["kind"].as_str().unwrap_or("relation");
    let medium = item
        .get("medium")
        .and_then(Value::as_str)
        .map_or(String::new(), |medium| format!("  {medium}"));
    let id = item.get("id").and_then(Value::as_str).unwrap_or("");
    match kind {
        "fabric_link" => format!(
            "link   {} -> {}{medium}  [{id}]",
            port_label(&item["from"]),
            port_label(&item["to"])
        ),
        "physical_cable" => format!(
            "cable  {} <-> {}{medium}  [{id}]",
            port_label(&item["connector_a"]["port"]),
            port_label(&item["connector_b"]["port"])
        ),
        "fabric_binding" => format!(
            "binding  {} <- {}",
            port_label(&item["fabric_port"]),
            port_label(&item["internal"])
        ),
        // A link inside a device carries its two ends and medium as a cable does, so the
        // reply of a board trace reads as the reply of a cable.
        "internal_link" if item.get("from").is_some() && item.get("to").is_some() => format!(
            "internal_link  {} <-> {}{medium}  [{id}]",
            port_label(&item["from"]),
            port_label(&item["to"])
        ),
        _ => {
            let mut line = format!("{kind}  {id}");
            if let Some(owner) = item.get("owner_path").and_then(Value::as_str) {
                line.push_str(&format!("  {owner}"));
            }
            line
        }
    }
}

/// The lines of a `connections` answer: one per physical cable, with the fabric link it carries
/// folded in (both rows share the cable's id), and one per other relation.
fn connection_lines(items: &[Value]) -> Vec<String> {
    let id_of = |item: &Value| item.get("id").and_then(Value::as_str).map(str::to_owned);
    let cables: std::collections::BTreeSet<String> = items
        .iter()
        .filter(|item| item["kind"] == "physical_cable")
        .filter_map(id_of)
        .collect();
    let links: std::collections::BTreeSet<String> = items
        .iter()
        .filter(|item| item["kind"] == "fabric_link")
        .filter_map(id_of)
        .collect();
    // A conductor inside a device (a board trace, a bus bar, a rail) is attached to its two
    // neighbours by two rows; both rows are one line, as a cable's two ends are (RT-ARCH-799).
    let attachment = |item: &Value| -> Option<(String, bool)> {
        let id = id_of(item)?;
        if item["kind"] != "internal_link" {
            return None;
        }
        let (base, end) = id.rsplit_once("/attachment/")?;
        Some((base.to_owned(), end == "a"))
    };
    let mut halves: std::collections::BTreeMap<String, [Option<&Value>; 2]> = Default::default();
    for item in items {
        if let Some((base, is_a)) = attachment(item) {
            halves.entry(base).or_default()[usize::from(!is_a)] = Some(item);
        }
    }
    let mut folded = std::collections::BTreeSet::new();
    items
        .iter()
        .filter_map(|item| {
            if let Some((base, _)) = attachment(item) {
                if let Some([Some(a), Some(b)]) = halves.get(&base) {
                    if !folded.insert(base.clone()) {
                        return None;
                    }
                    let medium = a
                        .get("medium")
                        .and_then(Value::as_str)
                        .map_or(String::new(), |medium| format!("  {medium}"));
                    return Some(format!(
                        "internal_link  {} <-> {}{medium}  [{base}]",
                        port_label(&a["to"]),
                        port_label(&b["to"])
                    ));
                }
            }
            let id = id_of(item);
            match (item["kind"].as_str(), id) {
                // The link row of a cable that is listed itself adds nothing to its line.
                (Some("fabric_link"), Some(id)) if cables.contains(&id) => None,
                (Some("physical_cable"), Some(id)) if links.contains(&id) => {
                    Some(format!("{}  (carries a fabric link)", relation_line(item)))
                }
                _ => Some(relation_line(item)),
            }
        })
        .collect()
}

/// The endpoints, medium and length of one cable, by a `connections` and an `inspect` query.
fn cable_summary(session: &TargetSession, id: &str) -> Option<String> {
    let entity = json!({"kind":"cable","id":id});
    let connections = one_shot_query(
        session,
        "connections",
        &json!({"entity":entity,"direction":"both"}).to_string(),
    )
    .ok()?;
    let relations = connections["items"].as_array()?;
    let ends_of = |item: &Value| match item["kind"].as_str() {
        Some("physical_cable") => Some((
            format!(
                "{} <-> {}",
                port_label(&item["connector_a"]["port"]),
                port_label(&item["connector_b"]["port"])
            ),
            item["medium"].as_str().map(str::to_owned),
        )),
        Some("fabric_link") => Some((
            format!(
                "{} <-> {}",
                port_label(&item["from"]),
                port_label(&item["to"])
            ),
            item["medium"].as_str().map(str::to_owned),
        )),
        _ => None,
    };
    let (ends, medium) = relations
        .iter()
        .find(|item| item["kind"] == "physical_cable")
        .and_then(ends_of)
        .or_else(|| relations.iter().find_map(ends_of))?;
    let inspected =
        one_shot_query(session, "inspect", &json!({"entity":entity}).to_string()).ok()?;
    let properties = &inspected["detail"]["properties"];
    let medium = medium.or_else(|| properties.get("medium").map(property_text));
    let length = properties
        .get("length_m")
        .map_or_else(|| "length unknown".to_owned(), property_text);
    Some(format!(
        "{ends}  {}  {length}",
        medium.unwrap_or_else(|| "medium unknown".into())
    ))
}

/// The compact human form of a one-shot `list`, `inspect`, `connections` or `dependencies` reply.
fn compact_reply(session: &TargetSession, operation: &str, reply: &Value) -> String {
    let mut out = String::new();
    let count = |what: &str| {
        let returned = reply["returned_count"]
            .as_u64()
            .or_else(|| reply["items"].as_array().map(|items| items.len() as u64))
            .unwrap_or(0);
        match reply["total_count"].as_u64() {
            Some(total) if total != returned => format!("{returned} of {total} {what}"),
            _ => format!("{returned} {what}"),
        }
    };
    match operation {
        "validate" => {
            out.push_str(&format!(
                "Validation {} (policy {}, evidence {})\n{}\n",
                reply["verdict"].as_str().unwrap_or("unknown"),
                reply["authority"]["policy"].as_str().unwrap_or("unknown"),
                reply["authority"]["evidence_level"]
                    .as_str()
                    .unwrap_or("unknown"),
                count("check(s)")
            ));
            if let Some(reason) = reply["reason"].as_str() {
                out.push_str(&format!("  {reason}\n"));
            }
            for item in reply["items"].as_array().into_iter().flatten() {
                let status = if item["passed"] == true {
                    "PASS"
                } else {
                    item["severity"].as_str().unwrap_or("unknown")
                };
                out.push_str(&format!(
                    "  {status}  {}  {}\n",
                    scalar(&item["check_name"]),
                    scalar(&item["message"])
                ));
            }
        }
        "list" => {
            let items = reply["items"].as_array().cloned().unwrap_or_default();
            out.push_str(&format!("{}\n", count("item(s)")));
            let cables = items
                .iter()
                .filter(|item| item["entity"]["kind"] == "cable")
                .count();
            for item in &items {
                let kind = item["entity"]["kind"].as_str().unwrap_or("?");
                let mut label = item["label"]
                    .as_str()
                    .map_or_else(|| entity_label(&item["entity"]), str::to_owned);
                // A terminal's own label is its port name; the part it belongs to is what
                // tells two of them apart.
                if kind == "internal_port" {
                    let entity = &item["entity"];
                    if let (Some(owner), Some(component)) = (
                        entity["owner_path"].as_str(),
                        entity["component_id"].as_str(),
                    ) {
                        label = format!("{owner}/{component}/{label}");
                    }
                }
                let detail = if kind == "cable" && cables <= COMPACT_CABLE_DETAIL_LIMIT {
                    cable_summary(session, &entity_label(&item["entity"]))
                } else if let Some(members) = item["member_count"].as_u64() {
                    Some(format!("{members} terminal(s)"))
                } else {
                    None
                };
                match detail {
                    Some(detail) => out.push_str(&format!("{kind}  {label}  {detail}\n")),
                    None => out.push_str(&format!("{kind}  {label}\n")),
                }
            }
            if cables > COMPACT_CABLE_DETAIL_LIMIT {
                out.push_str(&format!(
                    "{cables} cables: endpoints, medium and length are shown for at most {COMPACT_CABLE_DETAIL_LIMIT}; use `target query ... connections` on one cable, or --json.\n"
                ));
            }
        }
        "inspect" => {
            let detail = &reply["detail"];
            let label = detail["label"]
                .as_str()
                .map_or_else(|| entity_label(&detail["entity"]), str::to_owned);
            out.push_str(&format!(
                "{}  {label}\n",
                detail["entity"]["kind"].as_str().unwrap_or("?")
            ));
            if let Some(properties) = detail["properties"].as_object() {
                for (name, property) in properties {
                    out.push_str(&format!("  {name}: {}\n", property_text(property)));
                }
            }
            for member in detail["members"].as_array().into_iter().flatten() {
                out.push_str(&format!("  member: {}\n", scalar(member)));
            }
            if let Some(counts) = detail["related_counts"].as_object() {
                let counts = counts
                    .iter()
                    .map(|(name, count)| format!("{count} {name}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                out.push_str(&format!("  related: {counts}\n"));
            }
        }
        "connections" => {
            let items = reply["items"].as_array().cloned().unwrap_or_default();
            let lines = connection_lines(&items);
            let returned = items.len();
            let complete = reply["total_count"]
                .as_u64()
                .map_or(true, |total| total == returned as u64);
            let heading = if !complete {
                count("relation(s)")
            } else if lines.len() == returned {
                format!("{} connection(s)", lines.len())
            } else {
                format!(
                    "{} connection(s) ({returned} relation rows: a cable and the fabric link it carries are one line; --json lists every row)",
                    lines.len()
                )
            };
            out.push_str(&format!("{}: {heading}\n", entity_label(&reply["entity"])));
            for line in lines {
                out.push_str(&format!("  {line}\n"));
            }
        }
        _ => {
            out.push_str(&format!("{}\n", count("item(s)")));
            for item in reply["items"].as_array().into_iter().flatten() {
                let mut line = format!(
                    "  {}  {}",
                    item["kind"].as_str().unwrap_or("?"),
                    item["uri"]
                        .as_str()
                        .map_or_else(|| item.to_string(), str::to_owned)
                );
                if let Some(roles) = item["roles"].as_array() {
                    let roles = roles.iter().map(scalar).collect::<Vec<_>>().join(",");
                    line.push_str(&format!("  ({roles})"));
                }
                out.push_str(&format!("{line}\n"));
            }
        }
    }
    if reply.get("caller_context").is_some() {
        out.push_str("caller_context: supplied by the caller, unverified; shown in --json.\n");
    }
    out.push_str(COMPACT_JSON_HINT);
    out.push('\n');
    out
}

fn log_export_size(kind: &str, bytes: u64) {
    eprintln!("target {kind}_bytes={bytes}");
}

#[allow(dead_code)]
fn riscv_runtime_guidance(profile: &Value, contract: &Value, cuts_sha256: Option<&str>) -> Value {
    let run = if cuts_sha256.is_some() {
        "python3 examples/workloads/riscv-life/run.py --capture /tmp/life-capture.json --firmware /tmp/life-firmware --generations 3 --declared-cuts CUTS_FILE --output /tmp/life-result.json"
    } else {
        "python3 examples/workloads/riscv-life/run.py --capture /tmp/life-capture.json --firmware /tmp/life-firmware --generations 3 --output /tmp/life-result.json"
    };
    let generic_run = if cuts_sha256.is_some() {
        "PYTHONPATH=python/computwin_topology/src python3 examples/workloads/riscv-life/run_generic.py --model MODEL --computwin COMPUTWIN --owner OWNER --component COMPONENT --firmware FIRMWARE_DIR --reads READS_JSON --instruction-budget INSTRUCTIONS --declared-cuts CUTS_FILE --output /tmp/generic-result.json"
    } else {
        "PYTHONPATH=python/computwin_topology/src python3 examples/workloads/riscv-life/run_generic.py --model MODEL --computwin COMPUTWIN --owner OWNER --component COMPONENT --firmware FIRMWARE_DIR --reads READS_JSON --instruction-budget INSTRUCTIONS --output /tmp/generic-result.json"
    };
    json!({
        "contract": "riscv-hall-life-v1",
        "provenance": {
            "profile_sha256": format!("sha256:{:x}", Sha256::digest(include_bytes!("../runtime/hall_execution_profile.json"))),
            "chip_contract_sha256": profile["chip_contract_sha256"],
            "source_repository": contract["source_repository"],
            "source_revision": contract["source_revision"],
            "declared_cuts_sha256": cuts_sha256,
        },
        "execution": {
            "backend": "computwin-rv32-functional-v1",
            "isa": contract["cpu"]["isa"],
            "abi": contract["cpu"]["abi"],
            "byte_order": contract["cpu"]["byte_order"],
            "shape": contract["shape"],
            "registers": contract["cpu"]["registers"],
            "completion": contract["completion"],
            "mesh": contract["mesh"],
        },
        "memory": {
            "bank_bytes": contract["memory"]["bank_bytes"],
            "base": contract["memory"]["base"],
            "limit_exclusive": contract["memory"]["limit_exclusive"],
            "bank_layout": "Core n uses bank base n * bank_bytes, reset PC at that base and stack top at base + bank_bytes.",
            "host_bank_access": contract["memory"]["host_bank_access"],
            "host_coherent": contract["memory"]["host_coherent"],
            "remote_access": contract["memory"]["remote_access"],
        },
        "communication": profile["transport_semantics"],
        "commands": {
            "context": "Run from a CompuTwin source checkout; install Python and the documented RISC-V LLVM tools. Use fresh output paths. Replace MODEL and COMPUTWIN with the model and CLI paths; when present, replace CUTS_FILE with the same cut declaration whose digest is listed above.",
            "build_firmware": "python3 examples/workloads/riscv-life/build_firmware.py --output /tmp/life-firmware",
            "capture": "PYTHONPATH=python/computwin_topology/src python3 examples/workloads/riscv-life/cli_capture.py --model MODEL --computwin COMPUTWIN --output /tmp/life-capture.json",
            "run": run,
            "generic_guide": "examples/workloads/riscv-life/GENERIC.md",
            "generic_run": generic_run,
        },
        "limitations": [
            "Functional demo execution and host-mediated halo transport; no physical hardware execution or cycle timing is established.",
            "The modeled adapter and hall geometry are authored demo choices; PCIe endpoint, electrical rate and physical bandwidth are unknown."
        ]
    })
}

/// Chip-contract format; its version is always 1.
const CHIP_CONTRACT_FORMAT: &str = "computwin-riscv-chip-contract";
const CHIP_CONTRACT_VERSION: u64 = 1;

fn chip_contract_identity(contract: &Value) -> Option<(&str, u64)> {
    Some((contract["format"].as_str()?, contract["version"].as_u64()?))
}

fn validate_runtime_chip_contract(profile: &Value, bytes: &[u8]) -> Result<Value> {
    let digest = format!("sha256:{:x}", Sha256::digest(bytes));
    ensure!(
        profile["chip_contract_sha256"].as_str() == Some(digest.as_str()),
        "chip contract digest mismatch"
    );
    let contract: Value = serde_json::from_slice(bytes)?;
    let (format, version) = chip_contract_identity(&contract).unwrap_or(("", 0));
    fabric_model::format_id::admit_format(
        "chip contract",
        &format!("{format} version {version}"),
        &format!("{CHIP_CONTRACT_FORMAT} version {CHIP_CONTRACT_VERSION}"),
    )
    .map_err(anyhow::Error::msg)?;
    ensure!(
        contract["source_revision"].as_str().is_some()
            && contract["source_revision"] == profile["source_revision"],
        "chip contract source revision mismatch"
    );
    ensure!(
        contract["shape"]["cores"].as_u64().is_some()
            && contract["shape"]["cores"] == profile["shape"]["cores"]
            && contract["shape"]["nx"] == profile["shape"]["x"]
            && contract["shape"]["ny"] == profile["shape"]["y"]
            && contract["memory"]["bank_bytes"] == profile["bank_bytes"],
        "chip contract and execution profile disagree"
    );
    Ok(contract)
}

fn validate_hall_profile_groups(groups: &[Value]) -> Result<()> {
    let raw = include_bytes!("../runtime/hall_execution_profile.json");
    ensure!(
        format!("{:x}", Sha256::digest(raw))
            == "f184b98ad643afe8a14c15c1208b861c9872feb04f6daf7f40389f6404c06396",
        "unsupported hall execution profile"
    );
    let profile: Value = serde_json::from_slice(raw)?;
    for group in groups {
        let specification = &group["specification"];
        let id = specification["id"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("unknown target specification"))?;
        let expected = profile["specifications"]
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("unsupported target specification: {id}"))?;
        // A stand-in specification substitutes for a real part, so the
        // pinned runtime profile cannot be matched against it.
        ensure!(
            specification["state"] == "known",
            "target specification {id} is {}, not known",
            specification["state"]
        );
        ensure!(
            specification["sha256"] == expected["sha256"]
                && specification["definition"] == expected["definition"],
            "target specification does not match hall runtime profile: {id}"
        );
    }
    Ok(())
}

/// Resolve the explicit package ingress alias and its host-link attachment.
/// This does not validate the other end of the adapter or hall connectivity.
#[allow(dead_code)]
fn validate_riscv_chip_anchor<'a>(
    roles: &HallRoles,
    topology: &'a fabric_model::internal_topology::TopologyTemplate,
    chip: &str,
) -> Result<&'a str> {
    use fabric_model::internal_topology::TopologyEndpoint;
    let matches_ingress = |endpoint: &TopologyEndpoint, component: &str| {
        endpoint.component == component && endpoint.port.as_deref() == Some("ingress")
    };
    let mut anchor = None;
    for link in topology
        .links
        .iter()
        .filter(|link| link.medium == "interface_export")
    {
        let peer = if matches_ingress(&link.from, chip) {
            Some(&link.to)
        } else if matches_ingress(&link.to, chip) {
            Some(&link.from)
        } else {
            None
        };
        if let Some(peer) = peer {
            ensure!(
                link.bidirectional && peer.port.as_deref() == Some("ingress") && anchor.is_none(),
                "invalid or duplicate chip ingress export"
            );
            let core = topology
                .components
                .iter()
                .find(|c| c.id == peer.component)
                .ok_or_else(|| anyhow::anyhow!("missing ingress core"))?;
            ensure!(
                roles.fills("core", core) && core.parent_component.as_deref() == Some(chip),
                "invalid ingress core"
            );
            anchor = Some(core.id.as_str());
        }
    }
    let anchor = anchor.ok_or_else(|| anyhow::anyhow!("missing chip ingress export"))?;
    let mut attachment_count = 0;
    for link in topology
        .links
        .iter()
        .filter(|link| link.medium != "interface_export")
    {
        let peer = if matches_ingress(&link.from, anchor) {
            Some(&link.to)
        } else if matches_ingress(&link.to, anchor) {
            Some(&link.from)
        } else {
            None
        };
        if let Some(peer) = peer {
            attachment_count += 1;
            let adapter = topology
                .components
                .iter()
                .find(|c| c.id == peer.component)
                .ok_or_else(|| anyhow::anyhow!("missing host link"))?;
            ensure!(
                link.bidirectional
                    && roles.fills("host_link", adapter)
                    && matches!(peer.port.as_deref(), Some("a" | "b")),
                "invalid host-link attachment"
            );
        }
    }
    ensure!(
        attachment_count == 1,
        "missing or ambiguous host-link attachment"
    );
    Ok(anchor)
}

/// Validate one chip's local banks and directional mesh. The caller must still
/// verify the anchor, specification profile, adapter and hall connections.
#[allow(dead_code)]
fn validate_riscv_chip_topology(
    roles: &HallRoles,
    topology: &fabric_model::internal_topology::TopologyTemplate,
    chip: &str,
    anchor: &str,
) -> Result<()> {
    use std::collections::{BTreeMap, BTreeSet, VecDeque};
    let components: BTreeMap<_, _> = topology
        .components
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    ensure!(
        components.len() == topology.components.len(),
        "duplicate component"
    );
    let package = components
        .get(chip)
        .ok_or_else(|| anyhow::anyhow!("missing chip"))?;
    ensure!(
        roles.fills("chip", package) && package.core_count == Some(roles.cores as u64),
        "unsupported chip"
    );
    let children: Vec<_> = topology
        .components
        .iter()
        .filter(|c| c.parent_component.as_deref() == Some(chip))
        .collect();
    for child in &children {
        ensure!(
            ["core", "bank", "bank_link", "mesh_link"]
                .into_iter()
                .any(|role| roles.fills(role, child)),
            "unsupported or contradictory chip component kind"
        );
    }
    let cores: BTreeSet<_> = children
        .iter()
        .filter(|c| c.specification_id.as_deref() == Some(roles.spec("core")))
        .map(|c| c.id.as_str())
        .collect();
    let banks: BTreeSet<_> = children
        .iter()
        .filter(|c| {
            c.specification_id.as_deref() == Some(roles.spec("bank"))
                && c.capacity_bytes == Some(roles.bank_bytes)
        })
        .map(|c| c.id.as_str())
        .collect();
    ensure!(
        cores.len() == roles.cores && banks.len() == roles.cores && cores.contains(anchor),
        "incomplete core or bank population"
    );
    let local_links: BTreeSet<_> = children
        .iter()
        .filter(|c| c.kind == fabric_model::internal_topology::ComponentKind::InternalLink)
        .map(|c| c.id.as_str())
        .collect();
    let mut attachments: BTreeMap<&str, BTreeMap<&str, (&str, &str)>> = BTreeMap::new();
    for link in &topology.links {
        let a = &link.from;
        let b = &link.to;
        let (local, peer) = if local_links.contains(a.component.as_str()) {
            (a, b)
        } else if local_links.contains(b.component.as_str()) {
            (b, a)
        } else {
            continue;
        };
        ensure!(link.bidirectional, "directed chip link");
        let port = local
            .port
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("missing link terminal"))?;
        let peer_port = peer
            .port
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("missing endpoint terminal"))?;
        ensure!(
            matches!(port, "a" | "b")
                && attachments
                    .entry(&local.component)
                    .or_default()
                    .insert(port, (&peer.component, peer_port))
                    .is_none(),
            "duplicate link terminal"
        );
    }
    let mut mapped = BTreeSet::new();
    let mut used_banks = BTreeSet::new();
    let mut adjacent: BTreeMap<(&str, &str), &str> = BTreeMap::new();
    for component in children
        .iter()
        .filter(|c| c.kind == fabric_model::internal_topology::ComponentKind::InternalLink)
    {
        let ends = attachments
            .get(component.id.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing chip link"))?;
        ensure!(ends.len() == 2, "incomplete chip link");
        let mut a = ends["a"];
        let mut b = ends["b"];
        let link_role = roles
            .role_of_spec(component.specification_id.as_deref())
            .map(|(name, _)| name);
        match link_role {
            Some("bank_link") => {
                if banks.contains(a.0) {
                    std::mem::swap(&mut a, &mut b);
                }
                ensure!(
                    cores.contains(a.0)
                        && banks.contains(b.0)
                        && a.1 == "memory"
                        && b.1 == "memory"
                        && mapped.insert(a.0)
                        && used_banks.insert(b.0),
                    "invalid bank mapping"
                );
            }
            Some("mesh_link") => {
                ensure!(
                    cores.contains(a.0)
                        && cores.contains(b.0)
                        && matches!(
                            (a.1, b.1),
                            ("east", "west")
                                | ("west", "east")
                                | ("north", "south")
                                | ("south", "north")
                        ),
                    "invalid mesh link"
                );
                ensure!(
                    adjacent.insert(a, b.0).is_none() && adjacent.insert(b, a.0).is_none(),
                    "duplicate mesh attachment"
                );
            }
            _ => anyhow::bail!("unsupported chip-local link"),
        }
    }
    ensure!(
        mapped == cores && used_banks == banks,
        "incomplete bank mapping"
    );
    let mut coords = BTreeMap::from([(anchor, (0i32, 0i32))]);
    let mut queue = VecDeque::from([anchor]);
    while let Some(core) = queue.pop_front() {
        let (x, y) = coords[core];
        for (direction, dx, dy) in [
            ("east", 1, 0),
            ("west", -1, 0),
            ("north", 0, 1),
            ("south", 0, -1),
        ] {
            let next = (x + dx, y + dy);
            let inside = (0..16).contains(&next.0) && (0..8).contains(&next.1);
            let peer = adjacent.get(&(core, direction)).copied();
            ensure!(peer.is_some() == inside, "missing or extra mesh attachment");
            if let Some(peer) = peer {
                if let Some(previous) = coords.get(peer) {
                    ensure!(*previous == next, "inconsistent mesh coordinates");
                } else {
                    coords.insert(peer, next);
                    queue.push_back(peer);
                }
            }
        }
    }
    ensure!(
        coords.len() == cores.len()
            && coords.values().copied().collect::<BTreeSet<_>>().len() == 128,
        "incomplete mesh coverage"
    );
    Ok(())
}

/// Validate the named demo adapter population and exact board-local links.
/// Fabric binding and hall reachability are checked separately.
#[allow(dead_code)]
fn validate_riscv_board_adapters(
    roles: &HallRoles,
    topology: &fabric_model::internal_topology::TopologyTemplate,
    board: &str,
) -> Result<()> {
    use std::collections::{BTreeMap, BTreeSet};
    let all: BTreeMap<_, _> = topology
        .components
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    ensure!(
        all.len() == topology.components.len(),
        "duplicate component"
    );
    let parent = all
        .get(board)
        .ok_or_else(|| anyhow::anyhow!("missing board"))?;
    ensure!(
        roles.fills("board", parent) && parent.parent_component.is_none(),
        "invalid execution board"
    );
    let children: Vec<_> = topology
        .components
        .iter()
        .filter(|c| c.parent_component.as_deref() == Some(board))
        .collect();
    let by_spec = |id: &str| -> Vec<_> {
        children
            .iter()
            .copied()
            .filter(|c| c.specification_id.as_deref() == Some(id))
            .collect()
    };
    let chips = by_spec(roles.spec("chip"));
    let bridges = by_spec(roles.spec("bridge"));
    let roots = by_spec(roles.spec("root"));
    let nics = by_spec(roles.spec("nic"));
    let hosts = by_spec(roles.spec("host_link"));
    let pcie = by_spec(roles.spec("pcie_link"));
    ensure!(
        (1..=2).contains(&chips.len())
            && bridges.len() == chips.len()
            && hosts.len() == chips.len()
            && roots.len() == 1
            && nics.len() == 1
            && pcie.len() == chips.len() + 1,
        "incomplete board adapter population"
    );
    for c in &children {
        ensure!(
            ["chip", "bridge", "root", "nic", "host_link", "pcie_link"]
                .into_iter()
                .any(|role| roles.fills(role, c)),
            "unsupported or contradictory board component"
        );
    }
    let link_ids: BTreeSet<_> = hosts
        .iter()
        .chain(pcie.iter())
        .map(|c| c.id.as_str())
        .collect();
    let mut attachments: BTreeMap<&str, BTreeMap<&str, (&str, &str)>> = BTreeMap::new();
    for link in &topology.links {
        let (local, peer) = if link_ids.contains(link.from.component.as_str()) {
            (&link.from, &link.to)
        } else if link_ids.contains(link.to.component.as_str()) {
            (&link.to, &link.from)
        } else {
            continue;
        };
        ensure!(link.bidirectional, "directed board link");
        let terminal = local
            .port
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("missing board link terminal"))?;
        let peer_terminal = peer
            .port
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("missing board peer terminal"))?;
        ensure!(
            matches!(terminal, "a" | "b")
                && attachments
                    .entry(&local.component)
                    .or_default()
                    .insert(terminal, (&peer.component, peer_terminal))
                    .is_none(),
            "duplicate board link terminal"
        );
    }
    let root = roots[0].id.as_str();
    let nic = nics[0].id.as_str();
    let bridge_ids: BTreeSet<_> = bridges.iter().map(|c| c.id.as_str()).collect();
    let chip_ids: BTreeSet<_> = chips.iter().map(|c| c.id.as_str()).collect();
    let mut host_bridges = BTreeSet::new();
    let mut host_chips = BTreeSet::new();
    for link in hosts {
        let ends = attachments
            .get(link.id.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing host link"))?;
        ensure!(ends.len() == 2, "incomplete host link");
        let mut a = ends["a"];
        let mut b = ends["b"];
        if !bridge_ids.contains(a.0) {
            std::mem::swap(&mut a, &mut b);
        }
        let core = all
            .get(b.0)
            .ok_or_else(|| anyhow::anyhow!("missing host ingress core"))?;
        let chip = core
            .parent_component
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("missing chip owner"))?;
        ensure!(
            bridge_ids.contains(a.0)
                && a.1 == "host"
                && b.1 == "ingress"
                && roles.fills("core", core)
                && chip_ids.contains(chip)
                && host_bridges.insert(a.0)
                && host_chips.insert(chip),
            "invalid host adapter attachment"
        );
    }
    ensure!(
        host_bridges == bridge_ids && host_chips == chip_ids,
        "incomplete host adapter mapping"
    );
    let mut pcie_bridges = BTreeSet::new();
    let mut root_ports = BTreeSet::new();
    let mut nic_seen = false;
    for link in pcie {
        let ends = attachments
            .get(link.id.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing PCIe link"))?;
        ensure!(ends.len() == 2, "incomplete PCIe link");
        let mut a = ends["a"];
        let mut b = ends["b"];
        if a.0 != root {
            std::mem::swap(&mut a, &mut b);
        }
        ensure!(
            a.0 == root && root_ports.insert(a.1),
            "invalid or duplicate root attachment"
        );
        if a.1 == "nic" {
            ensure!(b == (nic, "pcie") && !nic_seen, "invalid NIC attachment");
            nic_seen = true;
        } else {
            ensure!(
                matches!(a.1, "chip0" | "chip1")
                    && b.1 == "pcie"
                    && bridge_ids.contains(b.0)
                    && pcie_bridges.insert(b.0),
                "invalid bridge attachment"
            );
        }
    }
    ensure!(
        nic_seen && pcie_bridges == bridge_ids,
        "incomplete PCIe adapter mapping"
    );
    Ok(())
}

/// Require the declared board-to-NIC export and an exact owned fabric port.
#[allow(dead_code)]
fn validate_riscv_fabric_binding(
    roles: &HallRoles,
    topology: &fabric_model::internal_topology::TopologyTemplate,
    bindings: &[fabric_model::internal_topology::FabricBinding],
    board: &str,
    device_ports: &[String],
) -> Result<String> {
    use fabric_model::internal_topology::TopologyEndpoint;
    let is_port = |endpoint: &TopologyEndpoint, component: &str, port: &str| {
        endpoint.component == component && endpoint.port.as_deref() == Some(port)
    };
    let nics: Vec<_> = topology
        .components
        .iter()
        .filter(|component| {
            component.parent_component.as_deref() == Some(board) && roles.fills("nic", component)
        })
        .collect();
    ensure!(nics.len() == 1, "missing or ambiguous board NIC");
    let nic = nics[0].id.as_str();
    let exports: Vec<_> = topology
        .links
        .iter()
        .filter(|link| link.medium == "interface_export" && is_port(&link.from, board, "network0"))
        .collect();
    ensure!(
        exports.len() == 1 && exports[0].bidirectional && is_port(&exports[0].to, nic, "network0"),
        "invalid board NIC export"
    );
    ensure!(
        bindings.len() == 1
            && is_port(&bindings[0].endpoint, nic, "network0")
            && device_ports
                .iter()
                .filter(|port| **port == bindings[0].fabric_port_path)
                .count()
                == 1,
        "invalid or unowned NIC fabric binding"
    );
    Ok(bindings[0].fabric_port_path.clone())
}

/// Check logical leaf/spine incidence over already admitted owners and ports.
/// This does not validate hierarchy, port ordinals or physical cable identity.
#[allow(dead_code)]
fn validate_leaf_spine_incidence<'a>(
    locations: &std::collections::BTreeMap<&'a str, (&'a str, &'a str)>,
    edges: &[((&'a str, &'a str), (&'a str, &'a str))],
) -> Result<()> {
    validate_leaf_spine_incidence_with_cuts(locations, edges, &[])
}

/// Validate declared absent links separately from the surviving fabric.
fn validate_leaf_spine_incidence_with_cuts<'a>(
    locations: &std::collections::BTreeMap<&'a str, (&'a str, &'a str)>,
    edges: &[((&'a str, &'a str), (&'a str, &'a str))],
    cuts: &[((&'a str, &'a str), (&'a str, &'a str))],
) -> Result<()> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut seen_ports = BTreeSet::new();
    let mut compute_incidence = BTreeMap::<&str, usize>::new();
    let mut pairs = BTreeSet::new();
    let mut active = BTreeSet::new();
    let leaves: BTreeSet<_> = locations
        .iter()
        .filter_map(|(&id, &(role, _))| (role == "leaf").then_some(id))
        .collect();
    let spines: BTreeSet<_> = locations
        .iter()
        .filter_map(|(&id, &(role, _))| (role == "spine").then_some(id))
        .collect();
    let compute: BTreeSet<_> = locations
        .iter()
        .filter_map(|(&id, &(role, _))| (role == "compute").then_some(id))
        .collect();
    ensure!(
        !compute.is_empty()
            && !leaves.is_empty()
            && !spines.is_empty()
            && compute.len() + leaves.len() + spines.len() == locations.len(),
        "unsupported hall roles"
    );
    for (&(mut a, mut b), is_cut) in edges
        .iter()
        .map(|edge| (edge, false))
        .chain(cuts.iter().map(|edge| (edge, true)))
    {
        ensure!(
            a != b && seen_ports.insert(a) && seen_ports.insert(b),
            "duplicate hall port attachment"
        );
        let mut a_role = *locations
            .get(a.0)
            .ok_or_else(|| anyhow::anyhow!("unknown hall endpoint"))?;
        let mut b_role = *locations
            .get(b.0)
            .ok_or_else(|| anyhow::anyhow!("unknown hall endpoint"))?;
        if a_role.0 == "leaf" && b_role.0 == "compute" || a_role.0 == "spine" && b_role.0 == "leaf"
        {
            std::mem::swap(&mut a, &mut b);
            std::mem::swap(&mut a_role, &mut b_role);
        }
        match (a_role.0, b_role.0) {
            ("compute", "leaf") => {
                ensure!(!is_cut, "compute cable cuts are unsupported");
                ensure!(a_role.1 == b_role.1, "compute attachment crosses rows");
                *compute_incidence.entry(a.0).or_default() += 1;
            }
            ("leaf", "spine") => {
                ensure!(pairs.insert((a.0, b.0)), "duplicate leaf-spine pair");
                if !is_cut {
                    active.insert((a.0, b.0));
                }
            }
            _ => anyhow::bail!("unsupported hall fabric connection"),
        }
    }
    ensure!(
        compute
            .iter()
            .all(|id| compute_incidence.get(id) == Some(&1)),
        "incomplete compute-to-leaf incidence"
    );
    ensure!(
        leaves
            .iter()
            .all(|leaf| spines.iter().all(|spine| pairs.contains(&(*leaf, *spine)))),
        "incomplete leaf-spine incidence"
    );
    validate_hall_surviving_spines(&leaves, &spines, &active)
}

fn validate_hall_surviving_spines(
    leaves: &std::collections::BTreeSet<&str>,
    spines: &std::collections::BTreeSet<&str>,
    active: &std::collections::BTreeSet<(&str, &str)>,
) -> Result<()> {
    for leaf in leaves {
        ensure!(
            spines.iter().any(|spine| active.contains(&(*leaf, *spine))),
            "leaf has no surviving spine"
        );
        for other in leaves {
            ensure!(
                spines
                    .iter()
                    .any(|spine| active.contains(&(*leaf, *spine))
                        && active.contains(&(*other, *spine))),
                "leaves lack a surviving shared spine"
            );
        }
    }
    Ok(())
}

type HallEdge<'a> = ((&'a str, &'a str), (&'a str, &'a str));
type DeclaredCut = [[String; 4]; 2];

/// The description's stand-in and omission summaries, then its power
/// budgets and accepted isolation findings, rendered exactly as `validate`
/// does.
fn print_description_substitutes(description: &Value) -> Result<()> {
    if let Some(summary) = description.get("stand_ins") {
        let summary: fabric_model::stand_ins::StandInSummary =
            serde_json::from_value(summary.clone())?;
        for line in summary.lines() {
            println!("{line}");
        }
    }
    if let Some(summary) = description.get("omissions") {
        let summary: fabric_model::omissions::OmissionSummary =
            serde_json::from_value(summary.clone())?;
        for line in summary.lines() {
            println!("{line}");
        }
    }
    if let Some(budgets) = description.get("power_budgets") {
        let budgets: Vec<fabric_model::power::PowerBudgetDisclosure> =
            serde_json::from_value(budgets.clone())?;
        for line in fabric_model::power::lines(&budgets) {
            println!("{line}");
        }
    }
    if let Some(findings) = description.get("isolation_findings") {
        let findings: Vec<fabric_model::isolation::IsolationFinding> =
            serde_json::from_value(findings.clone())?;
        for line in fabric_model::isolation::lines(&findings) {
            println!("{line}");
        }
    }
    Ok(())
}

fn parse_declared_cuts(bytes: &[u8]) -> Result<Vec<DeclaredCut>> {
    use std::collections::BTreeSet;
    let cuts: Vec<DeclaredCut> = serde_json::from_slice(bytes)?;
    let mut seen = BTreeSet::new();
    for cut in &cuts {
        for endpoint in cut {
            ensure!(
                endpoint[0] == "fabric"
                    && endpoint[2] == "ports"
                    && !endpoint[1].is_empty()
                    && !endpoint[3].is_empty(),
                "invalid declared cut endpoint"
            );
        }
        ensure!(cut[0] != cut[1], "declared cut has identical endpoints");
        let pair = if cut[0] < cut[1] {
            (&cut[0], &cut[1])
        } else {
            (&cut[1], &cut[0])
        };
        ensure!(seen.insert(pair), "duplicate declared cut");
    }
    Ok(cuts)
}

/// Resolve every declared cut endpoint from the sealed model and reject endpoints already
/// occupied by a live logical link or another cut. Topology-wide incidence is checked separately.
fn validate_saved_hall_cut_ports(session: &TargetSession, cuts: &[DeclaredCut]) -> Result<()> {
    let mut seen = std::collections::BTreeSet::new();
    let mut occupied = false;
    for endpoint in cuts.iter().flatten() {
        let owner = endpoint[1].as_str();
        let port = endpoint[3].as_str();
        let links = session
            .term_fabric_port_links(owner, port, Cancellation::default())?
            .context("declared cut port ownership mismatch")?;
        occupied |= !seen.insert((owner, port))
            || links
                .iter()
                .any(|link| link.from_port == port || link.to_port == port);
    }
    ensure!(!occupied, "duplicate hall port attachment");
    Ok(())
}

const HALL_COMPUTE_RACKS_PER_ROW: usize = 8;

fn validate_hall_compute_row_count(count: u128) -> Result<()> {
    ensure!(matches!(count, 2..=4), "invalid hall scope");
    Ok(())
}

fn validate_hall_leaf_count(expected: &mut Option<usize>, count: usize) -> Result<()> {
    ensure!(
        matches!(count, 1 | 2 | 4) && expected.is_none_or(|leaves| leaves == count),
        "inconsistent row leaves"
    );
    *expected = Some(count);
    Ok(())
}

fn validate_hall_rack_factors(
    expected: &mut Option<(usize, usize)>,
    mut boards_per_tray: impl ExactSizeIterator<Item = usize>,
) -> Result<()> {
    let trays = boards_per_tray.len();
    let boards = boards_per_tray
        .next()
        .context("uneven tray board population")?;
    ensure!(
        boards_per_tray.all(|count| count == boards),
        "uneven tray board population"
    );
    ensure!(
        matches!(trays, 1 | 2) && matches!(boards, 1 | 2),
        "unsupported tray or board population"
    );
    let factor = (trays, boards);
    ensure!(
        expected.is_none_or(|expected| expected == factor),
        "inconsistent rack population"
    );
    *expected = Some(factor);
    Ok(())
}

/// Validate the hall's modeled placement without assigning physical facts.
#[allow(dead_code)]
fn validate_hall_hierarchy(devices: &[HallPlacement]) -> Result<()> {
    use std::collections::{BTreeMap, BTreeSet};
    ensure!(!devices.is_empty(), "empty hall");
    let mut owners = BTreeSet::new();
    let mut datacenters = BTreeSet::new();
    let mut halls = BTreeSet::new();
    let mut rack_roles = BTreeMap::<&str, (&str, &str, usize)>::new();
    let mut tray_racks = BTreeMap::<&str, &str>::new();
    let mut row_racks = BTreeMap::<&str, BTreeSet<&str>>::new();
    let mut row_leaves = BTreeMap::<&str, usize>::new();
    let mut row_spines = BTreeMap::<&str, usize>::new();
    let mut rack_trays = BTreeMap::<&str, BTreeMap<&str, usize>>::new();
    for device in devices {
        let (owner, role, dc, hall, row, rack) = (
            device.owner.as_str(),
            device.role.as_str(),
            device.datacenter.as_str(),
            device.hall.as_str(),
            device.row.as_str(),
            device.rack.as_str(),
        );
        ensure!(
            !owner.is_empty()
                && !dc.is_empty()
                && !hall.is_empty()
                && !row.is_empty()
                && !rack.is_empty()
                && owners.insert(owner),
            "invalid or duplicate hall owner"
        );
        datacenters.insert(dc);
        halls.insert(hall);
        let entry = rack_roles.entry(rack).or_insert((row, role, 0));
        ensure!(
            entry.0 == row && entry.1 == role,
            "mixed rack roles or ownership"
        );
        entry.2 += 1;
        match role {
            "compute" => {
                let tray = device
                    .tray
                    .as_deref()
                    .filter(|tray| !tray.is_empty())
                    .ok_or_else(|| anyhow::anyhow!("compute has no tray"))?;
                if let Some(previous) = tray_racks.insert(tray, rack) {
                    ensure!(previous == rack, "tray crosses rack ownership");
                }
                row_racks.entry(row).or_default().insert(rack);
                *rack_trays.entry(rack).or_default().entry(tray).or_default() += 1;
            }
            "leaf" => {
                ensure!(device.tray.is_none(), "leaf in compute tray");
                *row_leaves.entry(row).or_default() += 1;
            }
            "spine" => {
                ensure!(device.tray.is_none(), "spine in compute tray");
                *row_spines.entry(row).or_default() += 1;
            }
            _ => anyhow::bail!("unsupported hall role"),
        }
    }
    ensure!(
        datacenters.len() == 1 && halls.len() == 1,
        "invalid hall scope"
    );
    validate_hall_compute_row_count(row_racks.len() as u128)?;
    ensure!(
        rack_roles
            .values()
            .all(|(_, role, count)| *role == "compute" || *count == 1),
        "switches share a rack"
    );
    let mut leaf_count = None;
    let mut factors = None;
    for (&row, racks) in &row_racks {
        ensure!(
            racks.len() == HALL_COMPUTE_RACKS_PER_ROW && !row_spines.contains_key(row),
            "invalid compute row rack population"
        );
        let leaves = row_leaves.get(row).copied().unwrap_or(0);
        validate_hall_leaf_count(&mut leaf_count, leaves)?;
        for rack in racks {
            validate_hall_rack_factors(&mut factors, rack_trays[rack].values().copied())?;
        }
    }
    ensure!(
        row_leaves.keys().all(|row| row_racks.contains_key(row)),
        "leaf outside compute row"
    );
    ensure!(
        row_spines.len() == 1
            && matches!(row_spines.values().next(), Some(1 | 2 | 4))
            && row_spines
                .keys()
                .all(|row| !row_racks.contains_key(row) && !row_leaves.contains_key(row)),
        "invalid spine row"
    );
    Ok(())
}

fn hall_ancestry_kinds(role: &str) -> Result<&'static [fabric_model::schema::NodeKind]> {
    use fabric_model::schema::NodeKind;
    Ok(match role {
        "compute" => &[
            NodeKind::Compute,
            NodeKind::Tray,
            NodeKind::Rack,
            NodeKind::Row,
            NodeKind::Hall,
            NodeKind::Datacenter,
        ],
        "leaf" | "spine" => &[
            NodeKind::Switch,
            NodeKind::Rack,
            NodeKind::Row,
            NodeKind::Hall,
            NodeKind::Datacenter,
        ],
        _ => anyhow::bail!("unsupported hall role"),
    })
}

/// Check the complete typed owner-to-datacenter chain without parsing paths.
#[cfg(test)]
fn validate_hall_ancestry(
    hierarchy: &fabric_model::GraphHierarchyIndex<'_>,
    owner: &str,
    role: &str,
) -> Result<()> {
    let kinds = hall_ancestry_kinds(role)?;
    let mut current = Some(owner);
    for kind in kinds {
        let path = current.ok_or_else(|| anyhow::anyhow!("incomplete hall ancestry"))?;
        let node = hierarchy.node(path).map_err(anyhow::Error::msg)?;
        ensure!(&node.kind == kind, "unsupported hall ancestry order");
        current = node.parent_path.as_deref();
    }
    ensure!(current.is_none(), "hall ancestry extends beyond datacenter");
    Ok(())
}

/// Check the direct typed hierarchy edges a term owns throughout the cell tree.
/// Each memo entry represents a term reached with one sequence of ancestor kinds.
fn validate_saved_hall_ancestry(model: &fabric_model::normalized::Model) -> Result<u128> {
    use fabric_model::{
        normalized::{Model, RowKey, Table, TermKey, REL},
        schema::NodeKind,
    };
    use std::collections::{BTreeMap, BTreeSet};

    fn rows(model: &Model, term: TermKey, table: Table) -> impl Iterator<Item = &Value> {
        model
            .rows
            .range(
                RowKey {
                    term,
                    table,
                    key: String::new(),
                }..,
            )
            .take_while(move |(key, _)| key.term == term && key.table == table)
            .map(|(_, value)| value)
    }

    type Memo = BTreeMap<TermKey, Vec<(Vec<NodeKind>, u128)>>;

    fn visit(
        model: &Model,
        term: TermKey,
        ancestors: &[NodeKind],
        memo: &mut Memo,
    ) -> Result<u128> {
        if let Some((_, count)) = memo
            .get(&term)
            .and_then(|entries| entries.iter().find(|(kinds, _)| kinds == ancestors))
        {
            return Ok(*count);
        }
        let rel = REL.to_string();
        let prefix = format!("{REL}/");
        let cells = model.cells_of(term);
        let cell_names: BTreeSet<_> = cells.iter().map(|cell| cell.name.as_str()).collect();
        let mut child_kinds = BTreeMap::new();
        for row in rows(model, term, Table::GraphHierarchy) {
            let path = row["path"]
                .as_str()
                .context("missing saved hall hierarchy path")?;
            let kind: NodeKind = serde_json::from_value(row["kind"].clone())?;
            let name = if term == model.root && row["parent_path"].is_null() {
                ensure!(
                    kind == NodeKind::Datacenter,
                    "unsupported hall ancestry order"
                );
                path
            } else {
                ensure!(
                    !ancestors.is_empty() && row["parent_path"].as_str() == Some(&rel),
                    "unsupported saved hall ancestry parent"
                );
                path.strip_prefix(&prefix)
                    .context("unsupported saved hall ancestry path")?
            };
            ensure!(
                cell_names.contains(name) && child_kinds.insert(name, kind).is_none(),
                "hall hierarchy row must name one direct child"
            );
        }
        let mut count = 0u128;
        for (table, role) in [(Table::Computes, "compute"), (Table::Switches, "leaf")] {
            let expected = hall_ancestry_kinds(role)?;
            for row in rows(model, term, table) {
                let path = row["path"]
                    .as_str()
                    .context("missing saved hall device path")?;
                let local_kind = if path == rel {
                    None
                } else {
                    let name = path
                        .strip_prefix(&prefix)
                        .context("unsupported saved hall device path")?;
                    Some(
                        child_kinds
                            .get(name)
                            .context("saved hall device has no typed hierarchy node")?,
                    )
                };
                ensure!(
                    local_kind
                        .into_iter()
                        .chain(ancestors.iter().rev())
                        .eq(expected.iter()),
                    "unsupported hall ancestry order"
                );
                count += 1;
            }
        }
        for cell in cells {
            let child_count = if let Some(kind) = child_kinds.get(cell.name.as_str()) {
                let mut chain = ancestors.to_vec();
                chain.push(kind.clone());
                visit(model, cell.child, &chain, memo)?
            } else {
                // Without a hierarchy node here, an owned row cannot refer to this parent.
                visit(model, cell.child, &[], memo)?
            };
            count = count
                .checked_add(child_count)
                .context("hall ancestry count overflow")?;
        }
        memo.entry(term)
            .or_default()
            .push((ancestors.to_vec(), count));
        Ok(count)
    }

    let affects_ancestry = |table| {
        matches!(
            table,
            Table::GraphHierarchy | Table::Computes | Table::Switches
        )
    };
    ensure!(
        model.terms.values().all(|term| term.variant_of.is_none())
            && !model
                .context_overrides
                .iter()
                .any(|row| affects_ancestry(row.table))
            && !model
                .placement_overrides
                .iter()
                .any(|row| affects_ancestry(row.table)),
        "unsupported saved hall ancestry context"
    );
    visit(model, model.root, &[], &mut BTreeMap::new())
}

/// Match each logical link with its physical cable and unordered endpoints.
#[allow(dead_code)]
fn validate_hall_cables<'a>(
    logical: &[(&'a str, HallEdge<'a>)],
    physical: &[(&'a str, HallEdge<'a>)],
) -> Result<()> {
    use std::collections::BTreeMap;
    fn index<'a>(rows: &[(&'a str, HallEdge<'a>)]) -> Result<BTreeMap<&'a str, HallEdge<'a>>> {
        let mut result = BTreeMap::new();
        for &(id, (mut a, mut b)) in rows {
            ensure!(
                !id.is_empty() && a != b,
                "invalid cable identity or endpoints"
            );
            if b < a {
                std::mem::swap(&mut a, &mut b);
            }
            ensure!(
                result.insert(id, (a, b)).is_none(),
                "duplicate cable identity"
            );
        }
        Ok(result)
    }
    ensure!(
        index(logical)? == index(physical)?,
        "physical and logical hall cables disagree"
    );
    Ok(())
}

/// The named runtime profile requires a direct physical cable and a logical link with the
/// same identity and terminal pair. A parent scope may own both terminals, but a representative
/// cannot certify any path that leaves the context owning the cable row.
fn saved_hall_cable_pair<'a>(
    scope: &str,
    cable: &'a fabric_engine::scoped_records::CableRecord,
    links: &[fabric_model::internal_topology::InternalFabricLink],
) -> Result<(&'a str, [&'a str; 2])> {
    let id = cable.cable.id.as_str();
    ensure!(
        cable.routes.cable_assemblies.is_empty(),
        "unsupported saved hall cable assembly"
    );
    let [link] = links else {
        anyhow::bail!("hall cable {id} requires exactly one logical link");
    };
    let connector_port = |connector: &fabric_model::connector_id::ConnectorId| {
        cable
            .routes
            .connectors
            .iter()
            .find(|row| &row.id == connector)
            .and_then(|row| row.bind_port.as_deref())
            .with_context(|| format!("hall cable {id} has no bound port for {connector}"))
    };
    let mut ports = [
        connector_port(&cable.cable.connector_a)?,
        connector_port(&cable.cable.connector_b)?,
    ];
    let inside = |path: &str| {
        scope.is_empty()
            || path
                .strip_prefix(scope)
                .is_some_and(|tail| tail.starts_with('/'))
    };
    ensure!(
        !id.is_empty() && inside(id) && ports.iter().all(|path| !path.is_empty() && inside(path)),
        "hall cable {id} leaves its saved placement context"
    );
    let mut logical_ports = [link.from_port.as_str(), link.to_port.as_str()];
    ports.sort_unstable();
    logical_ports.sort_unstable();
    ensure!(
        link.id == id
            && link.segment_cable_ids == [id]
            && ports[0] != ports[1]
            && ports == logical_ports,
        "physical and logical hall cable {id} disagree"
    );
    Ok((id, ports))
}

struct HallCableOwner<'a> {
    path: String,
    tray: Option<String>,
    rack: String,
    row: String,
    hall: String,
    role: &'a str,
    bound_nic: bool,
    port_index: u32,
}

fn saved_hall_cable_owner<'a>(
    session: &TargetSession,
    roles: &'a HallRoles,
    profile: &Value,
    port: &str,
) -> Result<HallCableOwner<'a>> {
    session
        .read_term_port_owner(port, Cancellation::default(), |device, view, nodes| {
            let role = validate_hall_device_role(roles, profile, device)?;
            let hierarchy =
                fabric_model::GraphHierarchyIndex::build(nodes).map_err(anyhow::Error::msg)?;
            let tray = hierarchy
                .ancestor(&device.path, fabric_model::schema::NodeKind::Tray)
                .map_err(anyhow::Error::msg)?
                .map(|tray| tray.path.clone());
            let rack = hierarchy
                .ancestor(&device.path, fabric_model::schema::NodeKind::Rack)
                .map_err(anyhow::Error::msg)?
                .context("hall device has no rack")?;
            let row = hierarchy
                .ancestor(&device.path, fabric_model::schema::NodeKind::Row)
                .map_err(anyhow::Error::msg)?
                .context("hall device has no row")?;
            let hall = hierarchy
                .ancestor(&device.path, fabric_model::schema::NodeKind::Hall)
                .map_err(anyhow::Error::msg)?
                .context("hall device has no hall")?;
            let mut bindings = view
                .internal_topology
                .iter()
                .flat_map(|topology| &topology.instances)
                .filter(|instance| instance.owner_path == device.path)
                .flat_map(|instance| &instance.bindings);
            let bound_nic = role == "compute"
                && bindings
                    .next()
                    .is_some_and(|binding| binding.fabric_port_path == port)
                && bindings.next().is_none();
            let port_index = device
                .ports
                .iter()
                .find(|terminal| terminal.path == port)
                .context("invalid hall fabric endpoint")?
                .index;
            Ok(HallCableOwner {
                path: device.path.clone(),
                tray,
                rack: rack.path.clone(),
                row: row.path.clone(),
                hall: hall.path.clone(),
                role,
                bound_nic,
                port_index,
            })
        })?
        .context("invalid hall fabric endpoint")
}

#[derive(Default)]
struct SavedHallUplinks {
    hall: Option<String>,
    spine_row: Option<String>,
    switch_racks: std::collections::BTreeMap<String, String>,
    pairs: std::collections::BTreeMap<(String, String), bool>,
    leaves: std::collections::BTreeSet<(String, u32)>,
    spines: std::collections::BTreeMap<String, (u32, std::collections::BTreeSet<u32>)>,
}

impl SavedHallUplinks {
    fn add(
        &mut self,
        leaf: HallCableOwner<'_>,
        spine: HallCableOwner<'_>,
        is_live: bool,
    ) -> Result<()> {
        ensure!(
            leaf.hall == spine.hall && self.hall.as_ref().is_none_or(|hall| *hall == leaf.hall),
            "invalid hall scope"
        );
        self.hall.get_or_insert(leaf.hall);
        // Every compute row has a leaf, and the full uplink product covers that leaf.
        ensure!(leaf.row != spine.row, "invalid compute row rack population");
        ensure!(
            self.spine_row.as_ref().is_none_or(|row| row == &spine.row),
            "invalid spine row"
        );
        self.spine_row.get_or_insert(spine.row);
        for (rack, path) in [(&leaf.rack, &leaf.path), (&spine.rack, &spine.path)] {
            let owner = self
                .switch_racks
                .entry(rack.clone())
                .or_insert_with(|| path.clone());
            ensure!(owner.as_str() == path.as_str(), "switches share a rack");
        }
        validate_hall_uplink_ordinals(leaf.port_index, spine.port_index)?;
        ensure!(
            self.pairs
                .insert((leaf.path.clone(), spine.path.clone()), is_live)
                .is_none(),
            "duplicate leaf-spine pair"
        );
        let (slot, ports) = self
            .spines
            .entry(spine.path)
            .or_insert_with(|| (leaf.port_index, std::collections::BTreeSet::new()));
        ensure!(
            *slot == leaf.port_index,
            "inconsistent spine uplink reservation"
        );
        ensure!(
            self.leaves.insert((leaf.path, leaf.port_index)) && ports.insert(spine.port_index),
            "duplicate switch port attachment"
        );
        Ok(())
    }

    fn prove(self, leaves: u128, spines: u128) -> Result<()> {
        use std::collections::BTreeSet;
        // Exact typed endpoint identities and one row per pair make the product cardinality
        // sufficient: there are no other leaves or spines that could substitute for a missing pair.
        let expected_pairs = leaves
            .checked_mul(spines)
            .context("hall uplink count overflow")?;
        ensure!(
            self.pairs.len() as u128 == expected_pairs,
            "incomplete leaf-spine incidence"
        );
        ensure!(matches!(spines, 1 | 2 | 4), "invalid spine row");
        let mut slots = BTreeSet::new();
        for (slot, ports) in self.spines.values() {
            ensure!(
                ports.iter().copied().eq(0..u32::try_from(leaves)?),
                "incomplete spine port reservations"
            );
            ensure!(slots.insert(*slot), "inconsistent spine uplink reservation");
        }
        let end = 32u32
            .checked_add(u32::try_from(spines)?)
            .context("spine count overflow")?;
        ensure!(
            slots.into_iter().eq(32..end),
            "incomplete leaf uplink reservations"
        );
        let leaves = self.pairs.keys().map(|(leaf, _)| leaf.as_str()).collect();
        let spines = self.spines.keys().map(String::as_str).collect();
        let active = self
            .pairs
            .iter()
            .filter_map(|((leaf, spine), &is_live)| {
                is_live.then_some((leaf.as_str(), spine.as_str()))
            })
            .collect();
        validate_hall_surviving_spines(&leaves, &spines, &active)
    }
}

#[derive(Default)]
struct SavedHallComputeRow {
    copies: u128,
    racks: std::collections::BTreeMap<String, std::collections::BTreeMap<String, usize>>,
    leaf_racks: std::collections::BTreeSet<String>,
    leaf_ports: std::collections::BTreeMap<String, std::collections::BTreeSet<u32>>,
}

/// Count every compute attachment exactly once: its owning Row partitions the
/// compute owners, so equality with the validated compute population proves coverage.
fn validate_saved_hall_cables(
    session: &TargetSession,
    roles: &HallRoles,
    profile: &Value,
    computes: u128,
    leaves: u128,
    spines: u128,
    cuts: &[DeclaredCut],
) -> Result<(u128, u128)> {
    use std::collections::{BTreeMap, BTreeSet};

    let mut rows = BTreeMap::<String, SavedHallComputeRow>::new();
    let mut cables = 0u128;
    let mut attachments = 0u128;
    let mut uplinks = SavedHallUplinks::default();
    let mut seen = BTreeSet::new();
    let native = session.visit_owned_term_cables(
        Cancellation::default(),
        |copies, scope, cable, links| {
            let (_, [a, b]) = saved_hall_cable_pair(scope, cable, links)?;
            let a = saved_hall_cable_owner(session, roles, profile, a)?;
            let b = saved_hall_cable_owner(session, roles, profile, b)?;
            cables = cables
                .checked_add(copies)
                .context("hall cable count overflow")?;
            let compute = match (a.role, b.role) {
                ("compute", "leaf") => Some((a, b)),
                ("leaf", "compute") => Some((b, a)),
                ("leaf", "spine") => {
                    ensure!(copies == 1, "saved uplink context is repeated");
                    uplinks.add(a, b, true)?;
                    None
                }
                ("spine", "leaf") => {
                    ensure!(copies == 1, "saved uplink context is repeated");
                    uplinks.add(b, a, true)?;
                    None
                }
                _ => anyhow::bail!("unsupported hall fabric connection"),
            };
            if let Some((compute, leaf)) = compute {
                ensure!(compute.row == leaf.row, "compute attachment crosses rows");
                ensure!(
                    scope == compute.row,
                    "saved compute attachment is not owned by its typed row"
                );
                ensure!(
                    compute.bound_nic && seen.insert(compute.path),
                    "compute NIC binding does not match its leaf connection"
                );
                ensure!(leaf.port_index < 32, "invalid row leaf downlink");
                let row = rows.entry(leaf.row).or_insert_with(|| SavedHallComputeRow {
                    copies,
                    ..SavedHallComputeRow::default()
                });
                ensure!(row.copies == copies, "inconsistent saved row multiplicity");
                row.leaf_racks.insert(leaf.rack);
                let tray = compute.tray.context("compute has no tray")?;
                *row.racks
                    .entry(compute.rack)
                    .or_default()
                    .entry(tray)
                    .or_default() += 1;
                ensure!(
                    row.leaf_ports
                        .entry(leaf.path)
                        .or_default()
                        .insert(leaf.port_index),
                    "duplicate switch port attachment"
                );
                attachments = attachments
                    .checked_add(copies)
                    .context("compute attachment count overflow")?;
            }
            Ok(())
        },
    )?;
    ensure!(native && cables > 0, "no sealed hall cable incidence");
    ensure!(
        attachments == computes,
        "incomplete compute-to-leaf incidence"
    );
    // Attachments are owned by their typed Row. Each group counts its represented
    // rows once regardless of the rack, board or cable population within that group.
    let compute_rows = rows.values().try_fold(0u128, |total, row| {
        total
            .checked_add(row.copies)
            .context("compute row count overflow")
    })?;
    validate_hall_compute_row_count(compute_rows)?;
    let mut leaf_count = None;
    let mut factors = None;
    let covered_leaves = rows.values().try_fold(0u128, |total, row| {
        ensure!(
            row.leaf_racks
                .iter()
                .all(|rack| !row.racks.contains_key(rack)),
            "mixed rack roles or ownership"
        );
        ensure!(
            row.racks.len() == HALL_COMPUTE_RACKS_PER_ROW,
            "invalid compute row rack population"
        );
        validate_hall_leaf_count(&mut leaf_count, row.leaf_ports.len())?;
        for trays in row.racks.values() {
            validate_hall_rack_factors(&mut factors, trays.values().copied())?;
        }
        let mut expected = None;
        for ports in row.leaf_ports.values() {
            ensure!(
                expected.is_none_or(|count| count == ports.len()),
                "unbalanced row leaf population"
            );
            expected = Some(ports.len());
            validate_hall_downlinks(ports, u32::try_from(ports.len())?)?;
        }
        row.copies
            .checked_mul(row.leaf_ports.len() as u128)
            .and_then(|count| total.checked_add(count))
            .context("hall leaf count overflow")
    })?;
    ensure!(
        covered_leaves == leaves,
        "incomplete leaf downlink reservations"
    );
    validate_saved_hall_cut_ports(session, cuts)?;
    for [a, b] in cuts {
        let a = saved_hall_cable_owner(session, roles, profile, &a[3])?;
        let b = saved_hall_cable_owner(session, roles, profile, &b[3])?;
        match (a.role, b.role) {
            ("leaf", "spine") => uplinks.add(a, b, false)?,
            ("spine", "leaf") => uplinks.add(b, a, false)?,
            ("compute", "leaf") | ("leaf", "compute") => {
                anyhow::bail!("compute cable cuts are unsupported");
            }
            _ => anyhow::bail!("unsupported hall fabric connection"),
        }
    }
    uplinks.prove(leaves, spines)?;
    Ok((cables, attachments))
}

fn validate_hall_uplink_ordinals(leaf: u32, spine: u32) -> Result<()> {
    ensure!(
        (32..36).contains(&leaf) && spine < 16,
        "invalid leaf-spine reservation"
    );
    Ok(())
}

/// Require the complete reservation interval in terminal ordinal order.
fn validate_hall_downlinks(ports: &std::collections::BTreeSet<u32>, count: u32) -> Result<()> {
    ensure!(
        ports.iter().copied().eq(0..count),
        "incomplete leaf downlink reservations"
    );
    Ok(())
}

/// Check switch terminal reservations from the pinned hall demo contract.
#[allow(dead_code)]
fn validate_hall_switch_ports<'a>(
    locations: &std::collections::BTreeMap<&'a str, (&'a str, &'a str)>,
    edges: &[((&'a str, u32), (&'a str, u32))],
) -> Result<()> {
    validate_hall_switch_ports_with_cuts(locations, edges, &[])
}

fn validate_hall_switch_ports_with_cuts<'a>(
    locations: &std::collections::BTreeMap<&'a str, (&'a str, &'a str)>,
    edges: &[((&'a str, u32), (&'a str, u32))],
    cuts: &[((&'a str, u32), (&'a str, u32))],
) -> Result<()> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut seen = BTreeSet::new();
    let mut down = BTreeMap::<&str, BTreeSet<u32>>::new();
    let mut spine_ports = BTreeMap::<&str, BTreeSet<u32>>::new();
    let mut spine_slots = BTreeMap::<&str, BTreeSet<u32>>::new();
    let mut pairs = BTreeSet::new();
    let leaves: Vec<_> = locations
        .iter()
        .filter_map(|(&owner, &(role, _))| (role == "leaf").then_some(owner))
        .collect();
    let spines: Vec<_> = locations
        .iter()
        .filter_map(|(&owner, &(role, _))| (role == "spine").then_some(owner))
        .collect();
    ensure!(
        !leaves.is_empty() && !spines.is_empty(),
        "missing hall switches"
    );
    for (&(mut a, mut b), is_cut) in edges
        .iter()
        .map(|edge| (edge, false))
        .chain(cuts.iter().map(|edge| (edge, true)))
    {
        ensure!(
            seen.insert(a) && seen.insert(b),
            "duplicate switch port attachment"
        );
        let mut ar = *locations
            .get(a.0)
            .ok_or_else(|| anyhow::anyhow!("unknown hall owner"))?;
        let mut br = *locations
            .get(b.0)
            .ok_or_else(|| anyhow::anyhow!("unknown hall owner"))?;
        if ar.0 == "leaf" && br.0 == "compute" || ar.0 == "spine" && br.0 == "leaf" {
            std::mem::swap(&mut a, &mut b);
            std::mem::swap(&mut ar, &mut br);
        }
        match (ar.0, br.0) {
            ("compute", "leaf") => {
                ensure!(!is_cut, "compute cable cuts are unsupported");
                ensure!(ar.1 == br.1 && b.1 < 32, "invalid row leaf downlink");
                down.entry(b.0).or_default().insert(b.1);
            }
            ("leaf", "spine") => {
                validate_hall_uplink_ordinals(a.1, b.1)?;
                ensure!(pairs.insert((a.0, b.0)), "invalid leaf-spine reservation");
                spine_ports.entry(b.0).or_default().insert(b.1);
                spine_slots.entry(b.0).or_default().insert(a.1);
            }
            _ => anyhow::bail!("unsupported hall connection"),
        }
    }
    for &leaf in &leaves {
        let row = locations[leaf].1;
        let row_computes = locations
            .values()
            .filter(|(role, r)| *role == "compute" && *r == row)
            .count();
        let row_leaves = locations
            .values()
            .filter(|(role, r)| *role == "leaf" && *r == row)
            .count();
        ensure!(
            row_leaves > 0 && row_computes % row_leaves == 0,
            "unbalanced row leaf population"
        );
        let count = u32::try_from(row_computes / row_leaves)?;
        validate_hall_downlinks(down.get(leaf).unwrap_or(&BTreeSet::new()), count)?;
        ensure!(
            spines.iter().all(|spine| pairs.contains(&(leaf, *spine))),
            "missing leaf-spine reservation"
        );
    }
    let mut used_slots = BTreeSet::new();
    for &spine in &spines {
        let count = u32::try_from(leaves.len())?;
        ensure!(
            spine_ports.get(spine).cloned().unwrap_or_default() == (0..count).collect(),
            "incomplete spine port reservations"
        );
        let slots = spine_slots
            .get(spine)
            .ok_or_else(|| anyhow::anyhow!("missing spine uplinks"))?;
        ensure!(
            slots.len() == 1 && used_slots.insert(*slots.first().expect("one slot")),
            "inconsistent spine uplink reservation"
        );
    }
    let end = 32u32
        .checked_add(u32::try_from(spines.len())?)
        .ok_or_else(|| anyhow::anyhow!("spine count overflow"))?;
    ensure!(
        used_slots == (32..end).collect(),
        "incomplete leaf uplink reservations"
    );
    Ok(())
}

/// Match a modeled switch port to the exact pinned terminal and ordinal.
fn validate_switch_terminal_index(
    definition: &Value,
    owner: &str,
    path: &str,
    index: u32,
) -> Result<()> {
    let prefix = format!("{owner}/");
    let terminal = path.strip_prefix(&prefix).unwrap_or(path);
    let terminals = definition["terminals"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("switch specification lacks terminals"))?;
    let mut matching = terminals
        .iter()
        .filter(|entry| entry["id"].as_str() == Some(terminal));
    let entry = matching
        .next()
        .ok_or_else(|| anyhow::anyhow!("unsupported switch terminal"))?;
    ensure!(
        matching.next().is_none() && entry["logical_index"].as_u64() == Some(u64::from(index)),
        "switch terminal index does not match specification"
    );
    Ok(())
}

fn validate_hall_device_role<'a>(
    roles: &'a HallRoles,
    profile: &Value,
    device: &fabric_model::materialized::MvDevice,
) -> Result<&'a str> {
    let spec = device
        .hardware_facts
        .as_ref()
        .map(|facts| facts.specification_id.as_str());
    let (role, kind) = roles.device_role(spec).context("unsupported hall device")?;
    ensure!(device.node_kind == kind, "contradictory hall device role");
    if role != "compute" {
        let spec = spec.context("missing switch specification")?;
        let definition = &profile["specifications"][spec]["definition"];
        for port in &device.ports {
            validate_switch_terminal_index(definition, &device.path, &port.path, port.index)?;
        }
    }
    Ok(role)
}

/// Validate each owned device and its pinned switch terminals once per placement context.
fn validate_saved_hall_device_roles<'a>(
    roles: &'a HallRoles,
    profile: &Value,
    session: &TargetSession,
) -> Result<std::collections::BTreeMap<&'a str, (u128, u128)>> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut counts = BTreeMap::<&str, (u128, u128)>::new();
    let native = session.visit_owned_term_views(Cancellation::default(), |copies, view| {
        let mut devices = BTreeSet::new();
        let mut ports = BTreeSet::new();
        for device in &view.devices {
            let role = validate_hall_device_role(roles, profile, device)?;
            ensure!(
                devices.insert(device.path.as_str()),
                "duplicate hall device"
            );
            ensure!(
                device
                    .ports
                    .iter()
                    .all(|port| ports.insert(port.path.as_str())),
                "duplicate hall fabric port"
            );
            let (devices, terminals) = counts.entry(role).or_default();
            *devices = devices
                .checked_add(copies)
                .context("hall device count overflow")?;
            *terminals = copies
                .checked_mul(device.ports.len() as u128)
                .and_then(|count| terminals.checked_add(count))
                .context("hall port count overflow")?;
        }
        Ok(())
    })?;
    ensure!(
        native
            && ["compute", "leaf", "spine"]
                .iter()
                .all(|role| counts.contains_key(role)),
        "saved hall is missing a required device role"
    );
    Ok(counts)
}

/// Extract exact native owners, row ancestry and logical fabric incidence.
/// Physical cable correspondence and hall layout are separate checks.
/// The term producer derives fabric links by composing physical cable segments.
/// Require that representation before using the one-link-per-cable proof.
fn validate_saved_hall_relation_scope(model: &fabric_model::normalized::Model) -> Result<u128> {
    use fabric_model::normalized::{Model, Table, TermKey};
    use std::collections::BTreeMap;

    fn count(
        model: &Model,
        term: TermKey,
        own: &BTreeMap<TermKey, u128>,
        memo: &mut BTreeMap<TermKey, u128>,
    ) -> Result<u128> {
        if let Some(&total) = memo.get(&term) {
            return Ok(total);
        }
        let total = model.cells_of(term).iter().try_fold(
            own.get(&term).copied().unwrap_or_default(),
            |total, cell| {
                total
                    .checked_add(count(model, cell.child, own, memo)?)
                    .context("hall cable count overflow")
            },
        )?;
        memo.insert(term, total);
        Ok(total)
    }

    let mut own = BTreeMap::new();
    for row in model.rows.keys() {
        match row.table {
            Table::TopoLogicalLinks => validate_runtime_relation_kind("logical_internal_link")?,
            Table::TopoFabricServiceTransits => validate_runtime_relation_kind("fabric_transit")?,
            Table::TopoFabricLinks
            | Table::Connections
            | Table::Connectors
            | Table::CableAssemblies => {
                anyhow::bail!("unsupported explicit saved hall cable relations");
            }
            Table::Cables => *own.entry(row.term).or_default() += 1,
            _ => {}
        }
    }
    // Independent of replaying hosted cable contexts. The caller has already
    // proved the ancestry term tree has no variants.
    count(model, model.root, &own, &mut BTreeMap::new())
}

fn validate_runtime_relation_kind(kind: &str) -> Result<()> {
    ensure!(
        matches!(
            kind,
            // A cable assembly is a passive association of terminals; the
            // runtime profile does not use it, as before it was a relation.
            "internal_link"
                | "fabric_binding"
                | "fabric_link"
                | "physical_cable"
                | "cable_assembly"
        ),
        "unsupported runtime connection semantics: {kind}"
    );
    Ok(())
}

#[cfg(test)]
fn validate_compute_binding_incidence(
    bindings: &std::collections::BTreeMap<&str, &str>,
    edges: &[((&str, &str), (&str, &str))],
) -> Result<()> {
    for (&owner, &port) in bindings {
        let incident: Vec<_> = edges
            .iter()
            .flat_map(|(a, b)| [a, b])
            .filter(|end| end.0 == owner)
            .collect();
        ensure!(
            incident.len() == 1 && incident[0].1 == port,
            "compute NIC binding does not match its leaf connection"
        );
    }
    Ok(())
}

fn validate_compute_board_coverage(computes: &[&str], board_owners: &[&str]) -> Result<()> {
    use std::collections::BTreeSet;
    let expected: BTreeSet<_> = computes.iter().copied().collect();
    let actual: BTreeSet<_> = board_owners.iter().copied().collect();
    ensure!(
        expected.len() == computes.len()
            && actual.len() == board_owners.len()
            && !expected.is_empty()
            && expected == actual,
        "each compute owner requires exactly one execution board"
    );
    Ok(())
}

/// Require every execution component to belong to the supported board/chip
/// hierarchy, including components that have no transport links.
fn validate_execution_component_containment(
    roles: &HallRoles,
    topology: &fabric_model::internal_topology::TopologyTemplate,
) -> Result<()> {
    use std::collections::BTreeMap;
    let components: BTreeMap<_, _> = topology
        .components
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    ensure!(
        components.len() == topology.components.len(),
        "duplicate execution component"
    );
    let mut boards = 0usize;
    for component in &topology.components {
        let (_, role) = roles
            .role_of_spec(component.specification_id.as_deref())
            .ok_or_else(|| anyhow::anyhow!("unsupported execution component specification"))?;
        let kind = role.kind.clone();
        let parent_kind = role
            .parent
            .as_deref()
            .map(|parent| roles.role(parent).kind.clone());
        ensure!(
            component.kind == kind,
            "execution component kind conflicts with specification"
        );
        if let Some(parent_kind) = parent_kind {
            let parent = component
                .parent_component
                .as_deref()
                .and_then(|id| components.get(id))
                .ok_or_else(|| anyhow::anyhow!("execution component has no parent"))?;
            ensure!(
                parent.kind == parent_kind,
                "unsupported execution component parent"
            );
        } else {
            boards += 1;
            ensure!(
                component.parent_component.is_none(),
                "execution board has a component parent"
            );
        }
    }
    ensure!(boards == 1, "compute topology requires one execution board");
    Ok(())
}

fn validate_execution_links(
    roles: &HallRoles,
    topology: &fabric_model::internal_topology::TopologyTemplate,
) -> Result<()> {
    use fabric_model::internal_topology::ComponentKind;
    use std::collections::{BTreeMap, BTreeSet};
    let components: BTreeMap<_, _> = topology
        .components
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    ensure!(
        components.len() == topology.components.len(),
        "duplicate execution component"
    );
    let mut ids = BTreeSet::new();
    let mut exports = BTreeSet::new();
    let mut attachments: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    for link in &topology.links {
        ensure!(
            ids.insert(link.id.as_str()),
            "duplicate execution link identity"
        );
        ensure!(link.bidirectional, "unsupported directed execution link");
        let endpoint = |end: &fabric_model::internal_topology::TopologyEndpoint| -> Result<_> {
            let component = components
                .get(end.component.as_str())
                .ok_or_else(|| anyhow::anyhow!("unknown execution endpoint component"))?;
            let port = end
                .port
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("execution endpoint lacks a port"))?;
            ensure!(
                component.ports.iter().any(|p| p == port),
                "undeclared execution endpoint port"
            );
            Ok(*component)
        };
        let from = endpoint(&link.from)?;
        let to = endpoint(&link.to)?;
        if link.medium == "interface_export" {
            ensure!(
                to.parent_component.as_deref() == Some(from.id.as_str()),
                "interface export changes containment"
            );
            let ends = (
                from.specification_id.as_deref(),
                to.specification_id.as_deref(),
                link.from.port.as_deref(),
                link.to.port.as_deref(),
            );
            let export = |owner: &str, part: &str, port: &str| {
                ends == (
                    Some(roles.spec(owner)),
                    Some(roles.spec(part)),
                    Some(port),
                    Some(port),
                )
            };
            ensure!(
                export("chip", "core", "ingress") || export("board", "nic", "network0"),
                "unsupported interface export"
            );
            ensure!(exports.insert(&link.from), "ambiguous interface export");
        } else {
            ensure!(
                (from.kind == ComponentKind::InternalLink)
                    != (to.kind == ComponentKind::InternalLink),
                "execution attachment must join a link and a device terminal"
            );
            ensure!(
                attachments.entry(&link.from).or_default().insert(&link.to),
                "duplicate execution attachment"
            );
            ensure!(
                attachments.entry(&link.to).or_default().insert(&link.from),
                "duplicate execution attachment"
            );
        }
    }
    for (endpoint, peers) in &attachments {
        ensure!(
            peers.len() == 1,
            "execution terminal has multiple attachments: {}",
            endpoint.component
        );
    }
    for component in &topology.components {
        if component.kind != ComponentKind::InternalLink {
            continue;
        }
        let a = fabric_model::internal_topology::TopologyEndpoint {
            component: component.id.clone(),
            port: Some("a".into()),
        };
        let b = fabric_model::internal_topology::TopologyEndpoint {
            component: component.id.clone(),
            port: Some("b".into()),
        };
        let ends = (attachments.get(&a), attachments.get(&b));
        ensure!(
            matches!(ends, (Some(x), Some(y)) if x.len() == 1 && y.len() == 1 && x != y),
            "internal link requires two distinct attached terminals"
        );
    }
    Ok(())
}

/// Check local chips, board adapters and fabric bindings in the retained
/// snapshot. Hall paths remain unverified.
struct HallPopulation {
    chips: u128,
    nic_bindings: std::collections::BTreeMap<String, String>,
}

/// Validate the boards and chips owned by one view. Native term readers visit
/// one such view per placement context, then account for all its copies.
fn validate_hall_population_view(
    roles: &HallRoles,
    view: &fabric_model::materialized::MaterializedView,
) -> Result<HallPopulation> {
    use fabric_model::schema::NodeKind;
    use std::collections::{BTreeMap, BTreeSet};

    let mut chips = 0u128;
    let mut boards = BTreeSet::new();
    let mut device_ports = BTreeMap::new();
    let mut computes = Vec::new();
    let mut nic_bindings = BTreeMap::new();
    for device in &view.devices {
        if device.node_kind == NodeKind::Compute {
            computes.push(device.path.as_str());
        }
        ensure!(
            device_ports
                .insert(
                    device.path.as_str(),
                    device
                        .ports
                        .iter()
                        .map(|port| port.path.clone())
                        .collect::<Vec<_>>(),
                )
                .is_none(),
            "duplicate hall device"
        );
    }
    let instances = view
        .internal_topology
        .iter()
        .flat_map(|view| &view.instances);
    for instance in instances.clone() {
        for component in &instance.topology.components {
            if component.kind != roles.role("board").kind {
                continue;
            }
            let board = component.id.as_str();
            ensure!(
                boards.insert((instance.owner_path.as_str(), board)),
                "duplicate board identity"
            );
            validate_execution_component_containment(roles, &instance.topology)?;
            validate_execution_links(roles, &instance.topology)?;
            validate_riscv_board_adapters(roles, &instance.topology, board)?;
            let ports = device_ports
                .get(instance.owner_path.as_str())
                .ok_or_else(|| anyhow::anyhow!("missing board owner device"))?;
            let port = validate_riscv_fabric_binding(
                roles,
                &instance.topology,
                &instance.bindings,
                board,
                ports,
            )?;
            ensure!(
                nic_bindings
                    .insert(instance.owner_path.clone(), port)
                    .is_none(),
                "duplicate compute NIC binding"
            );
        }
    }
    if !computes.is_empty() || !boards.is_empty() {
        let board_owners: Vec<_> = boards.iter().map(|(owner, _)| *owner).collect();
        validate_compute_board_coverage(&computes, &board_owners)?;
    }
    for instance in instances {
        for component in &instance.topology.components {
            if component.specification_id.as_deref() != Some(roles.spec("chip")) {
                continue;
            }
            let board = component
                .parent_component
                .as_deref()
                .ok_or_else(|| anyhow::anyhow!("chip lacks board ownership"))?;
            ensure!(
                boards.contains(&(instance.owner_path.as_str(), board)),
                "chip has no validated execution board"
            );
            let anchor = validate_riscv_chip_anchor(roles, &instance.topology, &component.id)?;
            validate_riscv_chip_topology(roles, &instance.topology, &component.id, anchor)?;
            chips = chips.checked_add(1).context("chip count overflow")?;
        }
    }
    Ok(HallPopulation {
        chips,
        nic_bindings,
    })
}

fn validate_saved_hall_population(
    roles: &HallRoles,
    session: &TargetSession,
) -> Result<Option<(u128, u128)>> {
    let mut chips = 0u128;
    let mut boards = 0u128;
    let term = session.visit_owned_term_views(Cancellation::default(), |copies, view| {
        let population = validate_hall_population_view(roles, view)?;
        chips = population
            .chips
            .checked_mul(copies)
            .and_then(|count| chips.checked_add(count))
            .context("chip count overflow")?;
        boards = (population.nic_bindings.len() as u128)
            .checked_mul(copies)
            .and_then(|count| boards.checked_add(count))
            .context("board count overflow")?;
        Ok(())
    })?;
    if term {
        ensure!(chips > 0, "no supported execution chips");
        Ok(Some((chips, boards)))
    } else {
        Ok(None)
    }
}

/// Declared cuts are evaluated against a runtime contract; passing them
/// without one is the caller's argument mistake (RT-ARCH-771). One check for
/// the CLI and the session so they cannot drift.
fn require_contract_for_cuts(declared_cuts: Option<&Path>, contract: Option<&str>) -> Result<()> {
    target_error::ensure(
        declared_cuts.is_none() || contract.is_some(),
        ErrorCode::InvalidArgument,
        "declared cuts require a runtime contract",
    )
}

/// Read a caller context file: one `computwin.caller-context.v1` document, unknown fields
/// rejected. Returns the typed document and the text it was read as.
fn read_context(
    path: &Path,
) -> Result<(fabric_dev_context::generated::RtCommonCallerContext, String)> {
    let text = std::fs::read_to_string(path).map_err(|error| {
        target_error::invalid_argument(format!("cannot read context {}: {error}", path.display()))
    })?;
    let context = serde_json::from_str(&text).map_err(|error| {
        target_error::invalid_argument(format!(
            "invalid caller context {} (format computwin.caller-context.v1; fields isa, os, toolchain, \
             memory_interface, communication; no others): {error}",
            path.display()
        ))
    })?;
    Ok((context, text))
}

/// The model facts a caller claim is compared with: only what the answer itself states as
/// validated by the model. The ISA of a validated runtime contract is one.
fn model_facts(guide: &Value) -> Vec<fabric_dev_context::caller_context::ModelFact> {
    let mut facts = Vec::new();
    if guide["runtime"]["state"] == "model_validated" {
        if let Some(isa) = guide["runtime"]["execution"]["isa"].as_str() {
            facts.push(fabric_dev_context::caller_context::ModelFact {
                field: "isa",
                value: isa.to_owned(),
                source: "runtime.execution.isa".to_owned(),
            });
        }
    }
    facts
}

fn programming_guide(
    session: &TargetSession,
    contract: Option<&str>,
    declared_cuts: Option<&Path>,
    context: Option<&fabric_dev_context::generated::RtCommonCallerContext>,
) -> Result<Value> {
    require_contract_for_cuts(declared_cuts, contract)?;
    let cut_input = declared_cuts
        .map(|path| {
            std::fs::read(path)
                .with_context(|| format!("cannot read declared cuts {}", path.display()))
        })
        .transpose()?;
    let cuts = cut_input
        .as_deref()
        .map(parse_declared_cuts)
        .transpose()?
        .unwrap_or_default();
    let mut guide = session.programming_brief(Cancellation::default())?;
    if let Some(contract) = contract {
        target_error::ensure(
            contract == "riscv-hall-life-v1",
            ErrorCode::ContractUnsupported,
            "unsupported runtime contract",
        )?;
        let groups = guide["hardware_groups"]
            .as_array()
            .ok_or_else(|| anyhow::anyhow!("invalid target hardware groups"))?;
        let roles = HallRoles::packaged()?;
        let (chip_id, leaf_id, spine_id) = (
            roles.spec("chip"),
            roles.device_spec("leaf"),
            roles.device_spec("spine"),
        );
        let has_chip = groups.iter().any(|group| {
            group["specification"]["id"] == chip_id
                && group["count"].as_u64().is_some_and(|count| count > 0)
        });
        let has_hall_switch = groups.iter().any(|group| {
            matches!(
                group["specification"]["id"].as_str(),
                Some(id) if id == leaf_id || id == spine_id
            ) && group["count"].as_u64().is_some_and(|count| count > 0)
        });
        if !(has_chip && has_hall_switch) {
            // RT-ARCH-771: name what the target lacks; the contract, not the
            // caller's syntax, is what this target cannot satisfy.
            let mut absent = Vec::new();
            if !has_chip {
                absent.push(format!("{chip_id} chips"));
            }
            if !has_hall_switch {
                absent.push(format!("{leaf_id} or {spine_id} hall switches"));
            }
            return Err(target_error::reject(
                ErrorCode::ContractUnsupported,
                &format!(
                    "runtime contract does not match target: riscv-hall-life-v1 needs {} and the target has none",
                    absent.join(" and ")
                ),
            ));
        }
        validate_hall_profile_groups(groups)?;
        let profile: Value =
            serde_json::from_slice(include_bytes!("../runtime/hall_execution_profile.json"))?;
        let chip_contract = validate_runtime_chip_contract(
            &profile,
            include_bytes!("../runtime/mesh128-contract.json"),
        )?;
        if let Some((chips, boards)) = validate_saved_hall_population(&roles, session)? {
            let count = |id: &str| -> Result<u128> {
                groups
                    .iter()
                    .filter(|group| group["specification"]["id"] == id)
                    .try_fold(0u128, |total, group| {
                        let count = group["count"]
                            .as_u64()
                            .context("invalid hardware group count")?;
                        total
                            .checked_add(u128::from(count))
                            .context("hardware group count overflow")
                    })
            };
            ensure!(
                chips == count(chip_id)?
                    && chips.checked_mul(roles.cores as u128) == Some(count(roles.spec("core"))?),
                "hardware groups differ from the validated hall chip population"
            );
            let population = validate_saved_hall_device_roles(&roles, &profile, session)?;
            let count =
                session.read_term_model(Cancellation::default(), validate_saved_hall_ancestry)?;
            let expected = population.values().try_fold(0u128, |count, (devices, _)| {
                count
                    .checked_add(*devices)
                    .context("hall device count overflow")
            })?;
            ensure!(
                count == Some(expected),
                "saved hall ancestry does not cover every device"
            );
            let expected_cables = session
                .read_term_model(Cancellation::default(), validate_saved_hall_relation_scope)?;
            let (cables, _) = validate_saved_hall_cables(
                session,
                &roles,
                &profile,
                boards,
                population["leaf"].0,
                population["spine"].0,
                &cuts,
            )?;
            ensure!(
                Some(cables) == expected_cables,
                "saved hall cable validation does not cover every physical relation"
            );
        } else {
            anyhow::bail!("runtime contract validation requires a sealed term model");
        }
        if let (Some(path), Some(original)) = (declared_cuts, cut_input.as_deref()) {
            ensure!(
                std::fs::read(path)? == original,
                "declared cuts changed during validation"
            );
        }
        let cut_digest = cut_input
            .as_ref()
            .map(|bytes| format!("sha256:{:x}", Sha256::digest(bytes)));
        let mut runtime = riscv_runtime_guidance(&profile, &chip_contract, cut_digest.as_deref());
        runtime["state"] = json!("model_validated");
        runtime["firmware_images"] = json!({"state":"not_supplied", "guidance":"The Life runner validates its firmware manifest and images before execution."});
        guide["runtime"] = runtime;
    }
    guide["format"] = json!("computwin.target-programming-guide.v1");
    guide["version"] = json!(1);
    guide["guidance"] = if contract.is_some() {
        json!({"hardware":"Use grouped model facts and source references to inspect target capabilities.", "runtime":"The named functional demo contract is checked against this snapshot. Firmware images are validated separately by the Life runner."})
    } else {
        json!({"hardware":"Use grouped model facts and source references to inspect target capabilities.", "runtime":"A verified runtime contract is required before choosing an ISA, memory interface, communication mechanism or build and run commands."})
    };
    if let Some(context) = context {
        // Its own key: nothing above reads it, and nothing in the model changes with it.
        let report = fabric_dev_context::caller_context::report(context, &model_facts(&guide))?;
        guide["caller_context"] = report;
    }
    Ok(guide)
}

/// `arguments` with the context document added as its `context`, in the text the caller wrote
/// (the strict request decoder reads it).
fn with_context_argument(arguments: &str, context: &str) -> Result<String> {
    let parsed: Value = serde_json::from_str(arguments).map_err(target_error::invalid_argument)?;
    let object = parsed
        .as_object()
        .ok_or_else(|| target_error::invalid_argument("query arguments must be an object"))?;
    target_error::ensure(
        !object.contains_key("context"),
        ErrorCode::InvalidArgument,
        "give the context with --context or as \"context\" in --arguments, not both",
    )?;
    let raw = arguments.trim();
    let body = raw[1..raw.len() - 1].trim();
    let separator = if body.is_empty() { "" } else { "," };
    Ok(format!(
        "{{{body}{separator}\"context\":{}}}",
        context.trim()
    ))
}

/// The part a request names, as `ports` and `trace` spell it: a device's path, a component's
/// owner path and id, or the part above a port.
fn entity_part(entity: &Value) -> Option<String> {
    let text = |key: &str| entity.get(key).and_then(Value::as_str);
    match entity.get("kind")?.as_str()? {
        "internal_component" => Some(format!("{}/{}", text("owner_path")?, text("component_id")?)),
        "internal_port" => Some(format!("{}/{}", text("owner_path")?, text("component_id")?)),
        _ => {
            let path = text("path")?;
            match entity.get("kind")?.as_str()? {
                "device" | "rack_equipment" => Some(path.to_owned()),
                _ => path.rsplit_once('/').map(|(part, _)| part.to_owned()),
            }
        }
    }
}

/// An entity that is not found names the parts whose path ends with or contains the one typed
/// (RT-ARCH-808).
pub(crate) fn with_part_candidates(
    error: anyhow::Error,
    session: &TargetSession,
    _model: &Path,
    arguments: &str,
) -> anyhow::Error {
    if target_error::code(&error) != ErrorCode::EntityNotFound {
        return error;
    }
    let Ok(arguments) = serde_json::from_str::<Value>(arguments) else {
        return error;
    };
    let entity = &arguments["entity"];
    let Some(part) = entity_part(entity) else {
        return error;
    };
    if matches!(entity["kind"].as_str(), Some("device" | "rack_equipment")) {
        match session.internal_component_at(&part) {
            Ok(Some(reference)) => {
                if let Ok(reference) = serde_json::to_string(&reference) {
                    return target_error::reject(
                        ErrorCode::EntityNotFound,
                        format!(
                            "The part '{part}' is an internal component.\nUse entity {reference}"
                        ),
                    );
                }
            }
            Err(problem) if target_error::code(&problem) == ErrorCode::StaleSnapshot => {
                return problem
            }
            _ => {}
        }
    }

    let hint = match session.captured_term_model() {
        Ok(Some(store)) => {
            let Ok(model) = crate::ports::term::TermModel::from_shared(store) else {
                return error;
            };
            crate::ports::term_hint_of(&model, &part)
        }
        Ok(None) => return error,
        Err(problem) if target_error::code(&problem) == ErrorCode::StaleSnapshot => return problem,
        Err(_) => return error,
    };
    if hint.is_empty() {
        return error;
    }
    target_error::reject(
        ErrorCode::EntityNotFound,
        format!(
            "{}; no part '{part}'{hint}",
            fabric_engine::verilog_diagnostics::cause_first(&error)
        ),
    )
}

pub fn run(action: TargetAction) -> Result<()> {
    let json = match &action {
        TargetAction::Describe { json, .. }
        | TargetAction::Inspect { json, .. }
        | TargetAction::Query { json, .. }
        | TargetAction::Brief { json, .. }
        | TargetAction::Guide { json, .. } => *json,
        TargetAction::Export { .. } | TargetAction::Session { .. } => true,
    };
    run_inner(action).map_err(|error| target_error::command(error, json))
}

fn run_inner(action: TargetAction) -> Result<()> {
    match action {
        TargetAction::Describe {
            model,
            json: as_json,
        } => {
            let session = open(&model, false)?;
            let reply = session.describe(Cancellation::default())?;
            if as_json {
                let mut value = reply.value().clone();
                detach_one_shot_evidence(&session, &mut value, SAME_EVIDENCE)?;
                write_reply(&mut std::io::stdout().lock(), &value)?;
            } else {
                println!("Target: {}", reply.value()["snapshot"]["fingerprint"]);
                println!(
                    "Devices: {}; internal components: {}",
                    reply.value()["summary"]["devices"],
                    reply.value()["summary"]["internal_components"]
                );
                println!(
                    "Authority: {}",
                    reply.value()["authority"]["evidence_level"]
                );
                println!(
                    "Runtime: {}",
                    reply.value()["runtime"]["state"]
                        .as_str()
                        .unwrap_or("unknown")
                );
                print_description_substitutes(reply.value())?;
                // RT-ARCH-771: one line per hardware group; the programming
                // facts stay in the JSON description.
                println!("Hardware groups:");
                for group in reply.value()["hardware_groups"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                {
                    let kind = group["entity_kind"].as_str().unwrap_or("entity");
                    match group["example"]["label"].as_str() {
                        Some(label) => println!("  {} {kind}, for example {label}", group["count"]),
                        None => println!("  {} {kind}", group["count"]),
                    }
                }
                println!(
                    "Programming facts: computwin target describe --json {model}, or computwin target guide {model}",
                    model = model.display()
                );
            }
        }
        TargetAction::Inspect {
            model,
            entity,
            json: as_json,
            evidence_output,
        } => {
            let session = open(&model, false)?;
            let arguments = format!("{{\"entity\":{entity}}}");
            let mut reply = one_shot_query(&session, "inspect", &arguments)
                .map_err(|error| with_part_candidates(error, &session, &model, &arguments))?;
            publish_one_shot_evidence(&session, &mut reply, evidence_output.as_deref())?;
            write_one_shot_reply(&session, "inspect", &reply, as_json)?;
        }
        TargetAction::Query {
            model,
            operation,
            arguments,
            context,
            json: as_json,
            evidence_output,
        } => {
            let arguments = match context.as_deref().map(read_context).transpose()? {
                Some((_, text)) => with_context_argument(&arguments, &text)?,
                None => arguments,
            };
            let session = open(&model, false)?;
            let mut reply = one_shot_query(&session, &operation, &arguments)
                .map_err(|error| with_part_candidates(error, &session, &model, &arguments))?;
            publish_one_shot_evidence(&session, &mut reply, evidence_output.as_deref())?;
            write_one_shot_reply(&session, &operation, &reply, as_json)?;
        }
        TargetAction::Brief {
            model,
            json: as_json,
            evidence_output,
        } => {
            let session = open(&model, false)?;
            let mut brief = session.programming_brief(Cancellation::default())?;
            if let Some(path) = evidence_output {
                let receipt = session.export_evidence(&path, Cancellation::default())?;
                log_export_size("evidence", receipt.bytes);
                brief["evidence"] = serde_json::to_value(receipt)?;
            } else {
                detach_one_shot_evidence(&session, &mut brief, "--evidence-output PATH")?;
            }
            if as_json {
                write_reply(&mut std::io::stdout().lock(), &brief)?;
            } else {
                print_compact_programming(&brief, "brief", &model)?;
            }
        }
        TargetAction::Guide {
            model,
            json: as_json,
            runtime_contract,
            declared_cuts,
            context,
        } => {
            require_contract_for_cuts(declared_cuts.as_deref(), runtime_contract.as_deref())?;
            let context = context.as_deref().map(read_context).transpose()?;
            let session = open(&model, false)?;
            let mut guide = programming_guide(
                &session,
                runtime_contract.as_deref(),
                declared_cuts.as_deref(),
                context.as_ref().map(|(context, _)| context),
            )?;
            detach_one_shot_evidence(&session, &mut guide, SAME_EVIDENCE)?;
            if as_json {
                write_reply(&mut std::io::stdout().lock(), &guide)?;
            } else {
                print_compact_programming(&guide, "guide", &model)?;
            }
        }
        TargetAction::Export {
            model,
            kind,
            output,
        } => {
            let session = open(&model, false)?;
            let kinds: Vec<_> = kind.iter().map(String::as_str).collect();
            let receipt = session.export(&kinds, &output, Cancellation::default())?;
            log_export_size("export", receipt.bytes);
            write_reply(
                &mut std::io::stdout().lock(),
                &serde_json::to_value(receipt)?,
            )?;
        }
        TargetAction::Session { model, frozen } => {
            let mut session = open(&model, frozen)?;
            let mut output = std::io::stdout().lock();
            let ready = session.resolve_metadata(Cancellation::default())?;
            write_reply(
                &mut output,
                &json!({"protocol_version":1,"status":"ready","snapshot_mode":if frozen {"frozen"} else {"strict"},"usage":session_usage(),"target":ready.value()}),
            )?;
            for line in std::io::stdin().lock().lines() {
                let line = line?;
                let request = Request::parse(&line);
                let id = request
                    .as_ref()
                    .map_or(Value::Null, |request| request.id.clone());
                let mut close = false;
                let result = (|| -> Result<Value> {
                    let request = request?;
                    target_error::ensure(
                        request.protocol_version == 1,
                        ErrorCode::ContractUnsupported,
                        &fabric_model::format_id::unsupported_format(
                            "target protocol",
                            &request.protocol_version.to_string(),
                            "1",
                        ),
                    )?;
                    target_error::ensure(
                        request.id.is_string() || request.id.is_u64(),
                        ErrorCode::InvalidArgument,
                        "id must be a string or unsigned integer",
                    )?;
                    match request.operation.as_str() {
                        "describe" => {
                            request.no_arguments()?;
                            Ok(session.describe(Cancellation::default())?.value().clone())
                        }
                        "brief" => {
                            request.no_arguments()?;
                            Ok(session.programming_brief(Cancellation::default())?)
                        }
                        "guide" => {
                            #[derive(Deserialize)]
                            #[serde(deny_unknown_fields)]
                            struct GuideArguments {
                                runtime_contract: Option<String>,
                                declared_cuts: Option<PathBuf>,
                                context:
                                    Option<fabric_dev_context::generated::RtCommonCallerContext>,
                            }
                            let args: GuideArguments = request.arguments()?;
                            programming_guide(
                                &session,
                                args.runtime_contract.as_deref(),
                                args.declared_cuts.as_deref(),
                                args.context.as_ref(),
                            )
                        }
                        "verify" => {
                            request.no_arguments()?;
                            session.verify_current(Cancellation::default())?;
                            Ok(json!({"snapshot":ready.value()["snapshot"],"verified":true}))
                        }
                        "evidence" => {
                            #[derive(Deserialize)]
                            #[serde(deny_unknown_fields)]
                            struct EvidenceArguments {
                                output: PathBuf,
                            }
                            let args: EvidenceArguments = request.arguments()?;
                            let receipt =
                                session.export_evidence(&args.output, Cancellation::default())?;
                            log_export_size("evidence", receipt.bytes);
                            Ok(json!({"snapshot": ready.value()["snapshot"], "receipt": receipt}))
                        }
                        "export" => {
                            #[derive(Deserialize)]
                            #[serde(deny_unknown_fields)]
                            struct ExportArguments {
                                kinds: Vec<String>,
                                output: PathBuf,
                            }
                            let args: ExportArguments = request.arguments()?;
                            let kinds: Vec<_> = args.kinds.iter().map(String::as_str).collect();
                            let receipt =
                                session.export(&kinds, &args.output, Cancellation::default())?;
                            log_export_size("export", receipt.bytes);
                            Ok(json!({"snapshot": ready.value()["snapshot"], "receipt": receipt}))
                        }
                        "close" => {
                            request.no_arguments()?;
                            session.close();
                            close = true;
                            Ok(json!({"closed":true}))
                        }
                        operation => {
                            // A first-timer's pre-written file has no ready line to copy from:
                            // an omitted contract_version is the current one and an omitted
                            // snapshot is this session's own. A given value is used as written
                            // (the strict form), so a stale snapshot still fails.
                            let arguments = with_session_defaults(
                                request.arguments,
                                &ready.value()["snapshot"],
                            );
                            session
                                .query(operation, &arguments, Cancellation::default())
                                .map(|reply| reply.value().clone())
                        }
                    }
                })();
                let response = match result {
                    Ok(value) => json!({"protocol_version":1,"id":id,"status":"ok","result":value}),
                    Err(error) => {
                        json!({"protocol_version":1,"id":id,"status":"error","error":target_error::fields(&error)})
                    }
                };
                write_reply(&mut output, &response)?;
                if close {
                    break;
                }
            }
        }
    }
    Ok(())
}
