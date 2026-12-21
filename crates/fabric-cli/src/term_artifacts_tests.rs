//! `artifacts` from the term model (RT-ARCH-1030): equal to the flat artifacts on the small designs.
use crate::term_artifacts::{term_bom_lines, term_cable_kinds};
use crate::term_graph_tests::{design, SMALL};

fn build_stored(path: &std::path::Path) -> fabric_engine::model_store::StoredModel {
    let dir = tempfile::tempdir().unwrap();
    crate::snapshot_compiler::build_archive(path, dir.path(), Default::default(), false).unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(dir.path()).unwrap();
    fabric_engine::model_store::physical::load_for_graph(&db).unwrap()
}

/// The flat `bom.csv` of a built design: the flat view of its stored model, as the oracle.
fn flat_bom(stored: &fabric_engine::model_store::StoredModel) -> String {
    let fabric = stored.fabric().unwrap();
    let view = crate::cmd::validated_workspace_view(&fabric, "computwin artifacts").unwrap();
    let out = tempfile::tempdir().unwrap();
    fabric_artifacts::generate_validated_bom(&view, out.path()).unwrap();
    std::fs::read_to_string(out.path().join("bom.csv")).unwrap()
}

fn without_cables(csv: &str) -> Vec<String> {
    csv.lines()
        .filter(|line| !line.starts_with("cable,") && !line.starts_with("cable_assembly,"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn the_part_lines_of_the_term_bom_equal_the_flat_bom() {
    for name in SMALL {
        if name == "lane-shuffle-800g" {
            continue;
        }
        let stored = build_stored(&design(name));
        let flat = flat_bom(&stored);
        let lines = term_bom_lines(&stored.model, &[]).unwrap();
        let term = String::from_utf8(fabric_artifacts::bom_csv_bytes(&lines).unwrap()).unwrap();
        assert_eq!(without_cables(&term), without_cables(&flat), "{name}");
    }
}

#[test]
fn the_term_bom_equals_the_flat_bom_with_its_cables() {
    for name in SMALL {
        if name == "lane-shuffle-800g" {
            continue;
        }
        let stored = build_stored(&design(name));
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let cables = term_cable_kinds(&stored.model).unwrap();
        let lines = term_bom_lines(&stored.model, &cables).unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "{name}: the term BOM expands no whole model"
        );
        let flat = flat_bom(&stored);
        assert!(
            fabric_engine::model_store::flat_expansions_on_this_thread() > before,
            "the counter sees the flat oracle"
        );
        let term = String::from_utf8(fabric_artifacts::bom_csv_bytes(&lines).unwrap()).unwrap();
        assert_eq!(term, flat, "{name}");
    }
}

/// The flat `cable_schedule.csv` of a built design, the oracle.
fn flat_schedule(stored: &fabric_engine::model_store::StoredModel) -> String {
    let fabric = stored.fabric().unwrap();
    let view = crate::cmd::validated_workspace_view(&fabric, "computwin artifacts").unwrap();
    let out = tempfile::tempdir().unwrap();
    fabric_artifacts::generate_validated_cable_schedule(&view, out.path()).unwrap();
    std::fs::read_to_string(out.path().join("cable_schedule.csv")).unwrap()
}

/// The rows of a schedule by cable id: the term track's order is the program's own, so the
/// comparison is of the rows.
fn rows_by_id(csv: &str) -> std::collections::BTreeMap<String, String> {
    let mut rows = std::collections::BTreeMap::new();
    for line in csv.lines().skip(1) {
        let id = line.split(',').next().unwrap().to_owned();
        assert!(rows.insert(id, line.to_owned()).is_none(), "a cable twice");
    }
    rows
}

#[test]
fn the_term_cable_schedule_has_the_rows_of_the_flat_schedule() {
    for name in SMALL {
        if name == "lane-shuffle-800g" {
            continue;
        }
        let stored = build_stored(&design(name));
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let spill = tempfile::tempdir().unwrap();
        let bytes = crate::term_artifacts::write_term_cable_schedule(
            &stored.model,
            Vec::new(),
            spill.path(),
            false,
        )
        .unwrap();
        assert_eq!(
            std::fs::read_dir(spill.path()).unwrap().count(),
            0,
            "{name}: the spill directory is removed"
        );
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "{name}: the term schedule expands no whole model"
        );
        let term = String::from_utf8(bytes).unwrap();
        let flat = flat_schedule(&stored);
        assert_eq!(term.lines().next(), flat.lines().next(), "{name}: header");
        assert_eq!(rows_by_id(&term), rows_by_id(&flat), "{name}");
        assert_eq!(
            term, flat,
            "{name}: the files are equal, in natural path order"
        );
    }
}

/// The flat `cable_labels.csv` of a built design, the oracle.
fn flat_labels(stored: &fabric_engine::model_store::StoredModel) -> String {
    let fabric = stored.fabric().unwrap();
    let view = crate::cmd::validated_workspace_view(&fabric, "computwin artifacts").unwrap();
    let out = tempfile::tempdir().unwrap();
    fabric_artifacts::generate_validated_cable_labels(&view, out.path()).unwrap();
    std::fs::read_to_string(out.path().join("cable_labels.csv")).unwrap()
}

#[test]
fn the_term_cable_labels_have_the_rows_of_the_flat_labels() {
    for name in SMALL {
        if name == "lane-shuffle-800g" {
            continue;
        }
        let stored = build_stored(&design(name));
        let spill = tempfile::tempdir().unwrap();
        let (_, labels) = crate::term_artifacts::write_term_cable_files::<Vec<u8>, Vec<u8>>(
            &stored.model,
            None,
            Some(Vec::new()),
            spill.path(),
        )
        .unwrap();
        let term = String::from_utf8(labels.unwrap()).unwrap();
        let flat = flat_labels(&stored);
        assert_eq!(term.lines().next(), flat.lines().next(), "{name}: header");
        assert_eq!(
            term, flat,
            "{name}: the files are equal, in natural path order"
        );
    }
}

/// The flat `validated_materialized_bom.csv` of a built design, the oracle.
fn flat_validated_bom(stored: &fabric_engine::model_store::StoredModel) -> String {
    let fabric = stored.fabric().unwrap();
    let view = crate::cmd::validated_workspace_view(&fabric, "computwin artifacts").unwrap();
    let out = tempfile::tempdir().unwrap();
    fabric_artifacts::generate_validated_materialized_bom(&view, out.path()).unwrap();
    std::fs::read_to_string(out.path().join("validated_materialized_bom.csv")).unwrap()
}

#[test]
fn the_term_validated_bom_equals_the_flat_one() {
    for name in SMALL {
        if name == "lane-shuffle-800g" {
            continue;
        }
        let stored = build_stored(&design(name));
        let spill = tempfile::tempdir().unwrap();
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let (bytes, coverage) = crate::term_artifacts::write_term_validated_bom(
            &stored.model,
            Vec::new(),
            spill.path(),
        )
        .unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "{name}: no whole model is expanded"
        );
        let mut csv = csv::Reader::from_reader(bytes.as_slice());
        let status = csv
            .headers()
            .unwrap()
            .iter()
            .position(|h| h == "part_status")
            .unwrap();
        let mut checked = fabric_artifacts::BomCoverage::default();
        for record in csv.records() {
            checked.component_lines += 1;
            checked.unbound_lines += usize::from(&record.unwrap()[status] == "unbound");
        }
        assert_eq!(coverage, checked, "{name}");
        let term = String::from_utf8(bytes).unwrap();
        let flat = flat_validated_bom(&stored);
        let (term_lines, flat_lines): (Vec<&str>, Vec<&str>) =
            (term.lines().collect(), flat.lines().collect());
        assert_eq!(term_lines.len(), flat_lines.len(), "{name}: row count");
        for (at, (left, right)) in term_lines.iter().zip(&flat_lines).enumerate() {
            assert_eq!(left, right, "{name}: line {at}");
        }
    }
}

