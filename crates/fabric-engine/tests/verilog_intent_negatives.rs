#![cfg(feature = "verilog")]
use serde_json::Value;
use std::{fs, path::PathBuf};
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The semantic reason each case is invalid, as a predicate of its parameters. The native error must
/// name this reason; the case's correction must make it stop holding.
fn reason_holds(case: &str, p: &Value) -> bool {
    let n = |k: &str| p[k].as_i64().unwrap();
    let (leaves, spines, ports) = (n("LEAVES"), n("SPINES"), n("LEAF_PORTS"));
    match case {
        "duplicate_tier_names" => p["LEAF_ID"] == p["SPINE_ID"],
        // The ratio must be at least one: num >= den > 0.
        "impossible_oversub" => n("OVERSUB_DEN") <= 0 || n("OVERSUB_NUM") < n("OVERSUB_DEN"),
        // Uplinks of all leaves exceed the ports of all spines (down = ports * num / (num + den)).
        "insufficient_spine_ports" => {
            let (num, den) = (n("OVERSUB_NUM"), n("OVERSUB_DEN"));
            let up = ports - ports * num / (num + den);
            leaves * up > spines * n("SPINE_PORTS")
        }
        "missing_endpoints" => n("ENDPOINTS") <= 0,
        other => panic!("unknown case {other}"),
    }
}

fn fixtures() -> PathBuf {
    root().join("tests/fixtures/verilog/intent-negatives")
}
#[test]
fn native_intent_negatives_retain_original_semantic_reasons() {
    let cases: Value =
        serde_json::from_slice(&fs::read(fixtures().join("cases.json")).unwrap()).unwrap();
    for case in cases["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        assert!(
            reason_holds(name, &case["parameters"]),
            "{name}: the stated parameters do not exhibit the semantic reason"
        );
        let mut corrected = case["parameters"].clone();
        for (key, value) in case["correction"].as_object().unwrap() {
            corrected[key] = value.clone();
        }
        assert!(
            !reason_holds(name, &corrected),
            "{name}: the correction does not remove the reason"
        );
        let path = fixtures()
            .join(case["name"].as_str().unwrap())
            .join("design.v");
        let manifest: Value =
            serde_json::from_slice(&fs::read(path.with_file_name("design.json")).unwrap()).unwrap();
        assert_eq!(manifest["parameters"], case["parameters"]);
        let error = match crate::phys::build(&path) {
            Ok(_) => panic!("invalid topology must reject"),
            Err(error) => error,
        };
        assert!(
            format!("{error:#}").contains(&format!(
                "ERROR: Module `\\{}' referenced",
                case["diagnostic"].as_str().unwrap()
            )),
            "wrong native rejection: {error:#}"
        );
    }
}

