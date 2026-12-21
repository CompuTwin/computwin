//! RT-ARCH-045 / RT-ARCH-035: strict versioned workspace documents and
//! receipt-bound reconciliation plans.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{TimeZone, Utc};
use fabric_model::{ComputeDef, ConnectionDef, FabricDef, PortDef, PortDirection, SwitchDef};
use fabric_reconcile::receipt::{PlanBindingError, ReconcilePolicy};
use fabric_reconcile::{fabric_to_observed, Evidence, Lens, ObservedTopology, ReconcileLinkScope};
use fabric_workspace::documents;
use fabric_workspace::{AuditAction, AuditEntry, Workspace};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/documents")
        .join(name)
}

fn fabric(links: u32) -> FabricDef {
    let mut fabric = FabricDef::new("strict");
    fabric.add_switch(SwitchDef {
        name: "sw0".into(),
        path: "dc/sw0".into(),
        tier: "leaf".into(),
        num_ports: 4,
        ports: (0..4)
            .map(|i| PortDef {
                index: i,
                path: format!("dc/sw0/p{i}"),
                direction: PortDirection::Down,
            })
            .collect(),
        ..Default::default()
    });
    for i in 0..links {
        fabric.add_compute(ComputeDef {
            name: format!("n{i}"),
            path: format!("dc/n{i}"),
            num_nics: 1,
            ports: vec![PortDef {
                index: 0,
                path: format!("dc/n{i}/nic0"),
                direction: PortDirection::Up,
            }],
            ..Default::default()
        });
        fabric.add_connection(ConnectionDef {
            src_path: format!("dc/sw0/p{i}"),
            dst_path: format!("dc/n{i}/nic0"),
            positions: 2,
            length_nm: Some(fabric_model::Length::from_cm(300).unwrap()),
            length_unknown: None,
            cable_name: Some(format!("CAB-{i}")),
            segment_cable_ids: Vec::new(),
            bundle_name: None,
            medium: fabric_model::CableMedium::Fiber,
            mate_key: None,
            polarity: None,
        });
    }
    fabric
}

fn observed(links: u32) -> ObservedTopology {
    fabric_to_observed(&fabric(links), Evidence::import_now("cutsheet")).unwrap()
}

const POLICY: ReconcilePolicy = ReconcilePolicy {
    lens: Lens::Mixed,
    link_scope: ReconcileLinkScope::ExternalOnly,
    stale_days: 90,
};

fn register_test_resolver() {
    use fabric_model::normalized::Model;
    use fabric_reconcile::term_plan::{DesiredConn, TermResolver, TermSession};
    use fabric_workspace::{register_term_resolver, SharedTermModel, TermFacts};

    struct TestResolver(SharedTermModel);
    struct TestSession;

    impl TermResolver for TestResolver {
        fn model(&self) -> &Model {
            &self.0
        }
        fn session(&self) -> Box<dyn TermSession + '_> {
            Box::new(TestSession)
        }
    }

    impl TermSession for TestSession {
        fn at_port(&self, _port: &str) -> anyhow::Result<Vec<DesiredConn>> {
            Ok(Vec::new())
        }
        fn of_cable(&self, _cable: &str) -> anyhow::Result<Vec<DesiredConn>> {
            Ok(Vec::new())
        }
        fn is_nvlink(&self, _port: &str) -> anyhow::Result<bool> {
            Ok(false)
        }
        fn device(
            &self,
            _path: &str,
        ) -> anyhow::Result<Option<fabric_reconcile::desired_catalog::DesiredDevice>> {
            Ok(None)
        }
        fn port_owner(&self, _port: &str) -> anyhow::Result<Option<String>> {
            Ok(None)
        }
        fn device_candidates(&self, _name: &str) -> anyhow::Result<Vec<String>> {
            Ok(Vec::new())
        }
        fn faceplate_label(
            &self,
            device: &str,
            label: &str,
        ) -> std::result::Result<String, fabric_model::faceplate_numbering::FaceplateLabelError>
        {
            Err(
                fabric_model::faceplate_numbering::FaceplateLabelError::NoNumbering {
                    device: device.to_string(),
                    label: label.to_string(),
                },
            )
        }
    }

    register_term_resolver(|facts: &TermFacts| Ok(Box::new(TestResolver(facts.model.clone()))));
}

