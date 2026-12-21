#![cfg(feature = "verilog")]
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
/// Copy an authored library directory verbatim (every file, every subdirectory)
/// so `include` siblings such as `.vh` headers stay next to the modules that use them.
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}
fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    // Preserve the authored layout: device and topology libraries share module
    // file names, so flattening them into one directory overwrites libraries.
    for library in ["devices", "topologies"] {
        copy_tree(
            &root().join("libraries").join(library),
            &dir.path().join("libraries").join(library),
        );
    }
    let source = root().join("examples/designs/rack-to-chip-ranked");
    for name in ["design.v", "constraints.tcl"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
    let mut specs = json!({"format":"computwin.specifications.v1","components":[]});
    for name in manifest["specifications"].as_array().unwrap() {
        let document: Value =
            serde_json::from_slice(&fs::read(source.join(name.as_str().unwrap())).unwrap())
                .unwrap();
        specs["components"]
            .as_array_mut()
            .unwrap()
            .extend(document["components"].as_array().unwrap().iter().cloned());
    }
    manifest["specifications"] = json!(["specifications.json"]);
    manifest["library_dirs"] = json!(["libraries/devices", "libraries/topologies"]);
    fs::write(
        dir.path().join("specifications.json"),
        serde_json::to_vec(&specs).unwrap(),
    )
    .unwrap();
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    dir
}
struct CompiledDeviceDesign {
    stored: fabric_engine::model_store::StoredModel,
    fabric: fabric_model::FabricDef,
    components: fabric_engine::verilog::BoundComponents,
    constraints: fabric_verilog::constraints::ConstraintSet,
    resolution: fabric_engine::verilog_resolution::ResolutionEvidence,
    device_preference_assessments: Vec<fabric_engine::verilog_devices::DevicePreferenceAssessment>,
}

impl std::fmt::Debug for CompiledDeviceDesign {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompiledDeviceDesign").finish()
    }
}

fn placed_constraints_from_stored(
    stored: &fabric_engine::model_store::StoredModel,
) -> fabric_verilog::constraints::ConstraintSet {
    use fabric_model::normalized::TermKey;
    use fabric_verilog::constraints::{ConstraintObligation, ConstraintSet};
    let Some(capture) = stored.producer.get("constraint_evaluation") else {
        return stored
            .constraint_declarations()
            .unwrap()
            .unwrap_or_else(|| {
                serde_json::from_value(json!({
                    "encoding": "computwin.constraints.v1",
                    "source_documents": [],
                    "obligations": []
                }))
                .unwrap()
            });
    };
    let mut constraints: ConstraintSet = serde_json::from_value(capture["root"].clone()).unwrap();
    if let Some(blocks) = capture.get("blocks").and_then(Value::as_object) {
        for (term_id, block) in blocks {
            let term = TermKey(term_id.parse::<u32>().unwrap());
            let Some(&count) = stored.model.placement_counts.get(&term) else {
                continue;
            };
            let Some(clauses) = block.get("obligations").and_then(Value::as_array) else {
                continue;
            };
            for rank in 0..count {
                let owner = if stored.model.variant_contexts.contains_key(&term) {
                    stored.model.variant_path_at(term, rank).unwrap()
                } else {
                    stored.model.nth_free_path(term, rank).unwrap()
                }
                .unwrap();
                for clause in clauses {
                    let mut ob_val = clause["obligation"].clone();
                    if !owner.is_empty() {
                        if let Some(target) = ob_val["target"].as_str() {
                            ob_val["target"] = json!(format!("{owner}/{target}"));
                        }
                        let prop: fabric_verilog::constraints::ConstraintProperty =
                            serde_json::from_value(ob_val["property"].clone()).unwrap();
                        use sha2::{Digest, Sha256};
                        let bytes = serde_json::to_vec(&(
                            "computwin.constraint-obligation.v1",
                            &ob_val["kind"],
                            &ob_val["target"],
                            prop.name(),
                            &ob_val["value"],
                            &ob_val["is_default"],
                        ))
                        .unwrap();
                        ob_val["id"] = json!(format!("sha256:{:x}", Sha256::digest(bytes)));
                    }
                    let ob: ConstraintObligation = serde_json::from_value(ob_val).unwrap();
                    // Deduplicate identical (property, target, value) restatements across root and scoped blocks.
                    let dup = constraints.obligations.iter().any(|existing| {
                        existing.property == ob.property
                            && existing.target == ob.target
                            && existing.value == ob.value
                    });
                    if !dup {
                        constraints.obligations.push(ob);
                    }
                }
            }
        }
    }
    constraints
}

fn compile_entry(entry: &Path) -> anyhow::Result<CompiledDeviceDesign> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir()?;
    physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false)?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    let fabric = stored.fabric()?;
    let tables = stored.component_tables()?;
    let mut decoded = std::collections::BTreeMap::new();
    for (binding_id, mut record) in tables.component_bindings {
        let obj = record.as_object_mut().unwrap();
        let spec_id = obj.remove("specification_id").unwrap();
        let spec = tables.component_specifications[spec_id.as_str().unwrap()].clone();
        obj.insert("specification".to_owned(), spec);
        let bound: fabric_verilog::specification::BoundSpecification =
            serde_json::from_value(record).unwrap();
        decoded.insert(binding_id, std::sync::Arc::new(bound));
    }
    let components = tables
        .components
        .into_iter()
        .map(|(path, binding_id)| (path, decoded[&binding_id].clone()))
        .collect();
    let constraints = placed_constraints_from_stored(&stored);
    let resolution = fabric_engine::term_graph::producer_fact(&stored, "resolution")?
        .or_else(|| stored.producer.get("resolution").cloned())
        .map(|v| serde_json::from_value(v).unwrap())
        .unwrap_or_default();
    let device_preference_assessments =
        fabric_engine::term_graph::producer_fact(&stored, "device_preference_assessments")?
            .or_else(|| {
                stored
                    .producer
                    .get("device_preference_assessments")
                    .cloned()
            })
            .map(|v| serde_json::from_value(v).unwrap())
            .unwrap_or_default();
    Ok(CompiledDeviceDesign {
        stored,
        fabric,
        components,
        constraints,
        resolution,
        device_preference_assessments,
    })
}

