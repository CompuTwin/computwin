//! A workspace that holds a sealed term model as its desired state (RT-ARCH-833 R3): the files,
//! the canonical bytes, the form switch, and the interrupted saves of RT-ARCH-768 for the term
//! pair. The registered reader is a stand-in that checks the seal's digest and reads a `FabricDef`
//! from the file, so the workspace's own rules are what these tests pin; the engine's reader is
//! tested in the CLI crate.
use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};

fn hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The reader the tests register: the engine's own verification of the file against its seal, and
/// its stored model (the CLI's reader does the same).
pub(crate) fn reader(path: &Path, seal: &[u8], _reader: &str) -> Result<desired::TermRead> {
    use fabric_engine::model_store::{physical, Seal};
    let seal = Seal::from_json(seal)?;
    let db = physical::open_sealed(path, &seal)?;
    let stored = std::sync::Arc::new(physical::load_primary(&db)?);
    Ok(desired::TermRead {
        model: desired::SharedTermModel::new(stored.clone()),
        checks: stored.checks.clone(),
        ranges: std::sync::Arc::new(|_, _| Ok(None)),
        points: std::sync::Arc::new(|_, _| Ok(None)),
        seal: seal.to_json()?,
        sha256: seal.sha256,
    })
}

/// How many placements of the leaf term a model holds.
pub(crate) fn leaf_placements(state: &DesiredState) -> u128 {
    let model = &state.term_model().unwrap().facts().model;
    let (&leaf, _) = model
        .terms
        .iter()
        .find(|(_, term)| term.label == "node")
        .unwrap();
    model.placement_counts[&leaf]
}

pub(crate) fn model_file(name: &str, nodes: usize) -> (Vec<u8>, Vec<u8>) {
    use fabric_engine::model_store::{physical, MODEL_FILE, SEAL_FILE};
    use fabric_model::optical::ConstraintMode;

    let project = tempfile::tempdir().unwrap();
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [{
            "id": "fixture.rack.v1",
            "revision": "1",
            "kind": "rack",
            "source": {
                "title": "Illustrative workspace test fixture; no vendor facts",
                "reference": "fixture",
                "revision": "1",
            },
            "facts": {
                "rack_units": {
                    "value": { "literal": 42 },
                    "unit": "rack_units",
                },
            },
            "modes": [{
                "id": "ethernet",
                "protocol": "ethernet",
                "rate_bps": { "literal": 100_000_000_000u64 },
                "lanes": { "literal": 1 },
            }],
        }],
    });
    let manifest = json!({
        "format": "computwin.design.v1",
        "top": name,
        "sources": ["design.v"],
        "specifications": ["specifications.json"],
    });
    let mut verilog =
        String::from("(* blackbox, rt_spec = \"fixture.rack.v1\" *)\nmodule node; endmodule\n");
    verilog.push_str(&format!("module {name};\n"));
    for index in 0..nodes {
        verilog.push_str(&format!("    node n{index}();\n"));
    }
    verilog.push_str("endmodule\n");
    fs::write(
        project.path().join("specifications.json"),
        serde_json::to_vec(&specs).unwrap(),
    )
    .unwrap();
    fs::write(
        project.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let entry = project.path().join("design.v");
    fs::write(&entry, verilog).unwrap();
    let archive = tempfile::tempdir().unwrap();
    physical::build_archive(&entry, archive.path(), ConstraintMode::Strict, false).unwrap();
    (
        fs::read(archive.path().join(MODEL_FILE)).unwrap(),
        fs::read(archive.path().join(SEAL_FILE)).unwrap(),
    )
}

pub(crate) fn term(name: &str, nodes: usize) -> DesiredState {
    desired::register_term_model_reader(reader);
    let (file, seal) = model_file(name, nodes);
    DesiredState::TermModel(TermModel::from_bytes(file, &seal, "test").unwrap())
}

fn workspace() -> (tempfile::TempDir, Workspace) {
    let dir = tempfile::tempdir().unwrap();
    let ws = Workspace::create(&dir.path().join("ws"), "term").unwrap();
    (dir, ws)
}

/// `ws` after a complete save of `state`: the timeline commit, then the files.
fn save(ws: &mut Workspace, state: &DesiredState, message: &str) {
    let store = timeline::TimelineStore::open(&ws.root).unwrap();
    let base = ws.current_desired_state().unwrap();
    timeline::change::apply_state_change(&store, state, message, None, base.as_ref()).unwrap();
    ws.save_desired_state(state).unwrap();
}

fn files(ws: &Workspace) -> Vec<String> {
    let mut found = Vec::new();
    let mut pending = vec![ws.root.join("desired")];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let relative = path.strip_prefix(&ws.root).unwrap();
                found.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    found.sort();
    found
}

const TERM_FILES: [&str; 2] = ["desired/model.sqlite", "desired/trust/model.sqlite.json"];

