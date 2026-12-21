use crate::term_fixture::term;
use fabric_workspace::{
    timeline::{canonical, change, TimelineStore},
    DesiredState, TermModel, Workspace,
};

fn native(nodes: usize) -> DesiredState {
    term("complete_fixture", nodes)
}

#[test]
fn v2_history_preserves_term_model_and_distinguishes_zero_cable_changes() {
    let tmp = tempfile::tempdir().unwrap();
    let store = TimelineStore::open(tmp.path()).unwrap();
    let first = native(1);
    let second = native(2);
    let genesis = change::apply_state_change(&store, &first, "first", None, None).unwrap();
    let revision =
        change::apply_state_change(&store, &second, "nodes only", None, Some(&first)).unwrap();
    assert_ne!(genesis.result_state, revision.result_state);
    assert!(revision.expected_delta.is_empty());
    let restored = change::revert_target_snapshot(&store, &revision.id)
        .unwrap()
        .unwrap()
        .into_state();
    assert_eq!(
        canonical::canonical_state_bytes(&restored).unwrap(),
        canonical::canonical_state_bytes(&first).unwrap()
    );
    let before = store.index_lines().unwrap();
    assert!(change::apply_state_change(&store, &second, "same", None, Some(&second)).is_err());
    assert_eq!(store.index_lines().unwrap(), before);
}

#[test]
fn prepared_revisions_bind_fresh_models_and_reject_a_divergent_base() {
    let tmp = tempfile::tempdir().unwrap();
    let store = TimelineStore::open(tmp.path()).unwrap();
    let first = native(1);
    let second = native(2);
    let prepare = canonical::PreparedDesiredSnapshot::new;
    let first_prepared = prepare(&first).unwrap();
    let first_bytes = first_prepared.bytes().to_vec();
    let genesis =
        change::apply_prepared_change(&store, None, &first_prepared, "first", None).unwrap();
    let second_prepared = prepare(&second).unwrap();
    assert_ne!(second_prepared.bytes(), first_bytes);
    let second_bytes = second_prepared.bytes().to_vec();
    let revision = change::apply_prepared_state_change(
        &store,
        &first,
        &first_bytes,
        second_prepared,
        "nodes only",
        None,
    )
    .unwrap();
    assert!(revision.expected_delta.is_empty());
    assert_ne!(genesis.result_state, revision.result_state);
    assert_eq!(store.get_blob(&genesis.result_state).unwrap(), first_bytes);
    assert_eq!(
        store.get_blob(&revision.result_state).unwrap(),
        second_bytes
    );
    let before = store.index_lines().unwrap();
    let refs = store.refs().unwrap();
    let error = change::apply_prepared_state_change(
        &store,
        &first,
        &first_bytes,
        prepare(&native(3)).unwrap(),
        "wrong base",
        None,
    )
    .unwrap_err();
    assert!(error.to_string().contains("diverges"), "{error:#}");
    assert_eq!(store.index_lines().unwrap(), before);
    assert_eq!(store.refs().unwrap(), refs);
}

#[test]
fn a_complete_snapshot_restores_the_complete_model_and_a_cable_only_blob_is_rejected() {
    let error =
        canonical::decode_desired_snapshot(b"desired\na.p0\tb.p0\t2\t100\tFiber\n").unwrap_err();
    assert_eq!(
        error.to_string(),
        "unsupported desired timeline format: found desired, accepted desired-v1"
    );
    let state = term("full_inventory", 2);
    let full =
        canonical::decode_desired_snapshot(&canonical::canonical_state_bytes(&state).unwrap())
            .unwrap()
            .into_state();
    assert_eq!(full.name(), "full_inventory");
}

#[test]
fn native_current_state_fails_closed_on_missing_or_corrupt_integrity() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("ws");
    let mut ws = Workspace::create(&path, "complete").unwrap();
    ws.save_desired_state(&native(2)).unwrap();
    let seal_path = path.join(SEAL);
    let seal = std::fs::read(&seal_path).unwrap();
    std::fs::remove_file(&seal_path).unwrap();
    assert!(ws.load_desired().is_err());
    std::fs::write(&seal_path, b"{}").unwrap();
    assert!(ws.load_desired().is_err());
    std::fs::write(&seal_path, seal).unwrap();
    ws.load_desired().unwrap();
}

#[test]
fn a_stray_yaml_inventory_is_not_desired_state() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("ws");
    let ws = Workspace::create(&path, "complete").unwrap();
    std::fs::write(path.join("desired/fabric.yaml"), "kind: fabric-def\n").unwrap();
    assert!(!ws.has_desired());
    assert!(ws.load_desired().is_err());
}