fn compile(path: &Path) -> anyhow::Result<CompiledDeviceDesign> {
    compile_entry(&path.join("design.v"))
}
#[test]
fn ranked_device_identity_selects_permitted_model_at_stable_cells() {
    let dir = project();
    let model = compile(dir.path())
        .expect("ranked device identity must select a permitted explicitly authored specification");
    assert_eq!(
        model.resolution.selected["TOR_PROFILE"],
        fabric_verilog::project::ParameterValue::Integer(1)
    );
    for path in ["rack/tor_a_switch", "rack/tor_b_switch"] {
        assert_eq!(
            model.components[path].specification.id,
            "illustrative.tor32.roomy.v1"
        );
    }
    assert_eq!(model.fabric.computes.len(), 8);
    assert_eq!(model.fabric.connections.len(), 24);
}

#[test]
fn rack_and_device_objective_order_matches_the_physical_flat_tradeoff() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode::Strict;
    use fabric_verilog::project::ParameterValue::Integer;

    let rack = "RT_PREFERRED_RACK_U";
    let device = "RT_PREFERRED_DEVICE";
    for (objectives, profile, start) in [([rack, device], 0, 40), ([device, rack], 1, 39)] {
        let source = project();
        // This case exercises detached replay of historical root-authored choices.
        fs::write(
            source.path().join("constraints.tcl"),
            r#"for {set i 0} {$i < 8} {incr i} {
    set cell [format {rack/servers[%d]/host} $i]
    set_property RT_RACK_U [expr {1+2*$i}] [get_cells $cell]
}
set_property RT_ALLOWED_RACK_U {39 40} [get_cells {rack/tor_a_switch}]
set_property RT_PREFERRED_RACK_U {40 39} [get_cells {rack/tor_a_switch}]
set_property RT_RACK_U 41 [get_cells {rack/tor_b_switch}]
set_property RT_PHYSICAL_PORT nic0 [get_pins {rack/servers[0]/host/uplink[0]}]

set tors [concat [get_cells {rack/tor_a_switch}] [get_cells {rack/tor_b_switch}]]
set_property RT_ALLOWED_DEVICES {illustrative.tor32.v1 illustrative.tor32.roomy.v1} $tors
set_property RT_PREFERRED_DEVICE {illustrative.tor32.roomy.v1 illustrative.tor32.v1} $tors
"#,
        )
        .unwrap();
        change(source.path(), "design.json", |manifest| {
            manifest["objectives"] = json!(objectives);
        });
        let entry = source.path().join("design.json");
        let output = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, output.path(), Strict, false).unwrap();
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert!(!saved.producer.contains_key("constraints"));
        assert!(saved.producer["constraint_evaluation"]["retained_root"].is_array());
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        assert_eq!(resolution.selected["TOR_PROFILE"], Integer(profile));
        assert_eq!(resolution.selected_placements.len(), 1);
        assert_eq!(resolution.selected_placements[0].start_u, start);
        let candidates = &resolution.candidates;
        assert_eq!(candidates.len(), 4);
        assert!(candidates[..3].iter().all(|candidate| candidate.feasible));
        let rejected = &candidates[3];
        assert!(!rejected.feasible);
        assert_eq!(rejected.parameters["TOR_PROFILE"], Integer(1));
        assert_eq!(rejected.placements[0].start_u, 40);
        let message = rejected.rejection.as_deref().unwrap();
        assert!(
            message.contains("rack/tor_a_switch at U40..U41"),
            "{message}"
        );
        assert!(
            message.contains("rack/tor_b_switch at U41..U42"),
            "{message}"
        );
        assert!(rejected.constraint_failure.is_some());
        assert!(saved
            .producer
            .get("device_preference_assessments")
            .is_some());
        let owner = "rack/tor_a_switch";
        let mut cur = saved.model.root;
        for seg in owner.split('/') {
            cur = saved
                .model
                .cells_of(cur)
                .iter()
                .find(|c| c.name == seg)
                .unwrap()
                .child;
        }
        let spec_id = saved.bindings.bindings[&saved.bindings.terms[&cur]]["specification_id"]
            .as_str()
            .unwrap();
        let expected_spec = if profile == 1 {
            "illustrative.tor32.roomy.v1"
        } else {
            "illustrative.tor32.v1"
        };
        assert_eq!(spec_id, expected_spec);
    }
}