fn workspace(dir: &Path) -> Workspace {
    register_test_resolver();
    let mut ws = Workspace::create(&dir.join("ws"), "strict").unwrap();
    ws.save_desired_state(&crate::term_fixture::term("strict_fixture", 2))
        .unwrap();
    ws.save_observed(&observed(1)).unwrap();
    ws
}

/// Every byte under a directory, for no-mutation assertions.
fn tree(path: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            let entry = entry.unwrap().path();
            if entry.is_dir() {
                out.extend(tree(&entry));
            } else {
                out.insert(entry.clone(), fs::read(&entry).unwrap());
            }
        }
    }
    out
}

fn approved_plan(ws: &mut Workspace) -> PathBuf {
    let document = ws
        .mint_plan(POLICY, Utc::now())
        .unwrap()
        .approve("operator", Utc::now())
        .unwrap();
    ws.save_plan(&document).unwrap()
}

fn error_text(result: anyhow::Result<impl std::fmt::Debug>) -> String {
    format!("{:#}", result.unwrap_err())
}

// ─── Desired model in another seal format (XIAO w3) ─────────────

/// Rewrite the desired seal's format to an unsupported version: present on
/// disk, so loading must report the format error rather than "Run 'design' first".
fn rewrite_desired_seal_format(ws: &Workspace, format: &str) {
    let seal_path = ws.root.join("desired/trust/model.sqlite.json");
    let mut seal: serde_json::Value =
        serde_json::from_slice(&fs::read(&seal_path).unwrap()).unwrap();
    seal["format"] = format.into();
    fs::write(&seal_path, serde_json::to_vec(&seal).unwrap()).unwrap();
}

#[test]
fn plan_on_another_desired_format_says_rebuild_not_run_design() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = workspace(tmp.path());
    rewrite_desired_seal_format(&ws, "computwin.model-seal.v2");
    let error = error_text(ws.mint_plan(POLICY, Utc::now()));
    assert!(!error.contains("Run 'design' first"), "{error}");
    assert!(error.contains("computwin.model-seal.v2"), "{error}");
    let error = error_text(ws.load_desired());
    assert!(!error.contains("Run 'design' first"), "{error}");
}

#[test]
fn plan_without_desired_state_still_says_run_design() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = Workspace::create(&tmp.path().join("ws"), "strict").unwrap();
    ws.save_observed(&observed(1)).unwrap();
    let error = error_text(ws.mint_plan(POLICY, Utc::now()));
    assert!(error.contains("Run 'design' first"), "{error}");
}

// ─── Observed slot ───────────────────────────────────────────────

#[test]
fn observed_slot_round_trips_through_kind_and_digest_bound_ref() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = workspace(tmp.path());
    let second = ws.save_observed(&observed(2)).unwrap();
    let latest = ws.load_latest_observed().unwrap().unwrap();
    assert_eq!(latest.links.len(), 2);
    let reference =
        documents::decode_latest_ref(&fs::read(ws.root.join("observed/LATEST.json")).unwrap())
            .unwrap();
    assert_eq!(
        reference.target_kind,
        fabric_reconcile::codec::OBSERVED_SNAPSHOT_KIND
    );
    assert_eq!(
        reference.file,
        second.file_name().unwrap().to_str().unwrap()
    );
}

#[test]
fn observed_latest_is_the_ref_not_the_lexically_last_file() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = workspace(tmp.path());
    let first = ws.save_observed(&observed(2)).unwrap();
    let ref_bytes = fs::read(ws.root.join("observed/LATEST.json")).unwrap();
    ws.save_observed(&observed(1)).unwrap();
    // Point the ref back at the earlier (lexically smaller) snapshot.
    fs::write(ws.root.join("observed/LATEST.json"), ref_bytes).unwrap();
    assert!(first.exists());
    assert_eq!(ws.load_latest_observed().unwrap().unwrap().links.len(), 2);
}

