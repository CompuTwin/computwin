use fabric_design::{
    capture::{CapturedInput, CapturedProject},
    project::{GenerationLockDeclaration, InputDigest, Manifest},
    root::{StructuralRoot, ROOT_FORMAT},
    specification::{Scalar, SpecificationRegistry},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn refresh(root: &mut StructuralRoot, capture: &mut CapturedProject, manifest: &Manifest) {
    capture
        .inputs
        .iter_mut()
        .find(|i| i.identity == capture.manifest_identity)
        .unwrap()
        .bytes = serde_json::to_vec(manifest).unwrap();
    root.design.evidence.inputs = capture
        .inputs
        .iter()
        .map(|i| InputDigest {
            path: i.identity.clone().into(),
            sha256: format!("{:x}", Sha256::digest(&i.bytes)),
        })
        .collect();
    root.validate().unwrap();
}

fn sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn add_generation_lock(
    root: &mut StructuralRoot,
    manifest: &mut Manifest,
    capture: &mut CapturedProject,
) {
    let generator = b"raise RuntimeError('captured admission must never execute')\n".to_vec();
    let input = br#"{"mapping":[1,0]}"#.to_vec();
    let output = b"generated immutable facts\n".to_vec();
    let lock = serde_json::to_vec(&json!({
        "format":"computwin.offline-generation-lock.v1",
        "runtime_contract":"test runtime; never invoked",
        "generator":{"path":"generator.py","sha256":sha256(&generator)},
        "mapping_source":"explicit",
        "inputs":{"input.json":sha256(&input)},
        "outputs":{"output.bin":sha256(&output)},
        "admission":"Captured reopen hash-checks bytes without executing the generator"
    }))
    .unwrap();
    manifest.generation_locks.push(GenerationLockDeclaration {
        path: "generation.lock.json".into(),
        root: ".".into(),
    });
    for (identity, bytes) in [
        ("/removed/generation.lock.json", lock),
        ("/removed/generator.py", generator),
        ("/removed/input.json", input),
        ("/removed/output.bin", output),
    ] {
        capture.inputs.push(CapturedInput {
            identity: identity.into(),
            bytes,
        });
    }
    refresh(root, capture, manifest);
}
fn fixture() -> (
    StructuralRoot,
    Manifest,
    CapturedProject,
    SpecificationRegistry,
) {
    let manifest: Manifest = serde_json::from_value(json!({"format":"computwin.design.v1", "top":"design", "sources":["design.v"], "specifications":["devices.json"]})).unwrap();
    let mut document: Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/verilog/direct/devices.json"
    ))
    .unwrap();
    let mut unused = document["components"][0].clone();
    unused["id"] = "unused.source.v1".into();
    unused["facts"]["rack_units"]["value"] = json!({"unknown":"source omitted height"});
    unused["modes"][0]["rate_bps"] = json!({"parameter":"RATE"});
    document["components"].as_array_mut().unwrap().push(unused);
    let specifications = serde_json::to_string(&document).unwrap();
    let registry = SpecificationRegistry::from_json(&specifications).unwrap();
    let mut capture = CapturedProject {
        format: "computwin.captured-project.v1".into(),
        manifest_identity: "/removed/design.json".into(),
        inputs: vec![
            CapturedInput {
                identity: "/removed/design.json".into(),
                bytes: serde_json::to_vec(&manifest).unwrap(),
            },
            CapturedInput {
                identity: "/removed/design.v".into(),
                bytes: b"unverified HDL bytes".to_vec(),
            },
            CapturedInput {
                identity: "/removed/devices.json".into(),
                bytes: specifications.into_bytes(),
            },
        ],
    };
    let mut root = StructuralRoot::decode(&serde_json::to_vec(&json!({"format":ROOT_FORMAT,"design":{
        "top":"design", "modules":{"design":{}},
        "declarations":{"design":{"name":"design","blackbox":false,"source":"design.v:1","parameters":[],"cells":[]}},
        "instances":[], "evidence":{"profile":"test.structural.v1","tool_version":"fixture, not source authentication","inputs":[],"parameters":{}}
    }})).unwrap()).unwrap();
    refresh(&mut root, &mut capture, &manifest);
    (root, manifest, capture, registry)
}
#[test]
fn complete_registry_binds_without_sources_and_survives_identity_relocation() {
    let (mut root, manifest, mut capture, registry) = fixture();
    let proof = capture
        .bind_specifications(&root, &manifest, &registry.components)
        .unwrap();
    assert_eq!(
        proof.scope(),
        "captured_specification_registry_relative_to_structural_root"
    );
    assert_eq!(
        registry.components["unused.source.v1"]
            .facts
            .rack_units
            .as_ref()
            .unwrap()
            .value,
        Scalar::Unknown {
            unknown: "source omitted height".into()
        }
    );
    for input in &mut capture.inputs {
        input.identity = input.identity.replace("/removed/", "/also-removed/");
    }
    capture.manifest_identity = "/also-removed/design.json".into();
    capture.inputs.reverse();
    refresh(&mut root, &mut capture, &manifest);
    capture
        .bind_specifications(&root, &manifest, &registry.components)
        .unwrap();
}
#[test]
fn full_registry_claim_rejects_height_modes_omission_extra_and_unused_changes() {
    let (root, manifest, capture, registry) = fixture();
    for mutation in 0..6 {
        let mut claimed = registry.components.clone();
        match mutation {
            0 => {
                claimed
                    .get_mut("example.server.v1")
                    .unwrap()
                    .facts
                    .rack_units
                    .as_mut()
                    .unwrap()
                    .value = Scalar::Literal { literal: 9 }
            }
            1 => {
                claimed.get_mut("example.server.v1").unwrap().modes[0].lanes =
                    Some(Scalar::Literal { literal: 4 })
            }
            2 => {
                claimed.remove("unused.source.v1");
            }
            3 => {
                claimed.insert("extra".into(), claimed["example.server.v1"].clone());
            }
            4 => {
                claimed.get_mut("unused.source.v1").unwrap().modes[0].rate_bps =
                    Some(Scalar::Parameter {
                        parameter: "DIFFERENT".into(),
                    })
            }
            5 => {
                claimed
                    .get_mut("unused.source.v1")
                    .unwrap()
                    .facts
                    .rack_units
                    .as_mut()
                    .unwrap()
                    .value = Scalar::Literal { literal: 0 }
            }
            _ => unreachable!(),
        }
        assert!(
            capture
                .bind_specifications(&root, &manifest, &claimed)
                .is_err(),
            "accepted claim mutation {mutation}"
        );
    }
}
#[test]
fn exact_path_digest_and_file_closure_reject_mutations() {
    let (root, manifest, capture, registry) = fixture();
    for mutation in 0..7 {
        let mut changed = capture.clone();
        match mutation {
            0 => {
                changed.inputs.pop();
            }
            1 => changed.inputs.push(changed.inputs[2].clone()),
            2 => changed.inputs[2].bytes.push(b' '),
            3 => {
                let id = changed.inputs[1].identity.clone();
                changed.inputs[1].identity = changed.inputs[2].identity.clone();
                changed.inputs[2].identity = id;
            }
            4 => changed.manifest_identity = "/elsewhere/design.json".into(),
            5 => changed.inputs.push(CapturedInput {
                identity: "/removed/extra.json".into(),
                bytes: b"{}".to_vec(),
            }),
            6 => changed.inputs[2].identity = "/removed/../removed/devices.json".into(),
            _ => unreachable!(),
        }
        assert!(
            changed
                .bind_specifications(&root, &manifest, &registry.components)
                .is_err(),
            "accepted capture mutation {mutation}"
        );
    }
    let mut wrong_manifest = manifest;
    wrong_manifest.specifications[0] = "design.v".into();
    assert!(capture
        .bind_specifications(&root, &wrong_manifest, &registry.components)
        .is_err());
}
#[test]
fn duplicate_definitions_and_ambiguous_json_reject_even_with_matching_digest_claims() {
    for mutation in 0..5 {
        let (mut root, mut manifest, mut capture, registry) = fixture();
        match mutation {
            0 => {
                let mut doc: Value = serde_json::from_slice(&capture.inputs[2].bytes).unwrap();
                let copy = doc["components"][0].clone();
                doc["components"].as_array_mut().unwrap().push(copy);
                capture.inputs[2].bytes = serde_json::to_vec(&doc).unwrap();
            }
            1 => {
                manifest.specifications.push("other.json".into());
                capture.inputs.push(CapturedInput {
                    identity: "/removed/other.json".into(),
                    bytes: capture.inputs[2].bytes.clone(),
                });
            }
            2 => {
                let text = String::from_utf8(capture.inputs[2].bytes.clone()).unwrap();
                capture.inputs[2].bytes=text.replacen("\"rack_units\":", "\"rack_units\":{\"value\":{\"literal\":9},\"unit\":\"rack_units\"},\"rack_units\":",1).into_bytes();
            }
            3 => {
                let mut doc: Value = serde_json::from_slice(&capture.inputs[2].bytes).unwrap();
                doc["invented_authority"] = true.into();
                capture.inputs[2].bytes = serde_json::to_vec(&doc).unwrap();
            }
            4 => manifest.specifications.push("devices.json".into()),
            _ => unreachable!(),
        }
        refresh(&mut root, &mut capture, &manifest);
        assert!(
            capture
                .bind_specifications(&root, &manifest, &registry.components)
                .is_err(),
            "accepted ambiguous source {mutation}"
        );
    }
}
#[test]
fn coherently_changed_capture_is_a_new_claim_not_historical_source_authentication() {
    let (mut root, manifest, mut capture, _) = fixture();
    let mut doc: Value = serde_json::from_slice(&capture.inputs[2].bytes).unwrap();
    doc["components"][0]["facts"]["rack_units"]["value"] = json!({"literal":9});
    capture.inputs[2].bytes = serde_json::to_vec(&doc).unwrap();
    let registry =
        SpecificationRegistry::from_json(std::str::from_utf8(&capture.inputs[2].bytes).unwrap())
            .unwrap();
    refresh(&mut root, &mut capture, &manifest);
    capture
        .bind_specifications(&root, &manifest, &registry.components)
        .unwrap();
}

