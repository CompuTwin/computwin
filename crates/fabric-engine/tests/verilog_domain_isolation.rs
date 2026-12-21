#![cfg(feature = "verilog")]
use serde_json::{json, Value};

fn base_planes() -> tempfile::TempDir {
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

fn isolated_planes() -> tempfile::TempDir {
    let dir = base_planes();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let panel_specs: Value = serde_json::from_slice(
        &std::fs::read(root.join("tests/fixtures/verilog/panels/devices.json")).unwrap(),
    )
    .unwrap();
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    let mut rack = panel_specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "fixture.rack.v1")
        .unwrap()
        .clone();
    rack["modes"] = json!([{"id":"eth100", "protocol":"ethernet", "rate_bps":{"literal":100000000000u64}, "lanes":{"literal":1}}]);
    specs["components"].as_array_mut().unwrap().push(rack);
    let mut panel = panel_specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "fixture.panel.v1")
        .unwrap()
        .clone();
    for interface in panel["interfaces"].as_object_mut().unwrap().values_mut() {
        interface["required"] = json!(false);
    }
    specs["components"].as_array_mut().unwrap().push(panel);
    std::fs::write(path, specs.to_string()).unwrap();
    std::fs::write(
        dir.path().join("design.v"),
        r#"
(* rt_spec="fixture.rack.v1" *) module rack(inout wire [1:0] a,b, inout wire pf,pb);
 wire [2:0] f,k; assign pf=f[0]; assign pb=k[0]; panel patch(.front(f),.back(k));
 wire [15:0] pa,pc; assign a=pa[1:0]; assign b=pc[1:0];
 rt_leaf16 leaf_a(.p(pa)); rt_leaf16 leaf_b(.p(pc));
endmodule
(* blackbox, rt_spec="fixture.panel.v1" *) module panel(inout wire [2:0] front,back); endmodule
module network;
 wire [1:0] aa,ab,ba,bb,l,r;
 wire pf,pb; rack rack_a(.a(aa),.b(ab),.pf(pf),.pb(pb)); rack rack_b(.a(ba),.b(bb));
 rt_server left(.uplink(l)); rt_server right(.uplink(r));

 rt_fiber #(.LENGTH_MM(1000)) left_patch(.a(l[0]),.b(pf));
 rt_fiber #(.LENGTH_MM(3000)) left_trunk(.a(pb),.b(aa[0]));
 rt_fiber #(.LENGTH_MM(1000)) left_other(.a(l[1]),.b(bb[0]));
 rt_fiber #(.LENGTH_MM(1000)) right_zero(.a(r[0]),.b(ba[0]));
 rt_fiber #(.LENGTH_MM(1000)) right_one(.a(r[1]),.b(ab[0]));
 rt_fiber #(.LENGTH_MM(6000)) plane_zero(.a(aa[1]),.b(ba[1]));
 rt_fiber #(.LENGTH_MM(6000)) plane_one(.a(ab[1]),.b(bb[1]));
endmodule
module design; network net(); endmodule
"#,
    )
    .unwrap();
    let path = dir.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&path)
        .unwrap()
        .replace("RT_MAX_HOP_COUNT 4", "RT_MAX_HOP_COUNT 12");
    std::fs::write(path, format!("{script}\n{}", contract_tcl(2, None))).unwrap();
    dir
}

/// Planes derived from `plane0..plane{planes-1}` and one contract over them: no switch and no
/// cable may be in two planes. The planes are the reachability domains the design already
/// declares, so nothing lists a switch.
fn contract_tcl(planes: usize, severity: Option<&str>) -> String {
    let mut script = String::new();
    for plane in 0..planes {
        script.push_str(&format!(
            "set_property RT_PLANE_FROM_DOMAIN [get_domains plane{plane}] [create_plane plane{plane}]\n"
        ));
    }
    script.push_str(
        "set contract [create_contract independent_planes]\n\
         set_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $contract\n\
         set_property RT_CONTRACT_DISJOINT {switch cable} $contract\n",
    );
    if let Some(severity) = severity {
        script.push_str(&format!(
            "set_property RT_CONTRACT_SEVERITY {severity} $contract\n"
        ));
    }
    script
}