#[test]
fn observed_slot_rejects_tampering_type_confusion_and_foreign_files() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = workspace(tmp.path());
    let path = ws.save_observed(&observed(1)).unwrap();
    let original = fs::read(&path).unwrap();
    let latest = ws.root.join("observed/LATEST.json");
    let original_ref = fs::read(&latest).unwrap();

    // Byte tampering of the referenced snapshot.
    let tampered = String::from_utf8(original.clone())
        .unwrap()
        .replace("dc/n0/nic0", "dc/n9/nic0");
    fs::write(&path, tampered).unwrap();
    assert!(error_text(ws.load_latest_observed()).contains("digest mismatch"));
    fs::write(&path, &original).unwrap();

    // A ref claiming a different kind.
    let wrong_kind = String::from_utf8(original_ref.clone()).unwrap().replace(
        fabric_reconcile::codec::OBSERVED_SNAPSHOT_KIND,
        "racktwin.reconcile-plan",
    );
    fs::write(&latest, wrong_kind).unwrap();
    assert!(error_text(ws.load_latest_observed()).contains("refers to kind"));

    // A ref with an unknown version.
    let future = String::from_utf8(original_ref.clone())
        .unwrap()
        .replace("\"version\":1", "\"version\":7");
    fs::write(&latest, future).unwrap();
    assert!(error_text(ws.load_latest_observed()).contains("found version 7, accepted version 1"));
    fs::write(&latest, &original_ref).unwrap();

    // Caller-type confusion: an approved plan document placed in the observed
    // slot with a matching digest still fails because its kind differs.
    let plan = fs::read(approved_plan(&mut ws)).unwrap();
    fs::write(&path, &plan).unwrap();
    let confused = String::from_utf8(original_ref.clone()).unwrap().replace(
        &documents::decode_latest_ref(&original_ref)
            .unwrap()
            .digest
            .to_string(),
        fabric_reconcile::codec::Sha256Digest::of(&plan).as_str(),
    );
    fs::write(&latest, confused).unwrap();
    assert!(error_text(ws.load_latest_observed())
        .contains(fabric_reconcile::receipt::PLAN_DOCUMENT_KIND));
    fs::write(&path, &original).unwrap();
    fs::write(&latest, &original_ref).unwrap();
    ws.load_latest_observed().unwrap().unwrap();

    // Bare legacy snapshot dropped into the slot.
    fs::write(
        ws.root
            .join("observed/snapshot_20991231T000000_000000000Z.json"),
        serde_json::to_string(&observed(1)).unwrap(),
    )
    .unwrap();
    assert!(error_text(ws.load_latest_observed()).contains(&format!(
        "not a {}",
        fabric_reconcile::codec::OBSERVED_SNAPSHOT_KIND
    )));
}

#[test]
fn slot_with_documents_but_no_ref_is_not_guessed_from_filenames() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = workspace(tmp.path());
    fs::remove_file(ws.root.join("observed/LATEST.json")).unwrap();
    assert!(error_text(ws.load_latest_observed()).contains("no LATEST.json ref"));
}

// RT-377: restored `test_workspace_no_observed` (deleted with the generic
// observed codec). A fresh workspace has an empty observed slot and no ref:
// that is "no snapshot yet", not an error and not a fabricated document.
#[test]
fn fresh_workspace_has_no_latest_observed_snapshot() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(&tmp.path().join("ws"), "fresh").unwrap();
    assert!(ws.load_latest_observed().unwrap().is_none());
    assert!(ws.load_operational_plan().unwrap().is_none());
}