#[test]
fn duplicate_manifest_map_keys_are_rejected_before_typed_equality() {
    let (mut root, mut manifest, mut capture, registry) = fixture();
    manifest.defines.insert("CHOICE".into(), "last".into());
    refresh(&mut root, &mut capture, &manifest);
    let input = capture
        .inputs
        .iter_mut()
        .find(|i| i.identity == capture.manifest_identity)
        .unwrap();
    let text = String::from_utf8(input.bytes.clone()).unwrap();
    input.bytes = text
        .replacen(
            "\"CHOICE\":\"last\"",
            "\"CHOICE\":\"first\",\"CHOICE\":\"last\"",
            1,
        )
        .into_bytes();
    // The ordinary map decoder has the same last value; the captured binding must
    // nevertheless reject the ambiguous serialized source, even with fresh digests.
    let decoded: Manifest = serde_json::from_slice(&input.bytes).unwrap();
    assert_eq!(decoded, manifest);
    root.design.evidence.inputs = capture
        .inputs
        .iter()
        .map(|i| InputDigest {
            path: i.identity.clone().into(),
            sha256: format!("{:x}", Sha256::digest(&i.bytes)),
        })
        .collect();
    assert!(capture
        .bind_specifications(&root, &manifest, &registry.components)
        .is_err());
}