/// Drop the plane and contract lines, leaving the reachability domains.
fn without_contract(script: &str) -> String {
    script
        .lines()
        .filter(|line| {
            ![
                "create_plane",
                "create_contract",
                "RT_PLANE_",
                "RT_CONTRACT_",
            ]
            .iter()
            .any(|marker| line.contains(marker))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn crossed_rack_reuse_is_valid_and_preserves_passive_path() {
    let dir = isolated_planes();
    let compiled = crate::phys::build(&dir.path().join("design.v"))
        .expect("different computers may reuse racks in different planes");
    assert_eq!(compiled.fabric.connections.len(), 6);
    assert!(compiled.isolation_constraints().findings.is_empty());
    let path = compiled
        .fabric
        .connections
        .iter()
        .find(|c| c.src_path == "net/left/nic0" || c.dst_path == "net/left/nic0")
        .unwrap();
    assert_eq!(
        path.segment_cable_ids
            .iter()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>(),
        ["net/left_patch".into(), "net/left_trunk".into()]
            .into_iter()
            .collect()
    );
    compiled.assert_round_trip();
}

#[test]
fn nearby_panel_and_crossed_rack_fixture_is_valid_without_a_contract() {
    let dir = isolated_planes();
    let path = dir.path().join("constraints.tcl");
    let script = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, without_contract(&script)).unwrap();
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    assert_eq!(compiled.fabric.computes.len(), 2);
    assert_eq!(compiled.fabric.switches.len(), 4);
    assert_eq!(compiled.fabric.connections.len(), 6);
    assert!(compiled.constraints().contracts.is_empty());
}

fn compile(dir: &tempfile::TempDir) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    crate::phys::build(&dir.path().join("design.v"))
}
fn edit(dir: &tempfile::TempDir, file: &str, change: impl FnOnce(String) -> String) {
    let path = dir.path().join(file);
    std::fs::write(&path, change(std::fs::read_to_string(&path).unwrap())).unwrap();
}

#[test]
fn one_computer_reaching_one_rack_in_two_planes_is_no_longer_a_finding() {
    // The destination-rack diversity rule is gone (RT-ARCH-742): racks are plane elements only
    // when a plane lists one. Here the left server's two planes both land in rack_a, on
    // different switches, so the planes still share no switch or cable.
    let dir = isolated_planes();
    edit(&dir, "design.v", |s| {
        s.replace(".b(bb[0])", ".b(TEMP)")
            .replace(".b(ab[0])", ".b(bb[0])")
            .replace(".b(TEMP)", ".b(ab[0])")
    });
    let compiled = compile(&dir).unwrap_or_else(|error| panic!("{error:#}"));
    assert!(compiled.isolation_constraints().findings.is_empty());
}

#[test]
fn a_nic_in_two_domains_is_rejected_before_any_plane_is_derived() {
    let dir = isolated_planes();
    edit(&dir, "constraints.tcl", |s| {
        s.replace("net/right/uplink[1]", "net/left/uplink[0]")
    });
    let error = compile(&dir).unwrap_err();
    assert!(format!("{error:#}").contains("overlapping"), "{error:#}");
}

#[test]
fn a_plane_derived_from_an_unknown_domain_is_an_input_error() {
    let dir = isolated_planes();
    edit(&dir, "constraints.tcl", |s| {
        format!(
            "{s}\nset_property RT_PLANE_FROM_DOMAIN [get_domains nowhere] [get_planes plane0]\n"
        )
    });
    let error = compile(&dir).unwrap_err();
    assert!(
        format!("{error:#}").contains("requires exactly one network domain"),
        "{error:#}"
    );
}

#[test]
fn persisted_contracts_recheck_routes_and_components() {
    let dir = isolated_planes();
    let compiled = compile(&dir).unwrap();
    let isolation_json = serde_json::to_value(compiled.isolation_constraints()).unwrap();
    assert!(isolation_json.get("destinations").is_none());
    assert_eq!(
        compiled.constraints().contracts.keys().collect::<Vec<_>>(),
        ["independent_planes"]
    );
    let mut wrong = compiled.fabric.clone();
    wrong.connections[0].dst_path = "net/wrong/port".into();
    assert!(
        fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(wrong))
            .is_err()
    );
    let mut wrong = compiled.fabric.clone();
    let row = wrong
        .connections
        .iter_mut()
        .find(|c| c.segment_cable_ids.len() == 2)
        .unwrap();
    row.segment_cable_ids = vec!["net/left_patch".into()];
    assert!(
        fabric_engine::physical_routes::diagnose_physical_routes(std::sync::Arc::new(wrong))
            .is_err()
    );
    let copy = compiled.clone_archive();
    {
        let db =
            rusqlite::Connection::open(copy.path().join(fabric_engine::model_store::MODEL_FILE))
                .unwrap();
        let deleted = db.execute("DELETE FROM installed_component", []).unwrap();
        assert!(deleted > 0);
    }
    assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
    crate::phys::reseal(copy.path());
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
    let tampered = fabric_engine::model_store::physical::load_for_graph(&db);
    assert!(
        tampered.is_err()
            || fabric_engine::verilog_isolation::compose_saved_contracts(&tampered.unwrap())
                .is_err()
    );
    // The removed destinations are not read back: a model that still carries them is rejected.
    let mut legacy = isolation_json;
    legacy["destinations"] = json!({});
    assert!(
        serde_json::from_value::<fabric_engine::verilog_isolation::IsolationConstraints>(legacy)
            .is_err()
    );
}