#[test]
fn complete_revision_rejects_a_base_that_diverges_from_captured_head_before_mutation() {
    let tmp = tempfile::tempdir().unwrap();
    let store = TimelineStore::open(tmp.path()).unwrap();
    let captured = native(1);
    change::apply_state_change(&store, &captured, "first", None, None).unwrap();
    let divergent = native(2);
    let next = native(3);
    let index = store.index_lines().unwrap();
    let refs = store.refs().unwrap();
    let object_count = std::fs::read_dir(tmp.path().join("timeline/objects/sha256"))
        .unwrap()
        .count();
    let error = change::apply_state_change(&store, &next, "wrong base", None, Some(&divergent))
        .unwrap_err();
    assert!(error.to_string().contains("diverges"), "{error:#}");
    assert_eq!(store.index_lines().unwrap(), index);
    assert_eq!(store.refs().unwrap(), refs);
    assert_eq!(
        std::fs::read_dir(tmp.path().join("timeline/objects/sha256"))
            .unwrap()
            .count(),
        object_count
    );
}

// ── Interrupted desired saves (RT-ARCH-768) ──────────────────────────────

fn document(state: &DesiredState) -> Vec<u8> {
    let DesiredState::TermModel(model) = state;
    model.model_bytes().to_vec()
}

fn seal_bytes(state: &DesiredState) -> Vec<u8> {
    let DesiredState::TermModel(model) = state;
    model.seal_bytes().to_vec()
}

fn id(state: &DesiredState) -> String {
    canonical::state_id(state).unwrap()
}

const MODEL: &str = "desired/model.sqlite";
const SEAL: &str = "desired/trust/model.sqlite.json";

/// A workspace and its timeline on one root: `first` committed and saved,
/// then `second` committed, so HEAD-desired is `second` and the pair is
/// still `first`'s (a save interrupted after its timeline commit).
fn committed_second(
    path: &std::path::Path,
) -> (Workspace, TimelineStore, DesiredState, DesiredState) {
    let mut ws = Workspace::create(path, "complete").unwrap();
    let store = TimelineStore::open(path).unwrap();
    let (first, second) = (native(1), native(2));
    change::apply_state_change(&store, &first, "first", None, None).unwrap();
    ws.save_desired_state(&first).unwrap();
    change::apply_state_change(&store, &second, "second", None, Some(&first)).unwrap();
    (ws, store, first, second)
}

fn pair(path: &std::path::Path) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    (
        std::fs::read(path.join(MODEL)).ok(),
        std::fs::read(path.join(SEAL)).ok(),
    )
}

#[test]
fn a_pair_torn_between_model_and_seal_reads_head_desired_and_saves() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("ws");
    let (mut ws, store, _first, second) = committed_second(&path);
    // The model rename landed; the seal rename did not.
    std::fs::write(path.join(MODEL), document(&second)).unwrap();
    let torn = pair(&path);
    assert_eq!(id(&ws.load_desired().unwrap()), id(&second));
    let (state, _) = ws.desired_state_digest().unwrap();
    assert_eq!(id(&state), id(&second));
    assert!(pair(&path) == torn, "reads never repair the pair");
    std::fs::remove_file(path.join(SEAL)).unwrap();
    assert_eq!(id(&ws.load_desired().unwrap()), id(&second));
    let third = native(3);
    change::apply_state_change(&store, &third, "third", None, Some(&second)).unwrap();
    ws.save_desired_state(&third).unwrap();
    let (model, seal) = pair(&path);
    let saved = TermModel::from_bytes(model.unwrap(), &seal.unwrap(), "test").unwrap();
    assert_eq!(id(&DesiredState::TermModel(saved)), id(&third));
}

#[test]
fn a_failed_seal_write_leaves_the_model_first_and_recoverable() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("ws");
    let (mut ws, _store, _first, second) = committed_second(&path);
    let trust = path.join("desired/trust");
    std::fs::remove_dir_all(&trust).unwrap();
    std::fs::write(&trust, b"not a directory").unwrap();
    assert!(ws.save_desired_state(&second).is_err());
    assert!(
        std::fs::read(path.join(MODEL)).unwrap() == document(&second),
        "the document is replaced before its seal"
    );
    std::fs::remove_file(&trust).unwrap();
    assert_eq!(id(&ws.load_desired().unwrap()), id(&second));
    ws.save_desired_state(&second).unwrap();
    let (model, seal) = pair(&path);
    TermModel::from_bytes(model.unwrap(), &seal.unwrap(), "test").unwrap();
}