#[test]
fn stock_ranked_device_search_builds_and_persists_as_terms() {
    use fabric_engine::model_store;

    let input = root().join("examples/designs/rack-to-chip-ranked/design.v");
    let before = model_store::flat_expansions_on_this_thread();
    let output = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&input, output.path(), Default::default(), false)
            .unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = model_store::physical::rebuild_matching(
        &input,
        replay_dir.path(),
        Default::default(),
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(replayed.model_id, sealed.seal.model_id);
    let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
    let actual = model_store::physical::load_primary(&db).unwrap();
    let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(actual.producer["resolution"].clone()).unwrap();
    assert_eq!(
        resolution.selected["TOR_PROFILE"],
        fabric_verilog::project::ParameterValue::Integer(1)
    );
    for path in ["rack/tor_a_switch", "rack/tor_b_switch"] {
        let mut cur = actual.model.root;
        for seg in path.split('/') {
            cur = actual
                .model
                .cells_of(cur)
                .iter()
                .find(|c| c.name == seg)
                .unwrap()
                .child;
        }
        let spec_id = actual.bindings.bindings[&actual.bindings.terms[&cur]]["specification_id"]
            .as_str()
            .unwrap();
        assert_eq!(spec_id, "illustrative.tor32.roomy.v1");
    }
    let assessments =
        fabric_engine::term_graph::producer_fact(&actual, "device_preference_assessments")
            .unwrap()
            .unwrap();
    assert_eq!(assessments.as_array().unwrap().len(), 2);
    let view = actual.flat_view().unwrap();
    assert_eq!(view.fabric.computes.len(), 8);
    assert_eq!(view.fabric.connections.len(), 24);
}

#[test]
fn term_device_alternatives_keep_flat_preferences_and_hard_rejections() {
    for (original, replacement) in [
        (
            "RT_PREFERRED_DEVICE {illustrative.tor32.roomy.v1 illustrative.tor32.v1}",
            "RT_PREFERRED_DEVICE {illustrative.tor32.v1 illustrative.tor32.roomy.v1}",
        ),
        (
            "RT_ALLOWED_DEVICES {illustrative.tor32.v1 illustrative.tor32.roomy.v1}",
            "RT_ALLOWED_DEVICES {illustrative.tor32.v1}",
        ),
    ] {
        let dir = project();
        replace_constraints(dir.path(), original, replacement);
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let check_archive = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            &dir.path().join("design.v"),
            check_archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before
        );
        let built = compile(dir.path()).unwrap();
        assert_eq!(
            built.resolution.selected["TOR_PROFILE"],
            fabric_verilog::project::ParameterValue::Integer(0),
            "{replacement}",
        );
        assert_eq!(
            built.device_preference_assessments.len(),
            2,
            "{replacement}",
        );
    }
}