/// RT-ARCH-742: dual top-of-rack. Each rack holds one host and one leaf of
/// each plane; the planes share no switch or cable, only racks.
fn dual_top_of_rack() -> tempfile::TempDir {
    let dir = isolated_planes();
    std::fs::write(
        dir.path().join("design.v"),
        r#"
(* rt_spec="fixture.rack.v1" *) module rack(inout wire a,b);
 wire [15:0] pa,pb; wire [1:0] u; assign a=pa[1]; assign b=pb[1];
 rt_leaf16 leaf_a(.p(pa)); rt_leaf16 leaf_b(.p(pb));
 rt_server host(.uplink(u));
 rt_fiber #(.LENGTH_MM(1000)) up_a(.a(u[0]),.b(pa[0]));
 rt_fiber #(.LENGTH_MM(1000)) up_b(.a(u[1]),.b(pb[0]));
endmodule
module network;
 wire a0,b0,a1,b1;
 rack rack_a(.a(a0),.b(b0)); rack rack_b(.a(a1),.b(b1));
 rt_fiber #(.LENGTH_MM(6000)) plane_zero(.a(a0),.b(a1));
 rt_fiber #(.LENGTH_MM(6000)) plane_one(.a(b0),.b(b1));
endmodule
module design; network net(); endmodule
"#,
    )
    .unwrap();
    edit(&dir, "constraints.tcl", |s| {
        s.replace("net/left/uplink", "net/rack_a/host/uplink")
            .replace("net/right/uplink", "net/rack_b/host/uplink")
    });
    dir
}

