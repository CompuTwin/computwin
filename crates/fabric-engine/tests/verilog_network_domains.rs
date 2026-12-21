#![cfg(feature = "verilog")]
use serde_json::{json, Value};

fn two_planes() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let library = std::fs::read_to_string(root.join("libraries/devices/fabric.v"))
        .unwrap()
        .replace(
            "module rt_server(inout wire uplink)",
            "module rt_server(inout wire [1:0] uplink)",
        );
    std::fs::write(dir.path().join("fabric.v"), library).unwrap();
    let mut specs: Value = serde_json::from_slice(
        &std::fs::read(root.join("specifications/illustrative.json")).unwrap(),
    )
    .unwrap();
    let server = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|s| s["id"] == "illustrative.server.v1")
        .unwrap();
    server["interfaces"]["uplink"]["binding"]["terminals"] = json!(["nic0", "nic1"]);
    let mut nic1 = server["terminals"][0].clone();
    nic1["id"] = json!("nic1");
    nic1["logical_index"] = json!(1);
    server["terminals"].as_array_mut().unwrap().push(nic1);
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    std::fs::write(
        dir.path().join("design.v"),
        r#"
module network;
 wire [15:0] p0,p1;
 wire [1:0] a,b;
 rt_leaf16 plane0(.p(p0)); rt_leaf16 plane1(.p(p1));
 rt_server left(.uplink(a)); rt_server right(.uplink(b));
 rt_fiber #(.LENGTH_MM(1000)) ca0(.a(a[0]),.b(p0[0]));
 rt_fiber #(.LENGTH_MM(1000)) cb0(.a(b[0]),.b(p0[1]));
 rt_fiber #(.LENGTH_MM(1000)) ca1(.a(a[1]),.b(p1[0]));
 rt_fiber #(.LENGTH_MM(1000)) cb1(.a(b[1]),.b(p1[1]));
endmodule
module design; network net(); endmodule
"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("design.json"),
        json!({
            "format":"computwin.design.v1", "top":"design", "sources":["design.v", "fabric.v"],
            "specifications":["devices.json"], "constraints":["constraints.tcl"]
        })
        .to_string(),
    )
    .unwrap();
    let mut script = String::new();
    for plane in 0..2 {
        script.push_str(&format!("create_network_domain plane{plane}\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins {{net/left/uplink[{plane}]}}] [get_pins {{net/right/uplink[{plane}]}}]] [get_domains plane{plane}]\nset_property RT_MAX_HOP_COUNT 4 [get_domains plane{plane}]\n"));
    }
    std::fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    dir
}

#[test]
fn named_planes_select_distinct_nics_on_the_same_computers() {
    let dir = two_planes();
    let compiled = crate::phys::build(&dir.path().join("design.v"))
        .expect("named network domains are independent of physical containment");
    assert_eq!(compiled.fabric.computes.len(), 2);
    assert_eq!(compiled.fabric.connections.len(), 4);
    let groups: std::collections::BTreeSet<Vec<String>> = compiled
        .fabric
        .required_reachability_domains
        .values()
        .cloned()
        .collect();
    assert_eq!(
        groups,
        [
            vec!["net/left/nic0".into(), "net/right/nic0".into()],
            vec!["net/left/nic1".into(), "net/right/nic1".into()],
        ]
        .into_iter()
        .collect()
    );
    let (_stored, restored) = compiled.reopen().unwrap();
    assert_eq!(
        restored.fabric.required_reachability_domains,
        compiled.fabric.required_reachability_domains
    );
    compiled.assert_round_trip();
}

#[test]
fn two_plane_fixture_has_exact_native_inventory_before_domain_constraints() {
    let dir = two_planes();
    let baseline = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert_eq!(baseline.fabric.computes.len(), 2);
    assert_eq!(baseline.fabric.connections.len(), 4);
    assert!(baseline.fabric.computes.iter().all(|c| c.ports.len() == 2));

    std::fs::write(dir.path().join("constraints.tcl"), "").unwrap();
    let err = match fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        tempfile::tempdir().unwrap().path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    ) {
        Ok(_) => panic!("disjoint planes without declared domains must fail global reachability"),
        Err(err) => err,
    };
    let failed = err
        .downcast_ref::<fabric_engine::model_store::physical::FailedChecks>()
        .expect("HDL lowering succeeds without domain constraints; only design reachability fails");
    assert!(!failed.checks.report.passed());
}