fn change(path: &Path, file: &str, f: impl FnOnce(&mut Value)) {
    let p = path.join(file);
    let mut value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    f(&mut value);
    fs::write(p, serde_json::to_vec(&value).unwrap()).unwrap();
}
fn replace_constraints(path: &Path, from: &str, to: &str) {
    let p = path.join("constraints.tcl");
    let s = fs::read_to_string(&p).unwrap();
    assert!(s.contains(from));
    fs::write(p, s.replace(from, to)).unwrap();
}
#[test]
fn preference_reversal_preserves_baseline_hard_inventory_and_wiring() {
    let dir = project();
    let roomy = compile(dir.path()).unwrap();
    replace_constraints(
        dir.path(),
        "RT_PREFERRED_DEVICE {illustrative.tor32.roomy.v1 illustrative.tor32.v1}",
        "RT_PREFERRED_DEVICE {illustrative.tor32.v1 illustrative.tor32.roomy.v1}",
    );
    let compact = compile(dir.path()).unwrap();
    assert_eq!(
        compact.resolution.selected["TOR_PROFILE"],
        fabric_verilog::project::ParameterValue::Integer(0)
    );
    for model in [&roomy, &compact] {
        assert_eq!(model.resolution.candidates.len(), 2);
        assert!(model.resolution.candidates.iter().all(|c| c.feasible));
    }
    let baseline = compile_entry(&root().join("examples/designs/rack-to-chip/design.v")).unwrap();
    for model in [&roomy, &compact] {
        assert_eq!(
            serde_json::to_value(&model.fabric.computes).unwrap(),
            serde_json::to_value(&baseline.fabric.computes).unwrap()
        );
        assert_eq!(
            serde_json::to_value(&model.fabric.connections).unwrap(),
            serde_json::to_value(&baseline.fabric.connections).unwrap()
        );
        let mut topology = serde_json::to_value(&model.fabric.internal_topology).unwrap();
        for instance in topology["instances"].as_array_mut().unwrap() {
            let owner = instance["owner_path"].as_str().unwrap();
            if ["rack/tor_a_switch", "rack/tor_b_switch"].contains(&owner) {
                assert_eq!(
                    instance["template"],
                    model.components[owner].specification.id
                );
                instance["template"] = json!("illustrative.tor32.v1");
            }
        }
        assert_eq!(
            topology,
            serde_json::to_value(&baseline.fabric.internal_topology).unwrap()
        );
        for s in &model.fabric.switches {
            assert_eq!(
                serde_json::to_value(&s.ports).unwrap(),
                serde_json::to_value(
                    &baseline
                        .fabric
                        .switches
                        .iter()
                        .find(|b| b.path == s.path)
                        .unwrap()
                        .ports
                )
                .unwrap()
            );
        }
    }
    for path in ["rack/tor_a_switch", "rack/tor_b_switch"] {
        assert_eq!(
            roomy
                .fabric
                .switches
                .iter()
                .find(|s| s.path == path)
                .unwrap()
                .height_u,
            Some(2)
        );
        assert_eq!(
            compact
                .fabric
                .switches
                .iter()
                .find(|s| s.path == path)
                .unwrap()
                .height_u,
            Some(1)
        );
    }
}
#[test]
fn hard_allowed_devices_and_rack_slots_override_device_preference() {
    for restriction in ["allowed", "placement"] {
        let dir = project();
        if restriction == "allowed" {
            replace_constraints(
                dir.path(),
                "RT_ALLOWED_DEVICES {illustrative.tor32.v1 illustrative.tor32.roomy.v1}",
                "RT_ALLOWED_DEVICES {illustrative.tor32.v1}",
            );
        } else {
            replace_constraints(dir.path(), "RT_RACK_U 41", "RT_RACK_U 40");
        }
        let model = compile(dir.path()).unwrap();
        assert_eq!(
            model.resolution.selected["TOR_PROFILE"],
            fabric_verilog::project::ParameterValue::Integer(0)
        );
        assert_eq!(
            model
                .resolution
                .candidates
                .iter()
                .filter(|c| c.feasible)
                .count(),
            1
        );
        change(dir.path(), "design.json", |m| {
            m["parameter_domains"] = json!({});
            m["parameters"] = json!({"TOR_PROFILE":1});
        });
        let error = compile(dir.path()).unwrap_err();
        assert!(
            matches!(error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>(),Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(c)) if c.len()==1),
            "{error:#}"
        );
    }
}
#[test]
fn missing_device_facts_and_unknown_ids_do_not_become_infeasibility() {
    for missing in ["height", "specification"] {
        let dir = project();
        if missing == "height" {
            change(dir.path(), "specifications.json", |s| {
                let c = s["components"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|c| c["id"] == "illustrative.tor32.roomy.v1")
                    .unwrap();
                c["facts"]["rack_units"]["value"] = json!({"unknown":"not authored"});
            });
            change(dir.path(), "design.json", |m| {
                m["parameter_domains"] = json!({});
                m["parameters"] = json!({"TOR_PROFILE":1});
            });
        } else {
            replace_constraints(
                dir.path(),
                "RT_PREFERRED_DEVICE {illustrative.tor32.roomy.v1 illustrative.tor32.v1}",
                "RT_PREFERRED_DEVICE {unknown.device illustrative.tor32.v1}",
            );
        }
        let error = compile(dir.path()).unwrap_err();
        assert!(
            error
                .downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
                .is_none(),
            "{error:#}"
        );
        assert!(
            format!("{error:#}").contains(if missing == "height" {
                "rack_units"
            } else {
                "unknown.device"
            }),
            "{error:#}"
        );
    }
}
#[test]
fn persisted_device_assessments_keep_exact_selected_specification_and_reject_tampering() {
    use fabric_engine::verilog_devices::{validate_persisted, DevicePreferenceAssessment};
    let dir = project();
    let model = compile(dir.path()).unwrap();
    let value = serde_json::to_value(&model.device_preference_assessments).unwrap();
    let assessments = value.as_array().unwrap();
    assert_eq!(assessments.len(), 2);
    for a in assessments {
        assert_eq!(a["specification"], "illustrative.tor32.roomy.v1");
        assert_eq!(a["rank"], 0);
        assert!(a.get("cable").is_none());
    }
    validate_persisted(
        &model.device_preference_assessments,
        &model.components,
        &model.constraints,
    )
    .unwrap();
    for field in ["device", "specification", "rank"] {
        let mut bad = value.clone();
        bad[0][field] = if field == "rank" {
            json!(99)
        } else {
            json!("invented")
        };
        let parsed: Vec<DevicePreferenceAssessment> = serde_json::from_value(bad).unwrap();
        assert!(validate_persisted(&parsed, &model.components, &model.constraints).is_err());
    }
    let _ = &model.stored;
}
#[test]
fn missing_library_include_is_invalid_input_not_resolution_failure() {
    // A frontend parse failure while enumerating parameter_domains is an input
    // defect: it must never be reported as infeasibility or a budget stop.
    let dir = project();
    fs::remove_file(dir.path().join("libraries/topologies/exact_packing.vh")).unwrap();
    let error = compile(dir.path()).unwrap_err();
    assert!(
        error
            .downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
            .is_none(),
        "{error:#}"
    );
    let message = format!("{error:#}");
    assert!(message.contains("exact_packing.vh"), "{message}");
    assert!(message.contains("not proven infeasible"), "{message}");
    // The public diagnostic surface classifies it as an authoring (invalid
    // input) failure, distinct from infeasible and resource_limit.
    let diagnostic = fabric_engine::verilog_diagnostics::authoring_error(&error);
    assert_eq!(diagnostic.class, "authoring_error", "{message}");
    assert_eq!(diagnostic.outcome, "failed", "{message}");
}