#[test]
fn interrupted_first_write_leaves_observed_and_plan_slots_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = Workspace::create(&tmp.path().join("ws"), "fresh").unwrap();
    for slot in ["observed", "plans"] {
        fs::write(ws.root.join(slot).join(".snapshot-interrupted"), b"partial").unwrap();
    }
    assert!(ws.load_latest_observed().unwrap().is_none());
    assert!(ws.load_latest_plan().unwrap().is_none());
}

#[test]
fn invalid_observed_snapshot_leaves_slot_and_meta_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = workspace(tmp.path());
    let before = tree(&ws.root);
    let mut bad = observed(1);
    bad.links[0].length_m = Some(f64::INFINITY);
    assert!(ws.save_observed(&bad).is_err());
    assert_eq!(tree(&ws.root), before);
}

// ─── Plans ───────────────────────────────────────────────────────

#[test]
fn only_approved_fresh_plans_are_operational() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = workspace(tmp.path());
    assert!(ws.load_operational_plan().unwrap().is_none());

    let pending = ws.mint_plan(POLICY, Utc::now()).unwrap();
    ws.save_plan(&pending).unwrap();
    assert!(
        ws.load_latest_plan().unwrap().is_some(),
        "display stays readable"
    );
    let error = ws.load_operational_plan().unwrap_err();
    assert_eq!(
        error.downcast_ref::<PlanBindingError>(),
        Some(&PlanBindingError::NotApproved)
    );

    approved_plan(&mut ws);
    let witness = ws.load_operational_plan().unwrap().unwrap();
    assert_eq!(witness.plan().summary.unexpected, 1);
    assert_eq!(witness.receipt().lens, Lens::Mixed);
}

#[test]
fn desired_and_observed_changes_invalidate_the_latest_plan() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = workspace(tmp.path());
    approved_plan(&mut ws);
    ws.save_desired_state(&crate::term_fixture::term("strict_fixture", 3))
        .unwrap();
    assert!(matches!(
        ws.load_operational_plan()
            .unwrap_err()
            .downcast_ref::<PlanBindingError>(),
        Some(PlanBindingError::DesiredChanged { .. })
    ));

    let tmp = tempfile::tempdir().unwrap();
    let mut ws = workspace(tmp.path());
    approved_plan(&mut ws);
    ws.save_observed(&observed(2)).unwrap();
    assert!(matches!(
        ws.load_operational_plan()
            .unwrap_err()
            .downcast_ref::<PlanBindingError>(),
        Some(PlanBindingError::ObservedChanged { .. })
    ));
}

#[test]
fn stale_plan_is_never_saved_and_rejection_mutates_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = workspace(tmp.path());
    let document = ws.mint_plan(POLICY, Utc::now()).unwrap();
    ws.save_desired_state(&crate::term_fixture::term("strict_fixture", 3))
        .unwrap();
    let before = tree(&ws.root);
    assert!(error_text(ws.save_plan(&document)).contains("desired state changed"));
    assert_eq!(tree(&ws.root), before);
}

#[test]
fn tampered_or_bare_plan_documents_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let mut ws = workspace(tmp.path());
    let path = approved_plan(&mut ws);
    let original = fs::read(&path).unwrap();

    let tampered = String::from_utf8(original.clone()).unwrap().replacen(
        "\"stale_days\":90",
        "\"stale_days\":1",
        1,
    );
    fs::write(&path, tampered).unwrap();
    assert!(error_text(ws.load_operational_plan()).contains("digest mismatch"));
    fs::write(&path, &original).unwrap();
    ws.load_operational_plan().unwrap().unwrap();

    fs::write(
        ws.root.join("plans/plan_99999999T999999_999999999Z.json"),
        r#"{"generated_at":"2026-01-01T00:00:00Z","lens":"Mixed","diffs":[]}"#,
    )
    .unwrap();
    assert!(error_text(ws.load_operational_plan()).contains("not a computwin.reconcile-plan"));
}

// ─── Workspace metadata and audit ────────────────────────────────

