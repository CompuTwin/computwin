#![cfg(feature = "verilog")]
//! The two A100 scaling strategies (a GPU target and a power bound), verified by analysis
//! (RT-ARCH-809): the population follows from the authored sizing parameters, and the wiring,
//! cable chains, NVLink, constraints and placement are formulas of that population
//! (`support/a100_analysis.rs`), each wrong design in `a100::mutations_are_rejected` being flagged.
use serde_json::Value;
use std::{fs, path::PathBuf};

include!("support/topology_analysis.rs");
include!("support/a100_analysis.rs");

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A scaling project with its sizing parameters replaced, the shipped libraries copied beside it.
fn project_with(name: &str, parameters: Value) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let project = root().join("examples/designs").join(name);
    for file in ["design.v", "constraints.tcl", "specifications.json"] {
        fs::copy(project.join(file), temp.path().join(file)).unwrap();
    }
    for directory in ["devices", "topologies"] {
        let target = temp.path().join(directory);
        fs::create_dir(&target).unwrap();
        for entry in fs::read_dir(root().join("libraries").join(directory)).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                fs::copy(&path, target.join(path.file_name().unwrap())).unwrap();
            }
        }
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    manifest["parameters"] = parameters;
    manifest["library_dirs"] = serde_json::json!(["devices", "topologies"]);
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    temp
}

struct ScalingModel {
    entry: PathBuf,
    archive: tempfile::TempDir,
    seal: fabric_engine::model_store::Seal,
    stored: fabric_engine::model_store::StoredModel,
    fabric: fabric_model::FabricDef,
    parameters: Value,
    resolution: fabric_engine::verilog_resolution::ResolutionEvidence,
}

impl std::fmt::Debug for ScalingModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScalingModel")
            .field("entry", &self.entry)
            .finish()
    }
}

fn build_scaling(entry: &std::path::Path) -> anyhow::Result<ScalingModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir()?;
    let built = physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false)?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    let fabric = stored.fabric()?;
    let resolution: fabric_engine::verilog_resolution::ResolutionEvidence =
        fabric_engine::term_graph::producer_fact(&stored, "resolution")?
            .or_else(|| stored.producer.get("resolution").cloned())
            .map(|v| serde_json::from_value(v).unwrap())
            .unwrap_or_default();
    let parameters = serde_json::to_value(&resolution.selected).unwrap();
    Ok(ScalingModel {
        entry: entry.to_path_buf(),
        archive,
        seal: built.seal,
        stored,
        fabric,
        parameters,
        resolution,
    })
}

fn check_design(native: &ScalingModel, spec: &a100::Spec, sizing: Value) {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    assert_eq!(native.parameters, sizing);
    assert_eq!(native.fabric.computes.len(), spec.computers());
    assert_eq!(a100::violations(&native.stored, spec), Vec::<String>::new());
    let replay_dir = tempfile::tempdir().unwrap();
    let replayed = physical::rebuild_matching(
        &native.entry,
        replay_dir.path(),
        ConstraintMode::Strict,
        &native.seal,
    )
    .unwrap();
    assert_eq!(replayed.model_id, native.seal.model_id);
    assert_eq!(replayed.sha256, native.seal.sha256);
    let (_, db) = physical::open_archive(native.archive.path()).unwrap();
    let restored = physical::load_primary(&db).unwrap();
    assert_eq!(a100::violations(&restored, spec), Vec::<String>::new());
    let restored_res: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(
            fabric_engine::term_graph::producer_fact(&restored, "resolution")
                .unwrap()
                .unwrap(),
        )
        .unwrap();
    assert_eq!(
        serde_json::to_value(&restored_res.selected).unwrap(),
        sizing
    );
    a100::mutations_are_rejected(&native.stored, spec);
}

/// GPU target 256 is 8 racks of 4 computers of 8 GPUs, in rows of 4 with one leaf rack per rail.
#[test]
fn gpu_target_satisfies_its_parameter_derived_structure() {
    let (target, gpus, per_rack) = (256, a100::GPUS, a100::COMPUTERS_PER_RACK);
    let racks = target / (gpus * per_rack);
    let native =
        build_scaling(&root().join("examples/designs/a100-brownfield-gpu-target/design.v"))
            .unwrap();
    let spec = a100::scaling(racks, 4, 1, 16000, a100::RACK_KW);
    assert_eq!(spec.computers() * gpus, target);
    check_design(&native, &spec, serde_json::json!({"GPU_TARGET": target}));
}

