#![cfg(feature = "verilog")]
//! Meta DSF (intent) is verified by analysis (RT-ARCH-809): wiring as formulas of the authored
//! dimensions, the product's graph distances against an independent formula graph, and mutation
//! checks (`support/meta_dsf_analysis.rs`), not comparison with a saved expansion.
use serde_json::Value;
use std::{fs, path::PathBuf};

include!("support/topology_analysis.rs");
include!("support/meta_dsf_analysis.rs");

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn meta_dsf_intent_satisfies_its_parameter_derived_structure() {
    let project = copied_project();
    let native = crate::phys::build(&project.path().join("design.v"))
        .expect("full Meta DSF native source translation must exist");
    let f = &native.fabric;
    assert_eq!(
        dsf::structure_violations(f, &dsf::SOURCE, true),
        Vec::<String>::new()
    );
    assert_eq!(
        dsf::distance_violations(f, &dsf::SOURCE),
        Vec::<String>::new()
    );
    assert!(f
        .computes
        .iter()
        .all(|c| c.position_3d.is_none() && c.nvlink_ports.is_empty()));
    dsf::mutations_are_rejected(f, &dsf::SOURCE, true);
    drop(project);
    let (_stored, reopened) = native.reopen().unwrap();
    assert_eq!(
        dsf::structure_violations(&reopened.fabric, &dsf::SOURCE, true),
        Vec::<String>::new()
    );
    native.assert_round_trip();
}

use std::collections::BTreeSet;

fn connections(
    f: &fabric_model::FabricDef,
    _original: bool,
) -> BTreeSet<(String, String, fabric_model::Length, u16, String)> {
    f.connections
        .iter()
        .map(|c| {
            let mut ends = [c.src_path.clone(), c.dst_path.clone()];
            ends.sort();
            (
                ends[0].clone(),
                ends[1].clone(),
                c.length_nm.unwrap(),
                c.positions,
                serde_json::to_string(&c.medium).unwrap(),
            )
        })
        .collect()
}

fn copied_project() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    for file in ["design.v", "design.json", "constraints.tcl"] {
        fs::copy(
            root().join("examples/designs/meta-dsf-inspired").join(file),
            directory.path().join(file),
        )
        .unwrap();
    }
    fs::create_dir(directory.path().join("lib")).unwrap();
    for (source, target) in [
        ("devices/meta_dsf.v", "devices.v"),
        ("topologies/meta_dsf.v", "topology.v"),
        ("topologies/rotating_tier.v", "rotating_tier.v"),
    ] {
        fs::copy(
            root().join("libraries").join(source),
            directory.path().join("lib").join(target),
        )
        .unwrap();
    }
    fs::copy(
        root().join("specifications/configured/meta-dsf-inspired.json"),
        directory.path().join("specifications.json"),
    )
    .unwrap();
    let path = directory.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    manifest["specifications"] = serde_json::json!(["specifications.json"]);
    fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    directory
}

#[test]
fn dsf_library_specializations_keep_rows_rails_and_parallel_ports_distinct() {
    let project = copied_project();
    fs::write(
        project.path().join("design.v"),
        r#"
(* rt_spec="configured.meta_dsf.datacenter.v1" *)
module small_dc;
 rt_meta_dsf_hall #(.ROWS(1),.COMPUTE_RACKS(1)) HALL();
endmodule
(* rt_spec="configured.meta_dsf.datacenter.v1" *)
module wide_dc;
 rt_meta_dsf_hall #(.ROWS(2),.COMPUTE_RACKS(3)) HALL();
endmodule
module design;
 small_dc SMALL();
 wide_dc WIDE();
endmodule
"#,
    )
    .unwrap();
    let mut constraints = String::new();
    let mut expected = BTreeSet::new();
    for (name, rows, racks) in [("SMALL", 1, 1), ("WIDE", 2, 3)] {
        for plane in 0..8 {
            let domain = format!("{name}_plane{plane}");
            constraints.push_str(&format!("create_network_domain {domain}\nset pins {{}}\n"));
            for row in 0..rows {
                let leaf =
                    format!("{name}/HALL/rows[{row}]/row/leaf_racks[0]/unit/leaves[{plane}]/unit");
                for rack in 0..racks {
                    for node in 0..8 {
                        let computer = format!(
                            "{name}/HALL/rows[{row}]/row/racks[{rack}]/unit/nodes[{node}]/unit"
                        );
                        constraints.push_str(&format!(
                            "lappend pins {{*}}[get_pins {{{computer}/p[{plane}]}}]\n"
                        ));
                        let mut ends = [
                            format!("{computer}/nic{plane}"),
                            format!("{leaf}/p{}", rack * 8 + node),
                        ];
                        ends.sort();
                        expected.insert((
                            ends[0].clone(),
                            ends[1].clone(),
                            fabric_model::Length::from_cm(1500).unwrap(),
                            12,
                            serde_json::to_string(&fabric_model::CableMedium::Fiber).unwrap(),
                        ));
                    }
                }
            }
            constraints.push_str(&format!(
                "set_property RT_REACHABILITY_TERMINALS $pins [get_domains {domain}]\n"
            ));
            // Enumerate destination blocks, independently of the HDL mapper's
            // source/link traversal. Each source consumes 32 ports per spine.
            for spine in 0..2 {
                for port in 0..rows * 32 {
                    let row = port / 32;
                    let uplink = 2 * (port % 32) + (spine ^ (row % 2));
                    let mut ends = [
                        format!("{name}/HALL/rows[{row}]/row/leaf_racks[0]/unit/leaves[{plane}]/unit/p{}", 64+uplink),
                        format!("{name}/HALL/planes[{plane}]/plane/spine_row/rack/spines[{spine}]/unit/p{port}"),
                    ];
                    ends.sort();
                    expected.insert((
                        ends[0].clone(),
                        ends[1].clone(),
                        fabric_model::Length::from_cm(1000).unwrap(),
                        12,
                        serde_json::to_string(&fabric_model::CableMedium::Fiber).unwrap(),
                    ));
                }
            }
        }
    }
    fs::write(project.path().join("constraints.tcl"), constraints).unwrap();
    let model = crate::phys::build(&project.path().join("design.v")).unwrap();
    assert_eq!(model.fabric.computes.len(), 56);
    assert_eq!(model.fabric.connections.len(), 56 * 8 + 3 * 8 * 64);
    assert_eq!(model.fabric.required_reachability_domains.len(), 16);
    assert_eq!(connections(&model.fabric, false), expected);
    for (domain, pins) in &model.fabric.required_reachability_domains {
        let prefix = if domain.contains("SMALL") {
            "SMALL/"
        } else {
            "WIDE/"
        };
        assert!(pins.iter().all(|pin| pin.starts_with(prefix)));
        assert_eq!(pins.len(), if prefix == "SMALL/" { 8 } else { 48 });
    }
}