/// The case the old own-rack exemption existed for: every host shares its rack with a leaf of
/// each plane. Planes are sets of switches and cables, not racks, so it passes with no
/// exemption written anywhere.
#[test]
fn dual_top_of_rack_passes_without_an_own_rack_exemption() {
    let dir = dual_top_of_rack();
    let compiled = compile(&dir).unwrap_or_else(|error| panic!("{error:#}"));
    assert!(compiled.isolation_constraints().findings.is_empty());
    let script = std::fs::read_to_string(dir.path().join("constraints.tcl")).unwrap();
    assert!(!script.contains("RT_ISOLATION"), "{script}");
    let constraints = compiled.constraints();
    let analyses = fabric_engine::verilog_isolation::analyze_contracts(
        &compiled.components,
        &constraints,
        &compiled.fabric,
        fabric_engine::verilog_isolation::ClosureRule::Claim,
    )
    .unwrap();
    // Each plane owns its two leaves (one per rack): the racks are in neither plane.
    for (plane, leaf) in [("plane0", "leaf_a"), ("plane1", "leaf_b")] {
        let switches: Vec<_> = analyses[0].plane_elements[plane]
            .iter()
            .filter(|(kind, _)| kind == "switch")
            .map(|(_, id)| id.as_str())
            .collect();
        assert_eq!(
            switches,
            [format!("net/rack_a/{leaf}"), format!("net/rack_b/{leaf}")]
        );
    }
}

#[test]
fn planes_sharing_a_switch_or_cable_reject_naming_what_they_share() {
    // A crosslink inside rack_a joins plane0's leaf to plane1's leaf, so
    // the leaves and the crosslink cable are in both planes.
    let dir = crossed_planes(None);
    let error = format!("{:#}", compile(&dir).unwrap_err());
    for expected in [
        "plane contract independent_planes:",
        "switch net/rack_a/leaf_a is in planes plane0, plane1",
        "switch net/rack_a/leaf_b is in planes plane0, plane1",
        "cable net/rack_a/cross is in planes plane0, plane1",
        "link net/rack_a/leaf_a/p2 - net/rack_a/leaf_b/p2 over net/rack_a/cross joins planes plane0 and plane1",
    ] {
        assert!(error.contains(expected), "{expected}: {error}");
    }
}

#[test]
fn planes_over_switches_of_any_tier_are_judged_alike() {
    // Plane1's switches are spines, as for a spine-attached management host.
    let dir = dual_top_of_rack();
    edit(&dir, "design.v", |s| {
        s.replace("rt_leaf16 leaf_b(.p(pb));", "rt_spine16 leaf_b(.p(pb));")
    });
    compile(&dir).unwrap_or_else(|error| panic!("{error:#}"));
}

/// dual_top_of_rack with a crosslink in every rack joining plane0's leaf to
/// plane1's, and `severity` set on the contract when given.
fn crossed_planes(severity: Option<&str>) -> tempfile::TempDir {
    let dir = dual_top_of_rack();
    edit(&dir, "design.v", |s| {
        s.replace(
            " rt_fiber #(.LENGTH_MM(1000)) up_b(.a(u[1]),.b(pb[0]));",
            " rt_fiber #(.LENGTH_MM(1000)) up_b(.a(u[1]),.b(pb[0]));\n rt_fiber #(.LENGTH_MM(1000)) cross(.a(pa[2]),.b(pb[2]));",
        )
    });
    if let Some(severity) = severity {
        edit(&dir, "constraints.tcl", |s| {
            format!("{s}\nset_property RT_CONTRACT_SEVERITY {severity} [get_contracts independent_planes]\n")
        });
    }
    dir
}