/// A 360 kW limit at 30 kW per rack is 12 racks, in rows of 6 with two leaf racks per rail.
#[test]
fn power_bound_satisfies_its_parameter_derived_structure() {
    let (limit_kw, rack_kw) = (360, a100::RACK_KW as usize);
    let racks = limit_kw / rack_kw;
    let native =
        build_scaling(&root().join("examples/designs/a100-brownfield-power-bound/design.v"))
            .unwrap();
    let spec = a100::scaling(racks, 6, 2, 18000, a100::RACK_KW);
    assert_eq!(spec.computers(), 48);
    check_design(
        &native,
        &spec,
        serde_json::json!({"POWER_LIMIT_KW": limit_kw, "CONFIGURED_RACK_POWER_KW": rack_kw}),
    );
}

/// The population follows the power sizing formula `racks = POWER_LIMIT_KW / CONFIGURED_RACK_POWER_KW`
/// (integer division). The authored leaf-rack specification fixes the hall at 12 racks (its `down`
/// interface is 24 ports wide: 12 racks * 4 computers / 2 leaf racks), so a pair whose formula gives
/// 12 builds the 12-rack structure and a pair giving any other count is rejected (6 at the leaf-rack
/// width binding, 13 by the hall's whole-row population guard).
/// A design that ignored the parameters would build every pair and fail this test. (Replaces the
/// saved one-step-reduced controls.)
#[test]
fn power_bound_population_follows_the_sizing_formula() {
    for (limit, rack_kw) in [
        (720usize, 60usize),
        (400, 33),
        (371, 30),
        (180, 30),
        (390, 30),
    ] {
        let racks = limit / rack_kw;
        let dir = project_with(
            "a100-brownfield-power-bound",
            serde_json::json!({"POWER_LIMIT_KW": limit, "CONFIGURED_RACK_POWER_KW": rack_kw}),
        );
        let compiled = build_scaling(&dir.path().join("design.v"));
        if racks != 12 {
            let error = compiled.err().unwrap_or_else(|| {
                panic!("{limit}/{rack_kw} gives {racks} racks and must not build")
            });
            assert!(
                // 6 racks fail the leaf-rack width binding; 13 is not a whole row of 6.
                format!("{error:#}").contains("width differs")
                    || format!("{error:#}")
                        .contains("rt_error_a100_scaling_population_outside_hall"),
                "{limit}/{rack_kw}: {error:#}"
            );
            continue;
        }
        let native = compiled.unwrap_or_else(|e| panic!("{limit}/{rack_kw}: {e:#}"));
        let spec = a100::scaling(racks, 6, 2, 18000, a100::RACK_KW);
        assert_eq!(
            native.fabric.computes.len(),
            racks * a100::COMPUTERS_PER_RACK
        );
        assert_eq!(
            a100::violations(&native.stored, &spec),
            Vec::<String>::new(),
            "{limit}/{rack_kw}"
        );
        // A one-row (6-rack) structure is rejected by the analysis of the 12-rack build.
        let other = a100::scaling(6, 6, 2, 18000, a100::RACK_KW);
        assert!(
            !a100::violations(&native.stored, &other).is_empty(),
            "{limit}/{rack_kw}: the 6 rack structure must not match"
        );
    }
}

/// The gpu-target project as a search over authored `GPU_TARGET` domains, with
/// the shipped libraries copied beside it.
fn gpu_target_search(domain: Value) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let project = root().join("examples/designs/a100-brownfield-gpu-target");
    for file in ["design.v", "constraints.tcl", "specifications.json"] {
        fs::copy(project.join(file), temp.path().join(file)).unwrap();
    }
    for directory in ["devices", "topologies"] {
        let target = temp.path().join(directory);
        fs::create_dir(&target).unwrap();
        for entry in fs::read_dir(root().join("libraries").join(directory)).unwrap() {
            let path = entry.unwrap().path();
            if path.is_file() {
                fs::copy(&path, target.join(path.file_name().unwrap())).unwrap();
            }
        }
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    manifest.as_object_mut().unwrap().remove("parameters");
    manifest["parameter_domains"] = serde_json::json!({ "GPU_TARGET": domain });
    manifest["library_dirs"] = serde_json::json!(["devices", "topologies"]);
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    temp
}

