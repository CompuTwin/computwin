//! Structural build and normalized placement resolution across design sizes.
use fabric_engine::build::uncomposed::is_uncomposed;
use fabric_engine::model_store::{physical, StoredModel};
use fabric_model::optical::ConstraintMode;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn build_stored(entry: &Path, mode: ConstraintMode) -> anyhow::Result<(u128, StoredModel)> {
    let output = tempfile::tempdir()?;
    let built = physical::build_archive(entry, output.path(), mode, false)?;
    let (_, db) = physical::open_archive(output.path())?;
    let stored = physical::load_primary(&db)?;
    Ok((built.checks.instances, stored))
}

/// A copy of `lane-shuffle-800g` in a temporary directory, with the manifest edited by `edit` and
/// the constraint script by `script`.
fn lane_shuffle(
    edit: impl FnOnce(&mut serde_json::Value),
    script: impl FnOnce(String) -> String,
) -> (tempfile::TempDir, PathBuf) {
    let source = repo().join("examples/designs/lane-shuffle-800g");
    let root = tempfile::tempdir().unwrap();
    for name in ["design.v", "components.v"] {
        std::fs::copy(source.join(name), root.path().join(name)).unwrap();
    }
    let constraints = std::fs::read_to_string(source.join("constraints.tcl")).unwrap();
    std::fs::write(root.path().join("constraints.tcl"), script(constraints)).unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    std::fs::copy(
        repo().join("specifications/configured/lane-shuffle-800g.json"),
        root.path().join("specifications.json"),
    )
    .unwrap();
    manifest["specifications"] = serde_json::json!(["specifications.json"]);
    edit(&mut manifest);
    let design = root.path().join("design.json");
    std::fs::write(&design, manifest.to_string()).unwrap();
    (root, design)
}

#[test]
fn a_design_the_term_entry_builds_is_built_as_terms() {
    for design in ["lane-shuffle-800g", "minimal-leaf-spine"] {
        let entry = repo().join(format!("examples/designs/{design}/design.v"));
        let (_, stored) = build_stored(&entry, ConstraintMode::Strict).unwrap();
        assert!(
            stored.model.terms.contains_key(&stored.model.root),
            "{design}"
        );
    }
}

#[test]
fn repeated_rack_choices_under_a_unique_parent_use_the_flat_candidate_order() {
    for (allowed, expected_start) in [("1 4", 1u64), ("2 4", 4u64)] {
        let (_root, entry) = lane_shuffle(
            |_| {},
            |script| {
                let fixed = "set_property RT_RACK_U 1 [get_cells eor]";
                assert!(script.contains(fixed));
                script.replace(
                    fixed,
                    &format!("set_property RT_ALLOWED_RACK_U {{{allowed}}} [get_cells eor]"),
                )
            },
        );
        let source = entry.with_file_name("design.v");
        let design = std::fs::read_to_string(&source).unwrap();
        let plane = "ls8_plane plane();";
        assert!(design.contains(plane));
        std::fs::write(
            &source,
            design.replace(plane, "ls8_plane plane(); ls8_plane extra();"),
        )
        .unwrap();

        let (_, stored) = build_stored(&entry, ConstraintMode::Strict).unwrap();
        let placements = stored.producer["resolution"]["selected_placements"]
            .as_array()
            .unwrap();
        assert_eq!(
            placements
                .iter()
                .map(|choice| (
                    choice["target"].as_str().unwrap(),
                    choice["start_u"].as_u64().unwrap()
                ))
                .collect::<Vec<_>>(),
            [("extra/eor", expected_start), ("plane/eor", expected_start)]
        );
    }
}

fn ranked_lane_shuffle(edit: impl FnOnce(String) -> String) -> (tempfile::TempDir, PathBuf) {
    lane_shuffle(
        |manifest| manifest["objectives"] = serde_json::json!(["RT_PREFERRED_RACK_U"]),
        |script| {
            let fixed = "set_property RT_RACK_U 1 [get_cells eor]";
            assert!(script.contains(fixed));
            edit(script.replace(
                fixed,
                "set_property RT_ALLOWED_RACK_U {1 2 4} [get_cells eor]\n    \
                 set_property RT_PREFERRED_RACK_U {4 1 2} [get_cells eor]",
            ))
        },
    )
}