/// RT-ARCH-124: each device preference assessment cites the producer origin of
/// its `RT_PREFERRED_DEVICE` clause (line 14 of the authored constraints), and
/// validation rejects any other source.
#[test]
fn persisted_device_assessments_are_source_bound() {
    use fabric_engine::verilog_devices::{validate_persisted, DevicePreferenceAssessment};
    let dir = project();
    let model = compile(dir.path()).unwrap();
    let line14 = fabric_verilog::constraints::ConstraintOrigin {
        file: "constraints.tcl".into(),
        line: Some(14),
    };
    assert!(!model.device_preference_assessments.is_empty());
    for assessment in &model.device_preference_assessments {
        assert_eq!(assessment.sources, vec![line14.clone()], "{assessment:?}");
    }
    validate_persisted(
        &model.device_preference_assessments,
        &model.components,
        &model.constraints,
    )
    .unwrap();
    let value = serde_json::to_value(&model.device_preference_assessments).unwrap();
    let rejects = |forged: Value, what: &str| {
        let parsed: Vec<DevicePreferenceAssessment> = serde_json::from_value(forged).unwrap();
        assert!(
            validate_persisted(&parsed, &model.components, &model.constraints).is_err(),
            "{what} was accepted"
        );
    };
    let mut bad = value.clone();
    bad[0]["sources"] = json!([{"file":"constraints.tcl","line":12}]);
    rejects(bad, "a different line");
    let mut bad = value.clone();
    bad[0]["sources"] = json!([]);
    rejects(bad, "no sources");
    let mut bad = value.clone();
    bad[0]["sources"] = json!([{"file":"other.tcl","line":13}]);
    rejects(bad, "a foreign document");
    let mut bad = value.clone();
    bad[0]["sources"] =
        json!([{"file":"constraints.tcl","line":13},{"file":"constraints.tcl","line":14}]);
    rejects(bad, "an extra source");
    // Every assessment forged consistently: only the source recheck can see it.
    let mut bad = value;
    for assessment in bad.as_array_mut().unwrap() {
        assessment["sources"] = json!([{"file":"constraints.tcl","line":1}]);
    }
    rejects(bad, "a consistent forgery of every assessment");
}

/// RT-ARCH-766 F8: restating RT_ALLOWED_DEVICES in another order is the same
/// unordered set, so it compiles with one obligation per target.
#[test]
fn reordered_allowed_devices_restatement_is_idempotent() {
    let dir = project();
    let path = dir.path().join("constraints.tcl");
    let mut script = fs::read_to_string(&path).unwrap();
    script.push_str("current_block rt_computer_rack {\n    set_property RT_ALLOWED_DEVICES {illustrative.tor32.roomy.v1 illustrative.tor32.v1} [get_cells tor_a_switch]\n}\n");
    fs::write(&path, script).unwrap();
    let compiled = compile(dir.path()).unwrap_or_else(|error| panic!("{error:#}"));
    let mut targets = std::collections::BTreeMap::<&str, usize>::new();
    for obligation in &compiled.constraints.obligations {
        if obligation.property.name() == "RT_ALLOWED_DEVICES" {
            *targets.entry(obligation.target.as_str()).or_default() += 1;
        }
    }
    assert!(targets.contains_key("rack/tor_a_switch"), "{targets:?}");
    assert!(targets.values().all(|count| *count == 1), "{targets:?}");
}

fn two_connected_racks() -> tempfile::TempDir {
    let source = project();
    let top = source.path().join("design.v");
    let design = fs::read_to_string(&top).unwrap();
    let extra = r#"
    wire [7:0] other_uplinks, other_endpoints;
    rt_computer_rack #(.SERVER_COUNT(SERVER_COUNT), .GPU_SERVER_COUNT(GPU_SERVER_COUNT),
        .TOR_PROFILE(TOR_PROFILE)) rack_b(.uplinks(other_uplinks));
    assign other_endpoints={spine1[7:4],spine0[7:4]};
    rt_leaf_spine_links #(.LEAVES(2),.SPINES(2),.LINKS_PER_PAIR(2),.LENGTH_MM(8000)) fabric_b(
        .leaf_ports(other_uplinks),.spine_ports(other_endpoints));
endmodule
"#;
    fs::write(&top, design.replace("endmodule", extra)).unwrap();
    source
}

#[test]
fn scoped_choices_on_two_connected_racks_preserve_all_candidate_ranks() {
    use fabric_engine::model_store;
    let source = two_connected_racks();
    let top = source.path().join("design.v");
    fs::write(
        source.path().join("constraints.tcl"),
        r#"current_block rt_computer_rack {
    set switches [get_cells -regexp {^tor_[ab]_switch$}]
    set_property RT_ALLOWED_DEVICES {illustrative.tor32.v1 illustrative.tor32.roomy.v1} $switches
    set_property RT_PREFERRED_DEVICE {illustrative.tor32.roomy.v1 illustrative.tor32.v1} $switches
}
"#,
    )
    .unwrap();
    let before = model_store::flat_expansions_on_this_thread();
    let archive = tempfile::tempdir().unwrap();
    model_store::physical::build_archive(&top, archive.path(), Default::default(), false).unwrap();
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    drop(source);
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let stored = model_store::physical::load_primary(&db).unwrap();
    let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(stored.producer["resolution"].clone()).unwrap();
    assert_eq!(
        resolution.selected["TOR_PROFILE"],
        fabric_verilog::project::ParameterValue::Integer(1)
    );
    let key = "device_preference_assessments";
    assert!(
        !stored.producer.contains_key(key),
        "repeated assessments must derive from the declaring module"
    );
    assert!(fabric_engine::term_graph::producer_fact_keys(&stored)
        .iter()
        .any(|k| k == key));
    let rows: Vec<fabric_engine::verilog_devices::DevicePreferenceAssessment> =
        serde_json::from_value(
            fabric_engine::term_graph::producer_fact(&stored, key)
                .unwrap()
                .unwrap(),
        )
        .unwrap();
    let targets = rows.iter().map(|a| a.device.as_str()).collect::<Vec<_>>();
    assert_eq!(
        targets,
        [
            "rack/tor_a_switch",
            "rack/tor_b_switch",
            "rack_b/tor_a_switch",
            "rack_b/tor_b_switch"
        ]
    );
}