#[test]
fn the_term_cable_contracts_hold_for_the_small_designs() {
    for name in SMALL {
        if name == "lane-shuffle-800g" {
            continue;
        }
        let stored = build_stored(&design(name));
        crate::term_artifacts::check_term_cable_contracts(&stored.model)
            .unwrap_or_else(|error| panic!("{name}: {error:#}"));
    }
}

/// A cable type whose two ends differ in capacity is refused by the term track in the words the
/// flat track refuses the same cable in.
#[test]
fn a_tampered_cable_type_is_refused_in_the_words_of_the_flat_track() {
    let stored = build_stored(&design("striped-row-800g"));
    let mut model = stored.model.clone();
    let key = model
        .rows
        .keys()
        .find(|key| key.table == fabric_model::normalized::Table::CableTypes)
        .unwrap()
        .clone();
    let row = model.rows.get_mut(&key).unwrap();
    row["ends"][1]["connector"] = serde_json::json!("Mpo8");
    let term = crate::term_artifacts::check_term_cable_contracts(&model)
        .expect_err("the term track refuses a cable whose ends differ in capacity");
    let term = format!("{term:#}");
    // The flat track: the same cable type, tampered in the flat model.
    let mut fabric = stored.fabric().unwrap();
    let first_b = fabric
        .connectors
        .iter_mut()
        .find(|connector| {
            connector.id.to_string().ends_with("/b0") && connector.connector_type == "Mpo12"
        })
        .unwrap();
    first_b.connector_type = "Mpo8".to_owned();
    let flat = crate::cmd::validated_workspace_view(&fabric, "computwin artifacts")
        .map(|_| ())
        .expect_err("the flat track refuses it too");
    let flat = format!("{flat:#}");
    assert!(
        flat.contains("connector capacities differ: 12 vs 8"),
        "flat words: {flat}"
    );
    assert!(
        term.contains("connector capacities differ: 12 vs 8"),
        "term words: {term}"
    );
}

#[test]
fn the_term_part_contracts_hold_for_the_small_designs() {
    for name in SMALL {
        if name == "lane-shuffle-800g" {
            continue;
        }
        let stored = build_stored(&design(name));
        crate::term_artifacts::check_term_part_contracts(&stored.model)
            .unwrap_or_else(|error| panic!("{name}: {error:#}"));
    }
}

