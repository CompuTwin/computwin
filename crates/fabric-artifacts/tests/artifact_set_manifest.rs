//! RT-ARCH-037/038/040: artifact-set manifest, exact byte binding and the
//! declared cable-schedule information contract.

use std::collections::BTreeMap;
use std::path::Path;

use crate::support;
use support::{mixed_media_fabric, panel_fabric, trusted};

use fabric_artifacts::{
    generate_artifact_set, generate_artifacts, generate_validated_cable_schedule,
    generate_validated_materialized_bom, prepare_artifact_set, reconcile_plan_digest,
    upstream_receipt_digest, verify_artifact_set, ArtifactOptions, ArtifactSetExpectations,
    ArtifactSetRequest, BomLine, PricingInput, ResolvedCost,
};
use fabric_reconcile::codec::Sha256Digest;
use fabric_reconcile::receipt::{
    CurrentPlanInputs, DesiredStateDigest, ReconcilePlanDocument, ReconcilePolicy,
    ValidatedReconcilePlan,
};
use fabric_reconcile::{Lens, ObservedTopology, ReconcileLinkScope};
use sha2::{Digest, Sha256};

const SET_MANIFEST: &str = "computwin-artifact-set.v1.json";

/// An approved plan minted from the fixture's desired state against an empty
/// observed snapshot, and proven fresh against those same inputs.
fn validated_plan(lens: Lens) -> ValidatedReconcilePlan {
    let desired = mixed_media_fabric();
    let at = chrono::DateTime::from_timestamp(1_760_000_000, 0).unwrap();
    let observed = ObservedTopology {
        name: "empty".into(),
        gathered_at: at,
        devices: Vec::new(),
        links: Vec::new(),
    };
    let inputs = CurrentPlanInputs {
        desired: fabric_reconcile::receipt::DesiredInput::Flat(&desired),
        desired_digest: DesiredStateDigest(Sha256Digest::of(b"mixed-media desired fixture")),
        observed: &observed,
    };
    let policy = ReconcilePolicy {
        lens,
        link_scope: ReconcileLinkScope::All,
        stale_days: 90,
    };
    ReconcilePlanDocument::mint(&inputs, policy, at)
        .unwrap()
        .approve("operator", at)
        .unwrap()
        .validate_operational(&inputs)
        .expect("approved fresh plan")
}

fn plan() -> ValidatedReconcilePlan {
    validated_plan(Lens::DesiredOnly)
}

fn all_options() -> ArtifactOptions {
    ArtifactOptions {
        cable_schedule: true,
        bom: true,
        labels: true,
        face_sheets: true,
        work_orders: true,
    }
}