#[test]
fn missing_overlapping_and_unreachable_named_membership_reject() {
    for (from, to, expected) in [
        ("[get_pins {net/right/uplink[1]}]", "", "omit NIC terminals"),
        (
            "[get_pins {net/right/uplink[1]}]",
            "[get_pins {net/right/uplink[0]}]",
            "overlapping",
        ),
        (
            "[get_pins {net/right/uplink[0]}]",
            "[get_pins {net/right/uplink[1]}]",
            "overlapping",
        ),
    ] {
        let dir = two_planes();
        let path = dir.path().join("constraints.tcl");
        let script = std::fs::read_to_string(&path).unwrap();
        std::fs::write(path, script.replace(from, to)).unwrap();
        let error = match crate::phys::build(&dir.path().join("design.v")) {
            Ok(_) => panic!("expected {expected} rejection"),
            Err(error) => error,
        };
        let message = format!("{error:#}");
        assert!(message.contains(expected), "{message}");
    }
    let dir = two_planes();
    let path = dir.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        path,
        script
            .replace("right/uplink[0]", "right/TEMP")
            .replace("right/uplink[1]", "right/uplink[0]")
            .replace("right/TEMP", "right/uplink[1]"),
    )
    .unwrap();
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("unreachable domain must reject"),
        Err(error) => error,
    };
    assert!(format!("{error:#}").contains("unreachable"), "{error:#}");
}

#[test]
fn named_domain_and_physical_cell_identity_do_not_collide() {
    let dir = two_planes();
    let path = dir.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&path).unwrap();
    std::fs::write(path, script.replace("plane0", "net")).unwrap();
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert!(compiled
        .fabric
        .required_reachability_domains
        .contains_key("domain:net"));
    let copy = compiled.clone_archive();
    {
        let db =
            rusqlite::Connection::open(copy.path().join(fabric_engine::model_store::MODEL_FILE))
                .unwrap();
        let deleted = db
            .execute(
                "DELETE FROM authored_clause WHERE rule = 'RT_REACHABILITY_TERMINALS'",
                [],
            )
            .unwrap();
        assert!(deleted > 0);
    }
    assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
    crate::phys::reseal(copy.path());
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
    assert!(fabric_engine::model_store::physical::load_primary(&db).is_err());
}

#[test]
fn named_domains_derive_planes_for_a_contract_and_keep_cell_ancestry() {
    let dir = two_planes();
    let path = dir.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        format!("{script}\nset_property RT_PLANE_FROM_DOMAIN [get_domains plane0] [create_plane plane0]\nset_property RT_PLANE_FROM_DOMAIN [get_domains plane1] [create_plane plane1]\nset c [create_contract planes]\nset_property RT_CONTRACT_PLANES [get_planes -glob {{plane*}}] $c\nset_property RT_CONTRACT_DISJOINT {{switch cable}} $c"),
    )
    .unwrap();
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert!(compiled.isolation_constraints().findings.is_empty());
    assert_eq!(
        compiled
            .constraints()
            .obligations
            .iter()
            .filter(
                |o| o.property == fabric_verilog::constraints::ConstraintProperty::PlaneFromDomain
            )
            .count(),
        2
    );
    std::fs::write(
        &path,
        script
            .replace("create_network_domain plane0", "")
            .replace("[get_domains plane0]", "[get_cells net/left]"),
    )
    .unwrap();
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("pins outside cell domain scope must reject"),
        Err(error) => error,
    };
    assert!(
        format!("{error:#}").contains("outside domain scope"),
        "{error:#}"
    );
}

#[test]
fn named_hop_failure_preserves_exact_typed_clause_references() {
    let dir = two_planes();
    let path = dir.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        path,
        script.replace("RT_MAX_HOP_COUNT 4", "RT_MAX_HOP_COUNT 3"),
    )
    .unwrap();
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("over-bound hop cap must reject"),
        Err(error) => error,
    };
    let Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(candidates)) =
        error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
    else {
        panic!("known over-bound path must be a typed infeasible candidate: {error:#}");
    };
    assert_eq!(candidates.len(), 1);
    let failure = candidates[0]
        .constraint_failure
        .as_ref()
        .expect("candidate retains typed hop rejection");
    failure.validate().unwrap();
    let references = &failure.diagnostics[0].obligations;
    assert_eq!(references.len(), 2);
    assert!(references.iter().all(
        |o| o.kind == fabric_verilog::constraints::ObjectKind::Domain
            && o.target == "plane0"
            && !o.source_refs.is_empty()
    ));
    assert!(references.iter().any(|o| o.property == "RT_MAX_HOP_COUNT"
        && o.value == fabric_verilog::constraints::ConstraintValue::Unsigned(3)));
}