/// A transceiver with fewer connector types than connectors is refused by the term track in the
/// words the flat track refuses it in: the same sentence for a transceiver of its own path.
#[test]
fn a_tampered_transceiver_is_refused_in_the_words_of_the_flat_track() {
    let stored = build_stored(&design("striped-row-800g"));
    let mut model = stored.model.clone();
    let key = model
        .rows
        .keys()
        .find(|key| key.table == fabric_model::normalized::Table::Transceivers)
        .unwrap()
        .clone();
    model.rows.get_mut(&key).unwrap()["connector_types"] = serde_json::json!(["Mpo12"]);
    let term = crate::term_artifacts::check_term_part_contracts(&model)
        .expect_err("the term track refuses it");
    let term = format!("{term:#}");
    let mut fabric = stored.fabric().unwrap();
    fabric.transceivers[0].connector_types = vec!["Mpo12".to_owned()];
    let flat = fabric_engine::materialization::materialize(&fabric, Default::default())
        .expect_err("the flat track refuses it");
    let flat = format!("{flat:#}");
    // The two tracks name the transceiver by its own path: with that path left out the sentences
    // are the same.
    let blank = |text: &str| {
        let mut out = String::new();
        let mut rest = text;
        while let Some(at) = rest.find('\'') {
            out.push_str(&rest[..at]);
            out.push_str("'<id>'");
            let tail = &rest[at + 1..];
            match tail.find('\'') {
                Some(end) => rest = &tail[end + 1..],
                None => {
                    rest = "";
                }
            }
        }
        out.push_str(rest);
        out
    };
    assert_eq!(blank(&term), blank(&flat), "term: {term}\nflat: {flat}");
}

/// A sealed term model of `name`, read as the workspace reads it.
fn term_state(name: &str) -> (tempfile::TempDir, fabric_workspace::TermModel) {
    let (project, dir) = crate::term_graph_tests::term_project(&design(name));
    let model = dir.join("model.sqlite");
    let seal = std::fs::read(dir.join("trust/model.sqlite.json")).unwrap();
    crate::cmd::register();
    let term = fabric_workspace::TermModel::read(&model, &seal, "test").unwrap();
    (project, term)
}

#[test]
fn validated_bom_reuses_a_complete_saved_schedule_without_resolving_routes_again() {
    use crate::term_artifacts::{
        prepare_term_artifact_set, term_upstream, VALIDATED_BOM_ROUTE_WALKS,
    };

    let (_project, term) = term_state("striped-row-800g");
    let scratch = tempfile::tempdir().unwrap();
    let export = |cable_schedule, labels, path: &str| {
        let options = fabric_artifacts::ArtifactOptions {
            cable_schedule,
            labels,
            face_sheets: false,
            ..Default::default()
        };
        let dir = scratch.path().join(path);
        prepare_term_artifact_set(&term, &options, None, None, None, &[], scratch.path())
            .unwrap()
            .commit(&dir)
            .unwrap();
        fabric_artifacts::verify_artifact_set(
            &dir,
            &fabric_artifacts::ArtifactSetExpectations {
                upstream_receipt_digest: Some(term_upstream(&term).unwrap().digest().unwrap()),
                ..Default::default()
            },
        )
        .unwrap();
        dir
    };
    let before = VALIDATED_BOM_ROUTE_WALKS.with(std::cell::Cell::get);
    let standalone = export(false, false, "bom-only");
    assert_eq!(
        VALIDATED_BOM_ROUTE_WALKS.with(std::cell::Cell::get) - before,
        1
    );
    for (labels, name) in [
        (false, "schedule-and-bom"),
        (true, "schedule-labels-and-bom"),
    ] {
        let before = VALIDATED_BOM_ROUTE_WALKS.with(std::cell::Cell::get);
        let combined = export(true, labels, name);
        for file in [
            "bom.csv",
            "validated_materialized_bom.csv",
            "validated_materialized_bom.receipt.json",
        ] {
            assert_eq!(
                std::fs::read(combined.join(file)).unwrap(),
                std::fs::read(standalone.join(file)).unwrap(),
                "{name}: {file}"
            );
        }
        assert_eq!(
            VALIDATED_BOM_ROUTE_WALKS.with(std::cell::Cell::get) - before,
            0,
            "{name} re-resolved the routes already verified by the schedule"
        );
    }
}