fn sha256(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

/// Independent oracle: every regular file under `root`, by `/`-joined
/// relative path, with its exact on-disk bytes.
fn files_on_disk(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .components()
                    .map(|component| component.as_os_str().to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("/");
                out.insert(relative, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn manifest(root: &Path) -> serde_json::Value {
    let path = root.join(SET_MANIFEST);
    let bytes = std::fs::read(&path).unwrap_or_else(|error| {
        panic!("artifact set manifest {} missing: {error}", path.display())
    });
    serde_json::from_slice(&bytes).expect("parse artifact set manifest")
}

fn priced(price: &'static str) -> impl Fn(&BomLine) -> anyhow::Result<ResolvedCost> {
    move |item: &BomLine| {
        Ok(ResolvedCost {
            part_key: Some(item.category.clone()),
            part_number: Some(item.category.clone()),
            unit_price: Some(support::price(price, "USD")?),
            currency: "USD".into(),
        })
    }
}

/// Generate a costed set whose pricing input is bound to `catalog` bytes.
fn costed_set(root: &Path, price: &'static str, catalog: &[u8]) {
    let view = trusted(mixed_media_fabric());
    let resolve = priced(price);
    generate_artifact_set(
        ArtifactSetRequest {
            view: &view,
            plan: None,
            classification: None,
            options: &no_options(),
            pricing: Some(PricingInput {
                resolve: &resolve,
                catalog_digest: sha256(catalog),
                catalog_media_type: "application/yaml".into(),
            }),
            caller_files: Vec::new(),
        },
        root,
    )
    .expect("costed set");
}

fn no_options() -> ArtifactOptions {
    ArtifactOptions {
        cable_schedule: false,
        bom: false,
        labels: false,
        face_sheets: false,
        work_orders: false,
    }
}

fn full_set(root: &Path) {
    let view = trusted(mixed_media_fabric());
    generate_artifacts(&view, Some(&plan()), root, &all_options()).expect("generate set");
}

fn verify(root: &Path) -> anyhow::Result<fabric_artifacts::VerifiedArtifactSet> {
    verify_artifact_set(root, &ArtifactSetExpectations::default())
}

fn rewrite_manifest(root: &Path, edit: impl FnOnce(&mut serde_json::Value)) {
    let mut value = manifest(root);
    edit(&mut value);
    std::fs::write(
        root.join(SET_MANIFEST),
        serde_json::to_vec_pretty(&value).unwrap(),
    )
    .unwrap();
}

fn assert_rejected(root: &Path, needle: &str) {
    let error = verify(root).expect_err("tampered set must be rejected");
    assert!(
        format!("{error:#}").contains(needle),
        "expected '{needle}' in: {error:#}"
    );
}

#[test]
fn rt_arch_038_every_emitted_file_is_bound_exactly_once_by_the_set_manifest() {
    let view = trusted(mixed_media_fabric());
    let dir = tempfile::tempdir().unwrap();
    generate_artifacts(&view, Some(&plan()), dir.path(), &all_options()).expect("generate set");

    let manifest = manifest(dir.path());
    let entries = manifest["entries"].as_array().expect("entries");
    let mut bound = BTreeMap::<String, (String, u64)>::new();
    for entry in entries {
        let path = entry["relative_path"].as_str().unwrap().to_string();
        let previous = bound.insert(
            path.clone(),
            (
                entry["digest"].as_str().unwrap().to_string(),
                entry["size_bytes"].as_u64().unwrap(),
            ),
        );
        assert!(previous.is_none(), "duplicate manifest entry {path}");
    }
    let mut disk = files_on_disk(dir.path());
    disk.remove(SET_MANIFEST).expect("manifest on disk");
    for family in [
        "cable_schedule.csv",
        "bom.csv",
        "validated_materialized_bom.csv",
        "validated_materialized_bom.receipt.json",
        "cable_labels.csv",
        "work_orders.csv",
        "panels/manifest.v1.json",
    ] {
        assert!(disk.contains_key(family), "family {family} was not emitted");
    }
    assert_eq!(
        bound.keys().collect::<Vec<_>>(),
        disk.keys().collect::<Vec<_>>(),
        "manifest must name every emitted file exactly once"
    );
    for (path, bytes) in &disk {
        let (digest, size) = &bound[path];
        assert_eq!(digest, &sha256(bytes), "{path} digest");
        assert_eq!(*size, bytes.len() as u64, "{path} size");
    }
}

#[test]
fn rt_arch_038_external_pricing_drift_is_bound_while_upstream_view_is_unchanged() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let catalog_a = b"parts: [] # catalog A".to_vec();
    let catalog_b = b"parts: [] # catalog B".to_vec();
    costed_set(first.path(), "10", &catalog_a);
    costed_set(second.path(), "11", &catalog_b);

    let first_costed = std::fs::read(first.path().join("costed_bom.csv")).unwrap();
    let second_costed = std::fs::read(second.path().join("costed_bom.csv")).unwrap();
    assert_ne!(first_costed, second_costed, "catalog drift changes bytes");
    // A trusted costed BOM must be named by a manifest binding its exact
    // bytes and the external catalog input that produced them.
    for (root, bytes, catalog) in [
        (first.path(), &first_costed, &catalog_a),
        (second.path(), &second_costed, &catalog_b),
    ] {
        let manifest = manifest(root);
        let entry = manifest["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["relative_path"] == "costed_bom.csv")
            .expect("costed BOM entry");
        assert_eq!(entry["digest"], sha256(bytes));
        assert_eq!(
            manifest["inputs"]["pricing_catalog"]["digest"],
            sha256(catalog)
        );
        assert_eq!(
            manifest["inputs"]["currency_semantics"]["value"]["registry"],
            fabric_model::money::CURRENCY_REGISTRY_VERSION
        );
        let inputs = entry["inputs"].as_array().unwrap();
        assert!(inputs.iter().any(|input| input == "pricing_catalog"));
        assert!(inputs.iter().any(|input| input == "currency_semantics"));
    }
    // Same upstream view: the bound view receipt is identical across both.
    assert_eq!(
        manifest(first.path())["inputs"]["materialized_view"],
        manifest(second.path())["inputs"]["materialized_view"]
    );
    // The verifier rejects a set against a drifted catalog.
    let stale = verify_artifact_set(
        first.path(),
        &ArtifactSetExpectations {
            pricing_catalog_digest: Some(sha256(&catalog_b)),
            ..Default::default()
        },
    )
    .expect_err("stale pricing input");
    assert!(
        format!("{stale:#}").contains("pricing_catalog"),
        "{stale:#}"
    );
    verify_artifact_set(
        first.path(),
        &ArtifactSetExpectations {
            pricing_catalog_digest: Some(sha256(&catalog_a)),
            ..Default::default()
        },
    )
    .expect("current pricing input");
}

#[test]
fn rt_arch_038_verifier_accepts_exact_set_and_binds_expected_inputs() {
    let dir = tempfile::tempdir().unwrap();
    full_set(dir.path());
    let view = trusted(mixed_media_fabric());
    let verified = verify_artifact_set(
        dir.path(),
        &ArtifactSetExpectations {
            upstream_receipt_digest: Some(upstream_receipt_digest(&view).unwrap()),
            work_order_inputs: Some(fabric_artifacts::WorkOrderInputs {
                plan_digest: Some(reconcile_plan_digest(&plan()).unwrap()),
                drift_classification_digest: None,
            }),
            pricing_catalog_digest: None,
        },
    )
    .expect("exact set verifies");
    // RT-ARCH-035: the plan input is the exact approved plan document.
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.path().join(SET_MANIFEST)).unwrap()).unwrap();
    let bound = &manifest["inputs"]["reconcile_plan"];
    assert_eq!(bound["kind"], "computwin.reconcile-plan-document.v1");
    assert_eq!(
        bound["digest"],
        sha256(&plan().document().encode().unwrap()),
        "plan input must be the digest of the exact plan document bytes"
    );
    assert_eq!(
        verified.manifest_digest,
        sha256(&std::fs::read(dir.path().join(SET_MANIFEST)).unwrap())
    );
    assert_eq!(verified.entries.len(), files_on_disk(dir.path()).len() - 1);

    // Determinism: regenerating identical inputs reproduces identical bytes.
    let again = tempfile::tempdir().unwrap();
    full_set(again.path());
    assert_eq!(files_on_disk(dir.path()), files_on_disk(again.path()));

    // A different approved plan (another lens) is a different bound input.
    let drifted = validated_plan(Lens::Mixed);
    let stale = verify_artifact_set(
        dir.path(),
        &ArtifactSetExpectations {
            work_order_inputs: Some(fabric_artifacts::WorkOrderInputs {
                plan_digest: Some(reconcile_plan_digest(&drifted).unwrap()),
                drift_classification_digest: None,
            }),
            ..Default::default()
        },
    )
    .expect_err("stale plan");
    assert!(format!("{stale:#}").contains("reconcile_plan"), "{stale:#}");
}

#[test]
fn rt_arch_038_verifier_rejects_byte_mutation_in_every_family() {
    let dir = tempfile::tempdir().unwrap();
    full_set(dir.path());
    let disk = files_on_disk(dir.path());
    for (path, bytes) in disk
        .iter()
        .filter(|(path, _)| path.as_str() != SET_MANIFEST)
    {
        let mut mutated = bytes.clone();
        let index = mutated.len() / 2;
        mutated[index] ^= 0x01;
        std::fs::write(dir.path().join(path), &mutated).unwrap();
        assert_rejected(dir.path(), path);
        std::fs::write(dir.path().join(path), bytes).unwrap();
        verify(dir.path()).expect("restored bytes verify again");
    }
}

#[test]
fn rt_arch_038_verifier_rejects_missing_extra_duplicate_and_unknown_version() {
    let dir = tempfile::tempdir().unwrap();
    full_set(dir.path());

    // Missing file.
    let labels = std::fs::read(dir.path().join("cable_labels.csv")).unwrap();
    std::fs::remove_file(dir.path().join("cable_labels.csv")).unwrap();
    assert_rejected(dir.path(), "missing manifest entry 'cable_labels.csv'");
    std::fs::write(dir.path().join("cable_labels.csv"), &labels).unwrap();

    // Extra, unmanifested file (top level and nested).
    std::fs::write(dir.path().join("notes.csv"), b"x").unwrap();
    assert_rejected(dir.path(), "unmanifested file 'notes.csv'");
    std::fs::remove_file(dir.path().join("notes.csv")).unwrap();
    std::fs::write(dir.path().join("panels/extra.csv"), b"x").unwrap();
    assert_rejected(dir.path(), "unmanifested file 'panels/extra.csv'");
    std::fs::remove_file(dir.path().join("panels/extra.csv")).unwrap();
    verify(dir.path()).expect("restored set verifies");

    let pristine = std::fs::read(dir.path().join(SET_MANIFEST)).unwrap();
    let restore = || std::fs::write(dir.path().join(SET_MANIFEST), &pristine).unwrap();

    // Duplicate entry.
    rewrite_manifest(dir.path(), |value| {
        let entries = value["entries"].as_array_mut().unwrap();
        let first = entries[0].clone();
        entries.insert(0, first);
    });
    assert_rejected(dir.path(), "strictly ordered");
    restore();

    // Unknown manifest version, unknown field, unknown family version.
    rewrite_manifest(dir.path(), |value| {
        value["manifest_format"] = "computwin.artifact-set-manifest.v999".into();
    });
    assert_rejected(
        dir.path(),
        "unsupported artifact set manifest format: found computwin.artifact-set-manifest.v999, \
         accepted computwin.artifact-set-manifest.v1",
    );
    restore();
    rewrite_manifest(dir.path(), |value| {
        value["unexpected"] = true.into();
    });
    assert_rejected(dir.path(), "unknown field");
    restore();
    rewrite_manifest(dir.path(), |value| {
        value["entries"][0]["schema_kind"] = "racktwin.bom.legacy-projection.v9".into();
    });
    assert_rejected(
        dir.path(),
        "format: found racktwin.bom.legacy-projection.v9, accepted computwin.",
    );
    restore();

    // Recorded size or digest that disagrees with the bytes.
    rewrite_manifest(dir.path(), |value| {
        let size = value["entries"][0]["size_bytes"].as_u64().unwrap();
        value["entries"][0]["size_bytes"] = (size + 1).into();
    });
    assert_rejected(dir.path(), "size");
    restore();

    // Input linkage: undeclared input, and a value that disagrees with its digest.
    rewrite_manifest(dir.path(), |value| {
        value["entries"][0]["inputs"] = serde_json::json!(["pricing_catalog"]);
    });
    assert_rejected(dir.path(), "undeclared input");
    restore();
    rewrite_manifest(dir.path(), |value| {
        value["inputs"]["artifact_options"]["value"]["labels"] = false.into();
    });
    assert_rejected(dir.path(), "does not match its digest");
    restore();

    // Missing manifest: never a trusted set.
    std::fs::remove_file(dir.path().join(SET_MANIFEST)).unwrap();
    assert_rejected(dir.path(), "no artifact set manifest");
    restore();
    verify(dir.path()).expect("restored manifest verifies");
}

#[test]
fn rt_arch_040_verifier_rejects_path_tamper_and_false_identity_mapping() {
    let dir = tempfile::tempdir().unwrap();
    full_set(dir.path());
    let pristine = std::fs::read(dir.path().join(SET_MANIFEST)).unwrap();
    for hostile in [
        "../cable_schedule.csv",
        "/etc/passwd",
        "panels/../bom.csv",
        "panels\\bom.csv",
        ".hidden.csv",
        "a/b/c.csv",
        "BOM.csv",
        "",
    ] {
        rewrite_manifest(dir.path(), |value| {
            value["entries"][0]["relative_path"] = hostile.into();
        });
        let error = verify(dir.path()).expect_err(hostile);
        let text = format!("{error:#}");
        assert!(
            text.contains("artifact path") || text.contains("does not match fixed path"),
            "{hostile:?}: {text}"
        );
        std::fs::write(dir.path().join(SET_MANIFEST), &pristine).unwrap();
    }
}

#[test]
fn rt_arch_038_failed_generation_leaves_no_trusted_partial_set() {
    let dir = tempfile::tempdir().unwrap();
    full_set(dir.path());
    verify(dir.path()).expect("initial set");

    // Pricing rejection is detected while rendering, before any write: the
    // prior trusted set is left exactly as it was.
    let before = files_on_disk(dir.path());
    let view = trusted(mixed_media_fabric());
    let reject =
        |_: &BomLine| -> anyhow::Result<ResolvedCost> { anyhow::bail!("catalog rejected") };
    generate_artifact_set(
        ArtifactSetRequest {
            view: &view,
            plan: None,
            classification: None,
            options: &all_options(),
            pricing: Some(PricingInput {
                resolve: &reject,
                catalog_digest: sha256(b"bad"),
                catalog_media_type: "application/yaml".into(),
            }),
            caller_files: Vec::new(),
        },
        dir.path(),
    )
    .expect_err("rejected pricing");
    assert_eq!(files_on_disk(dir.path()), before);
    verify(dir.path()).expect("prior set still trusted");

    // A prior panel manifest edited on disk is refused by commit's
    // read-only preflight (RT-ARCH-771), before the prior manifest is
    // retracted or any byte is written; the edited set itself no longer
    // verifies, so no mixed old/new set is trusted.
    let panel_manifest = dir.path().join("panels/manifest.v1.json");
    std::fs::write(&panel_manifest, b"{ not a manifest").unwrap();
    let before = files_on_disk(dir.path());
    generate_artifacts(&view, Some(&plan()), dir.path(), &all_options())
        .expect_err("edited prior panel manifest must fail the commit");
    assert_eq!(files_on_disk(dir.path()), before, "nothing written");
    assert_rejected(dir.path(), "panels/manifest.v1.json");
}

#[test]
fn rt_arch_038_regeneration_retires_owned_files_and_refuses_edited_ones() {
    let dir = tempfile::tempdir().unwrap();
    full_set(dir.path());
    let view = trusted(mixed_media_fabric());
    let schedule_only = ArtifactOptions {
        cable_schedule: true,
        ..no_options()
    };
    generate_artifacts(&view, None, dir.path(), &schedule_only).expect("narrower set");
    let names = files_on_disk(dir.path()).into_keys().collect::<Vec<_>>();
    assert_eq!(
        names,
        vec!["cable_schedule.csv".to_string(), SET_MANIFEST.to_string()]
    );
    verify(dir.path()).expect("narrower set verifies");

    // An owned file edited after publication is never silently deleted.
    full_set(dir.path());
    std::fs::write(dir.path().join("bom.csv"), b"edited by operator\n").unwrap();
    let before = files_on_disk(dir.path());
    let error =
        generate_artifacts(&view, None, dir.path(), &schedule_only).expect_err("edited owned file");
    assert!(
        format!("{error:#}").contains("modified after its manifest"),
        "{error:#}"
    );
    assert_eq!(
        files_on_disk(dir.path()),
        before,
        "nothing written on refusal"
    );
}

#[test]
fn rt_arch_037_schedule_omits_part_bundle_endpoint_role_status_and_polarity_facts() {
    // Executable proof that the projection is still not lossless: the two
    // fiber cables differ in their bundle, but every non-identity physical
    // schedule field (connector, strands, length, medium) is identical, and no
    // column carries part, bundle, endpoint port type, role, status, polarity
    // or provenance.
    let view = trusted(support::bundle_only_difference_fabric());
    let dir = tempfile::tempdir().unwrap();
    let path = generate_validated_cable_schedule(&view, dir.path()).unwrap();
    let header = support::csv_header(&path);
    for fact in [
        "part",
        "part_number",
        "bundle",
        "a_type",
        "b_type",
        "role",
        "status",
        "polarity",
        "provenance",
    ] {
        assert!(
            !header.iter().any(|column| column == fact),
            "schedule unexpectedly carries {fact}; revisit the projection contract"
        );
    }
    let rows = support::csv_maps(&path)
        .into_iter()
        .map(|row| {
            (
                row["cable_id"].clone(),
                (
                    row["connector_a"].clone(),
                    row["connector_b"].clone(),
                    row["strands"].clone(),
                    row["length_m"].clone(),
                    row["medium"].clone(),
                ),
            )
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(rows.len(), 2);
    let physical = rows.values().collect::<Vec<_>>();
    assert_eq!(
        physical[0], physical[1],
        "the two cables are indistinguishable in the projection"
    );
    let bundles = view
        .get()
        .cables
        .iter()
        .map(|cable| cable.bundle.clone())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(bundles.len(), 2, "model distinguishes the two cables");
}

#[test]
fn cable_schedule_rows_carry_medium_labels_and_rack_location() {
    let view = trusted(support::placed_mixed_media_fabric());
    let dir = tempfile::tempdir().unwrap();
    generate_artifacts(
        &view,
        None,
        dir.path(),
        &ArtifactOptions {
            cable_schedule: true,
            labels: true,
            ..no_options()
        },
    )
    .unwrap();
    let schedule = dir.path().join("cable_schedule.csv");
    assert_eq!(
        support::csv_header(&schedule),
        [
            "cable_id",
            "a_device",
            "a_port",
            "b_device",
            "b_port",
            "connector_a",
            "connector_b",
            "strands",
            "length_m",
            "medium",
            "a_label",
            "b_label",
            "a_rack",
            "a_u",
            "b_rack",
            "b_u",
            "a_faceplate",
            "b_faceplate",
        ]
    );
    let labels = support::csv_maps(&dir.path().join("cable_labels.csv"));
    let label = |id: &str, end: &str| {
        labels
            .iter()
            .find(|row| row["kind"] == "cable" && row["id"] == id && row["end"] == end)
            .unwrap_or_else(|| panic!("label {id} {end}: {labels:?}"))["label"]
            .clone()
    };
    let rows = support::csv_maps(&schedule);
    assert_eq!(rows.len(), 2, "{rows:?}");
    let placement = |device: &str| {
        view.get().device_rack_placements[device]
            .start_u
            .to_string()
    };
    // Inside a rack the cables get rack-scoped minted ids, so rows are found
    // by their compute end: node0 is on the fiber link, node1 on the DAC.
    for (node, medium) in [("dc.node0", "fiber"), ("dc.node1", "copper")] {
        let row = rows
            .iter()
            .find(|row| row["a_device"] == node || row["b_device"] == node)
            .unwrap_or_else(|| panic!("{node}: {rows:?}"));
        let id = row["cable_id"].as_str();
        assert_eq!(row["medium"], medium, "{row:?}");
        assert_eq!(row["a_label"], label(id, "a"), "{row:?}");
        assert_eq!(row["b_label"], label(id, "b"), "{row:?}");
        assert_eq!(row["a_rack"], "dc.rack0", "{row:?}");
        assert_eq!(row["b_rack"], "dc.rack0", "{row:?}");
        assert_eq!(row["a_u"], placement(&row["a_device"]), "{row:?}");
        assert_eq!(row["b_u"], placement(&row["b_device"]), "{row:?}");
    }
    let u_cells: std::collections::BTreeSet<String> = rows
        .iter()
        .flat_map(|row| [row["a_u"].clone(), row["b_u"].clone()])
        .collect();
    assert_eq!(u_cells, ["1", "3", "5"].map(String::from).into());
}

#[test]
fn rt_arch_037_schedule_declares_a_versioned_projection_only_contract() {
    let view = trusted(mixed_media_fabric());
    let dir = tempfile::tempdir().unwrap();
    generate_artifacts(
        &view,
        None,
        dir.path(),
        &ArtifactOptions {
            cable_schedule: true,
            bom: false,
            labels: false,
            face_sheets: false,
            work_orders: false,
        },
    )
    .unwrap();
    let manifest = manifest(dir.path());
    let entry = manifest["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["relative_path"] == "cable_schedule.csv")
        .expect("schedule entry");
    assert_eq!(
        entry["schema_kind"],
        fabric_artifacts::CABLE_SCHEDULE_SCHEMA_KIND
    );
    assert_eq!(entry["exact_import"], false);
}

/// Three other spellings of one `computwin.X.v1` identity: another version,
/// the old product prefix, and the empty string.
fn other_spellings(accepted: &str) -> [String; 3] {
    [
        accepted.replace(".v1", ".v2"),
        accepted.replace("computwin.", "racktwin."),
        String::new(),
    ]
}

/// A set holding every artifact family and every input the manifest names
/// (the cable-assembly schedule needs an assembly design and is covered in
/// `cable_assembly_membership_schedule.rs`).
fn set_with_every_family(root: &Path) {
    use fabric_artifacts::{
        classify_plan_drift_against_expected, CallerArtifactFile, PlannedChangeClassification,
        EGRESS_AUTHORITY_SCHEMA_KIND,
    };
    use fabric_reconcile::delta::StructuralDelta;
    let view = trusted(mixed_media_fabric());
    let validated = plan();
    let classification = PlannedChangeClassification {
        expected: None,
        change_id: "chg-head".into(),
        classification: classify_plan_drift_against_expected(
            validated.plan(),
            &StructuralDelta::default(),
            None,
        ),
    };
    let resolve = priced("1.00");
    generate_artifact_set(
        ArtifactSetRequest {
            view: &view,
            plan: Some(&validated),
            classification: Some(&classification),
            options: &all_options(),
            pricing: Some(PricingInput {
                resolve: &resolve,
                catalog_digest: sha256(b"price-list"),
                catalog_media_type: "text/csv".into(),
            }),
            caller_files: vec![CallerArtifactFile {
                relative_path: "authority.json".into(),
                schema_kind: EGRESS_AUTHORITY_SCHEMA_KIND.into(),
                bytes: br#"{"authority":"diagnostic"}"#.to_vec(),
            }],
        },
        root,
    )
    .expect("a set in every family");
}

/// One test per format family: the `v1` identity is verified and any other
/// identity is rejected with the common message
/// (`unsupported {what} format: found {found}, accepted {accepted}`).
#[test]
fn artifact_set_format_identities_v1_are_verified_and_any_other_is_rejected() {
    use fabric_artifacts::{
        ARTIFACT_OPTIONS_INPUT_KIND, ARTIFACT_RELATIVE_PATH_ENCODING, ARTIFACT_SET_MANIFEST_FORMAT,
        BOM_SCHEMA_KIND, CABLE_LABELS_SCHEMA_KIND, CABLE_SCHEDULE_SCHEMA_KIND,
        CALLER_RENDERED_FILE_INPUT_KIND, COSTED_BOM_SCHEMA_KIND, CURRENCY_SEMANTICS_INPUT_KIND,
        DRIFT_CLASSIFICATION_INPUT_KIND, EGRESS_AUTHORITY_SCHEMA_KIND,
        PANEL_FACE_SHEET_SCHEMA_KIND, PRICE_CATALOG_INPUT_KIND,
        VALIDATED_MATERIALIZED_BOM_SCHEMA_KIND, WORK_ORDERS_SCHEMA_KIND,
    };
    use fabric_model::money::{
        CURRENCY_REGISTRY_VERSION, MONEY_ROUNDING_POLICY, MONEY_TEXT_FORMAT,
    };
    let dir = tempfile::tempdir().unwrap();
    set_with_every_family(dir.path());
    verify(dir.path()).expect("a set in every v1 format verifies");
    let pristine = std::fs::read(dir.path().join(SET_MANIFEST)).unwrap();
    let restore = || std::fs::write(dir.path().join(SET_MANIFEST), &pristine).unwrap();
    let published = manifest(dir.path());

    // Every identity names version 1 of a computwin format.
    for identity in [
        ARTIFACT_SET_MANIFEST_FORMAT,
        ARTIFACT_RELATIVE_PATH_ENCODING,
        BOM_SCHEMA_KIND,
        CABLE_LABELS_SCHEMA_KIND,
        CABLE_SCHEDULE_SCHEMA_KIND,
        COSTED_BOM_SCHEMA_KIND,
        EGRESS_AUTHORITY_SCHEMA_KIND,
        PANEL_FACE_SHEET_SCHEMA_KIND,
        VALIDATED_MATERIALIZED_BOM_SCHEMA_KIND,
        WORK_ORDERS_SCHEMA_KIND,
        ARTIFACT_OPTIONS_INPUT_KIND,
        CALLER_RENDERED_FILE_INPUT_KIND,
        CURRENCY_SEMANTICS_INPUT_KIND,
        DRIFT_CLASSIFICATION_INPUT_KIND,
        PRICE_CATALOG_INPUT_KIND,
        CURRENCY_REGISTRY_VERSION,
        MONEY_ROUNDING_POLICY,
        MONEY_TEXT_FORMAT,
    ] {
        assert!(
            identity.starts_with("computwin.") && identity.ends_with(".v1"),
            "{identity}"
        );
    }

    // Manifest-level identities.
    for (field, what, accepted) in [
        (
            "manifest_format",
            "artifact set manifest",
            ARTIFACT_SET_MANIFEST_FORMAT,
        ),
        (
            "path_encoding",
            "artifact set path encoding",
            ARTIFACT_RELATIVE_PATH_ENCODING,
        ),
    ] {
        assert_eq!(published[field], accepted);
        for other in other_spellings(accepted) {
            rewrite_manifest(dir.path(), |value| value[field] = other.clone().into());
            assert_rejected(
                dir.path(),
                &format!("unsupported {what} format: found {other}, accepted {accepted}"),
            );
            restore();
        }
    }

    // Entry schema kinds, one fixed path per family.
    for (path, accepted) in [
        ("cable_schedule.csv", CABLE_SCHEDULE_SCHEMA_KIND),
        ("cable_labels.csv", CABLE_LABELS_SCHEMA_KIND),
        ("bom.csv", BOM_SCHEMA_KIND),
        (
            "validated_materialized_bom.csv",
            VALIDATED_MATERIALIZED_BOM_SCHEMA_KIND,
        ),
        (
            "validated_materialized_bom.receipt.json",
            "computwin.artifact-receipt.v1",
        ),
        ("work_orders.csv", WORK_ORDERS_SCHEMA_KIND),
        ("costed_bom.csv", COSTED_BOM_SCHEMA_KIND),
        ("authority.json", EGRESS_AUTHORITY_SCHEMA_KIND),
        (
            "panels/manifest.v1.json",
            "computwin.panel-face-sheet-manifest.v1",
        ),
    ] {
        let entry_kind = |value: &serde_json::Value| {
            value["entries"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["relative_path"] == path)
                .unwrap_or_else(|| panic!("{path} entry"))["schema_kind"]
                .clone()
        };
        assert_eq!(entry_kind(&published), accepted, "{path}");
        for other in other_spellings(accepted) {
            rewrite_manifest(dir.path(), |value| {
                value["entries"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|entry| entry["relative_path"] == path)
                    .unwrap()["schema_kind"] = other.clone().into();
            });
            // `cable_schedule.csv` is written by a plain set and by a
            // manufacturing set; the message names every kind the path accepts.
            assert_rejected(
                dir.path(),
                &format!("unsupported artifact {path} format: found {other}, accepted "),
            );
            assert_rejected(dir.path(), accepted);
            restore();
        }
    }

    // A face sheet itself: a panel fabric emits sheets, the mixed fabric none.
    let panels = tempfile::tempdir().unwrap();
    generate_artifacts(
        &trusted(panel_fabric(&["panel-a"])),
        None,
        panels.path(),
        &ArtifactOptions {
            face_sheets: true,
            ..no_options()
        },
    )
    .expect("a set with a panel face sheet");
    let sheet = manifest(panels.path())["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["relative_path"].as_str().unwrap().to_owned())
        .find(|path| path.starts_with("panels/panel-id-v1-sha256-"))
        .expect("a panel face sheet");
    for other in other_spellings(PANEL_FACE_SHEET_SCHEMA_KIND) {
        rewrite_manifest(panels.path(), |value| {
            value["entries"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|entry| entry["relative_path"] == sheet.as_str())
                .unwrap()["schema_kind"] = other.clone().into();
        });
        assert_rejected(
            panels.path(),
            &format!(
                "unsupported artifact {sheet} format: found {other}, accepted \
                 {PANEL_FACE_SHEET_SCHEMA_KIND}"
            ),
        );
    }

    // Input kinds.
    for (input, what, accepted) in [
        (
            "materialized_view",
            "materialized-view receipt input",
            "computwin.validated-materialized-view-receipt.v1",
        ),
        (
            "artifact_options",
            "artifact-options input",
            ARTIFACT_OPTIONS_INPUT_KIND,
        ),
        (
            "reconcile_plan",
            "reconcile-plan input",
            "computwin.reconcile-plan-document.v1",
        ),
        (
            "drift_classification",
            "drift-classification input",
            DRIFT_CLASSIFICATION_INPUT_KIND,
        ),
        (
            "pricing_catalog",
            "price-catalog input",
            PRICE_CATALOG_INPUT_KIND,
        ),
        (
            "currency_semantics",
            "currency-semantics input",
            CURRENCY_SEMANTICS_INPUT_KIND,
        ),
        (
            "caller_metadata",
            "caller-rendered file input",
            CALLER_RENDERED_FILE_INPUT_KIND,
        ),
    ] {
        assert_eq!(published["inputs"][input]["kind"], accepted, "{input}");
        for other in other_spellings(accepted) {
            rewrite_manifest(dir.path(), |value| {
                value["inputs"][input]["kind"] = other.clone().into();
            });
            assert_rejected(
                dir.path(),
                &format!("unsupported {what} format: found {other}, accepted {accepted}"),
            );
            restore();
        }
    }

    // Money semantics named by the currency-semantics input value.
    let semantics = &published["inputs"]["currency_semantics"]["value"];
    for (field, what, accepted) in [
        ("registry", "currency registry", CURRENCY_REGISTRY_VERSION),
        ("rounding", "money rounding policy", MONEY_ROUNDING_POLICY),
        ("text_format", "money text", MONEY_TEXT_FORMAT),
    ] {
        assert_eq!(semantics[field], accepted, "{field}");
        for other in other_spellings(accepted) {
            rewrite_manifest(dir.path(), |value| {
                let input = &mut value["inputs"]["currency_semantics"];
                input["value"][field] = other.clone().into();
                let bytes = serde_json::to_vec(&input["value"]).unwrap();
                input["digest"] = sha256(&bytes).into();
            });
            assert_rejected(
                dir.path(),
                &format!("unsupported {what} format: found {other}, accepted {accepted}"),
            );
            restore();
        }
    }
    verify(dir.path()).expect("the restored manifest verifies");
}

/// RT-ARCH-040 architecture guard: production artifact code may build output
/// paths only from fixed names, the versioned panel filename encoder, or
/// manifest relative paths that passed the path grammar. Any new path join
/// (for example `.join(&panel.id)`) fails here until it is reviewed.
#[test]
fn rt_arch_040_artifact_paths_never_interpolate_opaque_identities() {
    let allowed = [
        // lib.rs: fixed names and the encoded panel filename.
        "\"validated_materialized_bom.receipt.json\"",
        "&sheet.file_name",
        "ARTIFACT_NAME",
        "ARTIFACT_TEMP_NAME",
        "BACKUP_NAME",
        "PANELS_NAME",
        "RECEIPT_NAME",
        "RECEIPT_TEMP_NAME",
        "STAGED_NAME",
        "name",
        "retired_name",
        // lib.rs preflight_panel_face_sheets (RT-ARCH-771): the fixed panel
        // manifest name, prior names that validate_prior_panel_inventory
        // proved are owned by the prior panel manifest, and the two fixed
        // reserved staging names.
        "PANEL_FACE_SHEET_MANIFEST_NAME",
        "&file_name",
        "reserved",
        // artifact_set.rs: grammar-checked manifest paths and fixed names.
        "\"/\"",
        "\"panels\"",
        "&entry.relative_path",
        "&file.entry.relative_path",
        "ARTIFACT_SET_MANIFEST_NAME",
        "format!(\".{relative_path}.computwin-set-v1.tmp\")",
        "relative_path",
    ];
    let join = regex_lite_joins;
    for (file, source) in [
        ("lib.rs", include_str!("../src/lib.rs")),
        ("artifact_set.rs", include_str!("../src/artifact_set.rs")),
    ] {
        let production = source
            .find("#[cfg(test)]\nmod tests")
            .map_or(source, |index| &source[..index]);
        for argument in join(production) {
            assert!(
                allowed.contains(&argument.as_str()),
                "{file}: unreviewed artifact path join `.join({argument})`"
            );
            for identity in ["panel.id", "panel_id", "cable.id", "device", "port"] {
                assert!(
                    !argument.contains(identity),
                    "{file}: opaque identity interpolated into a path: `.join({argument})`"
                );
            }
        }
        assert!(
            !production.contains("format!(\"{}.csv\""),
            "{file}: identity-shaped filename formatting"
        );
    }
}

/// Extract `.join(<arg>)` arguments with one level of nested parentheses.
fn regex_lite_joins(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = source;
    while let Some(index) = rest.find(".join(") {
        rest = &rest[index + ".join(".len()..];
        let mut depth = 1usize;
        let mut end = 0usize;
        for (offset, character) in rest.char_indices() {
            match character {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = offset;
                        break;
                    }
                }
                _ => {}
            }
        }
        out.push(rest[..end].trim().to_string());
    }
    out
}

#[test]
fn rt_arch_040_set_manifest_maps_hostile_panel_identities_to_encoded_paths() {
    let hostile = [
        "../escape",
        "/abs/panel",
        "a\\b/c",
        "CON",
        "Panel",
        "panel",
        "caf\u{e9}",
        "cafe\u{301}",
        "%2e%2e",
    ];
    let view = trusted(panel_fabric(&hostile));
    let dir = tempfile::tempdir().unwrap();
    generate_artifacts(
        &view,
        None,
        dir.path(),
        &ArtifactOptions {
            face_sheets: true,
            ..no_options()
        },
    )
    .expect("hostile identities publish under encoded names");
    let verified = verify(dir.path()).expect("set verifies");
    let mut subjects = verified
        .entries
        .iter()
        .filter_map(|entry| {
            entry
                .subject_id
                .clone()
                .map(|id| (id, entry.relative_path.clone()))
        })
        .collect::<Vec<_>>();
    subjects.sort();
    let mut expected = hostile.iter().map(|id| id.to_string()).collect::<Vec<_>>();
    expected.sort();
    assert_eq!(
        subjects
            .iter()
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>(),
        expected,
        "each opaque identity maps to exactly one entry"
    );
    let paths = subjects
        .iter()
        .map(|(_, path)| path.clone())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(paths.len(), hostile.len(), "injective path mapping");
    for path in &paths {
        let name = path
            .strip_prefix("panels/panel-id-v1-sha256-")
            .expect("encoded");
        assert_eq!(name.len(), 64 + ".csv".len(), "{path}");
    }
    // Nothing escaped the output root.
    assert!(files_on_disk(dir.path())
        .keys()
        .all(|path| path == SET_MANIFEST || path.starts_with("panels/")));

    // A manifest that rebinds a path to a different identity is rejected.
    rewrite_manifest(dir.path(), |value| {
        let entries = value["entries"].as_array_mut().unwrap();
        let entry = entries
            .iter_mut()
            .find(|entry| entry["subject_id"] == "Panel")
            .unwrap();
        entry["subject_id"] = "panel".into();
    });
    assert_rejected(dir.path(), "does not encode subject_id");
}

#[test]
fn an_artifact_set_in_another_manifest_format_is_rejected_and_preserved() {
    let dir = tempfile::tempdir().unwrap();
    let view = trusted(mixed_media_fabric());
    let schedule_only = ArtifactOptions {
        cable_schedule: true,
        ..no_options()
    };
    generate_artifacts(&view, None, dir.path(), &schedule_only).unwrap();
    for other in [
        "computwin.artifact-set-manifest.v2",
        "racktwin.artifact-set-manifest.v1",
    ] {
        let current = dir.path().join(SET_MANIFEST);
        let pristine = std::fs::read(&current).unwrap();
        let mut manifest: serde_json::Value = serde_json::from_slice(&pristine).unwrap();
        assert_eq!(
            manifest["manifest_format"],
            "computwin.artifact-set-manifest.v1"
        );
        manifest["manifest_format"] = other.into();
        std::fs::write(&current, serde_json::to_vec_pretty(&manifest).unwrap()).unwrap();
        assert_rejected(
            dir.path(),
            &format!(
                "unsupported artifact set manifest format: found {other}, accepted \
                 computwin.artifact-set-manifest.v1"
            ),
        );
        let before = files_on_disk(dir.path());
        for options in [
            all_options(),
            ArtifactOptions {
                cable_schedule: true,
                ..no_options()
            },
        ] {
            assert!(generate_artifacts(&view, Some(&plan()), dir.path(), &options).is_err());
            assert_eq!(
                files_on_disk(dir.path()),
                before,
                "a set in another format must remain untouched"
            );
        }
        std::fs::write(&current, pristine).unwrap();
    }
}

#[test]
fn a_standalone_bom_receipt_in_another_format_is_preserved_before_set_publication() {
    let dir = tempfile::tempdir().unwrap();
    let view = trusted(mixed_media_fabric());
    generate_validated_materialized_bom(&view, dir.path()).unwrap();
    let path = dir.path().join("validated_materialized_bom.receipt.json");
    let mut receipt: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    receipt["receipt_format"] = "racktwin.artifact-receipt.v1".into();
    std::fs::write(path, serde_json::to_vec(&receipt).unwrap()).unwrap();
    let before = files_on_disk(dir.path());
    for options in [
        all_options(),
        ArtifactOptions {
            cable_schedule: true,
            ..no_options()
        },
    ] {
        assert!(generate_artifacts(&view, Some(&plan()), dir.path(), &options).is_err());
        assert_eq!(files_on_disk(dir.path()), before);
    }
}

#[test]
fn a_panel_inventory_in_another_manifest_format_is_preserved_before_mixed_publication() {
    let dir = tempfile::tempdir().unwrap();
    let view = trusted(mixed_media_fabric());
    let schedule_only = ArtifactOptions {
        cable_schedule: true,
        ..no_options()
    };
    generate_artifacts(&view, None, dir.path(), &schedule_only).unwrap();
    let panels = dir.path().join("panels");
    std::fs::create_dir(&panels).unwrap();
    let filename =
        "panel-id-v1-sha256-661cf70f68b1944e5633b2712f9e93836e6dbd7e9acdacb7aa24a0acd1273160.csv";
    let bytes = b"panel,face\npanel-a,front\n";
    std::fs::write(panels.join(filename), bytes).unwrap();
    let manifest = serde_json::json!({
        "manifest_format": "racktwin.panel-face-sheet-manifest.v1",
        "filename_encoding": "computwin.panel-face-sheet-filename.v1",
        "entries": [{"panel_id":"panel-a", "relative_path":format!("panels/{filename}"), "artifact_media_type":"text/csv", "artifact_digest":sha256(bytes), "artifact_size_bytes":bytes.len()}]
    });
    std::fs::write(
        panels.join("manifest.v1.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let before = files_on_disk(dir.path());
    let error = generate_artifacts(&view, Some(&plan()), dir.path(), &all_options())
        .expect_err("a foreign panel inventory must be rejected");
    assert!(
        format!("{error:#}").contains(
            "unsupported panel face-sheet manifest format: found \
             racktwin.panel-face-sheet-manifest.v1, accepted \
             computwin.panel-face-sheet-manifest.v1"
        ),
        "{error:#}"
    );
    assert_eq!(
        files_on_disk(dir.path()),
        before,
        "rejection must precede all publication writes"
    );
}

/// Every desired link of `plan()` as one HEAD-change addition, so every
/// Missing diff is the change's rollout.
fn planned_rollout(change_id: &str) -> fabric_artifacts::PlannedChangeClassification {
    use fabric_reconcile::Diff;
    let validated = plan();
    let links_added = validated
        .plan()
        .diffs
        .iter()
        .map(|diff| match diff {
            Diff::Missing {
                desired_src,
                desired_dst,
                ..
            } => (desired_src.clone(), desired_dst.clone()),
            other => panic!("plan() has only Missing diffs: {other:?}"),
        })
        .collect();
    fabric_artifacts::PlannedChangeClassification {
        expected: None,
        change_id: change_id.into(),
        classification: fabric_artifacts::classify_plan_drift_against_expected(
            validated.plan(),
            &fabric_reconcile::delta::StructuralDelta {
                links_added,
                links_removed: Vec::new(),
                links_changed: Vec::new(),
                ..Default::default()
            },
            None,
        ),
    }
}

fn work_order_set(root: &Path, planned: &fabric_artifacts::PlannedChangeClassification) {
    fabric_artifacts::generate_artifacts_with_drift_classification(
        &trusted(mixed_media_fabric()),
        Some(&plan()),
        Some(planned),
        root,
        &ArtifactOptions {
            work_orders: true,
            ..no_options()
        },
    )
    .expect("work-order set");
}

#[test]
fn drift_classification_binding_covers_the_planned_change_id() {
    let a = tempfile::tempdir().unwrap();
    let b = tempfile::tempdir().unwrap();
    let planned_a = planned_rollout("chg-a");
    work_order_set(a.path(), &planned_a);
    work_order_set(b.path(), &planned_rollout("chg-b"));
    let digest = |root: &Path| {
        manifest(root)["inputs"]["drift_classification"]["digest"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    assert_ne!(digest(a.path()), digest(b.path()));
    assert_ne!(
        std::fs::read(a.path().join("work_orders.csv")).unwrap(),
        std::fs::read(b.path().join("work_orders.csv")).unwrap()
    );
    let independent = sha256(
        &serde_json::to_vec(&serde_json::json!({
            "change_id": "chg-a",
            "classification": planned_a.classification,
        }))
        .unwrap(),
    );
    assert_eq!(digest(a.path()), independent);
    assert_eq!(
        fabric_artifacts::drift_classification_digest(&planned_a).unwrap(),
        independent
    );
    verify(a.path()).expect("labeled set verifies");
}

#[test]
fn planned_change_rollout_is_written_to_the_set_work_orders() {
    let dir = tempfile::tempdir().unwrap();
    let planned = planned_rollout("chg-head");
    work_order_set(dir.path(), &planned);
    let missing = plan().plan().summary.missing;
    assert!(missing > 0);
    let text = std::fs::read_to_string(dir.path().join("work_orders.csv")).unwrap();
    let rows: Vec<&str> = text.lines().skip(1).collect();
    assert_eq!(rows.len(), missing, "{text}");
    for row in rows {
        let cells: Vec<&str> = row.split(',').collect();
        assert_eq!(
            cells[1..5],
            ["INSTALL", "high", "planned_change", "chg-head"],
            "{row}"
        );
    }
    let entry = manifest(dir.path())["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["relative_path"] == "work_orders.csv")
        .cloned()
        .expect("work-order entry");
    assert!(
        entry["inputs"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!("drift_classification")),
        "{entry}"
    );
}

/// An approved plan whose observation is the desired fixture itself, so it
/// has no diffs.
fn zero_diff_plan() -> ValidatedReconcilePlan {
    let desired = mixed_media_fabric();
    let at = chrono::DateTime::from_timestamp(1_760_000_000, 0).unwrap();
    let mut evidence = fabric_reconcile::Evidence::import_now("desired fixture");
    evidence.last_seen = at;
    let mut observed = fabric_reconcile::fabric_to_observed(&desired, evidence).unwrap();
    observed.gathered_at = at;
    let inputs = CurrentPlanInputs {
        desired: fabric_reconcile::receipt::DesiredInput::Flat(&desired),
        desired_digest: DesiredStateDigest(Sha256Digest::of(b"mixed-media desired fixture")),
        observed: &observed,
    };
    let policy = ReconcilePolicy {
        lens: Lens::Mixed,
        link_scope: ReconcileLinkScope::All,
        stale_days: 90,
    };
    ReconcilePlanDocument::mint(&inputs, policy, at)
        .unwrap()
        .approve("operator", at)
        .unwrap()
        .validate_operational(&inputs)
        .expect("approved fresh plan")
}

#[test]
fn set_outcome_reports_why_requested_work_orders_were_not_written() {
    let view = trusted(mixed_media_fabric());
    let generate = |plan: Option<&ValidatedReconcilePlan>| {
        let dir = tempfile::tempdir().unwrap();
        let outcome = generate_artifact_set(
            ArtifactSetRequest {
                view: &view,
                plan,
                classification: None,
                options: &all_options(),
                pricing: None,
                caller_files: Vec::new(),
            },
            dir.path(),
        )
        .unwrap();
        (outcome, manifest(dir.path()))
    };

    let (outcome, _) = generate(None);
    assert_eq!(
        outcome.work_orders_not_written,
        Some("no approved reconciliation plan was supplied")
    );
    assert!(
        !outcome.formats.contains(&"work_orders"),
        "{:?}",
        outcome.formats
    );

    let quiet = zero_diff_plan();
    assert!(quiet.plan().diffs.is_empty(), "{:?}", quiet.plan().diffs);
    let (outcome, stored) = generate(Some(&quiet));
    assert_eq!(
        outcome.work_orders_not_written,
        Some("the reconciliation plan has no diffs")
    );
    assert!(
        !outcome.formats.contains(&"work_orders"),
        "{:?}",
        outcome.formats
    );
    assert_eq!(
        stored["inputs"]["reconcile_plan"]["digest"],
        reconcile_plan_digest(&quiet).unwrap()
    );

    let (outcome, _) = generate(Some(&plan()));
    assert_eq!(outcome.work_orders_not_written, None);
    assert!(
        outcome.formats.contains(&"work_orders"),
        "{:?}",
        outcome.formats
    );
}

// ---------------------------------------------------------------------------
// RT-ARCH-767: stale bound inputs are reported apart from tampering, and
// sets that requested work orders are compared exactly, absence included.
// ---------------------------------------------------------------------------

fn stale_inputs(error: &anyhow::Error) -> Vec<fabric_artifacts::StaleInput> {
    error
        .downcast_ref::<fabric_artifacts::StaleArtifactSet>()
        .unwrap_or_else(|| panic!("expected a stale set, got: {error:#}"))
        .stale
        .clone()
}

fn work_order_expectations(
    plan_digest: Option<String>,
    drift_classification_digest: Option<String>,
) -> ArtifactSetExpectations {
    ArtifactSetExpectations {
        work_order_inputs: Some(fabric_artifacts::WorkOrderInputs {
            plan_digest,
            drift_classification_digest,
        }),
        ..Default::default()
    }
}

#[test]
fn stale_inputs_are_reported_apart_from_tampering() {
    let dir = tempfile::tempdir().unwrap();
    full_set(dir.path());
    let other = upstream_receipt_digest(&trusted(panel_fabric(&["p0"]))).unwrap();
    let expectations = ArtifactSetExpectations {
        upstream_receipt_digest: Some(other.clone()),
        ..Default::default()
    };
    let error = verify_artifact_set(dir.path(), &expectations).expect_err("stale view");
    let bound = manifest(dir.path())["inputs"]["materialized_view"]["digest"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        stale_inputs(&error),
        [fabric_artifacts::StaleInput {
            input: "materialized_view".into(),
            bound: Some(bound),
            expected: Some(other),
        }]
    );
    assert!(format!("{error:#}").contains("is stale"), "{error:#}");

    let schedule = dir.path().join("cable_schedule.csv");
    let mut bytes = std::fs::read(&schedule).unwrap();
    let last = bytes.len() - 2;
    bytes[last] ^= 0x01;
    std::fs::write(&schedule, bytes).unwrap();
    let error = verify_artifact_set(dir.path(), &expectations).expect_err("tampered");
    assert!(
        error
            .downcast_ref::<fabric_artifacts::StaleArtifactSet>()
            .is_none(),
        "{error:#}"
    );
    assert!(
        format!("{error:#}").contains("cable_schedule.csv"),
        "{error:#}"
    );
}

#[test]
fn work_order_inputs_must_match_exactly_when_work_orders_were_requested() {
    let plan_digest = reconcile_plan_digest(&plan()).unwrap();
    let full = tempfile::tempdir().unwrap();
    full_set(full.path());

    // (a) No current plan, but the set bound one.
    let error = verify_artifact_set(full.path(), &work_order_expectations(None, None))
        .expect_err("plan absent now");
    assert_eq!(
        stale_inputs(&error),
        [fabric_artifacts::StaleInput {
            input: "reconcile_plan".into(),
            bound: Some(plan_digest.clone()),
            expected: None,
        }]
    );
    // (b) The same plan and, like the set, no classification.
    verify_artifact_set(
        full.path(),
        &work_order_expectations(Some(plan_digest.clone()), None),
    )
    .expect("exact work-order inputs");
    // (c) A classification exists now; the set bound none.
    let classification = format!("sha256:{}", "0".repeat(64));
    let error = verify_artifact_set(
        full.path(),
        &work_order_expectations(Some(plan_digest.clone()), Some(classification.clone())),
    )
    .expect_err("classification due");
    assert_eq!(
        stale_inputs(&error),
        [fabric_artifacts::StaleInput {
            input: "drift_classification".into(),
            bound: None,
            expected: Some(classification),
        }]
    );
    // (d) A set that did not request work orders ignores the plan.
    let schedule_only = tempfile::tempdir().unwrap();
    generate_artifacts(
        &trusted(mixed_media_fabric()),
        Some(&plan()),
        schedule_only.path(),
        &ArtifactOptions {
            cable_schedule: true,
            ..no_options()
        },
    )
    .unwrap();
    verify_artifact_set(
        schedule_only.path(),
        &work_order_expectations(Some(plan_digest.clone()), None),
    )
    .expect("work orders were not requested");
    // (e) Work orders requested without a plan; a plan exists now.
    let unplanned = tempfile::tempdir().unwrap();
    generate_artifacts(
        &trusted(mixed_media_fabric()),
        None,
        unplanned.path(),
        &all_options(),
    )
    .unwrap();
    let error = verify_artifact_set(
        unplanned.path(),
        &work_order_expectations(Some(plan_digest.clone()), None),
    )
    .expect_err("work orders due");
    assert_eq!(
        stale_inputs(&error),
        [fabric_artifacts::StaleInput {
            input: "reconcile_plan".into(),
            bound: None,
            expected: Some(plan_digest),
        }]
    );
}

// ---------------------------------------------------------------------------
// RT-ARCH-771: prepare (render in memory) and commit (write) are separate, so
// a dry-run can list exactly the files a run writes and refuse what it refuses.
// ---------------------------------------------------------------------------

fn mtimes(root: &Path) -> BTreeMap<String, std::time::SystemTime> {
    files_on_disk(root)
        .into_keys()
        .map(|name| {
            let modified = std::fs::metadata(root.join(&name))
                .unwrap()
                .modified()
                .unwrap();
            (name, modified)
        })
        .collect()
}

#[test]
fn prepared_set_names_exactly_the_files_commit_writes() {
    let view = trusted(mixed_media_fabric());
    let plan = plan();
    for options in [
        all_options(),
        ArtifactOptions {
            bom: true,
            ..no_options()
        },
    ] {
        let prepared = prepare_artifact_set(ArtifactSetRequest {
            view: &view,
            plan: Some(&plan),
            classification: None,
            options: &options,
            pricing: None,
            caller_files: Vec::new(),
        })
        .unwrap();
        let listed = prepared
            .relative_paths()
            .into_iter()
            .collect::<std::collections::BTreeSet<_>>();
        let manifest_digest = prepared.manifest_digest().to_owned();
        let plan_digest = prepared.plan_digest().map(str::to_owned);
        let dir = tempfile::tempdir().unwrap();
        prepared.preflight(dir.path()).unwrap();
        assert!(
            files_on_disk(dir.path()).is_empty(),
            "preflight writes nothing"
        );
        let outcome = prepared.commit(dir.path()).unwrap();
        assert_eq!(
            listed,
            files_on_disk(dir.path()).into_keys().collect(),
            "listed paths are exactly the written files"
        );
        assert!(listed.contains(SET_MANIFEST));
        assert_eq!(outcome.manifest_digest, manifest_digest);
        assert_eq!(outcome.plan_digest, plan_digest);
        assert_eq!(
            sha256(&std::fs::read(dir.path().join(SET_MANIFEST)).unwrap()),
            manifest_digest
        );
    }
}

#[test]
fn preflight_refuses_what_commit_refuses_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    full_set(dir.path());
    let view = trusted(mixed_media_fabric());
    let schedule_only = ArtifactOptions {
        cable_schedule: true,
        ..no_options()
    };
    let request = || ArtifactSetRequest {
        view: &view,
        plan: None,
        classification: None,
        options: &schedule_only,
        pricing: None,
        caller_files: Vec::new(),
    };
    std::fs::write(dir.path().join("bom.csv"), b"edited by operator\n").unwrap();
    let before = files_on_disk(dir.path());
    let times = mtimes(dir.path());
    let preflight = prepare_artifact_set(request())
        .unwrap()
        .preflight(dir.path())
        .expect_err("preflight refuses an edited owned file");
    assert_eq!(
        files_on_disk(dir.path()),
        before,
        "preflight writes nothing"
    );
    assert_eq!(mtimes(dir.path()), times, "preflight touches nothing");
    let commit = prepare_artifact_set(request())
        .unwrap()
        .commit(dir.path())
        .expect_err("commit refuses an edited owned file");
    assert_eq!(format!("{preflight:#}"), format!("{commit:#}"));
    assert!(
        format!("{preflight:#}").contains("modified after its manifest"),
        "{preflight:#}"
    );
    assert_eq!(files_on_disk(dir.path()), before);

    // An edited panel face sheet is refused before any byte is written.
    let dir = tempfile::tempdir().unwrap();
    let view = trusted(panel_fabric(&["p0", "p1"]));
    let options = ArtifactOptions {
        work_orders: false,
        ..all_options()
    };
    let full = || ArtifactSetRequest {
        view: &view,
        plan: None,
        classification: None,
        options: &options,
        pricing: None,
        caller_files: Vec::new(),
    };
    prepare_artifact_set(full())
        .unwrap()
        .commit(dir.path())
        .unwrap();
    let sheet = files_on_disk(dir.path())
        .into_keys()
        .find(|name| name.starts_with("panels/") && name != "panels/manifest.v1.json")
        .expect("the fixture has a panel face sheet");
    std::fs::write(dir.path().join(&sheet), b"edited by operator\n").unwrap();
    let before = files_on_disk(dir.path());
    let preflight = prepare_artifact_set(full())
        .unwrap()
        .preflight(dir.path())
        .expect_err("preflight refuses an edited panel sheet");
    assert_eq!(files_on_disk(dir.path()), before);
    let commit = prepare_artifact_set(full())
        .unwrap()
        .commit(dir.path())
        .expect_err("commit refuses an edited panel sheet");
    assert_eq!(format!("{preflight:#}"), format!("{commit:#}"));
    assert!(
        format!("{commit:#}").contains("does not match manifest"),
        "{commit:#}"
    );
    assert_eq!(
        files_on_disk(dir.path()),
        before,
        "commit refuses before writing any byte"
    );
}