fn corrected_project(case: &Value) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    for file in ["two_tier.v", "devices.v", "specifications.json"] {
        fs::copy(fixtures().join(file), dir.path().join(file)).unwrap();
    }
    fs::copy(
        fixtures()
            .join(case["name"].as_str().unwrap())
            .join("design.v"),
        dir.path().join("design.v"),
    )
    .unwrap();
    let mut manifest: Value = serde_json::from_slice(
        &fs::read(
            fixtures()
                .join(case["name"].as_str().unwrap())
                .join("design.json"),
        )
        .unwrap(),
    )
    .unwrap();
    manifest["sources"] = serde_json::json!(["design.v", "two_tier.v", "devices.v"]);
    manifest["specifications"] = serde_json::json!(["specifications.json"]);
    for (name, value) in case["correction"].as_object().unwrap() {
        manifest["parameters"][name] = value.clone();
    }
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    dir
}
#[test]
fn correcting_only_the_offending_parameter_produces_exact_real_wiring() {
    use std::collections::BTreeSet;
    let cases: Value =
        serde_json::from_slice(&fs::read(fixtures().join("cases.json")).unwrap()).unwrap();
    for case in cases["cases"].as_array().unwrap() {
        let dir = corrected_project(case);
        let model = crate::phys::build(&dir.path().join("design.v")).unwrap();
        let mut params = case["parameters"].clone();
        for (key, value) in case["correction"].as_object().unwrap() {
            params[key] = value.clone();
        }
        let n = |name: &str| params[name].as_u64().unwrap() as usize;
        let (leaves, spines, ports, endpoints) =
            (n("LEAVES"), n("SPINES"), n("LEAF_PORTS"), n("ENDPOINTS"));
        assert_eq!(model.fabric.computes.len(), endpoints);
        assert_eq!(model.fabric.switches.len(), leaves + spines);
        assert!(model
            .fabric
            .computes
            .iter()
            .all(|c| c.num_nics == 1 && c.height_u == Some(1)));
        for switch in &model.fabric.switches {
            assert_eq!(
                switch.num_ports as usize,
                if switch.tier == "leaf" {
                    ports
                } else {
                    n("SPINE_PORTS")
                }
            );
            assert_eq!(switch.height_u, Some(1));
        }
        let down = ports / 2;
        let up = ports - down;
        let pair = |a: String, b: String| if a < b { (a, b) } else { (b, a) };
        let mut expected = BTreeSet::new();
        for endpoint in 0..endpoints {
            expected.insert(pair(
                format!("topology/valid/hosts[{endpoint}]/device/nic0"),
                format!(
                    "topology/valid/leaves[{}]/device/p{}",
                    endpoint % leaves,
                    endpoint / leaves
                ),
            ));
        }
        for leaf in 0..leaves {
            for uplink in 0..up {
                expected.insert(pair(
                    format!("topology/valid/leaves[{leaf}]/device/p{}", down + uplink),
                    format!(
                        "topology/valid/spines[{}]/device/p{}",
                        uplink % spines,
                        leaf * (up / spines) + uplink / spines
                    ),
                ));
            }
        }
        let actual = model
            .fabric
            .connections
            .iter()
            .map(|c| pair(c.src_path.clone(), c.dst_path.clone()))
            .collect::<BTreeSet<_>>();
        assert_eq!(actual, expected);
        assert_eq!(actual.len(), endpoints + leaves * up);
        let link_configurations = model.link_configurations();
        assert_eq!(link_configurations.len(), actual.len());
        assert!(link_configurations
            .values()
            .all(|c| c.rate_bps == Some(100_000_000_000)));
        let view =
            fabric_engine::materialization::materialize(&model.fabric, Default::default()).unwrap();
        assert!(view.cables.iter().all(|c| c.strand_count == 12));
        for device in &view.devices {
            let parents = &device
                .hardware_facts
                .as_ref()
                .unwrap()
                .port_capacity_partitions;
            assert_eq!(parents.len(), device.ports.len());
            assert!(parents.iter().all(|p| p.form_factor == "QSFP-DD"
                && p.capacity_bps == 100_000_000_000
                && p.slices.len() == 1
                && p.slices[0].capacity_bps == 100_000_000_000));
        }
        assert!(fabric_trust::validate_materialized(&model.fabric, &view).is_empty());
        model.assert_round_trip();
    }
}

#[test]
fn guards_follow_parameter_values_and_reject_capacity_boundary() {
    let cases: Value =
        serde_json::from_slice(&fs::read(fixtures().join("cases.json")).unwrap()).unwrap();
    for case in cases["cases"].as_array().unwrap() {
        let dir = corrected_project(case);
        let path = dir.path().join("design.json");
        let mut manifest: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        match case["name"].as_str().unwrap() {
            "duplicate_tier_names" => {
                manifest["parameters"]["LEAF_ID"] = serde_json::json!("renamed");
                manifest["parameters"]["SPINE_ID"] = serde_json::json!("renamed");
            }
            "impossible_oversub" => manifest["parameters"]["OVERSUB_NUM"] = serde_json::json!(-3),
            "insufficient_spine_ports" => {
                manifest["parameters"]["SPINE_PORTS"] = serde_json::json!(191)
            }
            "missing_endpoints" => manifest["parameters"]["ENDPOINTS"] = serde_json::json!(-1),
            _ => panic!(),
        }
        fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        let error = match crate::phys::build(&dir.path().join("design.v")) {
            Ok(_) => panic!("invalid semantic boundary must reject"),
            Err(error) => error,
        };
        assert!(
            format!("{error:#}").contains(&format!(
                "ERROR: Module `\\{}' referenced",
                case["diagnostic"].as_str().unwrap()
            )),
            "wrong semantic boundary: {error:#}"
        );
    }
}