#[test]
fn a_bad_cable_placement_refuses_the_standalone_and_combined_bom() {
    use crate::term_artifacts::{check_term_cable_contracts, prepare_term_artifact_set};
    use crate::term_graph::{MODEL_FILE, SEAL_FILE};
    use fabric_model::normalized::Table;

    let scratch = tempfile::tempdir().unwrap();
    let model = scratch.path().join("model");
    crate::snapshot_compiler::build_archive(
        &design("striped-row-800g"),
        &model,
        Default::default(),
        false,
    )
    .unwrap();
    let broken = "slots[3]/patches[1]/patch";
    let sqlite = model.join(MODEL_FILE);
    let db = rusqlite::Connection::open(&sqlite).unwrap();
    assert_eq!(
        db.execute(
            "update physical_fact set value = json_remove(value, '$.ends[1]')
             where collection = 'cables' and key = ?1",
            [broken],
        )
        .unwrap(),
        1
    );
    drop(db);
    let resealed = fabric_engine::model_store::physical::seal(&sqlite).unwrap();
    let seal = resealed.to_json().unwrap();
    std::fs::write(model.join(SEAL_FILE), &seal).unwrap();
    let stored = fabric_engine::model_store::read_sealed(&sqlite, &resealed).unwrap();
    // The cached per-type checks still pass. The malformed placement is a later cable.
    check_term_cable_contracts(&stored.model).unwrap();
    assert!(stored
        .model
        .rows
        .iter()
        .any(|(key, row)| key.table == Table::Cables
            && key.key == broken
            && row["ends"].as_array().unwrap().len() == 1));
    crate::cmd::register();
    let term = fabric_workspace::TermModel::read(&model.join(MODEL_FILE), &seal, "test").unwrap();
    for (cable_schedule, labels) in [(false, false), (true, false), (true, true)] {
        let options = fabric_artifacts::ArtifactOptions {
            cable_schedule,
            labels,
            face_sheets: false,
            ..Default::default()
        };
        let output = scratch.path().join("artifacts");
        let error =
            prepare_term_artifact_set(&term, &options, None, None, None, &[], scratch.path())
                .and_then(|set| set.commit(&output))
                .unwrap_err();
        let words = format!("{error:#}");
        assert!(
            words.contains(broken) && words.contains("1 ends in its row, 2 in its type"),
            "{words}"
        );
        assert!(!output.exists());
    }
}

#[test]
fn schedule_and_labels_share_one_saved_walk_and_preserve_the_manifest() {
    use crate::term_artifacts::{
        prepare_term_artifact_set, term_upstream, write_term_cable_files,
        write_term_cable_schedule, CABLE_FILE_WALKS,
    };
    use fabric_artifacts::{
        TermSetBuilder, ARTIFACT_SET_MANIFEST_NAME, CABLE_LABELS_SCHEMA_KIND,
        CABLE_SCHEDULE_SCHEMA_KIND,
    };

    let (_project, term) = term_state("lane-shuffle-800g");
    let scratch = tempfile::tempdir().unwrap();
    let options = fabric_artifacts::ArtifactOptions {
        cable_schedule: true,
        labels: true,
        bom: false,
        face_sheets: false,
        work_orders: false,
    };
    let before = CABLE_FILE_WALKS.with(std::cell::Cell::get);
    let actual =
        prepare_term_artifact_set(&term, &options, None, None, None, &[], scratch.path()).unwrap();
    assert_eq!(CABLE_FILE_WALKS.with(std::cell::Cell::get) - before, 1);
    let output = scratch.path().join("combined");
    actual.commit(&output).unwrap();

    let model = &term.facts().model;
    let mut previous =
        TermSetBuilder::new(&term_upstream(&term).unwrap(), &options, scratch.path()).unwrap();
    previous
        .add_streamed(
            "cable_schedule.csv",
            CABLE_SCHEDULE_SCHEMA_KIND,
            None,
            &TermSetBuilder::VIEW_INPUTS,
            |out| write_term_cable_schedule(model, out, scratch.path(), false).map(|_| ()),
        )
        .unwrap();
    previous
        .add_streamed(
            "cable_labels.csv",
            CABLE_LABELS_SCHEMA_KIND,
            None,
            &TermSetBuilder::VIEW_INPUTS,
            |out| {
                write_term_cable_files::<std::io::Sink, _>(model, None, Some(out), scratch.path())
                    .map(|_| ())
            },
        )
        .unwrap();
    let expected = scratch.path().join("separate");
    previous.finish().unwrap().commit(&expected).unwrap();
    for file in [
        "cable_schedule.csv",
        "cable_labels.csv",
        ARTIFACT_SET_MANIFEST_NAME,
    ] {
        assert_eq!(
            std::fs::read(output.join(file)).unwrap(),
            std::fs::read(expected.join(file)).unwrap(),
            "{file}"
        );
    }
}