#[test]
fn scoped_choices_match_rejections_and_overlapping_preferences() {
    let common = "illustrative.tor32.v1 illustrative.tor32.roomy.v1";
    let opposite = "illustrative.tor32.roomy.v1 illustrative.tor32.v1";
    for hard in [true, false] {
        let project = two_connected_racks();
        let top = project.path().join("design.v");
        let allowed = if hard {
            "illustrative.tor32.v1"
        } else {
            common
        };
        let script=format!("set_property RT_PREFERRED_DEVICE {{{common}}} [get_cells {{rack_b/tor_b_switch}}]\ncurrent_block rt_computer_rack {{\nset_property RT_ALLOWED_DEVICES {{{allowed}}} [concat [get_cells tor_a_switch] [get_cells tor_b_switch]]\nset_property RT_PREFERRED_DEVICE {{{opposite}}} [get_cells tor_a_switch]\nset_property RT_PREFERRED_DEVICE {{{common}}} [get_cells tor_b_switch]\n}}\n");
        fs::write(project.path().join("constraints.tcl"), script).unwrap();
        let archive = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            &top,
            archive.path(),
            Default::default(),
            false,
        )
        .unwrap();
        drop(project);
        let (_, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let saved = fabric_engine::model_store::physical::load_primary(&db).unwrap();
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        assert_eq!(resolution.candidates.len(), 2);
        assert_eq!(
            resolution.candidates.iter().filter(|c| !c.feasible).count(),
            usize::from(hard)
        );
        let assessments: Vec<fabric_engine::verilog_devices::DevicePreferenceAssessment> =
            serde_json::from_value(
                fabric_engine::term_graph::producer_fact(&saved, "device_preference_assessments")
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(assessments.len(), 5);
        let ranks = assessments.iter().map(|a| a.rank).collect::<Vec<_>>();
        assert!(ranks.contains(&0) && ranks.contains(&1));
    }
}

fn stage_repeated_device_ranks() -> tempfile::TempDir {
    let source = project();
    let top = source.path().join("design.v");
    fs::write(
        &top,
        r#"module design #(parameter SERVER_COUNT=2, GPU_SERVER_COUNT=1, TOR_PROFILE=0);
    wire [31:0] spine0,spine1;
    rt_spine32 spine_a(.p(spine0));
    rt_spine32 spine_b(.p(spine1));
    genvar r;
    for (r=0; r<8; r=r+1) begin : racks
        wire [7:0] tor_uplinks, spine_endpoints;
        rt_computer_rack #(.SERVER_COUNT(SERVER_COUNT), .GPU_SERVER_COUNT(GPU_SERVER_COUNT),
            .TOR_PROFILE(TOR_PROFILE)) rack(.uplinks(tor_uplinks));
        assign spine_endpoints={spine1[4*r+:4],spine0[4*r+:4]};
        rt_leaf_spine_links #(.LEAVES(2),.SPINES(2),.LINKS_PER_PAIR(2),.LENGTH_MM(8000)) fabric(
            .leaf_ports(tor_uplinks),.spine_ports(spine_endpoints));
    end
endmodule
"#,
    )
    .unwrap();
    fs::write(
        source.path().join("constraints.tcl"),
        r#"current_block rt_computer_rack {
    set switches [concat [get_cells tor_a_switch] [get_cells tor_b_switch]]
    set_property RT_ALLOWED_DEVICES {illustrative.tor32.v1 illustrative.tor32.roomy.v1} $switches
    set_property RT_PREFERRED_DEVICE {illustrative.tor32.roomy.v1 illustrative.tor32.v1} [get_cells tor_a_switch]
    set_property RT_PREFERRED_DEVICE {illustrative.tor32.v1 illustrative.tor32.roomy.v1} [get_cells tor_b_switch]
}
"#,
    )
    .unwrap();
    source
}

#[test]
fn repeated_device_objective_ranks_are_compact_in_the_sealed_model() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode::Strict;

    let source = stage_repeated_device_ranks();
    let top = source.path().join("design.v");
    let archive = tempfile::tempdir().unwrap();
    let sealed = model_store::physical::build_archive(&top, archive.path(), Strict, false).unwrap();
    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal =
        model_store::physical::rebuild_matching(&top, replay_dir.path(), Strict, &sealed.seal)
            .unwrap();
    assert_eq!(replay_seal, sealed.seal);
    assert_eq!(
        fs::read(replay_dir.path().join("model.sqlite")).unwrap(),
        fs::read(archive.path().join("model.sqlite")).unwrap()
    );
    drop(source);
    let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
    let saved = model_store::physical::load_primary(&db).unwrap();
    let expanded = fabric_engine::term_graph::producer_fact(&saved, "resolution")
        .unwrap()
        .unwrap();
    let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(expanded).unwrap();
    assert_eq!(resolution.candidates.len(), 2);
    for (candidate, tile) in resolution.candidates.iter().zip([[1, 0], [0, 1]]) {
        assert!(candidate.feasible);
        assert_eq!(
            candidate.objective_ranks.as_ref().unwrap(),
            &[tile.repeat(8)]
        );
    }
}