#[test]
fn workspace_meta_is_strict_and_versioned() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = workspace(tmp.path());
    let path = ws.root.join("workspace.json");
    let original = fs::read_to_string(&path).unwrap();
    assert!(original.starts_with(&format!(
        "{{\"kind\":\"{}\",\"version\":1,",
        documents::WORKSPACE_META_KIND
    )));
    let current_kind = format!("\"kind\":\"{}\"", documents::WORKSPACE_META_KIND);
    for (from, to, needle) in [
        (
            "\"name\":\"strict\",",
            "\"name\":\"strict\",\"owner\":\"x\",",
            "unknown field",
        ),
        (
            "\"version\":1",
            "\"version\":2",
            "unsupported computwin.workspace-meta document format: found version 2, \
             accepted version 1",
        ),
        (
            current_kind.as_str(),
            "\"kind\":\"racktwin.audit-entry\"",
            "unsupported document format: found racktwin.audit-entry, accepted \
             computwin.workspace-meta",
        ),
    ] {
        fs::write(&path, original.replace(from, to)).unwrap();
        let error = error_text(Workspace::open(&ws.root));
        assert!(error.contains(needle), "{needle}: {error}");
    }
    let envelope: serde_json::Value = serde_json::from_str(&original).unwrap();
    fs::write(&path, serde_json::to_string(&envelope["payload"]).unwrap()).unwrap();
    assert!(error_text(Workspace::open(&ws.root)).contains("no `kind`/`version` envelope"));
}

/// One test per workspace document family: kind and version 1 are read; any
/// other kind, and any other version, is rejected with the common message.
#[test]
fn workspace_document_kind_and_version_v1_are_read_and_any_other_is_rejected() {
    type Decode = fn(&[u8]) -> Result<(), fabric_reconcile::codec::DocumentError>;
    let tmp = tempfile::tempdir().unwrap();
    let ws = workspace(tmp.path());
    let audit_log = fs::read_to_string(ws.root.join("audit/log.jsonl")).unwrap();
    let audit_row = format!("{}\n", audit_log.lines().next().expect("audit row"));
    let families: [(&str, &str, String, Decode); 3] = [
        (
            "computwin.workspace-meta",
            documents::WORKSPACE_META_KIND,
            fs::read_to_string(ws.root.join("workspace.json")).unwrap(),
            |bytes| documents::decode_meta(bytes).map(|_| ()),
        ),
        (
            "computwin.audit-entry",
            documents::AUDIT_ENTRY_KIND,
            audit_row,
            |bytes| documents::decode_audit_entry(bytes).map(|_| ()),
        ),
        (
            "computwin.workspace-latest-ref",
            documents::LATEST_REF_KIND,
            fs::read_to_string(ws.root.join("observed/LATEST.json")).unwrap(),
            |bytes| documents::decode_latest_ref(bytes).map(|_| ()),
        ),
    ];
    for (kind, constant, document, decode) in families {
        assert_eq!(constant, kind);
        assert!(document.contains(&format!("\"kind\":\"{kind}\",\"version\":1,")));
        decode(document.as_bytes()).unwrap_or_else(|error| panic!("{kind}: {error}"));
        let racktwin = kind.replace("computwin.", "racktwin.");
        let versioned = format!("{kind}.v2");
        for other in [racktwin.as_str(), versioned.as_str(), ""] {
            let tampered = document.replacen(kind, other, 1);
            let error = decode(tampered.as_bytes()).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("unsupported document format: found {other}, accepted {kind}"),
                "{kind} as {other:?}"
            );
        }
        for other in [0, 2, 99] {
            let tampered = document.replacen("\"version\":1,", &format!("\"version\":{other},"), 1);
            let error = decode(tampered.as_bytes()).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!(
                    "unsupported {kind} document format: found version {other}, accepted version 1"
                ),
                "{kind} version {other}"
            );
        }
    }
}