#[test]
fn the_sealed_shuffle_exports_every_harness_terminal_leg_and_label() {
    let name = "designer-shuffle";
    let (_project, term) = term_state(name);
    let out = tempfile::tempdir().unwrap();
    let options = fabric_artifacts::ArtifactOptions {
        cable_schedule: true,
        bom: false,
        labels: true,
        face_sheets: false,
        work_orders: false,
    };
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let set = out.path().join("set");
    crate::term_artifacts::prepare_term_artifact_set(
        &term,
        &options,
        None,
        None,
        None,
        &[],
        out.path(),
    )
    .unwrap()
    .commit(&set)
    .unwrap();
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
    let stored = build_stored(&design(name));
    let flat = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    let view = crate::cmd::validated_workspace_view(&flat, "assembly schedule oracle").unwrap();
    fabric_artifacts::generate_validated_cable_assembly_schedule(&view, out.path()).unwrap();
    fabric_artifacts::generate_validated_cable_schedule(&view, out.path()).unwrap();
    fabric_artifacts::generate_validated_cable_labels(&view, out.path()).unwrap();
    for file in [
        "cable_assembly_schedule.csv",
        "cable_schedule.csv",
        "cable_labels.csv",
    ] {
        let expected = std::fs::read_to_string(out.path().join(file)).unwrap();
        assert!(
            expected.contains("groups[0]/harness") && expected.contains("groups[1]/harness"),
            "{file}"
        );
        let actual =
            std::fs::read_to_string(set.join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        assert_eq!(actual, expected, "{file}");
    }
}

#[test]
fn the_term_artifact_set_commits_and_verifies_with_the_files_of_the_flat_track() {
    for name in ["striped-row-800g", "lane-shuffle-two-stage"] {
        let (_project, term) = term_state(name);
        let out = tempfile::tempdir().unwrap();
        let options = fabric_artifacts::ArtifactOptions {
            cable_schedule: true,
            bom: true,
            labels: true,
            face_sheets: true,
            work_orders: false,
        };
        let before = fabric_engine::model_store::flat_expansions_on_this_thread();
        let prepared = crate::term_artifacts::prepare_term_artifact_set(
            &term,
            &options,
            None,
            None,
            None,
            &[],
            out.path(),
        )
        .unwrap();
        assert_eq!(
            fabric_engine::model_store::flat_expansions_on_this_thread(),
            before,
            "{name}: the term set expands no whole model"
        );
        let set = out.path().join("set");
        let outcome = prepared.commit(&set).unwrap();
        assert!(outcome.paths.len() >= 5, "{name}: {:?}", outcome.paths);
        assert_eq!(
            std::fs::read_dir(out.path())
                .unwrap()
                .filter_map(Result::ok)
                .filter(|entry| entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("computwin-stage-"))
                .count(),
            0,
            "{name}: the staging directory is removed"
        );
        let seal = fabric_engine::model_store::Seal::from_json(term.seal_bytes()).unwrap();
        let upstream = fabric_artifacts::TermUpstream {
            model_sha256: format!("sha256:{}", seal.sha256),
            model_id: seal.model_id,
        };
        fabric_artifacts::verify_artifact_set(
            &set,
            &fabric_artifacts::ArtifactSetExpectations {
                upstream_receipt_digest: Some(upstream.digest().unwrap()),
                ..Default::default()
            },
        )
        .unwrap_or_else(|error| panic!("{name}: {error:#}"));
        // The data files are the flat track's, byte for byte.
        let stored = build_stored(&design(name));
        for (file, flat) in [
            ("cable_schedule.csv", flat_schedule(&stored)),
            ("cable_labels.csv", flat_labels(&stored)),
            ("bom.csv", flat_bom(&stored)),
            (
                "validated_materialized_bom.csv",
                flat_validated_bom(&stored),
            ),
        ] {
            let term_bytes = std::fs::read_to_string(set.join(file)).unwrap();
            assert_eq!(term_bytes, flat, "{name}: {file}");
        }
        // The face sheets are the flat track's, file by file, and so is their manifest.
        let flat_panels = tempfile::tempdir().unwrap();
        let fabric = stored.fabric().unwrap();
        let view = crate::cmd::validated_workspace_view(&fabric, "computwin artifacts").unwrap();
        fabric_artifacts::generate_validated_panel_face_sheets(&view, flat_panels.path()).unwrap();
        let names = |dir: &std::path::Path| {
            let mut names: Vec<String> = std::fs::read_dir(dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        let (term_dir, flat_dir) = (set.join("panels"), flat_panels.path().join("panels"));
        assert_eq!(
            names(&term_dir),
            names(&flat_dir),
            "{name}: the face sheets"
        );
        for file in names(&flat_dir) {
            assert_eq!(
                std::fs::read(term_dir.join(&file)).unwrap(),
                std::fs::read(flat_dir.join(&file)).unwrap(),
                "{name}: panels/{file}"
            );
        }
    }
}

#[test]
fn harness_panel_face_sheets_match_the_flat_track_without_expansion() {
    let design = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/spine-lead-panel/design.v");
    let stored = build_stored(&design);
    let fabric = stored.fabric().unwrap();
    let view = crate::cmd::validated_workspace_view(&fabric, "computwin artifacts").unwrap();
    let out = tempfile::tempdir().unwrap();
    let oracle = out.path().join("flat");
    let paths = fabric_artifacts::generate_validated_panel_face_sheets(&view, &oracle).unwrap();
    assert_eq!(paths.len(), 2, "one panel and its manifest");

    let (_project, graph) = crate::term_graph_tests::term_project(&design);
    let seal = std::fs::read(graph.join("trust/model.sqlite.json")).unwrap();
    crate::cmd::register();
    let term =
        fabric_workspace::TermModel::read(&graph.join("model.sqlite"), &seal, "test").unwrap();
    let options = fabric_artifacts::ArtifactOptions {
        face_sheets: true,
        ..Default::default()
    };
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let output = out.path().join("term");
    crate::term_artifacts::prepare_term_artifact_set(
        &term,
        &options,
        None,
        None,
        None,
        &[],
        out.path(),
    )
    .unwrap()
    .commit(&output)
    .unwrap();
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
    for path in paths {
        let relative = path.strip_prefix(&oracle).unwrap();
        assert_eq!(
            std::fs::read(output.join(relative)).unwrap(),
            std::fs::read(&path).unwrap(),
            "{}",
            relative.display()
        );
    }
}

/// The priced bill of materials of a term model is the flat track's: the lines come from the
/// counts by multiplication and are priced by the same resolver.
#[test]
fn the_term_costed_bom_equals_the_flat_one() {
    use fabric_artifacts::{CurrencyCode, Money, ResolvedCost};
    let resolve = |line: &fabric_artifacts::BomLine| -> anyhow::Result<ResolvedCost> {
        let usd = CurrencyCode::parse("USD")?;
        Ok(ResolvedCost {
            part_key: Some(format!("key-{}", line.category)),
            part_number: None,
            unit_price: (line.category == "cable").then(|| Money::from_minor_units(125, usd)),
            currency: "USD".to_owned(),
        })
    };
    for name in ["striped-row-800g", "lane-shuffle-two-stage"] {
        let (_project, term) = term_state(name);
        let out = tempfile::tempdir().unwrap();
        let options = fabric_artifacts::ArtifactOptions {
            cable_schedule: false,
            bom: false,
            labels: false,
            face_sheets: false,
            work_orders: false,
        };
        let pricing = fabric_artifacts::PricingInput {
            resolve: &resolve,
            catalog_digest: format!("sha256:{}", "0".repeat(64)),
            catalog_media_type: "text/csv".to_owned(),
        };
        let prepared = crate::term_artifacts::prepare_term_artifact_set(
            &term,
            &options,
            None,
            None,
            Some(&pricing),
            &[],
            out.path(),
        )
        .unwrap();
        let set = out.path().join("set");
        let outcome = prepared.commit(&set).unwrap();
        let summary = outcome.costed.expect("the set is costed");
        let term_costed = std::fs::read_to_string(set.join("costed_bom.csv")).unwrap();
        let stored = build_stored(&design(name));
        let fabric = stored.fabric().unwrap();
        let view = crate::cmd::validated_workspace_view(&fabric, "computwin artifacts").unwrap();
        let flat_dir = tempfile::tempdir().unwrap();
        let flat_summary =
            fabric_artifacts::generate_validated_costed_bom(&view, resolve, flat_dir.path())
                .unwrap();
        let flat_costed = std::fs::read_to_string(flat_dir.path().join("costed_bom.csv")).unwrap();
        assert_eq!(term_costed, flat_costed, "{name}");
        assert_eq!(summary.totals, flat_summary.totals, "{name}");
        assert_eq!(
            summary.unpriced_count, flat_summary.unpriced_count,
            "{name}"
        );
        assert_eq!(summary.line_count, flat_summary.line_count, "{name}");
    }
}

/// The facts of a closed link from the stored model (its cables in order, one length, one medium,
/// the strands of a lane) are the flat edge's, link by link (RT-ARCH-1029 hand-off).
#[test]
fn the_closed_link_facts_of_a_term_equal_the_flat_connections() {
    use fabric_engine::build::routes::{LinkLength, PanelWires};
    for name in SMALL {
        let stored = build_stored(&design(name));
        let wires = PanelWires::new(&stored.model);
        let fabric = stored.fabric().unwrap();
        let mut compared = 0;
        for connection in &fabric.connections {
            let Some((chain, pin)) = wires.port_terminal(&connection.src_path).unwrap() else {
                continue;
            };
            let Some(facts) = wires.closed_link_facts(&chain, pin).unwrap() else {
                continue;
            };
            assert_eq!(
                facts.segments, connection.segment_cable_ids,
                "{name}: {}",
                connection.src_path
            );
            match (connection.length_nm, &facts.length) {
                (Some(length), LinkLength::Authored(total)) => assert_eq!(length, *total, "{name}"),
                (None, LinkLength::Unknown(reason)) => {
                    assert_eq!(
                        connection.length_unknown.as_deref(),
                        Some(reason.as_str()),
                        "{name}"
                    )
                }
                other => panic!("{name}: length {other:?}"),
            }
            assert_eq!(facts.medium, Some(connection.medium), "{name}");
            assert_eq!(facts.strands, u32::from(connection.positions), "{name}");
            compared += 1;
        }
        assert!(compared > 0, "{name}: no link was compared");
    }
}

#[test]
fn sealed_reference_artifacts_match_the_independent_flat_build_without_sources() {
    for name in [
        "xiao-uart-cluster",
        "nanodc-mixed-media",
        "lane-shuffle-800g",
        "dual-rail-clos",
        "site-to-die",
        "site-to-die-fursoy",
        "striped-row-800g",
        "lane-shuffle-two-stage",
        "nvl72-one-rack",
        "nvl72-greenfield-fill",
        "board-pads",
        "rack-to-chip",
        "rack-to-chip-ranked",
    ] {
        let scratch = tempfile::tempdir().unwrap();
        let source = scratch.path().join("source");
        let source_project = source.join("examples/designs").join(name);
        let project_dir = design(name);
        let project_dir = project_dir.parent().unwrap();
        if name == "site-to-die-fursoy" {
            // Only the model inputs are needed. The upstream simulation RTL
            // behind the blackboxes is intentionally outside this project.
            for file in [
                "design.json",
                "design.v",
                "package.v",
                "rtl/fs_chip.v",
                "rtl/fs_dram.v",
                "fursoy-package.json",
                "fursoy-power.json",
                "constraints.tcl",
                "vendor/fs-package-pins.csv",
                "../site-to-die/connectors.json",
                "../site-to-die/site-and-network.json",
                "../site-to-die/power.json",
                "../site-to-die/recovery.json",
            ] {
                let target = source_project.join(file);
                std::fs::create_dir_all(target.parent().unwrap()).unwrap();
                std::fs::copy(project_dir.join(file), target).unwrap();
            }
        } else {
            crate::term_graph_tests::copy_dir(project_dir, &source_project);
        }
        let repository = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        for file in match name {
            "lane-shuffle-800g" | "striped-row-800g" | "lane-shuffle-two-stage" => {
                vec![format!("specifications/configured/{name}.json")]
            }
            "nvl72-one-rack" => vec![
                "libraries/devices/nvidia_nvl72.v".to_owned(),
                "specifications/nvidia/nvl72.json".to_owned(),
            ],
            "rack-to-chip" => vec!["specifications/illustrative.json".to_owned()],
            "rack-to-chip-ranked" => vec![
                "specifications/illustrative.json".to_owned(),
                "specifications/illustrative/rack-device-choices.json".to_owned(),
            ],
            _ => Vec::new(),
        } {
            let target = source.join(&file);
            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::copy(repository.join(&file), target).unwrap();
        }
        if matches!(
            name,
            "rack-to-chip" | "rack-to-chip-ranked" | "nvl72-greenfield-fill"
        ) {
            for library in ["libraries/devices", "libraries/topologies"] {
                crate::term_graph_tests::copy_dir(&repository.join(library), &source.join(library));
            }
        }
        let project = source_project.join("design.v");
        assert_detached_artifacts_match_flat(name, &project, scratch.path(), || {
            std::fs::remove_dir_all(source).unwrap()
        });
    }
}

#[test]
fn sealed_reduced_artifacts_match_independent_flat_builds() {
    use crate::ports_term_tests::minimal;

    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for relative in minimal::reduced_designs() {
        let original = root.join(&relative);
        let dir = original.parent().unwrap();
        let name = dir.file_name().unwrap().to_str().unwrap();
        let recipe = minimal::of(&relative).unwrap();
        let source = minimal::stage(dir, &recipe);
        let project = source.design.clone();
        let scratch = tempfile::tempdir().unwrap();
        assert_detached_artifacts_match_flat(name, &project, scratch.path(), || drop(source));
    }
    for halls in [2, 4] {
        let (source, project) = crate::term_view_tests::small_2gw_with_halls(halls);
        let scratch = tempfile::tempdir().unwrap();
        assert_detached_artifacts_match_flat(
            &format!("hyperscale-2gw-{halls}-halls"),
            &project,
            scratch.path(),
            || source.close().unwrap(),
        );
    }
}

fn assert_detached_artifacts_match_flat(
    name: &str,
    project: &std::path::Path,
    scratch: &std::path::Path,
    detach: impl FnOnce(),
) {
    let (_graph_owner, graph) = crate::term_graph_tests::term_project(project);
    assert!(!graph.join("meta.json").exists());
    detach();
    assert!(!project.exists());

    let (_, db) = fabric_engine::model_store::physical::open_archive(&graph).unwrap();
    let stored = fabric_engine::model_store::physical::load_for_graph(&db).unwrap();
    let flat = fabric_engine::build::expand::expand_stored(&stored).unwrap();
    let view = crate::cmd::validated_workspace_view(&flat, "reference artifact oracle")
        .unwrap_or_else(|error| panic!("{name} flat materialization: {error:#}"));
    if name == "nanodc-mixed-media" {
        let rail = "lab/bench/data/rack/rail_a";
        let source_device = flat
            .switches
            .iter()
            .find(|device| device.path == rail)
            .unwrap();
        assert_eq!(source_device.height_u, None);
        assert!(!flat.device_rack_placements.contains_key(rail));
        let mut placed = flat.clone();
        placed.device_rack_placements.insert(
            rail.to_owned(),
            fabric_model::RackPlacement {
                rack_path: "lab/bench/data/rack".to_owned(),
                start_u: 1,
                height_u: 1,
            },
        );
        let error =
            fabric_engine::materialization::materialize(&placed, Default::default()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("must match an existing equipment owner, rack and exact height"),
            "{error:#}"
        );
    }
    let expected = scratch.join("flat");
    fabric_artifacts::generate_validated_cable_schedule(&view, &expected).unwrap();
    fabric_artifacts::generate_validated_cable_labels(&view, &expected).unwrap();
    fabric_artifacts::generate_validated_bom(&view, &expected).unwrap();
    fabric_artifacts::generate_validated_materialized_bom(&view, &expected).unwrap();

    let panel_count = flat.panels.len();
    let has_panels = panel_count != 0;
    if name == "lane-shuffle-800g" {
        assert_eq!(panel_count, 4, "one-octet panel count");
    }
    let has_assemblies = !flat.cable_assemblies.is_empty();
    if has_assemblies {
        fabric_artifacts::generate_validated_cable_assembly_schedule(&view, &expected).unwrap();
    }
    if has_panels {
        fabric_artifacts::generate_validated_panel_face_sheets(&view, &expected).unwrap();
    }
    crate::cmd::register();
    let seal = std::fs::read(graph.join("trust/model.sqlite.json")).unwrap();
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let term = fabric_workspace::TermModel::read(&graph.join("model.sqlite"), &seal, name).unwrap();
    let options = fabric_artifacts::ArtifactOptions {
        cable_schedule: true,
        bom: true,
        labels: true,
        face_sheets: has_panels,
        ..Default::default()
    };
    let output = scratch.join("term");
    crate::term_artifacts::prepare_term_artifact_set(
        &term,
        &options,
        None,
        None,
        None,
        &[],
        scratch,
    )
    .unwrap_or_else(|error| panic!("{name} sealed artifacts: {error:#}"))
    .commit(&output)
    .unwrap();
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before
    );
    let upstream = crate::term_artifacts::term_upstream(&term).unwrap();
    let manifest = fabric_artifacts::verify_artifact_set(
        &output,
        &fabric_artifacts::ArtifactSetExpectations {
            upstream_receipt_digest: Some(upstream.digest().unwrap()),
            ..Default::default()
        },
    )
    .unwrap();
    for file in [
        "cable_schedule.csv",
        "cable_labels.csv",
        "bom.csv",
        "validated_materialized_bom.csv",
    ]
    .into_iter()
    .chain(has_assemblies.then_some("cable_assembly_schedule.csv"))
    {
        let term_csv = std::fs::read_to_string(output.join(file)).unwrap();
        let flat_csv = std::fs::read_to_string(expected.join(file)).unwrap();
        assert_eq!(term_csv, flat_csv, "{name}: {file}");
        if name == "dual-rail-clos" && file == "cable_assembly_schedule.csv" {
            assert_eq!(
                term_csv.lines().skip(1).count(),
                144,
                "{name}: assembly rows"
            );
        }
        if file == "cable_schedule.csv" {
            // XIAO's authored copper is board trace topology. NanoDC has
            // six UART cables and two USB cables.
            let rows = rows_by_id(&term_csv);
            if name == "xiao-uart-cluster" {
                assert!(rows.is_empty(), "{name}");
            }
            if matches!(name, "site-to-die" | "site-to-die-fursoy") {
                // Five fiber, four recovery USB and nine mains power cables.
                assert_eq!(rows.len(), 18, "{name}");
                for cable in [
                    "SITE/utility",
                    "SITE/hall/recovery[0]/usb_cable",
                    "SITE/hall/row/rack_to_rack",
                ] {
                    assert!(rows.contains_key(cable), "{name}: missing {cable}");
                }
            }
            if name == "lane-shuffle-800g" {
                // Sixteen each of host leads, tray patches, trunks and frame patches.
                assert_eq!(rows.len(), 64, "{name}");
            }
            if name == "nanodc-mixed-media" {
                assert_eq!(rows.len(), 8, "{name}");
                let uart = &rows["lab/bench/data/rack/trays[0]/data_a"];
                let fields: Vec<_> = uart.split(',').collect();
                assert_eq!(
                    &fields[12..16],
                    ["lab/bench/data/rack", "", "lab/bench/data/rack", ""]
                );
            }
        }
    }
    if has_panels {
        let panel_files = |dir: &std::path::Path| {
            std::fs::read_dir(dir.join("panels"))
                .unwrap()
                .map(|entry| {
                    let entry = entry.unwrap();
                    (entry.file_name(), std::fs::read(entry.path()).unwrap())
                })
                .collect::<std::collections::BTreeMap<_, _>>()
        };
        let expected = panel_files(&expected);
        assert_eq!(
            expected.len(),
            panel_count + 1,
            "{name}: face sheets and manifest"
        );
        assert_eq!(panel_files(&output), expected, "{name}: panel files");
    }
    let bom = manifest
        .entries
        .iter()
        .find(|entry| entry.relative_path == "validated_materialized_bom.csv")
        .unwrap();
    let receipt: serde_json::Value = serde_json::from_slice(
        &std::fs::read(output.join("validated_materialized_bom.receipt.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(receipt["receipt_format"], "computwin.artifact-receipt.v1");
    assert_eq!(receipt["artifact_media_type"], "text/csv");
    assert_eq!(receipt["artifact"], bom.relative_path);
    assert_eq!(receipt["artifact_digest"], bom.digest);
    assert_eq!(receipt["artifact_size_bytes"], bom.size_bytes);
    assert_eq!(receipt["links"][0]["in_hash"], upstream.model_sha256);
    assert_eq!(receipt["links"][0]["out_hash"], upstream.model_id);
    assert_eq!(receipt["links"][1]["in_hash"], upstream.model_id);
    assert_eq!(
        receipt["links"][1]["out_hash"],
        receipt["links"][2]["in_hash"]
    );
    assert_eq!(receipt["links"][2]["out_hash"], bom.digest);
}