#[test]
fn packed_device_ranks_keep_mixed_objective_order_and_rejected_candidates() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode::Strict;
    use fabric_verilog::project::ParameterValue::Integer;

    let rack = "RT_PREFERRED_RACK_U";
    let device = "RT_PREFERRED_DEVICE";
    for (objectives, profile, start) in [([rack, device], 0, 40), ([device, rack], 1, 39)] {
        let source = stage_repeated_device_ranks();
        let folder = source.path();
        let path = folder.join("constraints.tcl");
        let mut constraints = fs::read_to_string(&path).unwrap();
        constraints.push_str(
            r#"
set_property RT_ALLOWED_RACK_U {39 40} [get_cells {racks[0]/rack/tor_a_switch}]
set_property RT_PREFERRED_RACK_U {40 39} [get_cells {racks[0]/rack/tor_a_switch}]
set_property RT_RACK_U 41 [get_cells {racks[0]/rack/tor_b_switch}]
"#,
        );
        fs::write(path, constraints).unwrap();
        change(folder, "design.json", |manifest| {
            manifest["objectives"] = json!(objectives)
        });
        let input = folder.join("design.v");
        let output = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&input, output.path(), Strict, false).unwrap();
        drop(source);
        let (_, db) = model_store::physical::open_archive(output.path()).unwrap();
        let reopened = model_store::physical::load_primary(&db).unwrap();
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(
                fabric_engine::term_graph::producer_fact(&reopened, "resolution")
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(resolution.selected["TOR_PROFILE"], Integer(profile));
        assert_eq!(resolution.selected_placements[0].start_u, start);
        let outcomes = &resolution.candidates;
        assert_eq!(outcomes.len(), 4);
        assert!(outcomes[..3].iter().all(|candidate| candidate.feasible));
        assert!(!outcomes[3].feasible);
        assert!(outcomes[3]
            .rejection
            .as_deref()
            .unwrap()
            .contains("tor_a_switch at U40..U41"));
        assert!(outcomes[3].constraint_failure.is_some());
    }
}

#[test]
fn rack_choice_sets_preserve_two_switch_slots_and_all_candidate_outcomes() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode::Strict;

    for pinned in [false, true] {
        let source = project();
        let top = source.path().join("design.v");
        let mut script = String::from(
            "set pair [get_cells -regexp {^rack/tor_[ab]_switch$}]\n\
            set_property RT_ALLOWED_RACK_U {39 41} $pair\n\
            set_property RT_PREFERRED_RACK_U {41 39} $pair\n",
        );
        if pinned {
            script.push_str("current_block rt_computer_rack { set_property RT_RACK_U 39 [get_cells tor_a_switch] }\n");
        }
        fs::write(source.path().join("constraints.tcl"), script).unwrap();
        change(source.path(), "design.json", |m| {
            m["objectives"] = json!(["RT_PREFERRED_RACK_U"])
        });
        let before = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&top, out.path(), Strict, false).unwrap();
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let read = model_store::physical::load_primary(&db).unwrap();
        assert!(read.producer.contains_key("constraint_evaluation"));
        let expected = read.producer["resolution"].clone();
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(expected.clone()).unwrap();
        let choices = &resolution.selected_placements;
        assert_eq!(
            choices
                .iter()
                .map(|c| c.target.as_str())
                .collect::<Vec<_>>(),
            ["rack/tor_a_switch", "rack/tor_b_switch"]
        );
        assert_eq!(
            (choices[0].start_u, choices[1].start_u),
            if pinned { (39, 41) } else { (41, 39) }
        );
        assert_eq!(choices[0].pinned, pinned);
        assert!(resolution
            .candidates
            .iter()
            .any(|c| !c.feasible && c.constraint_failure.is_some()));

        let sqlite = out.path().join("model.sqlite");
        let forged_db = out.path().join("start.sqlite");
        fs::copy(&sqlite, &forged_db).unwrap();
        {
            let mut verdict = expected.clone();
            verdict["selected_placements"][0]["start_u"] = json!(1);
            let conn = rusqlite::Connection::open(&forged_db).unwrap();
            conn.execute(
                "UPDATE assessment SET result=?1 WHERE name='resolution'",
                [verdict.to_string()],
            )
            .unwrap();
        }
        let forged_seal = model_store::physical::seal(&forged_db).unwrap();
        let forged_conn = model_store::physical::open_sealed(&forged_db, &forged_seal).unwrap();
        let error = model_store::physical::load_primary(&forged_conn)
            .err()
            .expect("accepted forged rack evidence");
        assert!(format!("{error:#}").contains("persisted"), "{error:#}");
    }
}