#[test]
fn malformed_audit_rows_are_rejected_and_never_extended() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = workspace(tmp.path());
    let log = ws.root.join("audit/log.jsonl");
    let rows = fs::read_to_string(&log).unwrap();
    assert!(rows.lines().all(|row| {
        row.starts_with(&format!(
            "{{\"kind\":\"{}\",\"version\":1,\"payload\":{{",
            documents::AUDIT_ENTRY_KIND
        ))
    }));
    assert!(!ws.read_audit().unwrap().is_empty());

    for (bad, needle) in [
        (format!("{rows}{{malformed\n"), "row"),
        (
            format!("{rows}{}", rows.lines().next().unwrap()),
            "complete row",
        ),
        (
            format!(
                "{rows}{}\n",
                rows.lines()
                    .next()
                    .unwrap()
                    .replace("\"user\"", "\"host\":\"h\",\"user\"")
            ),
            "unknown field",
        ),
        (
            format!(
                "{rows}{}\n",
                serde_json::to_string(&AuditEntry::now(AuditAction::DesignSaved, "bare")).unwrap()
            ),
            "no `kind`/`version` envelope",
        ),
    ] {
        fs::write(&log, &bad).unwrap();
        assert!(error_text(ws.read_audit()).contains(needle), "{needle}");
        assert!(ws
            .append_audit(AuditEntry::now(AuditAction::DesignSaved, "next"))
            .is_err());
        assert_eq!(fs::read_to_string(&log).unwrap(), bad, "log must not grow");
    }
}

// ─── Checked fixtures: canonical vectors and rejected shapes ─────

#[test]
fn checked_fixtures_decode_canonically_or_fail_as_recorded() {
    let meta = fs::read(fixture("workspace-meta.v1.json")).unwrap();
    let decoded = documents::decode_meta(&meta).unwrap();
    assert_eq!(decoded.name, "fixture");
    assert_eq!(documents::encode_meta(&decoded).unwrap(), meta);

    let audit = fs::read(fixture("audit-log.v1.jsonl")).unwrap();
    let entries = documents::decode_audit_log(&audit).unwrap();
    assert_eq!(entries.len(), 2);
    let reencoded: Vec<u8> = entries
        .iter()
        .flat_map(|entry| documents::encode_audit_entry(entry).unwrap())
        .collect();
    assert_eq!(reencoded, audit);

    let observed = fs::read(fixture("observed-snapshot.v1.json")).unwrap();
    let topology = fabric_reconcile::codec::decode_observed_snapshot(&observed).unwrap();
    assert_eq!(
        fabric_reconcile::codec::encode_observed_snapshot(&topology).unwrap(),
        observed
    );
    assert_eq!(
        topology.gathered_at,
        Utc.with_ymd_and_hms(2026, 10, 1, 12, 0, 0).unwrap()
    );

    let reference = fs::read(fixture("latest-ref.v1.json")).unwrap();
    let decoded = documents::decode_latest_ref(&reference).unwrap();
    assert_eq!(
        decoded.digest,
        fabric_reconcile::codec::Sha256Digest::of(&observed)
    );

    // A document without the envelope, or in another version, is rejected,
    // never accepted by guessing from its fields.
    for (name, decode) in [
        (
            "bare-observed-snapshot.json",
            (|bytes: &[u8]| fabric_reconcile::codec::decode_observed_snapshot(bytes).map(|_| ()))
                as fn(&[u8]) -> Result<(), fabric_reconcile::codec::DocumentError>,
        ),
        ("bare-workspace-meta.json", |bytes: &[u8]| {
            documents::decode_meta(bytes).map(|_| ())
        }),
        ("other-version-workspace-meta.json", |bytes: &[u8]| {
            documents::decode_meta(bytes).map(|_| ())
        }),
    ] {
        let bytes = fs::read(fixture(name)).unwrap();
        assert!(decode(&bytes).is_err(), "{name} must be rejected");
    }
    assert!(
        documents::decode_audit_log(&fs::read(fixture("bare-audit-log.jsonl")).unwrap()).is_err()
    );
}
