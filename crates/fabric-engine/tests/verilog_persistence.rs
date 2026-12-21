#![cfg(feature = "verilog")]
use crate::component_bindings;
use crate::phys::{self, PhysicalTestBuild};
use fabric_engine::model_store::{physical, ELABORATION_FACT, MODEL_FILE};
use fabric_engine::physical_routes::diagnose_physical_routes;
use fabric_model::optical::ConstraintMode;
use serde_json::{json, Value};
use std::{path::PathBuf, sync::Arc};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn reload_tampered_error(archive: &std::path::Path) -> String {
    phys::reseal(archive);
    match phys::reopen_archive(archive) {
        Ok(_) => panic!("tampered physical snapshot must not reload cleanly"),
        Err(error) => format!("{error:#}"),
    }
}

#[test]
fn repeated_specifications_are_shared_and_complete_output_reconstructs_losslessly() {
    for path in [
        "tests/fixtures/verilog/direct/design.v",
        "examples/designs/rack-to-chip/design.v",
    ] {
        let compiled = phys::build(&root().join(path)).unwrap();
        assert!(compiled.component_bindings.len() < compiled.components.len());
        assert!(compiled.component_specifications.len() < compiled.components.len());
        let mut distinct = std::collections::BTreeSet::new();
        for (instance_path, component) in &compiled.components {
            assert_eq!(
                compiled.component_specifications[&component.specification.id],
                serde_json::to_value(&component.specification).unwrap()
            );
            let id = &compiled.component_ids[instance_path];
            distinct.insert(id.as_str());
            assert_eq!(
                compiled.component_bindings[id],
                json!({
                    "specification_id": component.specification.id,
                    "facts": component.facts,
                    "modes": component.modes,
                    "cable": component.cable,
                    "numa": component.numa,
                })
            );
        }
        assert_eq!(distinct.len(), compiled.component_bindings.len());
        let mut tables_doc = json!({
            "component_specifications": compiled.component_specifications,
            "component_bindings": compiled.component_bindings,
            "components": compiled.component_ids,
        });
        let expected_doc = tables_doc.clone();
        component_bindings::reidentify(&mut tables_doc);
        assert_eq!(
            tables_doc, expected_doc,
            "independent complete-content identity oracle"
        );
        compiled.assert_round_trip();
    }
}

#[test]
fn conflicting_immutable_definitions_with_the_same_id_fail_closed() {
    let mut compiled = phys::build(&root().join("tests/fixtures/verilog/direct/design.v")).unwrap();
    Arc::make_mut(compiled.components.get_mut("right").unwrap())
        .specification
        .revision
        .push_str("-conflict");
    let err = match fabric_engine::verilog_persistence::component_values(&compiled.components) {
        Ok(_) => panic!("conflicting specifications must be rejected"),
        Err(error) => format!("{error:#}"),
    };
    assert!(err.contains("conflicting specification"), "{err}");
}

#[test]
fn a_complete_binding_id_hashed_under_another_domain_is_rejected_even_with_current_encoding() {
    use sha2::{Digest, Sha256};
    let compiled = phys::build(&root().join("tests/fixtures/verilog/direct/design.v")).unwrap();
    let copy = compiled.clone_archive();
    {
        let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        for (current_id, binding) in &compiled.component_bindings {
            let spec =
                &compiled.component_specifications[binding["specification_id"].as_str().unwrap()];
            let mut hash = Sha256::new();
            hash.update(b"computwin.complete-binding.v2\0");
            hash.update(serde_json::to_vec(&json!([spec, binding])).unwrap());
            let other_id = format!("sha256:{:x}", hash.finalize());
            db.execute(
                "UPDATE component_binding SET id = ?1 WHERE id = ?2",
                rusqlite::params![other_id, current_id],
            )
            .unwrap();
            db.execute(
                "UPDATE installed_component SET binding = ?1 WHERE binding = ?2",
                rusqlite::params![other_id, current_id],
            )
            .unwrap();
        }
    }
    let err = reload_tampered_error(copy.path());
    assert!(err.contains("component binding identity"), "{err}");
}