/// RT-ARCH-125 (coordinator decision 2026-10-20): `rt_a100_scaling_hall` rejects
/// populations outside its authored hall with a named guard. In a search, that
/// guard rejects only the out-of-envelope candidate as infeasible; it is never
/// an authoring error and never changes the in-envelope selection.
#[test]
fn a100_population_guard_rejects_only_out_of_envelope_candidates() {
    const GUARD: &str = "rt_error_a100_scaling_population_outside_hall";
    // GPU_TARGET 640 is 20 racks: 80 computers exceed the 32 leaf uplinks and
    // the 64 spine ports of a plane. 256 is the authored 8-rack hall.
    let mixed = gpu_target_search(serde_json::json!([640, 256]));
    let selected = build_scaling(&mixed.path().join("design.v"))
        .expect("the in-envelope candidate must still resolve");
    assert_eq!(
        serde_json::to_value(&selected.resolution.selected).unwrap(),
        serde_json::json!({"GPU_TARGET":256})
    );
    assert_eq!(selected.fabric.computes.len(), 32);
    let outcomes = &selected.resolution.candidates;
    assert_eq!(outcomes.len(), 2, "{outcomes:#?}");
    let rejected = outcomes
        .iter()
        .find(|candidate| {
            serde_json::to_value(&candidate.parameters).unwrap()
                == serde_json::json!({"GPU_TARGET":640})
        })
        .expect("the out-of-envelope candidate is reported");
    assert!(!rejected.feasible);
    assert!(rejected.objective_ranks.is_none() && rejected.constraint_failure.is_none());
    let reason = rejected.rejection.as_deref().unwrap();
    assert!(
        reason.starts_with(&format!(
            "library precondition {GUARD} rejects candidate GPU_TARGET=640:"
        )),
        "{reason}"
    );
    assert!(outcomes.iter().any(|candidate| candidate.feasible));
    // The rejected candidate persists and reloads from the sealed archive.
    let (_, db) =
        fabric_engine::model_store::physical::open_archive(selected.archive.path()).unwrap();
    let restored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let restored_res: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(restored.producer["resolution"].clone()).unwrap();
    assert_eq!(restored_res.candidates.len(), 2);

    // Every candidate out of envelope: an exhaustive infeasibility proof, not
    // an authoring error and not an inconclusive search.
    let outside = gpu_target_search(serde_json::json!([640]));
    let error = build_scaling(&outside.path().join("design.v"))
        .expect_err("no candidate is inside the authored hall");
    let Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(candidates)) =
        error.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
    else {
        panic!("expected an infeasibility proof, got {error:#}");
    };
    assert_eq!(candidates.len(), 1);
    assert!(candidates[0].rejection.as_deref().unwrap().contains(GUARD));
    let message = format!("{error:#}");
    assert!(!message.contains("not proven infeasible"), "{message}");
    assert!(message.contains(GUARD), "{message}");

    // Control: an undeclared module that is not an `rt_error_*` guard is not a
    // library precondition. It keeps the inconclusive search outcome.
    // The 256 candidate is inside the hall, so only the ordinary module is missing.
    let ordinary = gpu_target_search(serde_json::json!([256]));
    let design = ordinary.path().join("design.v");
    let source = fs::read_to_string(&design).unwrap().replace(
        "endmodule",
        " if (GPU_TARGET == 256) begin: missing rt_missing_part extra(); end\nendmodule",
    );
    fs::write(&design, source).unwrap();
    let error = build_scaling(&design)
        .expect_err("an undeclared ordinary module is not a candidate rejection");
    let message = format!("{error:#}");
    assert!(message.contains("not proven infeasible"), "{message}");
    assert!(
        message.contains("while elaborating candidate GPU_TARGET=256"),
        "{message}"
    );
    assert!(message.contains("rt_missing_part"), "{message}");
}