#[test]
fn root_cell_sets_keep_exact_device_ranks_and_authorship_after_reopen() {
    use fabric_engine::{model_store, term_graph};
    use fabric_model::optical::ConstraintMode;
    use fabric_verilog::project::ParameterValue;

    for restrict in [false, true] {
        let source = two_connected_racks();
        let dir = source.path();
        let design = dir.join("design.v");
        let allowed = if restrict {
            "illustrative.tor32.roomy.v1"
        } else {
            "illustrative.tor32.v1 illustrative.tor32.roomy.v1"
        };
        let script = r"set switches [get_cells -regexp {^(rack|rack_b)/tor_[ab]_switch$}]
set_property RT_ALLOWED_DEVICES {STOCKS} $switches
set_property RT_PREFERRED_DEVICE {illustrative.tor32.roomy.v1 illustrative.tor32.v1} $switches
set_property RT_PREFERRED_DEVICE {illustrative.tor32.roomy.v1 illustrative.tor32.v1} [get_cells {rack_b/tor_b_switch}]
";
        fs::write(
            dir.join("constraints.tcl"),
            script.replace("STOCKS", allowed),
        )
        .unwrap();

        let before = model_store::flat_expansions_on_this_thread();
        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &design,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let replay_dir = tempfile::tempdir().unwrap();
        let replay = model_store::physical::rebuild_matching(
            &design,
            replay_dir.path(),
            ConstraintMode::Strict,
            &sealed.seal,
        )
        .unwrap();
        assert_eq!(
            (&replay.model_id, &replay.sha256),
            (&sealed.seal.model_id, &sealed.seal.sha256)
        );
        source.close().unwrap();

        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert!(!saved.producer.contains_key("device_preference_assessments"));
        let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
            serde_json::from_value(saved.producer["resolution"].clone()).unwrap();
        assert_eq!(
            resolution.selected["TOR_PROFILE"],
            ParameterValue::Integer(1)
        );
        let [first, second] = resolution.candidates.as_slice() else {
            panic!("unexpected device candidates: {:?}", resolution.candidates);
        };
        assert!(second.feasible);
        assert_eq!(second.objective_ranks, Some(vec![vec![0; 4]]));
        assert_eq!(first.feasible, !restrict);
        if restrict {
            assert!(first
                .rejection
                .as_ref()
                .unwrap()
                .contains("rack/tor_a_switch"));
            assert!(first.constraint_failure.is_some());
        } else {
            assert_eq!(first.objective_ranks, Some(vec![vec![1; 4]]));
        }
        let assessments: Vec<fabric_engine::verilog_devices::DevicePreferenceAssessment> =
            serde_json::from_value(
                term_graph::producer_fact(&saved, "device_preference_assessments")
                    .unwrap()
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(
            assessments
                .iter()
                .map(|item| item.device.as_str())
                .collect::<Vec<_>>(),
            [
                "rack/tor_a_switch",
                "rack/tor_b_switch",
                "rack_b/tor_a_switch",
                "rack_b/tor_b_switch"
            ]
        );
        assert_eq!(
            assessments[3]
                .sources
                .iter()
                .map(|origin| origin.line)
                .collect::<Vec<_>>(),
            [Some(3), Some(4)]
        );
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}

#[test]
fn block_scoped_cell_set_device_selectors_and_specialized_labels_match_flat_oracle() {
    use fabric_engine::model_store;
    use fabric_model::optical::ConstraintMode;

    // 1. Block-scoped ClauseTarget::Set device cell selector on non-root rack module.
    {
        let source = project();
        let dir = source.path();
        fs::write(
            dir.join("constraints.tcl"),
            "current_block rt_computer_rack {\n\
               set switches [get_cells -regexp {^tor_[ab]_switch$}]\n\
               set_property RT_ALLOWED_DEVICES {illustrative.tor32.v1 illustrative.tor32.roomy.v1} $switches\n\
               set_property RT_PREFERRED_DEVICE {illustrative.tor32.roomy.v1 illustrative.tor32.v1} $switches\n\
             }\n",
        )
        .unwrap();
        let design = dir.join("design.v");
        let before = model_store::flat_expansions_on_this_thread();
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(
            &design,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.producer["resolution"]["selected"]["TOR_PROFILE"], 1);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }

    // 2. Same block-scoped ClauseTarget::Set + port-pool specialization producing `@[` labels.
    {
        let dir = tempfile::tempdir().unwrap();
        let source = json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let mode = json!({"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100_000_000_000_u64},"lanes":{"literal":1}});
        let specs = json!({
            "format": "computwin.specifications.v1",
            "components": [
                {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],"facts":{}},
                {"id":"fx.sw.a.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,
                 "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["p0","p1"]}}},
                 "terminals":[
                     {"id":"p0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                     {"id":"p1","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}
                 ],
                 "modes":[mode.clone()],"facts":{}},
                {"id":"fx.sw.b.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,
                 "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["p0","p1"]}}},
                 "terminals":[
                     {"id":"p0","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                     {"id":"p1","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}
                 ],
                 "modes":[mode.clone()],"facts":{}},
                {"id":"fx.cable.v1","revision":"1","kind":"cable","source":source,
                 "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                               "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
                 "terminals":[
                     {"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100"]},
                     {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100"]}
                 ],
                 "modes":[mode],
                 "cable":{"medium":"fiber","positions":{"literal":2}},
                 "facts":{"length":{"value":{"literal":1000},"unit":"millimeters"}}}
            ]
        });
        fs::write(dir.path().join("specifications.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"(* blackbox, rt_spec = TOR_PROFILE == 0 ? "fx.sw.a.v1" : "fx.sw.b.v1" *)
module sw_mod #(parameter TOR_PROFILE=0)(inout wire p); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod #(parameter TOR_PROFILE=0);
  wire wa, wb;
  sw_mod #(.TOR_PROFILE(TOR_PROFILE)) tor_a_switch(.p(wa));
  sw_mod #(.TOR_PROFILE(TOR_PROFILE)) tor_b_switch(.p(wb));
  fiber link0(.a(wa), .b(wb));
endmodule
module design #(parameter TOR_PROFILE=0);
  rack_mod #(.TOR_PROFILE(TOR_PROFILE)) rack();
endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "current_block rack_mod {\n\
               set switches [get_cells -regexp {^tor_[ab]_switch$}]\n\
               set_property RT_ALLOWED_DEVICES {fx.sw.a.v1 fx.sw.b.v1} $switches\n\
               set_property RT_PREFERRED_DEVICE {fx.sw.b.v1 fx.sw.a.v1} $switches\n\
               set_property RT_PHYSICAL_PORT p1 [get_pins {tor_a_switch/p}]\n\
               set_property RT_PHYSICAL_PORT p0 [get_pins {tor_b_switch/p}]\n\
             }\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["specifications.json"],"constraints":["constraints.tcl"],
                "parameter_domains":{"TOR_PROFILE":[0, 1]},
                "objectives":["RT_PREFERRED_DEVICE"]
            })
            .to_string(),
        )
        .unwrap();
        let before = model_store::flat_expansions_on_this_thread();
        let archive = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false)
            .unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        assert_eq!(saved.producer["resolution"]["selected"]["TOR_PROFILE"], 1);
        assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    }
}