#[test]
fn malformed_references_and_unaccounted_metadata_fail_closed() {
    let compiled = phys::build(&root().join("tests/fixtures/verilog/direct/design.v")).unwrap();
    let accepted = fabric_engine::verilog_persistence::COMPONENT_ENCODING;
    assert_eq!(accepted, "computwin.component-references.v1");
    for found in [
        "computwin.component-references.v2",
        "computwin.component-references.v0",
        "racktwin.component-references.v1",
        "",
    ] {
        let error = fabric_model::format_id::admit_format("component references", found, accepted)
            .unwrap_err();
        assert!(
            error.contains(&format!(
                "unsupported component references format: found {found}, accepted {accepted}"
            )),
            "{found}: {error}"
        );
    }

    let binding_id = compiled.component_ids["left"].clone();
    for mutation in 0..9 {
        let copy = compiled.clone_archive();
        let expected = {
            let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            match mutation {
                0 => {
                    db.execute(
                        "UPDATE installed_component SET binding = 'missing' WHERE binding = ?1",
                        [&binding_id],
                    )
                    .unwrap();
                    "unknown binding missing"
                }
                1 => {
                    let mut b = compiled.component_bindings[&binding_id].clone();
                    b["specification"] = json!({});
                    db.execute(
                        "UPDATE component_binding SET value = ?1 WHERE id = ?2",
                        rusqlite::params![b.to_string(), binding_id],
                    )
                    .unwrap();
                    "unknown field"
                }
                2 => {
                    let mut s = compiled.component_specifications["example.server.v1"].clone();
                    s["id"] = json!("different");
                    db.execute(
                        "UPDATE component_specification SET value = ?1 WHERE id = 'example.server.v1'",
                        [s.to_string()],
                    )
                    .unwrap();
                    "component binding identity"
                }
                3 => {
                    db.execute("DELETE FROM component_binding WHERE id = ?1", [&binding_id])
                        .unwrap();
                    "unknown binding"
                }
                4 => {
                    let b = compiled.component_bindings[&binding_id].clone();
                    db.execute(
                        "INSERT INTO component_binding VALUES ('duplicate-alias', ?1)",
                        [b.to_string()],
                    )
                    .unwrap();
                    "component binding identity"
                }
                5 => {
                    let mut b = compiled.component_bindings[&binding_id].clone();
                    b["facts"]["rack_units"]["value"] = json!(99);
                    db.execute(
                        "UPDATE component_binding SET value = ?1 WHERE id = ?2",
                        rusqlite::params![b.to_string(), binding_id],
                    )
                    .unwrap();
                    "component binding identity"
                }
                6 => {
                    let mut s = compiled.component_specifications["example.server.v1"].clone();
                    s["revision"] = json!("forged");
                    db.execute(
                        "UPDATE component_specification SET value = ?1 WHERE id = 'example.server.v1'",
                        [s.to_string()],
                    )
                    .unwrap();
                    "component binding identity"
                }
                7 => {
                    let mut b = compiled.component_bindings[&binding_id].clone();
                    b["specification_id"] = json!("missing");
                    db.execute(
                        "UPDATE component_binding SET value = ?1 WHERE id = ?2",
                        rusqlite::params![b.to_string(), binding_id],
                    )
                    .unwrap();
                    "has no component specification"
                }
                8 => {
                    db.execute("UPDATE snapshot SET format = 'future'", [])
                        .unwrap();
                    "unsupported physical snapshot format: future"
                }
                _ => unreachable!(),
            }
        };
        let error = reload_tampered_error(copy.path());
        assert!(error.contains(expected), "mutation {mutation}: {error}");
    }
}