fn findings_json(compiled: &crate::phys::PhysicalTestBuild) -> Vec<Value> {
    serde_json::to_value(&compiled.isolation_constraints().findings)
        .unwrap()
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn warning_severity_accepts_a_violation_and_reports_the_findings() {
    // `error` is the default and the explicit spelling alike.
    for severity in [None, Some("error")] {
        let error = format!("{:#}", compile(&crossed_planes(severity)).unwrap_err());
        assert!(
            error.contains("cable net/rack_a/cross is in planes plane0, plane1"),
            "{error}"
        );
    }
    let compiled = compile(&crossed_planes(Some("warning"))).unwrap_or_else(|e| panic!("{e:#}"));
    let findings = findings_json(&compiled);
    let of = |kind: &str, element_kind: &str| {
        findings
            .iter()
            .filter(|f| {
                f["kind"] == kind && f.get("element_kind").is_none_or(|k| k == element_kind)
            })
            .count()
    };
    // Both racks carry a crosslink: its cable and the two leaves it joins are in both planes.
    assert_eq!(of("shared_element", "switch"), 4, "{findings:?}");
    assert_eq!(of("shared_element", "cable"), 2, "{findings:?}");
    assert_eq!(of("crossing_link", ""), 2, "{findings:?}");
    assert!(findings
        .iter()
        .all(|f| f["contract"] == "independent_planes" && f["severity"] == "warning"));
    assert!(findings
        .iter()
        .all(|f| f["planes"] == json!(["plane0", "plane1"])));
    let crossing = findings
        .iter()
        .find(|f| f["kind"] == "crossing_link")
        .unwrap();
    assert_eq!(crossing["assembly"], json!(["net/rack_a/cross"]));
    assert_eq!(
        crossing["ports"],
        json!(["net/rack_a/leaf_a/p2", "net/rack_a/leaf_b/p2"])
    );
    // A clean design has no findings, and an unknown severity is an input error.
    let clean = compile(&dual_top_of_rack()).unwrap();
    assert!(clean.isolation_constraints().findings.is_empty());
    let error = format!("{:#}", compile(&crossed_planes(Some("info"))).unwrap_err());
    assert!(
        error.contains("must be \"error\" or \"warning\""),
        "{error}"
    );
}

#[test]
fn conflicting_severities_on_one_contract_are_rejected() {
    // (a) The constraint frontend rejects two authored values on one contract.
    let dir = crossed_planes(Some("warning"));
    edit(&dir, "constraints.tcl", |s| {
        format!("{s}\nset_property RT_CONTRACT_SEVERITY error [get_contracts independent_planes]\n")
    });
    let error = format!("{:#}", compile(&dir).unwrap_err());
    assert!(
        error.contains("conflicting RT_CONTRACT_SEVERITY on"),
        "{error}"
    );
    // (b) A persisted model carrying both values reaches the contract reader.
    let compiled = compile(&crossed_planes(Some("warning"))).unwrap_or_else(|e| panic!("{e:#}"));
    let mut constraints = compiled.constraints();
    let original = constraints
        .obligations
        .iter()
        .find(|o| {
            o.property == fabric_verilog::constraints::ConstraintProperty::ContractSeverity
                && o.target == "independent_planes"
        })
        .unwrap()
        .clone();
    let mut clone = original;
    clone.value = fabric_verilog::constraints::ConstraintValue::Text("error".into());
    constraints.obligations.push(clone);
    let error = format!(
        "{:#}",
        fabric_engine::verilog_isolation::analyze_contracts(
            &compiled.components,
            &constraints,
            &compiled.fabric,
            fabric_engine::verilog_isolation::ClosureRule::Claim,
        )
        .unwrap_err()
    );
    assert!(
        error.contains("conflicting RT_CONTRACT_SEVERITY"),
        "{error}"
    );
}

fn verify_stored_isolation(stored: &fabric_engine::model_store::StoredModel) -> anyhow::Result<()> {
    use fabric_model::isolation::ISOLATION_FINDINGS_ENCODING;
    let token = stored
        .producer
        .get("isolation_encoding")
        .and_then(Value::as_str)
        .unwrap_or("");
    anyhow::ensure!(
        token == ISOLATION_FINDINGS_ENCODING,
        "unsupported isolation evidence format: found {token}, accepted {ISOLATION_FINDINGS_ENCODING}"
    );
    let disclosures = stored.disclosures()?;
    let recomputed =
        fabric_engine::verilog_isolation::compose_saved_contracts(stored)?.unwrap_or_default();
    anyhow::ensure!(
        disclosures.isolation_findings == recomputed.findings,
        "persisted isolation findings differ from the findings recomputed from the model"
    );
    Ok(())
}

#[test]
fn accepted_findings_persist_and_must_match_on_reload() {
    let compiled = compile(&crossed_planes(Some("warning"))).unwrap_or_else(|e| panic!("{e:#}"));
    let (reopened, _) = compiled.reopen().unwrap();
    assert_eq!(
        reopened.producer["isolation_constraints"]["findings"],
        serde_json::to_value(&compiled.isolation_constraints().findings).unwrap()
    );
    assert_eq!(
        reopened.producer["isolation_constraints"]["findings"]
            .as_array()
            .unwrap()
            .len(),
        8
    );
    let accepted = fabric_model::isolation::ISOLATION_FINDINGS_ENCODING;
    assert_eq!(accepted, "computwin.isolation-findings.v1");
    assert_eq!(reopened.producer["isolation_encoding"], accepted);
    verify_stored_isolation(&reopened).unwrap();

    // Persisted findings must equal the recomputation.
    let mut removed = reopened.clone();
    removed
        .producer
        .get_mut("isolation_constraints")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("findings");
    assert!(
        format!("{:#}", verify_stored_isolation(&removed).unwrap_err())
            .contains("persisted isolation findings differ")
    );
    let mut edited = reopened.clone();
    edited.producer.get_mut("isolation_constraints").unwrap()["findings"][0]["message"] =
        json!("nothing to see");
    assert!(
        format!("{:#}", verify_stored_isolation(&edited).unwrap_err())
            .contains("persisted isolation findings differ")
    );

    // One format: v1 is read (above); any other token, and a missing one, is rejected with
    // the common message.
    for found in [
        "computwin.isolation-findings.v2",
        "computwin.isolation-findings.v0",
        "racktwin.isolation-findings.v1",
        "",
    ] {
        let mut other = reopened.clone();
        other
            .producer
            .insert("isolation_encoding".into(), json!(found));
        let err = format!("{:#}", verify_stored_isolation(&other).unwrap_err());
        assert!(
            err.contains(&format!(
                "unsupported isolation evidence format: found {found}, accepted {accepted}"
            )),
            "{found}: {err}"
        );
    }
    let mut missing = reopened.clone();
    missing.producer.remove("isolation_encoding");
    assert!(
        format!("{:#}", verify_stored_isolation(&missing).unwrap_err()).contains(&format!(
            "unsupported isolation evidence format: found , accepted {accepted}"
        ))
    );

    // A clean warning design carries the token and no findings key.
    let clean_dir = dual_top_of_rack();
    edit(&clean_dir, "constraints.tcl", |s| {
        format!(
            "{s}\nset_property RT_CONTRACT_SEVERITY warning [get_contracts independent_planes]\n"
        )
    });
    let clean_build = compile(&clean_dir).unwrap();
    let (clean, _) = clean_build.reopen().unwrap();
    assert_eq!(clean.producer["isolation_encoding"], accepted);
    assert!(clean.producer["isolation_constraints"]
        .get("findings")
        .is_none());
    verify_stored_isolation(&clean).unwrap();

    // An error-mode model carries the token and no findings.
    let error_build = compile(&dual_top_of_rack()).unwrap();
    let (error_mode, _) = error_build.reopen().unwrap();
    assert_eq!(error_mode.producer["isolation_encoding"], accepted);
    assert!(error_mode.producer["isolation_constraints"]
        .get("findings")
        .is_none());
    verify_stored_isolation(&error_mode).unwrap();
    let mut injected = error_mode;
    injected
        .producer
        .get_mut("isolation_constraints")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .insert(
            "findings".into(),
            reopened.producer["isolation_constraints"]["findings"].clone(),
        );
    assert!(verify_stored_isolation(&injected).is_err());
}

/// RT-ARCH-766 F11: a position-only connector spelling is rejected once at
/// lowering, naming the face that uses it and RT-ARCH-740, even when the
/// design declares a plane contract (whose route proof would otherwise abort on the
/// catalog-key error first).
#[test]
fn custom_connector_is_rejected_at_lowering_with_a_contract_declared() {
    let dir = isolated_planes();
    let path = dir.path().join("devices.json");
    let specs = std::fs::read_to_string(&path)
        .unwrap()
        .replace("\"LcDuplex\"", "\"custom2\"");
    std::fs::write(&path, specs).unwrap();
    let message = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("custom2 lowered"),
        Err(error) => format!("{error:#}"),
    };
    assert!(
        message.contains("uses position-only connector 'custom2'"),
        "{message}"
    );
    assert!(message.contains("RT-ARCH-740"), "{message}");
    assert!(
        !message.contains("plane contracts require authoritative complete physical routes"),
        "{message}"
    );
    assert!(
        !message.contains("expected a supplied connector catalog key"),
        "{message}"
    );
}

