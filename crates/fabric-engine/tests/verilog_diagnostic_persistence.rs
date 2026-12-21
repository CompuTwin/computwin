#![cfg(feature = "verilog")]
use serde_json::{json, Value};
use std::{fs, path::PathBuf};
fn verify_persisted_resolution(
    stored: &fabric_engine::model_store::StoredModel,
    resolution: &Value,
) -> anyhow::Result<()> {
    use fabric_engine::verilog_persistence::NativeSourcePathError;
    use fabric_verilog::constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass};
    use std::path::{Component, Path};

    let sources: std::collections::BTreeMap<&str, &str> = stored
        .sources
        .iter()
        .map(|s| (s.path.as_str(), s.sha256.as_str()))
        .collect();
    let check_path = |context: &'static str, raw: &str| -> anyhow::Result<()> {
        let p = Path::new(raw);
        if p.is_absolute() || !p.components().all(|c| matches!(c, Component::Normal(_))) {
            return Err(NativeSourcePathError {
                context,
                path: raw.to_owned(),
            }
            .into());
        }
        Ok(())
    };
    let parsed: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(resolution.clone())?;
    for candidate in &parsed.candidates {
        let Some(failure) = &candidate.constraint_failure else {
            continue;
        };
        failure.validate()?;
        anyhow::ensure!(
            !matches!(failure.class, ConstraintFailureClass::EnvironmentError),
            "candidate exclusion lacks hard constraint classification"
        );
        for diag in &failure.diagnostics {
            for decl in &diag.declarations {
                for src in &decl.source_refs {
                    check_path("diagnostic declaration", &src.document.path)?;
                    anyhow::ensure!(
                        sources.get(src.document.path.as_str()).copied()
                            == src.document.sha256.as_deref(),
                        "diagnostic declaration source digest mismatch"
                    );
                }
            }
            if let Some(rack) = &diag.rack_placement {
                for (path, decl) in rack
                    .rack
                    .iter()
                    .map(|r| (r.path.as_str(), r.declaration.as_ref()))
                    .chain(
                        rack.devices
                            .iter()
                            .map(|d| (d.path.as_str(), d.declaration.as_ref())),
                    )
                {
                    let decl = decl.ok_or_else(|| {
                        anyhow::anyhow!(
                            "persisted rack diagnostic reference {path} has no HDL declaration"
                        )
                    })?;
                    anyhow::ensure!(decl.line.is_some(), "HDL declaration at {path} has no line");
                    check_path("diagnostic HDL declaration", &decl.document.path)?;
                    anyhow::ensure!(
                        sources.get(decl.document.path.as_str()).copied()
                            == decl.document.sha256.as_deref(),
                        "HDL declaration source digest mismatch at {path}"
                    );
                }
            }
        }
        let _: &ConstraintFailure = failure;
    }
    if let Some(captured) = stored.constraint_declarations()? {
        let known_ids: std::collections::BTreeSet<String> = captured
            .domains
            .values()
            .filter_map(|d| {
                let origin = d.origins.first()?;
                let sha = sources.get(origin.file.as_str())?;
                Some(format!(
                    "{}:{}:{:?}:{}",
                    d.name, origin.file, origin.line, sha
                ))
            })
            .collect();
        let known_names: std::collections::BTreeSet<&str> =
            captured.domains.keys().map(String::as_str).collect();
        if !known_names.is_empty() {
            for candidate in &parsed.candidates {
                if let Some(failure) = &candidate.constraint_failure {
                    for diag in &failure.diagnostics {
                        if diag
                            .obligations
                            .iter()
                            .any(|o| o.property == "RT_MAX_HOP_COUNT")
                        {
                            anyhow::ensure!(
                                !diag.declarations.is_empty()
                                    && diag
                                        .declarations
                                        .iter()
                                        .all(|d| known_names.contains(d.name.as_str())),
                                "missing or forged domain declaration in candidate diagnostic"
                            );
                            let _ = &known_ids;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

#[test]
fn actual_rejected_domain_candidate_retains_declaration_identity_and_rejects_mutations() {
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    let mut switch = specs["components"][0].clone();
    switch["id"] = json!("fixture.switch.v1");
    switch["kind"] = json!("switch");
    switch["switch_tier"] = json!("leaf");
    switch["interfaces"] = json!({"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p0"]},"required":true},"b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p1"]},"required":true}});
    let mut terminal = switch["terminals"][0].clone();
    terminal["id"] = json!("p0");
    let mut other = terminal.clone();
    other["id"] = json!("p1");
    other["logical_index"] = json!(1);
    switch["terminals"] = json!([terminal, other]);
    specs["components"].as_array_mut().unwrap().push(switch);
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        dir.path().join("design.v"),
        r#"
(* blackbox,rt_spec="example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox,rt_spec="example.fiber.v1" *) module fiber(inout wire a,b); endmodule
(* blackbox,rt_spec="fixture.switch.v1" *) module sw(inout wire a,b); endmodule
module design #(parameter LONG=0);
 wire l,r; server left(.uplink(l)); server right(.uplink(r));
 generate if(LONG==0) begin: short_path
  fiber cable(.a(l),.b(r));
 end else begin: long_path
  wire a,b; sw hop(.a(a),.b(b)); fiber first(.a(l),.b(a)); fiber last(.a(b),.b(r));
 end endgenerate
endmodule
"#,
    )
    .unwrap();
    fs::write(dir.path().join("design.json"),json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],"specifications":["devices.json"],"constraints":["domains.tcl"],"parameter_domains":{"LONG":[0,1]}}).to_string()).unwrap();
    fs::write(dir.path().join("domains.tcl"),"create_network_domain {plane/[0]}\nset_property RT_REACHABILITY_TERMINALS [concat [get_pins left/uplink] [get_pins right/uplink]] [get_domains {plane/[0]}]\nset_property RT_MAX_HOP_COUNT 1 [get_domains {plane/[0]}]\n").unwrap();
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    let resolution = compiled.resolution();
    let rejected = resolution
        .candidates
        .iter()
        .position(|c| !c.feasible)
        .expect("long path must violate one-hop cap");
    let failure = resolution.candidates[rejected]
        .constraint_failure
        .as_ref()
        .unwrap();
    failure.validate().unwrap();
    assert_eq!(failure.diagnostics[0].declarations.len(), 1);
    assert_eq!(failure.diagnostics[0].declarations[0].name, "plane/[0]");
    assert_eq!(
        failure.diagnostics[0].declarations[0].source_refs[0].line,
        Some(1)
    );
    dir.close().unwrap();
    let (reopened, _) = compiled.reopen().unwrap();
    compiled.assert_round_trip();
    let resolution_json = serde_json::to_value(&resolution).unwrap();
    verify_persisted_resolution(&reopened, &resolution_json).unwrap();
    let other_input_hash = json!(
        reopened
            .sources
            .iter()
            .find(|input| input.path.ends_with("design.v"))
            .unwrap()
            .sha256
    );
    for mutation in 0..5 {
        let mut bad = resolution_json.clone();
        let diagnostic = &mut bad["candidates"][rejected]["constraint_failure"]["diagnostics"][0];
        match mutation {
            0 => diagnostic["declarations"][0]["id"] = json!("0".repeat(64)),
            1 => diagnostic["declarations"][0]["name"] = json!("forged"),
            2 => {
                diagnostic["declarations"][0]["source_refs"][0]["document"]["sha256"] =
                    json!("0".repeat(64))
            }
            3 => diagnostic["declarations"] = json!([]),
            _ => {
                diagnostic["declarations"][0]["source_refs"][0]["document"]["sha256"] =
                    other_input_hash.clone()
            }
        }
        assert!(
            verify_persisted_resolution(&reopened, &bad).is_err(),
            "mutation {mutation}"
        );
    }
    // RT-ARCH-771: environment_error is a run outcome, never persisted
    // candidate evidence; a candidate relabelled with it is rejected.
    let mut bad = resolution_json;
    let failure = &mut bad["candidates"][rejected]["constraint_failure"];
    failure["class"] = json!("environment_error");
    failure["diagnostics"][0]["code"] = json!("environment_error");
    let error = verify_persisted_resolution(&reopened, &bad)
        .err()
        .expect("environment_error candidate evidence must be rejected");
    assert!(
        format!("{error:#}").contains("lacks hard constraint classification"),
        "{error:#}"
    );
}