#[test]
fn ranked_rack_choices_match_the_exhaustive_flat_resolution_after_detachment() {
    let (source, entry) = ranked_lane_shuffle(|script| script);
    let verilog = entry.with_file_name("design.v");
    let design = std::fs::read_to_string(&verilog).unwrap();
    let plane = "ls8_plane plane();";
    assert!(design.contains(plane));
    std::fs::write(
        &verilog,
        design.replace(plane, "ls8_plane plane(); ls8_plane extra();"),
    )
    .unwrap();

    let output = tempfile::tempdir().unwrap();
    physical::build_archive(&entry, output.path(), ConstraintMode::Strict, false).unwrap();
    source.close().unwrap();
    assert!(!entry.exists());
    let (_, db) = physical::open_archive(output.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    physical::replay_authored_clauses(&db).unwrap();
    let resolution = &stored.producer["resolution"];
    let candidates = resolution["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 9);
    assert_eq!(
        candidates
            .iter()
            .filter(|c| c["feasible"].as_bool() == Some(true))
            .count(),
        4
    );
    let assessments = resolution["placement_preference_assessments"]
        .as_array()
        .unwrap();
    assert_eq!(
        assessments
            .iter()
            .map(|a| (
                a["target"].as_str().unwrap(),
                a["start_u"].as_u64().unwrap(),
                a["rank"].as_u64().unwrap()
            ))
            .collect::<Vec<_>>(),
        [("extra/eor", 4, 0), ("plane/eor", 4, 0)]
    );
}

#[test]
fn ranked_rack_choices_without_a_fixed_rack_clause_replay_from_their_seal() {
    let (_source, entry) = ranked_lane_shuffle(|script| {
        script
            .replace("RT_ALLOWED_RACK_U {1 2 4}", "RT_ALLOWED_RACK_U {1 2 4 49}")
            .lines()
            .filter(|line| !line.contains("set_property RT_RACK_U "))
            .collect::<Vec<_>>()
            .join("\n")
    });
    let output = tempfile::tempdir().unwrap();
    let sealed =
        physical::build_archive(&entry, output.path(), ConstraintMode::Strict, false).unwrap();
    let (_, db) = physical::open_archive(output.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let resolution = &stored.producer["resolution"];
    let candidates = resolution["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 4);
    let (overflow, fits) = candidates.split_last().unwrap();
    assert!(fits.iter().all(|c| c["feasible"].as_bool() == Some(true)));
    assert_eq!(overflow["feasible"].as_bool(), Some(false));
    assert!(overflow["rejection"]
        .as_str()
        .unwrap()
        .contains("capacity 48"));
    assert_eq!(
        resolution["selected_placements"][0]["start_u"].as_u64(),
        Some(4)
    );

    let replay_dir = tempfile::tempdir().unwrap();
    let replay_seal = physical::rebuild_matching(
        &entry,
        replay_dir.path(),
        ConstraintMode::Strict,
        &sealed.seal,
    )
    .unwrap();
    assert_eq!(replay_seal.model_id, sealed.seal.model_id);
    assert_eq!(replay_seal.sha256, sealed.seal.sha256);
}

#[test]
fn mixed_parent_rack_choices_build_as_normalized_placements() {
    let rack_choice = |script: String| {
        let fixed = "set_property RT_RACK_U 1 [get_cells eor]";
        assert!(script.contains(fixed));
        script.replace(
            fixed,
            "set_property RT_ALLOWED_RACK_U {1 4} [get_cells eor]",
        )
    };
    let (_root, entry) = lane_shuffle(|_| {}, rack_choice);
    let (_, single) = build_stored(&entry, ConstraintMode::Strict).unwrap();
    let choices = single.producer["resolution"]["selected_placements"]
        .as_array()
        .unwrap();
    assert_eq!(choices.len(), 1);
    assert_eq!(
        (
            choices[0]["target"].as_str().unwrap(),
            choices[0]["start_u"].as_u64().unwrap()
        ),
        ("plane/eor", 1)
    );

    let source = entry.with_file_name("design.v");
    let design = std::fs::read_to_string(&source).unwrap();
    let top = "module design;\n    ls8_plane plane();\nendmodule";
    assert!(design.contains(top));
    std::fs::write(
        &source,
        design.replace(
            top,
            "module ls8_scope;\n    ls8_plane plane();\nendmodule\n\n\
             module ls8_paired;\n    ls8_plane plane(); ls8_plane other();\nendmodule\n\n\
             module design;\n    ls8_scope plane(); ls8_scope extra(); ls8_paired paired();\nendmodule",
        ),
    )
    .unwrap();
    let (_, build) = build_stored(&entry, ConstraintMode::Strict).unwrap();
    let choices = build.producer["resolution"]["selected_placements"]
        .as_array()
        .unwrap();
    assert_eq!(
        choices
            .iter()
            .map(|c| (
                c["target"].as_str().unwrap(),
                c["start_u"].as_u64().unwrap(),
                c["pinned"].as_bool().unwrap()
            ))
            .collect::<Vec<_>>(),
        [
            ("extra/plane/eor", 1, false),
            ("paired/other/eor", 1, false),
            ("paired/plane/eor", 1, false),
            ("plane/plane/eor", 1, false)
        ]
    );
}

#[test]
fn a_fault_of_the_design_is_an_error_and_never_a_fallback() {
    // A hop bound of 3 on a fabric whose furthest computers are 10 hops apart.
    let (_root, design) = lane_shuffle(
        |_| {},
        |script| script.replace("RT_MAX_HOP_COUNT 10", "RT_MAX_HOP_COUNT 3"),
    );
    let error = build_stored(&design, ConstraintMode::Strict)
        .err()
        .expect("the physical build reports the fault");
    assert!(
        !is_uncomposed(&error),
        "a fault is not a refusal: {error:#}"
    );
    let words = format!("{error:#}");
    assert!(words.contains("exceeding 3"), "{words}");
}

#[test]
fn the_public_build_keeps_repeated_placements_in_the_hierarchy() {
    let (_root, design) = lane_shuffle(|_| {}, |script| script);
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let (instances, stored) = build_stored(&design, ConstraintMode::Strict).unwrap();
    assert!(instances > stored.model.terms.len() as u128);
    assert!(stored.model.placements.is_empty());
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
}