fn bytes_of(state: &DesiredState) -> Vec<u8> {
    timeline::canonical::canonical_state_bytes(state).unwrap()
}

#[test]
fn a_term_model_saves_as_its_file_and_seal_and_loads_back() {
    let (_dir, mut ws) = workspace();
    let state = term("pod", 3);
    save(&mut ws, &state, "first");
    assert_eq!(files(&ws), TERM_FILES);
    let DesiredState::TermModel(model) = &state;
    assert_eq!(
        fs::read(ws.root.join(TERM_FILES[0])).unwrap(),
        model.model_bytes()
    );
    assert_eq!(
        fs::read(ws.root.join(TERM_FILES[1])).unwrap(),
        model.seal_bytes()
    );
    assert!(ws.has_desired());
    let loaded = ws.load_desired().unwrap();
    assert!(matches!(loaded, DesiredState::TermModel(_)));
    assert_eq!(loaded.name(), "pod");
    assert_eq!(leaf_placements(&loaded), 3);
    assert_eq!(bytes_of(&loaded), bytes_of(&state));
}

#[test]
fn the_canonical_bytes_of_a_term_state_are_a_function_of_the_file_and_its_seal() {
    let first = term("pod", 2);
    let again = term("pod", 2);
    let other = term("pod", 3);
    let bytes = bytes_of(&first);
    assert_eq!(bytes, bytes_of(&again));
    assert_eq!(
        timeline::canonical::state_id(&first).unwrap(),
        timeline::canonical::state_id(&again).unwrap()
    );
    assert_ne!(bytes, bytes_of(&other));
    let DesiredState::TermModel(model) = &first;
    // The header line of the flat form, the kind, the seal and the length, then the file raw.
    let mut expected = b"desired-v1\n{\"kind\":\"term_model\",\"integrity\":".to_vec();
    expected.extend_from_slice(model.seal_bytes());
    expected.extend_from_slice(format!(",\"bytes\":{}}}\n", model.model_bytes().len()).as_bytes());
    expected.extend_from_slice(model.model_bytes());
    assert_eq!(bytes, expected);
    // The blob alone opens again, without the build directory, and encodes to the same bytes.
    let snapshot = timeline::canonical::decode_desired_snapshot(&bytes).unwrap();
    let state = snapshot.into_state();
    assert!(matches!(state, DesiredState::TermModel(_)));
    assert_eq!(bytes_of(&state), bytes);
    // Its link rows are those of its connections, as the flat form's are.
    let rows = timeline::canonical::decode_canonical_link_rows(&bytes).unwrap();
    assert_eq!(rows.rows.len(), 0);
}

#[test]
fn a_term_blob_is_read_strictly() {
    let bytes = bytes_of(&term("pod", 2));
    let decode = |bytes: &[u8]| timeline::canonical::decode_desired_snapshot(bytes);
    decode(&bytes).unwrap();
    // Shorter or longer than the envelope says.
    assert!(decode(&bytes[..bytes.len() - 1]).is_err());
    let mut longer = bytes.clone();
    longer.push(b' ');
    assert!(decode(&longer).is_err());
    // A flipped byte of the file fails the seal's digest.
    let mut flipped = bytes.clone();
    let last = flipped.len() - 2;
    flipped[last] ^= 1;
    let error = format!("{:#}", decode(&flipped).unwrap_err());
    assert!(error.contains("integrity mismatch"), "{error}");
    // A seal that is not in the canonical bytes is refused even when it names the same digest.
    let first = bytes.iter().position(|b| *b == b'\n').unwrap();
    let line = first + 1 + bytes[first + 1..].iter().position(|b| *b == b'\n').unwrap();
    let header = String::from_utf8(bytes[..line].to_vec()).unwrap();
    let spaced = header.replacen("\"sha256\":\"", "\"sha256\": \"", 1);
    assert_ne!(spaced, header);
    let mut spaced = spaced.into_bytes();
    spaced.extend_from_slice(&bytes[line..]);
    assert!(decode(&spaced).is_err());
    // Not UTF-8 in a non-term body is rejected.
    assert!(decode(b"desired-v1\nnot-term\xff").is_err());
}