#[test]
fn constraint_ids_and_captured_source_digests_survive_source_removal_and_reject_forgery() {
    let directory = tempfile::tempdir().unwrap();
    let fixture = root().join("tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(fixture.join(name), directory.path().join(name)).unwrap();
    }
    let path = directory.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["constraints"] = json!(["requirements.tcl"]);
    std::fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::write(
        directory.path().join("requirements.tcl"),
        "set_property RT_REQUIRE_MODE eth100 [get_nets left_end]\nset_property RT_REQUIRE_MODE eth100 [get_nets left_end]\n",
    )
    .unwrap();
    let compiled = phys::build(&directory.path().join("design.v")).unwrap();
    let decls = compiled.constraints();
    assert_eq!(decls.obligations[0].origins.len(), 2);
    directory.close().unwrap();

    let (reopened, _flat) = compiled.reopen().unwrap();
    assert_eq!(
        reopened.producer["constraint_evaluation"],
        compiled.stored.producer["constraint_evaluation"]
    );

    let raw_capture = compiled.stored.producer["constraint_evaluation"].clone();
    // 1. Bad obligation id
    {
        let copy = compiled.clone_archive();
        let mut bad = raw_capture.clone();
        bad["root"]["obligations"][0]["id"] = json!(format!("sha256:{}", "0".repeat(64)));
        let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        db.execute(
            "UPDATE assessment SET result = ?1 WHERE name = 'constraint_evaluation'",
            [bad.to_string()],
        )
        .unwrap();
        drop(db);
        let err = reload_tampered_error(copy.path());
        assert!(err.contains("obligation identity"), "{err}");
    }
    // 2. Bad captured source_documents digest
    {
        let copy = compiled.clone_archive();
        let mut bad = raw_capture.clone();
        bad["root"]["source_documents"]["requirements.tcl"] = json!("0".repeat(64));
        let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        db.execute(
            "UPDATE assessment SET result = ?1 WHERE name = 'constraint_evaluation'",
            [bad.to_string()],
        )
        .unwrap();
        drop(db);
        let err = reload_tampered_error(copy.path());
        assert!(err.contains("captured"), "{err}");
    }
    // 3. Bad origin document file
    {
        let copy = compiled.clone_archive();
        let mut bad = raw_capture;
        bad["root"]["obligations"][0]["origins"][0]["file"] = json!("missing.tcl");
        let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        db.execute(
            "UPDATE assessment SET result = ?1 WHERE name = 'constraint_evaluation'",
            [bad.to_string()],
        )
        .unwrap();
        drop(db);
        let err = reload_tampered_error(copy.path());
        assert!(
            err.contains("captured document identity") || err.contains("obligation identity"),
            "{err}"
        );
    }
}

#[test]
fn equal_native_instances_share_complete_binding_storage() {
    let compiled = phys::build(&root().join("tests/fixtures/verilog/direct/design.v")).unwrap();
    let left = &compiled.components["left"];
    let right = &compiled.components["right"];
    assert_eq!(left.specification, right.specification);
    assert_eq!(left.facts, right.facts);
    assert!(
        Arc::ptr_eq(left, right),
        "equal specialized module instances must share BoundSpecification Arc"
    );
    assert!(std::ptr::eq(&left.specification, &right.specification));
    assert!(std::ptr::eq(&left.facts, &right.facts));
    assert!(std::ptr::eq(&left.modes, &right.modes));

    let (_reopened, flat) = compiled.reopen().unwrap();
    assert_eq!(flat.components["left"], flat.components["right"]);
    assert_eq!(
        serde_json::to_value(&flat.fabric).unwrap(),
        serde_json::to_value(&compiled.fabric).unwrap()
    );
}