#[test]
fn torn_pair_recovery_accepts_only_the_head_document() {
    type Corrupt = fn(&std::path::Path, &DesiredState, &DesiredState, &TimelineStore);
    const MISMATCH: &str = "system model integrity mismatch";
    const NOT_HEAD: &str = "desired model is neither sealed nor identical to HEAD-desired";
    let cases: [(&str, &str, Option<&str>, Corrupt); 5] = [
        (
            "head document plus a space",
            MISMATCH,
            Some(NOT_HEAD),
            |path, _first, second, _| {
                let mut bytes = document(second);
                bytes.push(b' ');
                std::fs::write(path.join(MODEL), bytes).unwrap();
            },
        ),
        (
            "head's base beside head's seal",
            MISMATCH,
            Some(NOT_HEAD),
            |path, first, second, _| {
                std::fs::write(path.join(MODEL), document(first)).unwrap();
                std::fs::write(path.join(SEAL), seal_bytes(second)).unwrap();
            },
        ),
        (
            "no HEAD-desired",
            MISMATCH,
            None,
            |path, _first, second, _| {
                std::fs::write(path.join(MODEL), document(second)).unwrap();
                std::fs::write(path.join("timeline/refs.json"), b"{}\n").unwrap();
            },
        ),
        (
            "head document plus a byte, empty seal",
            "missing field",
            Some(NOT_HEAD),
            |path, _first, second, _| {
                let mut bytes = document(second);
                bytes.push(b'\n');
                std::fs::write(path.join(MODEL), bytes).unwrap();
                std::fs::write(path.join(SEAL), b"{}").unwrap();
            },
        ),
        (
            "corrupt HEAD blob",
            MISMATCH,
            Some("HEAD-desired cannot be read"),
            |path, _first, second, store| {
                std::fs::write(path.join(MODEL), document(second)).unwrap();
                let head = store.refs().unwrap()["HEAD-desired"].clone();
                let change = change::load_changes(store)
                    .unwrap()
                    .into_iter()
                    .find(|change| change.id == head)
                    .unwrap();
                let blob = path
                    .join("timeline/objects/sha256")
                    .join(format!("{}.blob", change.result_state));
                std::fs::write(blob, b"other bytes").unwrap();
            },
        ),
    ];
    for (name, root, context, corrupt) in cases {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("ws");
        let (ws, store, first, second) = committed_second(&path);
        corrupt(&path, &first, &second, &store);
        let before = pair(&path);
        let error = ws.load_desired().unwrap_err();
        let message = format!("{error:#}");
        assert!(
            error.root_cause().to_string().contains(root),
            "{name}: {message}"
        );
        match context {
            Some(context) => assert!(message.starts_with(context), "{name}: {message}"),
            None => assert!(message.contains(root), "{name}: {message}"),
        }
        if name == "corrupt HEAD blob" {
            assert!(message.contains("timeline integrity failure"), "{message}");
        }
        assert!(pair(&path) == before, "{name}: a failed read wrote");
    }
}

#[test]
fn a_pairless_workspace_with_desired_history_reads_head_desired() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("ws");
    let ws = Workspace::create(&path, "complete").unwrap();
    let store = TimelineStore::open(&path).unwrap();
    let first = native(1);
    // A first save stopped after its timeline commit, before the model.
    change::apply_state_change(&store, &first, "first", None, None).unwrap();
    assert_eq!(id(&ws.load_desired().unwrap()), id(&first));
    assert_eq!(
        id(&ws.current_desired_state().unwrap().unwrap()),
        id(&first)
    );
    // A staging file left by an interrupted atomic write is not a model.
    std::fs::write(path.join("desired/.snapshot-0123456789abcdef"), b"partial").unwrap();
    assert_eq!(id(&ws.load_desired().unwrap()), id(&first));
    assert_eq!(
        id(&ws.current_desired_state().unwrap().unwrap()),
        id(&first)
    );
    assert!(pair(&path) == (None, None), "reads never write the pair");
    // A seal without its model is not an interrupted save the tool writes.
    std::fs::create_dir_all(path.join("desired/trust")).unwrap();
    std::fs::write(path.join(SEAL), seal_bytes(&first)).unwrap();
    assert!(ws.load_desired().is_err());
    assert!(ws.current_desired_state().is_err());

    let fresh = tmp.path().join("fresh");
    let ws = Workspace::create(&fresh, "complete").unwrap();
    assert!(ws.current_desired_state().unwrap().is_none());
    assert!(ws.load_desired().is_err());
}