/// RT-ARCH-128 box 3(c): a rejected candidate's rack-overlap diagnostic keeps
/// the authored HDL instance declarations through persistence, and a forged
/// declaration digest or line is rejected on reload.
#[test]
fn rejected_rack_overlap_candidate_persists_hdl_declarations_and_rejects_forgery() {
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    let mut big = specs["components"][0].clone();
    big["id"] = json!("fixture.server-3u.v1");
    big["facts"]["rack_units"]["value"]["literal"] = json!(3);
    specs["components"].as_array_mut().unwrap().push(big);
    specs["components"].as_array_mut().unwrap().push(json!({"id":"fixture.rack.v1","revision":"1","kind":"rack","source":{"title":"Test rack","reference":"fixture","revision":"1"},"facts":{"rack_units":{"value":{"literal":6},"unit":"rack_units"}}}));
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    let source = r#"(* blackbox,rt_spec="example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox,rt_spec="fixture.server-3u.v1" *) module big(inout wire uplink); endmodule
(* blackbox,rt_spec="example.fiber.v1" *) module fiber(inout wire a,b); endmodule
(* rt_spec="fixture.rack.v1" *) module rack_model #(parameter BIG=0);
 wire l,r;
 generate if(BIG==0) begin: g
  server left(.uplink(l));
 end else begin: g
  big left(.uplink(l));
 end endgenerate
 server right(.uplink(r));
 fiber cable(.a(l),.b(r));
endmodule
module design #(parameter BIG=0);
 rack_model #(.BIG(BIG)) rack();
endmodule
"#;
    fs::write(dir.path().join("design.v"), source).unwrap();
    fs::write(dir.path().join("design.json"),json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],"specifications":["devices.json"],"constraints":["placements.tcl"],"parameter_domains":{"BIG":[0,1]}}).to_string()).unwrap();
    fs::write(
        dir.path().join("placements.tcl"),
        "set_property RT_RACK_U 1 [get_cells rack/g/left]\nset_property RT_RACK_U 3 [get_cells rack/right]\n",
    )
    .unwrap();
    let line_of = |needle: &str| {
        source
            .lines()
            .position(|line| line.contains(needle))
            .map(|index| index as u32 + 1)
            .unwrap()
    };
    let digest = format!("{:x}", Sha256::digest(source.as_bytes()));
    let compiled = crate::phys::build(&dir.path().join("design.v")).unwrap();
    let resolution = compiled.resolution();
    let rejected = resolution
        .candidates
        .iter()
        .position(|c| !c.feasible)
        .expect("the 3U variant must overlap the neighbor at U3");
    let failure = resolution.candidates[rejected]
        .constraint_failure
        .as_ref()
        .unwrap();
    failure.validate().unwrap();
    let context = failure.diagnostics[0]
        .rack_placement
        .as_ref()
        .expect("overlap carries its rack context");
    let expected = [
        ("rack", line_of("rack_model #(.BIG(BIG)) rack(")),
        ("rack/g/left", line_of("big left(")),
        ("rack/right", line_of("server right(")),
    ];
    let actual: Vec<_> = context
        .rack
        .iter()
        .map(|rack| (rack.path.as_str(), rack.declaration.as_ref()))
        .chain(
            context
                .devices
                .iter()
                .map(|device| (device.path.as_str(), device.declaration.as_ref())),
        )
        .map(|(path, declaration)| {
            let declaration = declaration.unwrap_or_else(|| panic!("{path} has no declaration"));
            // Project-relative, never the host path of the temporary project.
            assert_eq!(declaration.document.path, "design.v");
            assert_eq!(declaration.document.sha256.as_ref(), Some(&digest));
            (path, declaration.line.unwrap())
        })
        .collect();
    assert_eq!(actual, expected);
    let (reopened, _) = compiled.reopen().unwrap();
    compiled.assert_round_trip();
    let value = serde_json::to_value(&resolution).unwrap();
    verify_persisted_resolution(&reopened, &value).unwrap();
    let pointer = format!(
        "/candidates/{rejected}/constraint_failure/diagnostics/0/rack_placement/devices/0/declaration"
    );
    assert!(value.pointer(&pointer).is_some(), "{value}");
    for (field, forged, message) in [
        ("/document/sha256", json!("0".repeat(64)), "HDL declaration"),
        ("/document/path", json!("other.v"), "HDL declaration"),
        ("/line", json!(0), "invalid diagnostic source reference"),
        ("/line", Value::Null, "has no line"),
    ] {
        let mut mutated = value.clone();
        *mutated.pointer_mut(&format!("{pointer}{field}")).unwrap() = forged.clone();
        let error = match verify_persisted_resolution(&reopened, &mutated) {
            Ok(_) => panic!("forged declaration {field}={forged} must not reload"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains(message), "{field}={forged}: {error}");
    }
    // A forged absolute document path is a host-bound label, not metadata. The
    // reader rejects it with the typed RT-ARCH-343 error naming the diagnostic
    // declaration context and carrying the forged path verbatim.
    let forged_absolute = dir.path().join("design.v").to_str().unwrap().to_owned();
    let mut mutated = value.clone();
    *mutated
        .pointer_mut(&format!("{pointer}/document/path"))
        .unwrap() = json!(forged_absolute);
    let error = match verify_persisted_resolution(&reopened, &mutated) {
        Ok(_) => panic!("forged absolute declaration path must not reload"),
        Err(error) => error,
    };
    let typed = error
        .downcast_ref::<fabric_engine::verilog_persistence::NativeSourcePathError>()
        .unwrap_or_else(|| panic!("not a NativeSourcePathError: {error:#}"));
    assert_eq!(typed.context, "diagnostic HDL declaration");
    assert_eq!(typed.path, forged_absolute);
    // A stripped declaration is not an omission the producer can make: every
    // rack reference (the rack and each device) must keep its declaration.
    for owner in ["rack", "devices/0", "devices/1"] {
        let parent = format!(
            "/candidates/{rejected}/constraint_failure/diagnostics/0/rack_placement/{owner}"
        );
        let mut stripped = value.clone();
        let removed = stripped
            .pointer_mut(&parent)
            .and_then(Value::as_object_mut)
            .and_then(|object| object.remove("declaration"));
        assert!(removed.is_some(), "{parent} carries a declaration");
        let error = match verify_persisted_resolution(&reopened, &stripped) {
            Ok(_) => panic!("stripped declaration at {owner} must not reload"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains("has no HDL declaration"), "{owner}: {error}");
    }
}