/// Three planes in two typed racks, one leaf per plane in each rack (RT-ARCH-765).
/// The left server's three NICs land in rack_a, the right server's in
/// rack_b, and plane trunks join peer leaves. With `cross`, rack_a joins
/// leaf_a to leaf_b and rack_b joins leaf_b to leaf_c, so plane0 and plane2
/// reach plane1's switches but never each other's. Severity is warning, so every finding
/// is listed.
fn three_planes(cross: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let library = std::fs::read_to_string(root.join("libraries/devices/fabric.v"))
        .unwrap()
        .replace(
            "module rt_server(inout wire uplink)",
            "module rt_server(inout wire [2:0] uplink)",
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
    server["interfaces"]["uplink"]["binding"]["terminals"] = json!(["nic0", "nic1", "nic2"]);
    for index in 1..3 {
        let mut nic = server["terminals"][0].clone();
        nic["id"] = json!(format!("nic{index}"));
        nic["logical_index"] = json!(index);
        server["terminals"].as_array_mut().unwrap().push(nic);
    }
    let panel_specs: Value = serde_json::from_slice(
        &std::fs::read(root.join("tests/fixtures/verilog/panels/devices.json")).unwrap(),
    )
    .unwrap();
    let mut rack = panel_specs["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "fixture.rack.v1")
        .unwrap()
        .clone();
    rack["modes"] = json!([{"id":"eth100", "protocol":"ethernet", "rate_bps":{"literal":100000000000u64}, "lanes":{"literal":1}}]);
    specs["components"].as_array_mut().unwrap().push(rack);
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    let rack_module = |name: &str, link: &str| {
        format!(
            r#"(* rt_spec="fixture.rack.v1" *) module {name}(inout wire [1:0] a,b,c);
 wire [15:0] pa,pb,pc; assign a=pa[1:0]; assign b=pb[1:0]; assign c=pc[1:0];
 rt_leaf16 leaf_a(.p(pa)); rt_leaf16 leaf_b(.p(pb)); rt_leaf16 leaf_c(.p(pc));
 {}
endmodule
"#,
            if cross { link } else { "" }
        )
    };
    let design = format!(
        r#"{}{}
module network;
 wire [1:0] aa,ab,ac,ba,bb,bc; wire [2:0] l,r;
 rack_ab rack_a(.a(aa),.b(ab),.c(ac));
 rack_bc rack_b(.a(ba),.b(bb),.c(bc));
 rt_server left(.uplink(l)); rt_server right(.uplink(r));
 rt_fiber #(.LENGTH_MM(1000)) l0(.a(l[0]),.b(aa[0]));
 rt_fiber #(.LENGTH_MM(1000)) l1(.a(l[1]),.b(ab[0]));
 rt_fiber #(.LENGTH_MM(1000)) l2(.a(l[2]),.b(ac[0]));
 rt_fiber #(.LENGTH_MM(1000)) r0(.a(r[0]),.b(ba[0]));
 rt_fiber #(.LENGTH_MM(1000)) r1(.a(r[1]),.b(bb[0]));
 rt_fiber #(.LENGTH_MM(1000)) r2(.a(r[2]),.b(bc[0]));
 rt_fiber #(.LENGTH_MM(6000)) plane_zero(.a(aa[1]),.b(ba[1]));
 rt_fiber #(.LENGTH_MM(6000)) plane_one(.a(ab[1]),.b(bb[1]));
 rt_fiber #(.LENGTH_MM(6000)) plane_two(.a(ac[1]),.b(bc[1]));
endmodule
module design; network net(); endmodule
"#,
        rack_module(
            "rack_ab",
            "rt_fiber #(.LENGTH_MM(1000)) cross(.a(pa[3]),.b(pb[3]));"
        ),
        rack_module(
            "rack_bc",
            "rt_fiber #(.LENGTH_MM(1000)) cross(.a(pb[3]),.b(pc[3]));"
        ),
    );
    std::fs::write(dir.path().join("design.v"), design).unwrap();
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
    for plane in 0..3 {
        script.push_str(&format!("create_network_domain plane{plane}\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins {{net/left/uplink[{plane}]}}] [get_pins {{net/right/uplink[{plane}]}}]] [get_domains plane{plane}]\n"));
    }
    script.push_str(&contract_tcl(3, Some("warning")));
    std::fs::write(dir.path().join("constraints.tcl"), script).unwrap();
    dir
}

#[test]
fn three_independent_planes_have_no_findings() {
    let compiled = compile(&three_planes(false)).unwrap_or_else(|e| panic!("{e:#}"));
    assert!(compiled.isolation_constraints().findings.is_empty());
}

#[test]
fn three_planes_report_only_the_pairs_that_share() {
    let compiled = compile(&three_planes(true)).unwrap_or_else(|e| panic!("{e:#}"));
    let findings = findings_json(&compiled);
    let pairs = |kind: &str, element_kind: Option<&str>| -> Vec<(String, Value)> {
        let mut pairs: Vec<_> = findings
            .iter()
            .filter(|f| {
                f["kind"] == kind
                    && element_kind.is_none_or(|expected| f["element_kind"] == expected)
            })
            .map(|f| {
                (
                    f.get("element")
                        .or_else(|| f.get("link"))
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .to_owned(),
                    f["planes"].clone(),
                )
            })
            .collect();
        pairs.sort_by_key(|p| p.0.clone());
        pairs
    };
    // Plane0 and plane2 reach plane1's regions but never each other's: no finding names that
    // pair, and each crosslink joins exactly the two planes it touches.
    assert_eq!(
        pairs("shared_element", Some("cable")),
        [
            ("net/rack_a/cross".to_owned(), json!(["plane0", "plane1"])),
            ("net/rack_b/cross".to_owned(), json!(["plane1", "plane2"])),
        ]
    );
    assert_eq!(
        pairs("shared_element", Some("switch")),
        [
            ("net/rack_a/leaf_a".to_owned(), json!(["plane0", "plane1"])),
            ("net/rack_a/leaf_b".to_owned(), json!(["plane0", "plane1"])),
            ("net/rack_b/leaf_b".to_owned(), json!(["plane1", "plane2"])),
            ("net/rack_b/leaf_c".to_owned(), json!(["plane1", "plane2"])),
        ]
    );
    let crossing = pairs("crossing_link", None);
    assert_eq!(crossing.len(), 2, "{crossing:?}");
    assert_eq!(crossing[0].1, json!(["plane0", "plane1"]));
    assert_eq!(crossing[1].1, json!(["plane1", "plane2"]));
    assert!(findings
        .iter()
        .all(|f| f["planes"] != json!(["plane0", "plane2"])));
}