#[test]
fn physical_routes_are_checked_on_encode_and_decode_without_isolation_constraints() {
    for fixture in ["direct", "panels"] {
        let entry = root().join(format!("tests/fixtures/verilog/{fixture}/design.v"));
        let compiled = phys::build(&entry).unwrap();
        assert!(compiled.isolation_constraints().findings.is_empty());

        let mut broken = compiled.fabric.clone();
        let original_count = broken.connections.len();
        let source = broken.connections[0].src_path.clone();
        broken.connections[0].dst_path = source;
        assert_eq!(broken.connections.len(), original_count);

        assert!(
            diagnose_physical_routes(Arc::new(broken.clone())).is_err(),
            "{fixture}: diagnose_physical_routes must reject self-loop physical route"
        );
    }
}

#[test]
fn specialized_parameter_bindings_remain_distinct_and_round_trip_exactly() {
    let directory = tempfile::tempdir().unwrap();
    let fixture = root().join("tests/fixtures/verilog/direct");
    std::fs::copy(
        fixture.join("design.json"),
        directory.path().join("design.json"),
    )
    .unwrap();
    let mut specs: Value =
        serde_json::from_slice(&std::fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    specs["components"][0]["facts"]["rack_units"]["value"] = json!({"parameter":"HEIGHT_U"});
    std::fs::write(directory.path().join("devices.json"), specs.to_string()).unwrap();
    std::fs::write(
        directory.path().join("design.v"),
        r#"
(* rt_spec = "example.server.v1" *)
module server #(parameter HEIGHT_U=2)(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a,b); endmodule
module design;
  wire a,b,c,d;
  server #(.HEIGHT_U(2)) left(.uplink(a)), right(.uplink(b));
  server #(.HEIGHT_U(3)) tall_left(.uplink(c)), tall_right(.uplink(d));
  fiber first(.a(a),.b(b)), second(.a(c),.b(d));
endmodule
"#,
    )
    .unwrap();
    let compiled = phys::build(&directory.path().join("design.v")).unwrap();
    assert_eq!(
        compiled.component_ids["left"],
        compiled.component_ids["right"]
    );
    assert_eq!(
        compiled.component_ids["tall_left"],
        compiled.component_ids["tall_right"]
    );
    assert_ne!(
        compiled.component_ids["left"],
        compiled.component_ids["tall_left"]
    );
    assert_eq!(
        compiled.components["left"].facts["rack_units"].value,
        Some(2)
    );
    assert_eq!(
        compiled.components["tall_left"].facts["rack_units"].value,
        Some(3)
    );
    assert!(std::ptr::eq(
        &compiled.components["left"].facts,
        &compiled.components["right"].facts
    ));
    assert!(std::ptr::eq(
        &compiled.components["tall_left"].facts,
        &compiled.components["tall_right"].facts
    ));
    assert!(!std::ptr::eq(
        &compiled.components["left"].facts,
        &compiled.components["tall_left"].facts
    ));
    compiled.assert_round_trip();
}

#[test]
fn copy_on_write_binding_mutation_does_not_change_another_instance() {
    let mut compiled = phys::build(&root().join("tests/fixtures/verilog/direct/design.v")).unwrap();
    assert!(Arc::ptr_eq(
        &compiled.components["left"],
        &compiled.components["right"]
    ));
    let original = compiled.components["right"].clone();
    Arc::make_mut(compiled.components.get_mut("left").unwrap())
        .facts
        .get_mut("rack_units")
        .unwrap()
        .value = Some(3);
    assert_eq!(*compiled.components["right"], *original);
    assert_eq!(
        compiled.components["right"].facts["rack_units"].value,
        Some(2)
    );
    assert_eq!(
        compiled.components["left"].facts["rack_units"].value,
        Some(3)
    );
    assert!(!Arc::ptr_eq(
        &compiled.components["left"],
        &compiled.components["right"]
    ));
}

/// Compile the direct fixture with one authored Tcl script so the persisted
/// physical archive carries both elaborator and constraint-evaluator identities.
fn constrained_direct_model() -> (tempfile::TempDir, PhysicalTestBuild) {
    let directory = tempfile::tempdir().unwrap();
    let fixture = root().join("tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json", "devices.json"] {
        std::fs::copy(fixture.join(name), directory.path().join(name)).unwrap();
    }
    let path = directory.path().join("design.json");
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["constraints"] = json!(["requirements.tcl"]);
    std::fs::write(path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::write(
        directory.path().join("requirements.tcl"),
        "set_property RT_REQUIRE_MODE eth100 [get_nets left_end]\n",
    )
    .unwrap();
    let built = phys::build(&directory.path().join("design.v")).unwrap();
    (directory, built)
}

/// RT-ARCH-128 box 3(a): stored tool/profile identities are recorded and checked against sources.
#[test]
fn forged_tool_version_or_profile_in_persisted_evidence_fails_closed() {
    let (dir, built) = constrained_direct_model();
    let elab = &built.stored.producer[ELABORATION_FACT];
    assert_eq!(elab["profile"], fabric_verilog::elaborate::PROFILE);
    assert_eq!(
        elab["constraints_profile"],
        fabric_verilog::tcl_tool::TCL_PROFILE
    );
    assert_eq!(
        built.constraints().profile,
        fabric_verilog::tcl_tool::TCL_PROFILE
    );
    built.assert_round_trip();

    for (column, forged) in [
        ("profile", ""),
        ("profile", "forged.profile"),
        ("frontend", ""),
        ("frontend", "forged-elaborator 1.0"),
        ("constraints_profile", "forged.tcl"),
    ] {
        let copy = built.clone_archive();
        {
            let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            db.execute(&format!("UPDATE compiler SET {column} = ?1"), [forged])
                .unwrap();
        }
        // Unresealed compiler tampering fails open_archive; resealed tampering fails rebuild_matching.
        assert!(
            physical::open_archive(copy.path()).is_err(),
            "{column}={forged:?}"
        );
        let forged_seal = phys::reseal(copy.path());
        let rebuild_dir = tempfile::tempdir().unwrap();
        assert!(
            physical::rebuild_matching(
                &dir.path().join("design.v"),
                rebuild_dir.path(),
                ConstraintMode::Strict,
                &forged_seal
            )
            .is_err(),
            "{column}={forged:?}"
        );
    }
}

/// RT-ARCH-128 box 5: a model produced under another elaborator release is
/// not current and is never silently accepted by `is_supported_front_end`.
#[test]
fn persisted_evidence_with_a_different_tool_version_is_not_current() {
    use fabric_verilog::elaborate::{is_supported_front_end, NATIVE_TOOL_VERSION, YOSYS_VERSION};
    let (_dir, built) = constrained_direct_model();
    let stored = built.stored.producer[ELABORATION_FACT]["tool_version"]
        .as_str()
        .unwrap();
    assert_eq!(stored, NATIVE_TOOL_VERSION);
    assert!(is_supported_front_end(stored));
    assert!(
        !is_supported_front_end("computwin native front end 2 (Yosys 0.70 contract)"),
        "another native front end revision is not current"
    );
    assert!(
        is_supported_front_end(&format!("{YOSYS_VERSION} Release, another packaging)")),
        "pinned release with another build suffix is current"
    );
    for other in [
        "Yosys 0.69 (git sha1 28ba3cb92, Release)",
        "Yosys 0.70 (git sha1 0000000aa, Release)",
        "Yosys 0.70+12 (git sha1 28ba3cb92, Release)",
        "Yosys 0.70 (git sha1 28ba3cb92, Release, Clang /workspace/YoWASP/yosys/wasi-sdk/bin/clang++ 22.1.0)",
    ] {
        assert!(!is_supported_front_end(other), "{other:?} must not be current");
    }
}

/// One format each: `computwin.verilog-2005.v1` and `computwin.tcl.v1` are read; any other
/// profile token is rejected with the common message.
#[test]
fn verilog_and_tcl_profiles_v1_are_read_and_any_other_is_rejected_with_the_common_message() {
    use fabric_model::format_id::admit_format;
    use fabric_verilog::{elaborate::PROFILE, tcl_tool::TCL_PROFILE};
    assert_eq!(PROFILE, "computwin.verilog-2005.v1");
    assert_eq!(TCL_PROFILE, "computwin.tcl.v1");
    let (_dir, built) = constrained_direct_model();
    assert_eq!(built.stored.producer[ELABORATION_FACT]["profile"], PROFILE);
    assert_eq!(
        built.stored.producer[ELABORATION_FACT]["constraints_profile"],
        TCL_PROFILE
    );
    for (what, accepted, family) in [
        ("Verilog profile", PROFILE, "verilog-2005"),
        ("Tcl constraint profile", TCL_PROFILE, "tcl"),
    ] {
        admit_format(what, accepted, accepted).expect("v1 profile accepted");
        for found in [
            format!("computwin.{family}.v2"),
            format!("computwin.{family}.v0"),
            format!("racktwin.{family}.v1"),
            String::new(),
        ] {
            let error = admit_format(what, &found, accepted).unwrap_err();
            assert!(
                error.contains(&format!(
                    "unsupported {what} format: found {found}, accepted {accepted}"
                )),
                "{what}={found:?}: {error}"
            );
        }
    }
}

/// RT-ARCH-764: producer assessments and physical_fact rows decode through strict typed
/// codecs, so an unknown key injected into persisted SQLite JSON fails reload.
#[test]
fn persisted_producer_facts_reject_unknown_keys_in_nested_objects() {
    const KEY: &str = "zz_unknown_764";
    let compiled = phys::build(&root().join("examples/designs/rack-to-chip/design.v")).unwrap();
    compiled.assert_round_trip();

    // Unknown key in FabricDef fails strict deserialization.
    let mut fabric_val = serde_json::to_value(&compiled.fabric).unwrap();
    fabric_val
        .as_object_mut()
        .unwrap()
        .insert(KEY.into(), json!(0));
    let fabric_err = format!(
        "{:#}",
        serde_json::from_value::<fabric_model::FabricDef>(fabric_val).unwrap_err()
    );
    assert!(
        fabric_err.contains("unknown field") && fabric_err.contains(KEY),
        "{fabric_err}"
    );

    // Unknown key in constraint_evaluation assessment fails physical snapshot reload.
    let copy = compiled.clone_archive();
    {
        let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
        let mut capture = compiled.stored.producer["constraint_evaluation"].clone();
        capture
            .as_object_mut()
            .unwrap()
            .insert(KEY.into(), json!(0));
        db.execute(
            "UPDATE assessment SET result = ?1 WHERE name = 'constraint_evaluation'",
            [capture.to_string()],
        )
        .unwrap();
    }
    let error = reload_tampered_error(copy.path());
    assert!(
        error.contains("unknown field") && error.contains(KEY),
        "{error}"
    );
}

/// tests/fixtures/verilog/direct with stand-ins and an omission on the server
/// specification (instances left and right) and a whole-component stand-in on
/// the cable specification (instance cable). Test inputs, not hardware facts.
fn substituted_direct_model() -> (tempfile::TempDir, PhysicalTestBuild) {
    let directory = tempfile::tempdir().unwrap();
    let fixture = root().join("tests/fixtures/verilog/direct");
    for name in ["design.v", "design.json"] {
        std::fs::copy(fixture.join(name), directory.path().join(name)).unwrap();
    }
    let mut specs: Value =
        serde_json::from_slice(&std::fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    let components = specs["components"].as_array_mut().unwrap();
    let server = components
        .iter_mut()
        .find(|c| c["id"] == "example.server.v1")
        .unwrap();
    server["stand_ins"] = json!([{"fact": "/terminals/0/connector",
        "actual": "fixture header", "reason": "fixture"}]);
    server["omissions"] = json!([{"part": "bezel", "quantity": 1, "reason": "not modeled"}]);
    let cable = components
        .iter_mut()
        .find(|c| c["id"] == "example.fiber.v1")
        .unwrap();
    cable["stand_ins"] = json!([{"fact": "", "actual": "fixture lead", "reason": "fixture"}]);
    std::fs::write(
        directory.path().join("devices.json"),
        serde_json::to_vec(&specs).unwrap(),
    )
    .unwrap();
    let built = phys::build(&directory.path().join("design.v")).unwrap();
    (directory, built)
}

/// RT-ARCH-764: the per-instance stand-in and omission copies in the physical snapshot
/// match the persisted specifications and cannot be tampered past seal / source verification.
#[test]
fn persisted_component_stand_ins_and_omissions_must_match_their_specifications() {
    let (dir, built) = substituted_direct_model();
    built.assert_round_trip();
    assert_eq!(
        built
            .fabric
            .component_omissions
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["left", "right"]
    );
    assert!(built.fabric.component_stand_ins.contains_key("cable"));

    for table in ["component_omissions", "component_stand_ins"] {
        let copy = built.clone_archive();
        {
            let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            db.execute("DELETE FROM physical_fact WHERE collection = ?1", [table])
                .unwrap();
        }
        assert!(physical::open_archive(copy.path()).is_err(), "{table}");
        let forged_seal = phys::reseal(copy.path());
        let rebuild_dir = tempfile::tempdir().unwrap();
        let err = physical::rebuild_matching(
            &dir.path().join("design.v"),
            rebuild_dir.path(),
            ConstraintMode::Strict,
            &forged_seal,
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("the model was not built from these sources"),
            "{table}: {err:#}"
        );
    }
}

/// RT-ARCH-799: power facts and conductor end faces projected from the physical snapshot
/// match their bound specifications, validate their terminals, and reject tampering.
#[test]
fn persisted_power_facts_and_end_faces_must_match_their_specifications() {
    let entry = root().join("examples/designs/site-to-die/design.json");
    let compiled = phys::build(&entry).unwrap();
    compiled.assert_round_trip();
    assert!(compiled.fabric.power_network.parts.len() > 10);
    assert!(!compiled.fabric.end_faces.is_empty());
    compiled.fabric.power_network.validate().unwrap();

    // Dropping a power terminal a conductor meets is rejected by PowerNetwork::validate.
    let mut dropped = compiled.fabric.power_network.clone();
    dropped
        .parts
        .get_mut("SITE/hall/row/racks[0]/rack/nodes[0]/node/psu")
        .unwrap()
        .terminals
        .remove("dc")
        .unwrap();
    let err = dropped.validate().unwrap_err();
    assert!(err.contains("is no power terminal of the model"), "{err}");

    // Every persisted end face declares the exact connector of its bound conductor specification.
    for end in &compiled.fabric.end_faces {
        let spec_connector = compiled.components[&end.conductor]
            .specification
            .terminals
            .iter()
            .find(|t| t.id == end.end)
            .and_then(|t| t.connector.as_deref());
        assert_eq!(spec_connector, Some(end.own.as_str()));
    }

    // Tampering power_network or end_faces in model.sqlite fails seal check and rebuild_matching.
    for table in ["power_parts", "faces"] {
        let copy = compiled.clone_archive();
        {
            let db = rusqlite::Connection::open(copy.path().join(MODEL_FILE)).unwrap();
            db.execute("DELETE FROM physical_fact WHERE collection = ?1", [table])
                .unwrap();
        }
        assert!(physical::open_archive(copy.path()).is_err(), "{table}");
        let forged_seal = phys::reseal(copy.path());
        let rebuild_dir = tempfile::tempdir().unwrap();
        assert!(physical::rebuild_matching(
            &entry,
            rebuild_dir.path(),
            ConstraintMode::Strict,
            &forged_seal
        )
        .is_err());
    }
}