#[test]
fn declared_files_merge_without_order_or_storage_authority() {
    let (mut root, mut manifest, mut capture, registry) = fixture();
    let mut document: Value = serde_json::from_slice(&capture.inputs[2].bytes).unwrap();
    let other = document["components"].as_array_mut().unwrap().remove(1);
    capture.inputs[2].bytes = serde_json::to_vec(&document).unwrap();
    capture.inputs.push(CapturedInput {
        identity: "/removed/cable.json".into(),
        bytes: serde_json::to_vec(
            &json!({"format":"computwin.specifications.v1", "components":[other]}),
        )
        .unwrap(),
    });
    manifest.specifications.insert(0, "cable.json".into());
    refresh(&mut root, &mut capture, &manifest);
    capture
        .bind_specifications(&root, &manifest, &registry.components)
        .unwrap();
    manifest.specifications.reverse();
    capture.inputs.reverse();
    refresh(&mut root, &mut capture, &manifest);
    capture
        .bind_specifications(&root, &manifest, &registry.components)
        .unwrap();
}

#[test]
fn generation_lock_binds_source_free_bytes_and_rejects_missing_or_stale_members() {
    let (mut root, mut manifest, mut capture, registry) = fixture();
    add_generation_lock(&mut root, &mut manifest, &mut capture);
    capture
        .bind_specifications(&root, &manifest, &registry.components)
        .unwrap();

    for identity in [
        "/removed/generator.py",
        "/removed/input.json",
        "/removed/output.bin",
    ] {
        let mut changed_root = root.clone();
        let mut changed_capture = capture.clone();
        changed_capture
            .inputs
            .iter_mut()
            .find(|input| input.identity == identity)
            .unwrap()
            .bytes
            .push(b'!');
        refresh(&mut changed_root, &mut changed_capture, &manifest);
        let error = changed_capture
            .bind_specifications(&changed_root, &manifest, &registry.components)
            .unwrap_err()
            .to_string();
        assert!(error.contains("digest differs"), "{identity}: {error}");
    }

    let mut missing_root = root.clone();
    let mut missing = capture.clone();
    missing
        .inputs
        .retain(|input| input.identity != "/removed/input.json");
    refresh(&mut missing_root, &mut missing, &manifest);
    let error = missing
        .bind_specifications(&missing_root, &manifest, &registry.components)
        .unwrap_err()
        .to_string();
    assert!(error.contains("reference is missing"), "{error}");

    let mut malformed_root = root;
    let mut malformed = capture;
    let lock = malformed
        .inputs
        .iter_mut()
        .find(|input| input.identity == "/removed/generation.lock.json")
        .unwrap();
    let text = String::from_utf8(lock.bytes.clone()).unwrap();
    lock.bytes = text
        .replacen(
            &sha256(b"raise RuntimeError('captured admission must never execute')\n"),
            "short",
            1,
        )
        .into_bytes();
    refresh(&mut malformed_root, &mut malformed, &manifest);
    let error = malformed
        .bind_specifications(&malformed_root, &manifest, &registry.components)
        .unwrap_err()
        .to_string();
    assert!(error.contains("64 lowercase"), "{error}");
}

#[test]
fn the_captured_project_format_is_v1_and_any_other_is_rejected() {
    let (root, manifest, mut capture, registry) = fixture();
    assert_eq!(
        fabric_design::capture::CAPTURE_FORMAT,
        "computwin.captured-project.v1"
    );
    capture.format = "computwin.captured-project.v1".into();
    assert!(capture
        .bind_specifications(&root, &manifest, &registry.components)
        .is_ok());
    for other in [
        "racktwin.captured-project.v1",
        "computwin.captured-project.v2",
        "computwin.captured-project.v0",
        "",
    ] {
        capture.format = other.into();
        let error = capture
            .bind_specifications(&root, &manifest, &registry.components)
            .unwrap_err();
        assert!(
            format!("{error:#}").contains(&format!(
                "unsupported capture format: found {other}, accepted \
                 computwin.captured-project.v1"
            )),
            "{other}: {error:#}"
        );
    }
}