#[test]
fn a_tampered_model_or_seal_fails_with_the_verify_words() {
    // No history: a seal that does not verify cannot be recovered from HEAD-desired.
    let (_dir, mut ws) = workspace();
    ws.save_desired_state(&term("pod", 2)).unwrap();
    let model = ws.root.join(TERM_FILES[0]);
    let seal = ws.root.join(TERM_FILES[1]);
    let (good_model, good_seal) = (fs::read(&model).unwrap(), fs::read(&seal).unwrap());

    let mut tampered = good_model.clone();
    tampered.insert(0, b' ');
    fs::write(&model, &tampered).unwrap();
    let error = format!("{:#}", ws.load_desired().unwrap_err());
    assert!(error.contains("integrity mismatch"), "{error}");
    fs::write(&model, &good_model).unwrap();

    let mut forged: serde_json::Value = serde_json::from_slice(&good_seal).unwrap();
    forged["sha256"] = json!(hex(b"other"));
    let forged = serde_json::to_vec(&forged).unwrap();
    fs::write(&seal, forged).unwrap();
    let error = format!("{:#}", ws.load_desired().unwrap_err());
    assert!(error.contains("integrity mismatch"), "{error}");
    fs::write(&seal, &good_seal).unwrap();
    ws.load_desired().unwrap();
}

#[test]
fn a_term_save_commits_head_desired_before_the_model_and_the_model_before_its_seal() {
    let (_dir, mut ws) = workspace();
    save(&mut ws, &term("pod", 1), "first");
    let store = timeline::TimelineStore::open(&ws.root).unwrap();
    let state = term("pod", 2);
    let base = ws.current_desired_state().unwrap();
    let events = desired::durability_observation::events(|| {
        timeline::change::apply_state_change(&store, &state, "term", None, base.as_ref()).unwrap();
        ws.save_desired_state(&state).unwrap();
    });
    let position = |event: &str, path: &Path| {
        events
            .iter()
            .position(|(e, p)| *e == event && p == path)
            .unwrap_or_else(|| panic!("no {event} {} in {events:#?}", path.display()))
    };
    let timeline = ws.root.join("timeline");
    let model = ws.root.join(TERM_FILES[0]);
    let seal = ws.root.join(TERM_FILES[1]);
    let head = events
        .iter()
        .rposition(|(e, p)| *e == "dir-synced" && p == &timeline)
        .unwrap();
    assert!(position("renamed", &timeline.join("refs.json")) < head);
    assert!(head < position("renamed", &model), "{events:#?}");
    assert!(position("renamed", &model) < position("renamed", &seal));
    assert!(position("renamed", &model) < position("dir-synced", &ws.root.join("desired")));
    assert!(position("renamed", &seal) < position("dir-synced", &ws.root.join("desired/trust")));
    assert_eq!(files(&ws), TERM_FILES);
}

/// What an interrupted save leaves: the timeline commit made, the files not (all) written.
fn interrupted(base: &DesiredState, new: &DesiredState) -> (tempfile::TempDir, Workspace) {
    let (dir, mut ws) = workspace();
    save(&mut ws, base, "base");
    let store = timeline::TimelineStore::open(&ws.root).unwrap();
    timeline::change::apply_state_change(&store, new, "new", None, Some(base)).unwrap();
    (dir, ws)
}

fn write_pair(ws: &Workspace, state: &DesiredState, model: bool, seal: bool) {
    let prepared = timeline::canonical::PreparedDesiredSnapshot::new(state).unwrap();
    if model {
        desired::atomic_write(&ws.root.join(TERM_FILES[0]), prepared.document()).unwrap();
    }
    if seal {
        desired::atomic_write(&ws.root.join(TERM_FILES[1]), &prepared.seal().unwrap()).unwrap();
    }
}

#[test]
fn a_term_first_save_stopped_before_its_files_reads_head_desired() {
    let (_dir, ws) = workspace();
    let state = term("pod", 2);
    let store = timeline::TimelineStore::open(&ws.root).unwrap();
    timeline::change::apply_state_change(&store, &state, "first", None, None).unwrap();
    assert!(!ws.has_desired());
    let loaded = ws.load_desired().unwrap();
    assert!(matches!(loaded, DesiredState::TermModel(_)));
    assert_eq!(bytes_of(&loaded), bytes_of(&state));
}

#[test]
fn a_term_save_stopped_between_the_model_and_its_seal_reads_head_desired() {
    let base = term("pod", 1);
    let new = term("pod", 2);
    // The new model is in place, its seal is the old one's (stale) or missing.
    for remove_seal in [false, true] {
        let (_dir, ws) = interrupted(&base, &new);
        write_pair(&ws, &new, true, false);
        if remove_seal {
            fs::remove_file(ws.root.join(TERM_FILES[1])).unwrap();
        }
        let loaded = ws.load_desired().unwrap();
        assert_eq!(
            bytes_of(&loaded),
            bytes_of(&new),
            "remove_seal={remove_seal}"
        );
    }
}

#[test]
fn a_term_model_that_is_neither_sealed_nor_head_desired_is_refused() {
    let base = term("pod", 1);
    let new = term("pod", 2);
    let (_dir, ws) = interrupted(&base, &new);
    let model = ws.root.join(TERM_FILES[0]);
    let mut foreign = fs::read(&model).unwrap();
    foreign.insert(0, b' ');
    fs::write(&model, foreign).unwrap();
    let error = format!("{:#}", ws.load_desired().unwrap_err());
    assert!(
        error.contains("neither sealed nor identical to HEAD-desired"),
        "{error}"
    );
    // A seal without its model is an error too.
    fs::remove_file(&model).unwrap();
    assert!(ws.load_desired().is_err());
}

#[test]
fn a_term_state_is_not_verified_again_when_it_is_saved() {
    let (_dir, mut ws) = workspace();
    let state = term("pod", 2);
    let prepared = timeline::canonical::PreparedDesiredSnapshot::new(&state).unwrap();
    assert!(
        prepared.is_proven(),
        "a state made from a verified file carries the proof"
    );
    let store = timeline::TimelineStore::open(&ws.root).unwrap();
    timeline::change::apply_prepared_change(&store, None, &prepared, "first", None).unwrap();
    ws.save_prepared_desired_state(&prepared).unwrap();
    assert_eq!(files(&ws), [TERM_FILES[0], TERM_FILES[1]]);
}

#[test]
fn bytes_that_do_not_verify_never_become_a_state_or_a_file() {
    desired::register_term_model_reader(reader);
    let (_dir, ws) = workspace();
    let (file, seal) = model_file("pod", 2);
    let mut wrong: serde_json::Value = serde_json::from_slice(&seal).unwrap();
    wrong["sha256"] = json!(hex(b"not the file"));
    let wrong = serde_json::to_vec(&wrong).unwrap();
    let error = format!(
        "{:#}",
        TermModel::from_bytes(file, &wrong, "test").unwrap_err()
    );
    assert!(error.contains("integrity mismatch"), "{error}");
    assert!(files(&ws).is_empty());
}

#[test]
fn a_term_state_changes_history_like_a_flat_one() {
    let (_dir, mut ws) = workspace();
    save(&mut ws, &term("pod", 2), "first");
    save(&mut ws, &term("pod", 3), "more");
    let store = timeline::TimelineStore::read_only(&ws.root);
    let changes = timeline::change::load_changes(&store).unwrap();
    assert_eq!(changes.len(), 2);
    // The first state is read again from its blob, without any file.
    let first = timeline::change::revert_target_snapshot(&store, &changes[1].id)
        .unwrap()
        .unwrap()
        .into_state();
    assert_eq!(leaf_placements(&first), 2);
    assert!(matches!(first, DesiredState::TermModel(_)));
    let delta = timeline::change::structural_from_canonical(
        &timeline::change::state_bytes(
            &store,
            &timeline::change::resolve_ref(&store, &changes[0].id).unwrap(),
        )
        .unwrap(),
        &bytes_of(&first),
    )
    .unwrap();
    assert!(delta.links_added.is_empty());
    // A model that differs in the placements of a term gives a delta of runs, not of links.
    assert!(delta.runs_added.is_empty() && delta.runs_removed.is_empty());
}

#[test]
fn reverting_genesis_leaves_vacant_desired_state_and_allows_redesign_and_re_revert() {
    let (_dir, mut ws) = workspace();
    let genesis_state = term("pod", 2);
    save(&mut ws, &genesis_state, "genesis");
    fs::write(ws.root.join("desired/authority.json"), b"{}").unwrap();

    let store = timeline::TimelineStore::open(&ws.root).unwrap();
    let changes = timeline::change::load_changes(&store).unwrap();
    assert_eq!(changes.len(), 1);
    let genesis_id = changes[0].id.clone();

    let revert = timeline::change::revert_change(&store, &genesis_id).unwrap();
    ws.clear_desired().unwrap();

    assert!(!ws.root.join("desired/authority.json").exists());
    assert!(!ws.has_desired());
    assert!(ws.current_desired_state().unwrap().is_none());
    let err = ws.load_desired().unwrap_err().to_string();
    assert!(err.contains("No desired state found"), "{err}");
    timeline::change::validate_desired_base(&store, None).unwrap();

    // Reverting the revert from the vacant HEAD-desired must restore the genesis state cleanly.
    let target = timeline::change::revert_target_snapshot(&store, &revert.id)
        .unwrap()
        .unwrap()
        .into_state();
    let restored = timeline::change::revert_change(&store, &revert.id).unwrap();
    ws.save_desired_state(&target).unwrap();
    assert_eq!(
        bytes_of(&ws.load_desired().unwrap()),
        bytes_of(&genesis_state)
    );
    assert_ne!(restored.id, revert.id);

    // Reverting back to empty and then authoring a new genesis design also works.
    timeline::change::revert_change(&store, &restored.id).unwrap();
    ws.clear_desired().unwrap();
    assert!(ws.current_desired_state().unwrap().is_none());
    let next_state = term("pod", 3);
    save(&mut ws, &next_state, "redesign");
    assert_eq!(leaf_placements(&ws.load_desired().unwrap()), 3);
}
