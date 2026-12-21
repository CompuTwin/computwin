//! RT-ARCH-379: native Verilog designs earn checked certificates.
//!
//! Green: small public native examples get `computwin.native-design-certificate.v1`.
//! Forgeries: a tampered FabricDef, a tampered graph, a missing anchor and an
//! unsupported slice are each rejected by the independent checker.
use fabric_graph::{EdgeSink, FabricGraph, GraphBuilder, TopologyMetadata};
use fabric_model::{schema::NodeKind, FabricDef};
use fabric_trust::fabric_def_identity;
use fabric_trust::native_certificate::{
    check_native_design_certificate, read_native_certificate, AnchorAdmission,
    NativeCertificateError as E, NativeDesignCertificate, NATIVE_CERTIFICATE_PATH,
};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    process::{Command, Output},
};

const LEAF_SPINE: &str = "examples/designs/minimal-leaf-spine/design.v";
const PANELS: &str = "examples/designs/onboarding-structured-cabling/design.v";
const NVL72: &str = "examples/designs/nvl72-gb200/design.v";
const UNSUPPORTED: &str = "examples/designs/binary-cable-shuffle/design.v";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .current_dir(root())
        .args(args)
        .output()
        .unwrap()
}
fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// A checked build of `example`, with everything the checker re-derives from.
struct Built {
    _dir: tempfile::TempDir,
    graph_dir: PathBuf,
    model: Value,
    fabric: FabricDef,
    certificate: NativeDesignCertificate,
}
fn build_checked_dir(example: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let graph_dir = dir.path().join("out.graph");
    let out = cli(&[
        "build",
        example,
        "-o",
        graph_dir.to_str().unwrap(),
        "--require-checked",
    ]);
    assert!(out.status.success(), "{example}: {}", text(&out));
    (dir, graph_dir)
}

impl Built {
    fn admission(&self) -> AnchorAdmission {
        let anchor = &self.model["binding_anchor"];
        AnchorAdmission {
            source_digest: anchor["source_digest"].as_str().unwrap().into(),
            bindings_digest: anchor["bindings_digest"].as_str().unwrap().into(),
        }
    }
    fn graph(&self) -> FabricGraph {
        FabricGraph::open(&self.graph_dir).unwrap()
    }
    fn check(
        &self,
        certificate: &NativeDesignCertificate,
        model: &Value,
        fabric: &FabricDef,
        admitted: bool,
    ) -> Result<bool, E> {
        let admission = self.admission();
        check_native_design_certificate(
            certificate,
            model,
            fabric,
            &self.graph(),
            admitted.then_some(&admission),
        )
        .map(|outcome| outcome.anchor_admitted)
    }
    /// A forger who rehashes the certificate after editing the FabricDef.
    fn rehashed(&self, fabric: &FabricDef) -> NativeDesignCertificate {
        let mut certificate = self.certificate.clone();
        certificate.fabric_identity = fabric_def_identity(fabric).unwrap().to_string();
        certificate
    }
}

/// RT-ARCH-970: two leaves and two spines of one specification, the spines' tier set by
/// constraints. The build is checked, the saved directory is rechecked without its source, the
/// saved graph holds each instance's tier, and a stored definition whose tier no longer says what
/// its instances' rows say is refused.
const TIER_INSTANCES: &str = "tests/fixtures/verilog/switch-tier-instances/design.json";

#[test]
fn a_per_instance_switch_tier_is_checked_and_saved() {
    use fabric_engine::model_store::{self, Seal};
    let (_dir, graph_dir) = build_checked_dir(TIER_INSTANCES);
    let database = graph_dir.join("model.sqlite");
    let seal = Seal::from_json(&std::fs::read(graph_dir.join("trust/model.sqlite.json")).unwrap())
        .unwrap();
    let stored = model_store::read_sealed(&database, &seal).unwrap();
    let loaded = stored.flat_view().unwrap();
    let mut tiers: Vec<(String, String)> = loaded
        .fabric
        .switches
        .iter()
        .map(|s| (s.path.clone(), s.tier.clone()))
        .collect();
    tiers.sort();
    let want = [
        ("leaf0", "leaf"),
        ("leaf1", "leaf"),
        ("spine0", "spine"),
        ("spine1", "spine"),
    ];
    assert_eq!(
        tiers,
        want.map(|(p, t)| (p.to_owned(), t.to_owned())).to_vec()
    );
    let out = validate_dir(&graph_dir, &["--require-checked"]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(authority_of(&out)["evidence_level"], "checked");
    // The saved graph's tier table: two switches at each tier.
    let info = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .current_dir(std::env::temp_dir())
        .args(["info", graph_dir.to_str().unwrap()])
        .output()
        .unwrap();
    let info = text(&info);
    assert!(info.contains("leaf (Leaf role): switches 2"), "{info}");
    assert!(info.contains("spine (Spine role): switches 2"), "{info}");
    // The BOM: the switch lines carry ONE specification id (split by role, as for authored
    // tiers) and sum to four pieces; the stored `#switch_tier` key is not printed.
    let workspace = tempfile::tempdir().unwrap();
    let ws = workspace.path().join("ws");
    for args in [
        vec!["design", TIER_INSTANCES, "-w", ws.to_str().unwrap()],
        vec!["artifacts", "-w", ws.to_str().unwrap(), "--bom"],
    ] {
        let out = cli(&args);
        assert!(out.status.success(), "{args:?}: {}", text(&out));
    }
    let bom = std::fs::read_to_string(ws.join("artifacts/bom.csv")).unwrap();
    let mut lines = bom.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    let column = |name: &str| header.iter().position(|h| *h == name).unwrap();
    let (category, specification, quantity) = (
        column("category"),
        column("specification"),
        column("quantity"),
    );
    let mut ids = std::collections::BTreeSet::new();
    let mut pieces = 0u32;
    for line in lines {
        // The description is quoted and holds no comma here; split on the unquoted commas.
        let mut fields = vec![String::new()];
        let mut quoted = false;
        for c in line.chars() {
            match c {
                '"' => quoted = !quoted,
                ',' if !quoted => fields.push(String::new()),
                _ => fields.last_mut().unwrap().push(c),
            }
        }
        if fields[category] == "switch" {
            ids.insert(fields[specification].clone());
            pieces += fields[quantity].parse::<u32>().unwrap();
        }
    }
    assert_eq!(ids, ["illustrative.leaf16.v1".to_owned()].into(), "{bom}");
    assert_eq!(pieces, 4, "{bom}");
    // One authored specification, two stored definitions (never one per instance).
    let specifications = &stored.bindings.specifications;
    assert_eq!(specifications.len(), 3, "{specifications:?}");
    let spine_spec = "illustrative.leaf16.v1#switch_tier=spine";
    assert_eq!(specifications[spine_spec]["switch_tier"], "spine");

    // Keep the physical graph commitment and issue a fresh integrity seal for
    // changed specification bytes. The checked certificate must reject them.
    let work = tempfile::tempdir().unwrap();
    let forged = work.path().join("forged.graph");
    copy_graph(&graph_dir, &forged);
    reseal_physical_with(&forged, &seal, |db| {
        assert_eq!(db.execute(
            "update component_specification set value=json_set(value,'$.switch_tier','core') where id=?",
            [spine_spec],
        ).unwrap(), 1);
    });
    let out = validate_dir(&forged, &["--require-checked"]);
    assert!(
        !out.status.success(),
        "forged tier accepted: {}",
        text(&out)
    );
    let diagnostic = text(&out);
    assert!(
        diagnostic.contains("component binding identity mismatch: sha256:"),
        "{diagnostic}"
    );
}

#[test]
fn small_public_native_examples_get_checked_certificates() {
    for example in [LEAF_SPINE, PANELS, NVL72] {
        let out = cli(&["validate", example, "--require-checked"]);
        let report = text(&out);
        assert!(out.status.success(), "{example}: {report}");
        assert!(
            report.contains("evidence_level=checked, policy_satisfied=true"),
            "{example}: {report}"
        );
        let (_dir, graph_dir) = build_checked_dir(example);
        let certificate = read_native_certificate(&graph_dir).unwrap();
        assert!(graph_dir.join(NATIVE_CERTIFICATE_PATH).is_file());
        assert_eq!(
            fabric_trust::native_term_certificate::is_term_certificate(&certificate),
            graph_dir.join("model.sqlite").is_file(),
        );
        let checked = validate_dir(&graph_dir, &["--require-checked"]);
        assert!(checked.status.success(), "{example}: {}", text(&checked));
        assert_eq!(authority_of(&checked)["evidence_level"], "checked");
        let authority: Value =
            serde_json::from_slice(&std::fs::read(graph_dir.join("trust/authority.json")).unwrap())
                .unwrap();
        assert_eq!(authority["evidence_level"], "checked", "{example}");
        assert_eq!(authority["policy_satisfied"], true, "{example}");
        assert!(
            fabric_trust::native_term_certificate::is_term_certificate(&certificate),
            "{example}"
        );
        let source = root().join(example);
        let anchored = validate_dir(
            &graph_dir,
            &["--require-checked", "--sources", source.to_str().unwrap()],
        );
        assert!(anchored.status.success(), "{example}: {}", text(&anchored));
        assert_eq!(authority_of(&anchored)["evidence_level"], "checked");
    }
}

#[test]
fn default_validate_stays_diagnostic_and_builds_carry_no_certificate() {
    let out = cli(&["validate", LEAF_SPINE]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("evidence_level=diagnostic_only"),
        "{}",
        text(&out)
    );
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("d.graph");
    assert!(cli(&["build", LEAF_SPINE, "-o", graph.to_str().unwrap()])
        .status
        .success());
    assert!(!graph.join(NATIVE_CERTIFICATE_PATH).exists());
}

#[test]
fn unsupported_slice_fails_closed_in_cli_and_checker() {
    let out = cli(&["validate", UNSUPPORTED, "--require-checked"]);
    assert!(!out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("outside the checked native slice"),
        "{}",
        text(&out)
    );
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("u.graph");
    let out = cli(&[
        "build",
        UNSUPPORTED,
        "-o",
        graph.to_str().unwrap(),
        "--require-checked",
    ]);
    assert!(!out.status.success());
    assert!(!graph.exists(), "a refused checked build publishes nothing");

    let built = flat_checked_oracle(LEAF_SPINE);
    let mut fabric = built.fabric.clone();
    fabric
        .dedicated_leaf_row_ordinals
        .insert("DC/row".into(), 0);
    let certificate = built.rehashed(&fabric);
    assert_eq!(
        built.check(&certificate, &built.model, &fabric, true),
        Err(E::UnsupportedSlice("dedicated_leaf_row_ordinals"))
    );
}

#[test]
fn tampered_fabricdef_is_rejected() {
    let built = flat_checked_oracle(LEAF_SPINE);
    let mut fabric = built.fabric.clone();
    fabric.name.push_str("-forged");
    assert!(matches!(
        built.check(&built.certificate, &built.model, &fabric, true),
        Err(E::FabricIdentity(_))
    ));
    // A rehashed forgery that drops a cable no longer matches the lowered graph.
    let mut fabric = built.fabric.clone();
    fabric.connections.pop();
    let certificate = built.rehashed(&fabric);
    assert!(matches!(
        built.check(&certificate, &built.model, &fabric, true),
        Err(E::Lower(_))
    ));
}

/// RT-ARCH-775: a certificate identity is parsed under its own schema before
/// it is compared, so an identity of another schema is refused naming the schema found and the
/// schema accepted even when its hex matches.
#[test]
fn another_fabric_identity_schema_in_certificate_is_rejected_by_schema() {
    let built = flat_checked_oracle(LEAF_SPINE);
    let current = built.certificate.fabric_identity.clone();
    let hex = current.rsplit(':').next().unwrap();
    let mut c = built.certificate.clone();
    c.fabric_identity = format!("computwin.fabric-def.v1:sha256:{hex}");
    match built.check(&c, &built.model, &built.fabric, true) {
        Err(E::FabricIdentity(message)) => {
            assert!(
                message.contains("accepted computwin.fabric-def-digest.v1"),
                "{message}"
            );
            assert!(!message.contains("but the model is"), "{message}");
        }
        other => panic!("expected a fabric identity refusal, got {other:?}"),
    }
}

#[test]
fn tampered_graph_is_rejected() {
    let built = flat_checked_oracle(LEAF_SPINE);
    let mut certificate = built.certificate.clone();
    certificate.graph_digest = "sha256:00".into();
    assert!(matches!(
        built.check(&certificate, &built.model, &built.fabric, true),
        Err(E::GraphDigest(_))
    ));
    // A real byte flip in a graph artifact moves the digest (or refuses to open).
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("t.graph");
    Command::new("cp")
        .args(["-R"])
        .arg(&built.graph_dir)
        .arg(&copy)
        .status()
        .unwrap();
    let victim = std::fs::read_dir(&copy)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| {
            p.is_file()
                && p.file_name().unwrap() != "model.sqlite"
                && !p.to_string_lossy().contains("receipt")
                && std::fs::metadata(p).unwrap().len() > 0
        })
        .expect("graph artifact file");
    let mut bytes = std::fs::read(&victim).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x01;
    std::fs::write(&victim, bytes).unwrap();
    match FabricGraph::open(&copy) {
        Err(_) => {}
        Ok(graph) => {
            let result = check_native_design_certificate(
                &built.certificate,
                &built.model,
                &built.fabric,
                &graph,
                Some(&built.admission()),
            );
            assert!(
                result.is_err(),
                "tampered graph file {victim:?} was certified"
            );
        }
    }
}

#[test]
fn missing_or_wrong_anchor_is_rejected() {
    let built = flat_checked_oracle(LEAF_SPINE);
    let mut model = built.model.clone();
    model.as_object_mut().unwrap().remove("binding_anchor");
    assert_eq!(
        built.check(&built.certificate, &model, &built.fabric, true),
        Err(E::MissingAnchor)
    );
    let mut model = built.model.clone();
    model["binding_anchor"]["bindings_digest"] = "sha256:forged".into();
    assert!(matches!(
        built.check(&built.certificate, &model, &built.fabric, true),
        Err(E::AnchorMismatch(_))
    ));
    // The re-elaboration disagrees with the anchor.
    let mut admission = built.admission();
    admission.source_digest = "sha256:other".into();
    assert!(matches!(
        check_native_design_certificate(
            &built.certificate,
            &built.model,
            &built.fabric,
            &built.graph(),
            Some(&admission)
        ),
        Err(E::AnchorMismatch(_))
    ));
    // No admission at all: internally consistent, but never reported as admitted.
    assert_eq!(
        built.check(&built.certificate, &built.model, &built.fabric, false),
        Ok(false)
    );
    // A tampered elaboration identity is not the persisted one.
    let mut certificate = built.certificate.clone();
    certificate.elaboration.tool_version.push('x');
    assert!(matches!(
        built.check(&certificate, &built.model, &built.fabric, true),
        Err(E::Elaboration(_))
    ));
}

#[test]
fn anchor_digest_and_encoding_forgeries_are_rejected() {
    let built = flat_checked_oracle(LEAF_SPINE);
    let mut certificate = built.certificate.clone();
    certificate.anchor.source_digest = "sha256:forged".into();
    assert!(matches!(
        built.check(&certificate, &built.model, &built.fabric, true),
        Err(E::AnchorMismatch(_))
    ));
    let mut admission = built.admission();
    admission.bindings_digest = "sha256:other".into();
    assert!(matches!(
        check_native_design_certificate(
            &built.certificate,
            &built.model,
            &built.fabric,
            &built.graph(),
            Some(&admission)
        ),
        Err(E::AnchorMismatch(_))
    ));
    // An empty elaboration identity is refused even when model and certificate agree.
    let mut model = built.model.clone();
    model["evidence"]["profile"] = "".into();
    let mut certificate = built.certificate.clone();
    certificate.elaboration.profile.clear();
    assert!(matches!(
        built.check(&certificate, &model, &built.fabric, true),
        Err(E::Elaboration(_))
    ));
    for other in [
        "racktwin.binding-anchor.v1",
        "computwin.binding-anchor.v2",
        "computwin.binding-anchor.v0",
        "",
    ] {
        let mut model = built.model.clone();
        model["binding_anchor"]["encoding"] = other.into();
        assert_eq!(
            built.check(&built.certificate, &model, &built.fabric, true),
            Err(E::MissingAnchor)
        );
    }
}

#[test]
fn certificate_format_and_lists_are_exact() {
    let built = flat_checked_oracle(LEAF_SPINE);
    assert_eq!(
        built.certificate.format,
        "computwin.native-design-certificate.v1"
    );
    assert_eq!(
        built.certificate.slice_version,
        "computwin.native-checked-slice.v1"
    );
    for other in [
        "computwin.native-design-certificate.v2",
        "racktwin.native-design-certificate.v1",
        "computwin.native-design-certificate.v0",
        "",
    ] {
        let mut c = built.certificate.clone();
        c.format = other.into();
        assert!(
            matches!(
                built.check(&c, &built.model, &built.fabric, true),
                Err(E::Format(_))
            ),
            "{other:?}"
        );
    }
    for other in [
        "computwin.native-checked-slice.v2",
        "racktwin.native-checked-slice.v1",
        "",
    ] {
        let mut c = built.certificate.clone();
        c.slice_version = other.into();
        assert!(
            matches!(
                built.check(&c, &built.model, &built.fabric, true),
                Err(E::SliceVersion(_))
            ),
            "{other:?}"
        );
    }
    let mut c = built.certificate.clone();
    c.slice_version.push('x');
    assert!(matches!(
        built.check(&c, &built.model, &built.fabric, true),
        Err(E::SliceVersion(_))
    ));
    let mut c = built.certificate.clone();
    c.diagnostic_slices.clear();
    assert_eq!(
        built.check(&c, &built.model, &built.fabric, true),
        Err(E::SliceLists)
    );
    let mut c = built.certificate.clone();
    c.checked_slices.pop();
    assert_eq!(
        built.check(&c, &built.model, &built.fabric, true),
        Err(E::SliceLists)
    );
}

#[test]
fn panel_structure_forgeries_are_rejected() {
    let built = flat_checked_oracle(PANELS);
    assert!(!built.fabric.panels.is_empty());
    for (what, edit) in [
        (
            "positions",
            Box::new(|f: &mut FabricDef| f.panels[0].positions += 1) as Box<dyn Fn(&mut FabricDef)>,
        ),
        (
            "rack",
            Box::new(|f: &mut FabricDef| f.panels[0].rack_id = "no-such-rack".into()),
        ),
        (
            "shared port",
            Box::new(|f: &mut FabricDef| {
                let port = f.panels[0].front_ports.as_ref().unwrap()[0].clone();
                f.panels[1].front_ports.as_mut().unwrap()[0] = port;
            }),
        ),
        (
            "duplicate id",
            Box::new(|f: &mut FabricDef| f.panels[1].id = f.panels[0].id.clone()),
        ),
        (
            "no face",
            Box::new(|f: &mut FabricDef| f.panels[0].back_ports = None),
        ),
    ] {
        let mut fabric = built.fabric.clone();
        edit(&mut fabric);
        let certificate = built.rehashed(&fabric);
        let result = built.check(&certificate, &built.model, &fabric, true);
        assert!(
            matches!(result, Err(E::PanelStructure(_)) | Err(E::Lower(_))),
            "{what}: {result:?}"
        );
    }
    let mut fabric = built.fabric.clone();
    fabric.panels.clear();
    let certificate = built.rehashed(&fabric);
    assert!(built
        .check(&certificate, &built.model, &fabric, true)
        .is_err());
}

#[test]
fn auxiliary_and_tier_identity_forgeries_are_rejected() {
    let nvl = flat_checked_oracle(NVL72);
    assert!(!nvl.fabric.auxiliary_switch_kinds.is_empty());
    // An NVLink tray promoted back to a fabric switch needs a tier; none exists.
    let mut fabric = nvl.fabric.clone();
    let path = fabric.auxiliary_switch_kinds.keys().next().unwrap().clone();
    fabric.auxiliary_switch_kinds.remove(&path);
    let certificate = nvl.rehashed(&fabric);
    assert!(matches!(
        nvl.check(&certificate, &nvl.model, &fabric, true),
        Err(E::TierIdentity(_)) | Err(E::Lower(_))
    ));
    // An auxiliary kind for a path that is no switch.
    let mut fabric = nvl.fabric.clone();
    fabric
        .auxiliary_switch_kinds
        .insert("no/such/switch".into(), NodeKind::NvSwitch);
    let certificate = nvl.rehashed(&fabric);
    assert!(matches!(
        nvl.check(&certificate, &nvl.model, &fabric, true),
        Err(E::TierIdentity(_)) | Err(E::Lower(_))
    ));
    // Every fabric switch marked auxiliary leaves tiers with no fabric switch.
    let ls = flat_checked_oracle(LEAF_SPINE);
    let mut fabric = ls.fabric.clone();
    for switch in &fabric.switches {
        fabric
            .auxiliary_switch_kinds
            .insert(switch.path.clone(), NodeKind::NvSwitch);
    }
    let certificate = ls.rehashed(&fabric);
    assert!(matches!(
        ls.check(&certificate, &ls.model, &fabric, true),
        Err(E::TierIdentity(_)) | Err(E::Lower(_))
    ));
}

fn lower_flat_graph(path: &Path, fabric: &FabricDef) -> Option<FabricGraph> {
    let scope = fabric_engine::native_reachability_scope_contract(fabric).ok()?;
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).ok()?;
    let metadata = TopologyMetadata {
        name: fabric.name.clone(),
        num_vertices: cardinality.num_vertices,
        estimated_edges: cardinality.num_edges,
    };
    let mut builder =
        GraphBuilder::new_with_exact_lowering_capacity(path, metadata, cardinality.num_cables)
            .ok()?;
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).ok()?;
    builder.finish().ok()?;
    FabricGraph::open(path).ok()
}

/// Build the independent flat certificate so its semantic forgery cases still
/// run when the native producer selects the checked term format.
fn flat_checked_oracle(example: &str) -> Built {
    use fabric_trust::native_certificate::{
        mint_native_design_certificate, NATIVE_ANCHOR_ENCODING,
    };
    use sha2::{Digest, Sha256};

    let source = root().join(example);
    let (_archive, seal, stored) = crate::common::build_physical_archive(&source);
    let fabric = stored.fabric().unwrap();
    let tables = stored.component_tables().unwrap();
    let bindings_bytes = serde_json::to_vec(&serde_json::json!({
        "components": tables.components,
        "component_bindings": tables.component_bindings,
        "component_specifications": tables.component_specifications,
    }))
    .unwrap();
    let bindings_digest = format!("sha256:{:x}", Sha256::digest(&bindings_bytes));
    let source_digest = seal.model_id.clone();
    let mut model = crate::common::physical_archive_document(&stored);
    model["binding_anchor"] = serde_json::json!({
        "encoding": NATIVE_ANCHOR_ENCODING,
        "source_digest": source_digest,
        "bindings_digest": bindings_digest,
    });
    model["evidence"]["profile"] = stored.producer["elaboration"]["profile"].clone();
    model["evidence"]["tool_version"] = stored.producer["elaboration"]["tool_version"].clone();
    model["constraints"] = serde_json::json!({
        "profile": stored.producer["elaboration"]["constraints_profile"].clone(),
    });
    for extra in ["hop_constraints", "service_bindings"] {
        if let Some(fact) = fabric_engine::term_graph::producer_fact(&stored, extra).unwrap() {
            model[extra] = fact;
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let graph_dir = dir.path().join("out.graph");
    let graph = lower_flat_graph(&graph_dir, &fabric).unwrap();
    let admission = AnchorAdmission {
        source_digest,
        bindings_digest,
    };
    let certificate = mint_native_design_certificate(&model, &fabric, &graph, &admission).unwrap();
    Built {
        _dir: dir,
        graph_dir,
        model,
        fabric,
        certificate,
    }
}

/// A coherent forger: lowers the forged FabricDef into a fresh graph and
/// rehashes both digests, so only the semantic checks can reject it.
fn coherent_forgery(
    built: &Built,
    fabric: &FabricDef,
) -> Option<(tempfile::TempDir, FabricGraph, NativeDesignCertificate)> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f.graph");
    let graph = lower_flat_graph(&path, fabric)?;
    let mut certificate = built.rehashed(fabric);
    certificate.graph_digest = fabric_trust::graph_artifact_digest(&graph).unwrap();
    Some((dir, graph, certificate))
}

fn check_forged(built: &Built, fabric: &FabricDef) -> Option<Result<bool, E>> {
    let (_dir, graph, certificate) = coherent_forgery(built, fabric)?;
    let admission = built.admission();
    Some(
        check_native_design_certificate(
            &certificate,
            &built.model,
            fabric,
            &graph,
            Some(&admission),
        )
        .map(|outcome| outcome.anchor_admitted),
    )
}

#[test]
fn coherent_forgeries_are_rejected_by_the_semantic_checks() {
    let built = flat_checked_oracle(LEAF_SPINE);
    // Control: a coherent rebuild of the untouched FabricDef is certified.
    assert_eq!(check_forged(&built, &built.fabric), Some(Ok(true)));
    // The lowering builder itself refuses a tier forgery (so no consistent graph exists).
    let mut ghost = built.fabric.clone();
    ghost.switches[0].tier = "ghost".into();
    assert!(check_forged(&built, &ghost).is_none());

    let panels = flat_checked_oracle(PANELS);
    let mut fabric = panels.fabric.clone();
    let endpoint = fabric.connections[0].src_path.clone();
    fabric.panels[0].front_ports.as_mut().unwrap()[0] = endpoint;
    let result = check_forged(&panels, &fabric).expect("panel terminals lower");
    assert!(matches!(result, Err(E::PanelStructure(_))), "{result:?}");
}

#[test]
fn tier_forgeries_against_the_original_graph_are_rejected() {
    let built = flat_checked_oracle(LEAF_SPINE);
    let mut renamed = built.fabric.clone();
    renamed.switch_tiers[0].name = "forged".into();
    let mut ghost = built.fabric.clone();
    ghost.switches[0].tier = "ghost".into();
    let mut unused = built.fabric.clone();
    for switch in unused.switches.iter().filter(|s| s.tier == "spine") {
        unused
            .auxiliary_switch_kinds
            .insert(switch.path.clone(), NodeKind::NvSwitch);
    }
    for (what, fabric) in [
        ("renamed tier", renamed),
        ("ghost tier", ghost),
        ("unused tier", unused),
    ] {
        let certificate = built.rehashed(&fabric);
        let result = built.check(&certificate, &built.model, &fabric, true);
        assert!(matches!(result, Err(E::Lower(_))), "{what}: {result:?}");
    }
}

fn validate_dir(dir: &Path, extra: &[&str]) -> Output {
    // Run outside the repository: the persisted directory is all validation may use.
    let mut command = Command::new(env!("CARGO_BIN_EXE_computwin"));
    command
        .current_dir(std::env::temp_dir())
        .args(["validate", dir.to_str().unwrap(), "--format", "json"])
        .args(extra);
    if !extra.contains(&"--sources") {
        command.env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys");
    }
    command.output().unwrap()
}
fn copy_graph(from: &Path, to: &Path) {
    assert!(Command::new("cp")
        .arg("-R")
        .arg(from)
        .arg(to)
        .status()
        .unwrap()
        .success());
}
fn authority_of(output: &Output) -> Value {
    let report: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
    report["authority"].clone()
}

/// Independently run the graph validators on the same bounded input. This graph lives only
/// for the comparison; the production build publishes just the normalized database.
fn independently_checked_rows(directory: &Path) -> Vec<Value> {
    use fabric_engine::model_store::{self, MODEL_FILE, SEAL_FILE};
    let seal =
        model_store::Seal::from_json(&std::fs::read(directory.join(SEAL_FILE)).unwrap()).unwrap();
    assert!(seal.graph.is_none());
    let stored = model_store::read_sealed(&directory.join(MODEL_FILE), &seal).unwrap();
    let fabric = stored.fabric().unwrap();
    let producer = stored.disclosures().unwrap();
    let scope = fabric_engine::native_reachability_scope_contract(&fabric).unwrap();
    let (graph, _temporary) =
        fabric_verify::generators::build_graph_from_def_with_scope(&fabric, scope).unwrap();
    graph_findings(&fabric, &producer, graph)
}

fn graph_findings(
    fabric: &FabricDef,
    producer: &fabric_model::disclosures::ProducerDisclosures,
    graph: FabricGraph,
) -> Vec<Value> {
    use fabric_verify::design_validation::{with_design_validation, DesignCheckInputs};

    let (report, _) = with_design_validation(
        DesignCheckInputs { fabric, producer },
        graph,
        Default::default(),
        |report| report.into_display_report(),
    )
    .unwrap();
    report
        .checks()
        .iter()
        .map(|row| serde_json::to_value(row).unwrap())
        .collect()
}

fn source_graph_findings(source: &Path) -> Vec<Value> {
    let (_archive, _seal, stored) = crate::common::build_physical_archive(source);
    let fabric = stored.fabric().unwrap();
    let producer = stored.disclosures().unwrap();
    let output = tempfile::tempdir().unwrap();
    let graph = lower_flat_graph(output.path(), &fabric).unwrap();
    graph_findings(&fabric, &producer, graph)
}

fn report_findings(output: &Output) -> Vec<Value> {
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .cloned()
        .collect()
}

#[test]
fn persisted_native_certificate_is_rechecked_without_source() {
    use fabric_engine::model_store::{self, MODEL_FILE, SEAL_FILE};

    let (_source, graph) = build_checked_dir(LEAF_SPINE);
    let original = read_native_certificate(&graph).unwrap();
    assert!(fabric_trust::native_term_certificate::is_term_certificate(
        &original
    ));
    let out = validate_dir(&graph, &["--require-checked"]);
    assert!(out.status.success(), "{}", text(&out));
    let authority = authority_of(&out);
    assert_eq!(authority["evidence_level"], "checked", "{}", text(&out));
    assert_eq!(authority["policy_satisfied"], true);
    // The default policy reports the same independently re-derived level.
    let out = validate_dir(&graph, &[]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(authority_of(&out)["evidence_level"], "checked");

    let work = tempfile::tempdir().unwrap();
    // A tampered persisted certificate is refused, not downgraded.
    let tampered = work.path().join("cert.graph");
    copy_graph(&graph, &tampered);
    let path = tampered.join(NATIVE_CERTIFICATE_PATH);
    let mut cert: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    cert["fabric_identity"] = format!(
        "{}sha256:00",
        fabric_trust::native_term_certificate::TERM_IDENTITY_PREFIX
    )
    .into();
    std::fs::write(&path, serde_json::to_vec_pretty(&cert).unwrap()).unwrap();
    for extra in [&["--require-checked"][..], &[][..]] {
        let out = validate_dir(&tampered, extra);
        assert!(
            !out.status.success(),
            "tampered certificate accepted: {}",
            text(&out)
        );
        let diagnostic = text(&out);
        assert!(
            diagnostic.contains("certified model sha256:00 but the sealed model is"),
            "{diagnostic}"
        );
    }

    // A deleted certificate behind a checked marker is refused.
    let missing = work.path().join("missing.graph");
    copy_graph(&graph, &missing);
    std::fs::remove_file(missing.join(NATIVE_CERTIFICATE_PATH)).unwrap();
    assert!(!validate_dir(&missing, &["--require-checked"])
        .status
        .success());

    // Re-sealing an altered source commitment does not earn checked authority.
    let resealed = work.path().join("resealed.graph");
    copy_graph(&graph, &resealed);
    let (original_seal, stored) = crate::common::verified_model(&resealed);
    let source = &stored.sources[0];
    let changed = "0".repeat(source.sha256.len());
    assert_ne!(changed, source.sha256);
    let file = resealed.join(MODEL_FILE);
    let db = rusqlite::Connection::open(&file).unwrap();
    assert_eq!(
        db.execute(
            "UPDATE source_artifact SET sha256=? WHERE path=? AND sha256=?",
            rusqlite::params![changed, source.path, source.sha256],
        )
        .unwrap(),
        1
    );
    drop(db);
    let seal = model_store::physical::seal(&file).unwrap();
    assert_ne!(seal.model_id, original_seal.model_id);
    std::fs::write(resealed.join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
    model_store::physical::open_sealed(&file, &seal).unwrap();
    let out = validate_dir(&resealed, &["--require-checked"]);
    assert!(!out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("certificate source digest differs"),
        "{}",
        text(&out)
    );

    // A byte flip in the sealed model is refused by the integrity seal.
    let flipped = work.path().join("flipped.graph");
    copy_graph(&graph, &flipped);
    let mut bytes = std::fs::read(flipped.join(MODEL_FILE)).unwrap();
    let last = bytes.len() / 2;
    bytes[last] ^= 0x01;
    std::fs::write(flipped.join(MODEL_FILE), bytes).unwrap();
    let out = validate_dir(&flipped, &["--require-checked"]);
    assert!(!out.status.success(), "{}", text(&out));
    assert!(
        text(&out).contains("model integrity mismatch"),
        "{}",
        text(&out)
    );
}

#[test]
fn checked_seal_rederives_the_closed_chain_before_trusting_its_claim() {
    let work = tempfile::tempdir().unwrap();
    let source = work.path().join("authoring");
    std::fs::create_dir(&source).unwrap();
    let input = crate::common::direct_project(&source);
    let manifest = source.join("design.json");
    let document: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();

    std::fs::write(manifest, serde_json::to_vec(&document).unwrap()).unwrap();
    let (_producer, graph) = build_checked_dir(input.to_str().unwrap());
    let (seal, stored) = crate::common::verified_model(&graph);

    assert!(stored.instances > 1 && seal.graph.is_none());
    assert!(!graph.join("meta.json").exists());

    let anchored = validate_dir(
        &graph,
        &["--require-checked", "--sources", input.to_str().unwrap()],
    );
    assert!(anchored.status.success(), "{}", text(&anchored));
    std::fs::rename(source, work.path().join("retired")).unwrap();
    assert!(!input.exists());
    let offline = validate_dir(&graph, &["--require-checked"]);
    assert!(offline.status.success(), "{}", text(&offline));
    assert_eq!(authority_of(&offline)["evidence_level"], "checked");
    let known_checks = |output: &Output| {
        let report: Value = serde_json::from_slice(&output.stdout).unwrap();
        report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["check_name"] != "validate.rederivation")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(known_checks(&anchored), known_checks(&offline));

    // Re-sealing a changed report with the original certificate must fail too.
    let altered_report = work.path().join("altered-report.graph");
    copy_graph(&graph, &altered_report);
    let mut changed = stored.clone();
    let row = changed
        .checks
        .iter_mut()
        .find(|row| row["check_name"] == "graph.no_bridges")
        .unwrap();
    row["message"] = "changed bridge finding".into();
    reseal_physical_finding(&altered_report, &seal, &changed.checks);
    let refused = validate_dir(&altered_report, &["--require-checked"]);
    assert!(
        !refused.status.success(),
        "changed report earned checked authority: {}",
        text(&refused)
    );
    assert!(refused.stdout.is_empty(), "{}", text(&refused));
    assert!(
        text(&refused).contains("the stored report row graph.no_bridges differs from the independently recomputed finding"),
        "{}",
        text(&refused)
    );
}

#[test]
fn checked_switch_report_matches_graph_ir_after_sealing_and_source_removal() {
    const SWITCH: &str = "tests/fixtures/verilog/checked-switch-report/design.v";
    let (_bounded_dir, bounded) = build_checked_dir(SWITCH);
    let checked_default = validate_dir(&bounded, &["--require-checked"]);
    assert!(
        checked_default.status.success(),
        "{}",
        text(&checked_default)
    );
    assert!(!bounded.join("meta.json").exists());

    let work = tempfile::tempdir().unwrap();
    for path in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(root().join(path), work.path().join(path)).unwrap();
    }
    let source = work.path().join("tests/fixtures/verilog/switch");
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    copy_graph(root().join(SWITCH).parent().unwrap(), &source);
    let manifest = source.join("design.json");
    let document: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();

    std::fs::write(manifest, serde_json::to_vec(&document).unwrap()).unwrap();
    let input = source.join("design.v");
    let (_producer, graph) = build_checked_dir(input.to_str().unwrap());
    assert!(!graph.join("meta.json").exists());
    std::fs::remove_dir_all(source).unwrap();

    let checked = validate_dir(&graph, &["--require-checked"]);
    assert!(checked.status.success(), "{}", text(&checked));
    assert_eq!(authority_of(&checked), authority_of(&checked_default));
    let rows = report_findings(&checked);
    assert_eq!(rows, independently_checked_rows(&bounded));
    assert_eq!(rows.len(), 6);
    assert!(rows[2]["message"].as_str().unwrap().contains("19 vertices"));
    assert_eq!(
        rows[3]["details"]["sample_attachment_bridges"],
        serde_json::json!(["cable_a", "cable_b"])
    );
    assert_eq!(rows[3]["details"]["endpoint_attachment_cable_bridges"], 2);
    assert!(rows[4]["passed"].as_bool().unwrap());
    assert!(rows[5]["message"]
        .as_str()
        .unwrap()
        .contains("'cable_a' has stock 2 m"));
}

const DECLARED_LEAF_SPINE: &str =
    include_str!("../../../tests/fixtures/verilog/checked-leaf-spine/constraints.tcl");

fn stage_example(root_dir: &Path, design: &str) -> PathBuf {
    for path in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(root().join(path), root_dir.join(path)).unwrap();
    }
    let input = root_dir.join(design);
    let source = input.parent().unwrap();
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    copy_graph(root().join(design).parent().unwrap(), source);
    input
}

fn stage_leaf_spine(root_dir: &Path, constraints: &str) -> PathBuf {
    use std::io::Write as _;
    let input = stage_example(root_dir, LEAF_SPINE);
    let mut tcl = std::fs::OpenOptions::new()
        .append(true)
        .open(input.with_file_name("constraints.tcl"))
        .unwrap();
    writeln!(tcl, "{constraints}").unwrap();
    input
}

#[test]
fn the_dual_rail_clos_earns_the_root_assembly_certificate_from_its_seal() {
    use fabric_engine::{
        build::assemblies::prove_saved_cable_assemblies, model_store,
        verilog_isolation::compose_saved_contracts,
    };
    use fabric_model::{
        cable_assembly::validate_cable_assemblies,
        normalized::{RowKey, Table},
    };
    use fabric_verify::{
        design_validation::{with_design_validation, DesignCheckInputs, DesignValidationOptions},
        producer_checks::{producer_checks, POWER_BUDGET_NEAR_CAP_CHECK},
        structure_cable_diagnostics::{
            summarize_cable_length_feasibility, word_cable_length_feasibility,
        },
    };

    let work = tempfile::tempdir().unwrap();
    let example = "examples/designs/dual-rail-clos/design.v";
    let input = stage_example(work.path(), example);
    let (_producer, graph) = build_checked_dir(input.to_str().unwrap());
    assert!(!graph.join("meta.json").exists());
    let certificate = read_native_certificate(&graph).unwrap();
    assert!(certificate
        .checked_slices
        .contains(&"cable-assemblies".to_owned()));
    let admission = validate_dir(
        &graph,
        &["--require-checked", "--sources", input.to_str().unwrap()],
    );
    assert!(admission.status.success(), "{}", text(&admission));
    assert_eq!(authority_of(&admission)["evidence_level"], "checked");
    let (_, saved_model) = crate::common::verified_model(&graph);
    let flat_disclosures = saved_model.disclosures().unwrap();
    assert_eq!(flat_disclosures.plane_contracts[0].cuts.len(), 32);
    let flat_power: Vec<_> = producer_checks(&flat_disclosures)
        .into_iter()
        .filter(|check| check.check_name() == POWER_BUDGET_NEAR_CAP_CHECK.name())
        .collect();
    assert_eq!(flat_power.len(), 1);
    let flat = saved_model.fabric().unwrap();
    assert_eq!(flat.cable_assemblies.len(), 16);
    let flat_graph = lower_flat_graph(&work.path().join("independent.graph"), &flat).unwrap();
    let (flat_report, _) = with_design_validation(
        DesignCheckInputs {
            fabric: &flat,
            producer: &flat_disclosures,
        },
        flat_graph,
        DesignValidationOptions::default(),
        |report| report.into_display_report(),
    )
    .unwrap();

    std::fs::remove_dir_all(input.parent().unwrap()).unwrap();
    let (seal, stored) = crate::common::verified_model(&graph);
    assert!(seal.graph.is_none());

    assert_eq!(
        prove_saved_cable_assemblies(&stored.model).unwrap(),
        Some(16)
    );
    let outcome =
        fabric_dev_context::term_certificate::check(&certificate, &stored, &seal.model_id, None)
            .unwrap();
    assert!(!outcome.anchor_admitted);

    let report = validate_dir(&graph, &["--require-checked"]);
    assert!(report.status.success(), "{}", text(&report));
    assert_eq!(authority_of(&report)["evidence_level"], "checked");
    let before = model_store::flat_expansions_on_this_thread();
    assert!(fabric_dev_context::term_certificate::verify_saved_report(&stored).unwrap());
    let isolated = compose_saved_contracts(&stored).unwrap().unwrap();
    assert_eq!(isolated.contracts, flat_disclosures.plane_contracts);
    assert_eq!(isolated.findings, flat_disclosures.isolation_findings);
    assert_eq!(model_store::flat_expansions_on_this_thread(), before);
    let findings = report_findings(&report);
    assert_eq!(
        findings,
        serde_json::to_value(flat_report.checks())
            .unwrap()
            .as_array()
            .unwrap()
            .clone()
    );
    assert_eq!(findings[3]["details"]["contract_degraded_bridges"], 16);
    assert_eq!(
        findings[3]["details"]["endpoint_attachment_cable_bridges"],
        130
    );
    assert_eq!(
        findings[3]["details"]["sample_contract_degraded_pairs"][0],
        456
    );
    let flat_reach = word_cable_length_feasibility(&summarize_cable_length_feasibility(&flat));
    let saved_reach = fabric_dev_context::term_certificate::rederive_cable_reach(&stored)
        .unwrap()
        .expect("the saved model proves cable reach including its assemblies");
    assert_eq!(
        serde_json::to_value(saved_reach).unwrap(),
        serde_json::to_value(flat_reach).unwrap()
    );
    let saved_power = fabric_dev_context::term_certificate::rederive_power_budget_policy(&stored)
        .unwrap()
        .expect("the saved model proves the authored power budgets");
    assert_eq!(
        serde_json::to_value(saved_power).unwrap(),
        serde_json::to_value(flat_power).unwrap()
    );
    let report: Value = serde_json::from_slice(&report.stdout).unwrap();
    let rows = report["checks"].as_array().unwrap();
    for name in ["verify.CableLengthFeasibility", "verify.PowerBudgetNearCap"] {
        assert!(rows.iter().any(|row| row["check_name"] == name));
    }
    assert!(rows
        .iter()
        .all(|row| row["check_name"] != "validate.rederivation"));

    let fork = |name: &str| {
        let forged = work.path().join(format!("{name}.graph"));
        copy_graph(&graph, &forged);
        forged
    };
    for check in ["graph.no_bridges", "verify.IsolationIndependence"] {
        let mut changed = stored.clone();
        let row = changed
            .checks
            .iter_mut()
            .find(|row| row["check_name"] == check)
            .unwrap();
        row["message"] = "altered finding".into();
        let forged = fork(check);
        reseal_physical_finding(&forged, &seal, &changed.checks);
        let refused = validate_dir(&forged, &["--require-checked"]);
        assert!(!refused.status.success(), "{}", text(&refused));
        assert!(
            text(&refused).contains(&format!("stored report row {check} differs")),
            "{}",
            text(&refused)
        );
    }
    let mut changed = stored.clone();
    let contract = changed.producer.get_mut("isolation_constraints").unwrap();
    contract["contracts"][0]["cuts"][0]["pairs_affected"] = 0.into();
    let forged = fork("contract-cut");
    reseal_physical_with(&forged, &seal, |db| {
        assert_eq!(
            db.execute(
                "update assessment set result=? where name='isolation_constraints'",
                [contract.to_string()],
            )
            .unwrap(),
            1
        );
    });
    let refused = validate_dir(&forged, &["--require-checked"]);
    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(
        text(&refused).contains("stored isolation disclosures differ"),
        "{}",
        text(&refused)
    );

    let local_name = "planes[0]/trunks[0]/trunk";
    let name = format!("hall/{local_name}");
    let hall = stored
        .model
        .cells_of(stored.model.root)
        .iter()
        .find(|cell| cell.name == "hall")
        .unwrap()
        .child;
    assert_eq!(stored.model.placement_counts.get(&hall), Some(&1));
    let cable = stored
        .model
        .cells_of(hall)
        .iter()
        .find(|cell| cell.name == local_name)
        .unwrap();
    let key = RowKey {
        term: cable.child,
        table: Table::CableTypes,
        key: String::new(),
    };
    let catalog = flat.checked_connector_catalog().unwrap();
    for damage in ["strand", "connector"] {
        let mut changed = stored.clone();
        let mut flat = flat.clone();
        let template = &mut changed.model.rows.get_mut(&key).unwrap()["harness"]["template"];
        let assembly = flat
            .cable_assemblies
            .iter_mut()
            .find(|assembly| assembly.id == name)
            .unwrap();
        if damage == "strand" {
            template["strands"][0]["a"]["position"] = 99.into();
            assembly.strands[0].a.position = 99;
        } else {
            template["terminals"][0]["connector_type"] = "LcDuplex".into();
            assembly.terminals[0].connector_type = Some("LcDuplex".into());
        }
        let expected = validate_cable_assemblies(&flat, &catalog).unwrap_err();
        assert_eq!(
            prove_saved_cable_assemblies(&changed.model)
                .unwrap_err()
                .to_string(),
            expected
        );
        let forged = fork(damage);
        reseal_physical_with(&forged, &seal, |db| {
            assert_eq!(
                db.execute(
                    "update physical_fact set value=? where term=? and collection=? and key=?",
                    rusqlite::params![
                        changed.model.rows[&key].to_string(),
                        key.term.0,
                        key.table.name(),
                        key.key
                    ],
                )
                .unwrap(),
                1
            );
        });
        let refused = validate_dir(&forged, &["--require-checked"]);
        assert!(!refused.status.success(), "{}", text(&refused));
        assert!(
            text(&refused).contains("differs from its bound cable map"),
            "{}",
            text(&refused)
        );
        assert!(text(&refused).contains(&expected), "{}", text(&refused));
    }
}

#[test]
fn the_saved_assembly_checks_off_switch_ends_and_distinguishes_closed_repeated_owners() {
    use fabric_engine::build::assemblies::prove_saved_cable_assemblies;
    use fabric_model::normalized::Table;

    let work = tempfile::tempdir().unwrap();
    let example = "tests/fixtures/verilog/cable-harness/design.v";
    let input = stage_example(work.path(), example);
    let (_producer, graph) = build_checked_dir(input.to_str().unwrap());
    let (_, mut stored) = crate::common::verified_model(&graph);
    assert_eq!(
        prove_saved_cable_assemblies(&stored.model).unwrap(),
        Some(1)
    );
    let face = stored
        .model
        .rows
        .iter_mut()
        .find(|(key, row)| {
            key.table == Table::Faces && key.key == "nic0" && row["connector"] == "LcDuplex"
        })
        .unwrap()
        .1;
    face["connector"] = "Mpo8".into();

    let flat = tempfile::tempdir().unwrap();
    let flat_input = stage_example(flat.path(), example);
    let spec = flat_input.with_file_name("devices.json");
    let mut document: Value = serde_json::from_slice(&std::fs::read(&spec).unwrap()).unwrap();
    let host = document["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|component| component["id"] == "fixture.server100.v1")
        .unwrap();
    host["terminals"][0]["connector"] = "Mpo8".into();
    std::fs::write(spec, serde_json::to_vec(&document).unwrap()).unwrap();
    let stage = tempfile::tempdir().unwrap();
    let expected = fabric_engine::model_store::physical::build_archive(
        &flat_input,
        stage.path(),
        Default::default(),
        false,
    )
    .err()
    .expect("mismatched connector must fail");
    let actual = prove_saved_cable_assemblies(&stored.model).unwrap_err();
    assert!(actual.to_string().contains("hosts[0]/server/nic0"));
    assert!(format!("{expected:#}").contains(&actual.to_string()));

    let source = std::fs::read_to_string(&input).unwrap();
    let source = source.replacen("module design;", "module enclosed;", 1);
    std::fs::write(
        &input,
        format!("{source}\nmodule design; enclosed left(); enclosed right(); endmodule\n"),
    )
    .unwrap();
    std::fs::write(
        input.with_file_name("constraints.tcl"),
        r#"create_network_domain left
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^left/hosts\[[0-3]\]/server/uplink$}] [get_domains left]
create_network_domain right
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^right/hosts\[[0-3]\]/server/uplink$}] [get_domains right]
"#,
    )
    .unwrap();
    let manifest = input.with_file_name("design.json");
    let mut design: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    design["constraints"] = serde_json::json!(["constraints.tcl"]);
    std::fs::write(manifest, serde_json::to_vec(&design).unwrap()).unwrap();
    let nested = work.path().join("nested.graph");
    let ordinary = cli(&[
        "build",
        input.to_str().unwrap(),
        "-o",
        nested.to_str().unwrap(),
    ]);
    assert!(ordinary.status.success(), "{}", text(&ordinary));
    let (_, repeated) = crate::common::verified_model(&nested);
    let closed = repeated.fabric().unwrap();
    assert_eq!(closed.cable_assemblies.len(), 2);
    assert_eq!(closed.connections.len(), 8);
    assert_eq!(
        prove_saved_cable_assemblies(&repeated.model).unwrap(),
        Some(closed.cable_assemblies.len())
    );
    let (_checked_dir, nested_checked) = build_checked_dir(input.to_str().unwrap());

    let open = source
        .replace(
            "module enclosed;",
            "module enclosed(inout wire [3:0] face);",
        )
        .replace("wire [3:0] face, host;", "wire [3:0] host;")
        .replace("harness_leaf leaf(.f0(face));", "");
    std::fs::write(
        &input,
        format!(
            "{open}\nmodule design;
             wire [3:0] left_face, right_face;
             enclosed left(.face(left_face));
             enclosed right(.face(right_face));
             harness_leaf left_leaf(.f0(left_face));
             harness_leaf right_leaf(.f0(right_face));
             endmodule\n"
        ),
    )
    .unwrap();
    let exported = work.path().join("exported.graph");
    let ordinary = cli(&[
        "build",
        input.to_str().unwrap(),
        "-o",
        exported.to_str().unwrap(),
    ]);
    assert!(ordinary.status.success(), "{}", text(&ordinary));
    let (_, repeated) = crate::common::verified_model(&exported);
    let open = repeated.fabric().unwrap();
    assert_eq!(open.cable_assemblies.len(), 2);
    assert_eq!(open.connections.len(), 8);
    assert!(open.connections.iter().any(|route| {
        route.src_path.starts_with("left_leaf/") || route.dst_path.starts_with("left_leaf/")
    }));
    assert_eq!(prove_saved_cable_assemblies(&repeated.model).unwrap(), None);
    let exported_checked = work.path().join("exported-checked.graph");
    let refused = cli(&[
        "build",
        input.to_str().unwrap(),
        "-o",
        exported_checked.to_str().unwrap(),
        "--require-checked",
    ]);
    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(
        text(&refused).contains("authored slice \"cable_assemblies\""),
        "{}",
        text(&refused)
    );
    assert!(!exported_checked.exists());
    std::fs::remove_dir_all(input.parent().unwrap()).unwrap();
    for model in [&nested_checked, &nested_checked.join("model.sqlite")] {
        let result = validate_dir(model, &["--require-checked"]);
        assert!(result.status.success(), "{}", text(&result));
    }
}

#[test]
fn checked_stock_leaf_spine_report_matches_graph_ir_without_sources() {
    for constraints in ["", DECLARED_LEAF_SPINE] {
        let bounded_source = tempfile::tempdir().unwrap();
        let input = stage_leaf_spine(bounded_source.path(), constraints);
        let (_bounded_dir, bounded) = build_checked_dir(input.to_str().unwrap());
        let checked_default = validate_dir(&bounded, &["--require-checked"]);
        assert!(
            checked_default.status.success(),
            "{}",
            text(&checked_default)
        );
        assert!(!bounded.join("meta.json").exists());

        let work = tempfile::tempdir().unwrap();
        let input = stage_leaf_spine(work.path(), constraints);
        let (_producer, graph) = build_checked_dir(input.to_str().unwrap());
        assert!(!graph.join("meta.json").exists());
        std::fs::remove_dir_all(input.parent().unwrap()).unwrap();

        let checked = validate_dir(&graph, &["--require-checked"]);
        assert!(checked.status.success(), "{}", text(&checked));
        assert_eq!(authority_of(&checked), authority_of(&checked_default));
        let findings = report_findings(&checked);
        assert_eq!(findings, independently_checked_rows(&bounded));
        assert_eq!(findings.len(), 6);
        let nic_words = if constraints.is_empty() {
            "8 NICs"
        } else {
            "fabric: 8 NICs"
        };
        assert!(findings[0]["message"].as_str().unwrap().contains(nic_words));
        assert!(findings[2]["message"]
            .as_str()
            .unwrap()
            .contains("59 vertices"));
        assert_eq!(
            findings[3]["details"]["endpoint_attachment_cable_bridges"],
            8
        );
        assert_eq!(findings[3]["details"]["fabric_cable_bridges"], 0);
        assert!(findings[4]["passed"].as_bool().unwrap());
        assert_eq!(findings[5]["details"]["physical_cable_count"], 16);
        assert!(findings[5]["message"]
            .as_str()
            .unwrap()
            .contains("'fabric/valid/leaves[0]/spines[0]/links[0]/cable' has stock 8 m"));
    }
}

#[test]
fn separated_nic_domains_match_graph_ir_without_the_sources() {
    const DESIGN: &str = "tests/fixtures/verilog/checked-separated-nic-domains/design.v";
    let (_bounded_dir, bounded) = build_checked_dir(DESIGN);
    let checked_default = validate_dir(&bounded, &["--require-checked"]);
    assert!(
        checked_default.status.success(),
        "{}",
        text(&checked_default)
    );
    assert!(!bounded.join("meta.json").exists());

    let work = tempfile::tempdir().unwrap();
    for path in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(root().join(path), work.path().join(path)).unwrap();
    }
    let input = work.path().join(DESIGN);
    let source = input.parent().unwrap();
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    copy_graph(root().join(DESIGN).parent().unwrap(), source);
    let manifest = source.join("design.json");
    let design: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();

    std::fs::write(manifest, serde_json::to_vec(&design).unwrap()).unwrap();
    let (_producer, sealed) = build_checked_dir(input.to_str().unwrap());
    assert!(!sealed.join("meta.json").exists());
    std::fs::remove_dir_all(source).unwrap();
    let checked = validate_dir(&sealed, &["--require-checked"]);
    assert!(checked.status.success(), "{}", text(&checked));
    assert_eq!(authority_of(&checked), authority_of(&checked_default));

    let findings = report_findings(&checked);
    assert_eq!(findings, independently_checked_rows(&bounded));
    assert_eq!(findings.len(), 6);
    for row in &findings[..2] {
        assert!(row["message"]
            .as_str()
            .unwrap()
            .contains("alpha: 3 NICs, zeta: 2 NICs"));
    }
    assert_eq!(
        findings[2]["details"]["component_sizes"],
        serde_json::json!([20, 19])
    );
    assert_eq!(findings[2]["details"]["scope_alignment"], "exact");
    assert_eq!(
        findings[3]["details"]["sample_attachment_bridges"],
        serde_json::json!([
            "green[0]/cable",
            "green[1]/cable",
            "green[2]/cable",
            "blue[0]/cable",
            "blue[1]/cable",
        ])
    );
    assert!(findings[4]["passed"].as_bool().unwrap());
    assert_eq!(findings[5]["details"]["physical_cable_count"], 5);
    assert!(findings[5]["message"]
        .as_str()
        .unwrap()
        .contains("'blue[0]/cable' has stock 2 m"));
}

#[test]
fn an_attached_singleton_domain_has_a_checked_saved_report() {
    const DESIGN: &str = "tests/fixtures/verilog/checked-separated-nic-domains/design.v";
    let work = tempfile::tempdir().unwrap();
    for path in ["libraries", "specifications"] {
        std::os::unix::fs::symlink(root().join(path), work.path().join(path)).unwrap();
    }
    let input = work.path().join(DESIGN);
    let source = input.parent().unwrap();
    std::fs::create_dir_all(source.parent().unwrap()).unwrap();
    copy_graph(root().join(DESIGN).parent().unwrap(), source);
    let original = std::fs::read_to_string(&input).unwrap();
    let with_singleton = original.replace(
        "endmodule",
        "wire [15:0] spare_ports; wire spare_uplink;
         rt_leaf16 spare_leaf(.p(spare_ports)); rt_server spare(.uplink(spare_uplink));
         rt_fiber #(.LENGTH_MM(2000)) amber_cable(.a(spare_uplink),.b(spare_ports[0]));
         endmodule",
    );
    std::fs::write(&input, with_singleton).unwrap();
    let constraints = source.join("constraints.tcl");
    let original = std::fs::read_to_string(&constraints).unwrap();
    std::fs::write(
        &constraints,
        format!(
            "{original}\ncreate_network_domain amber\n\
             set_property RT_REACHABILITY_TERMINALS [get_pins {{spare/uplink}}] [get_domains amber]\n"
        ),
    )
    .unwrap();

    let (_bounded_root, bounded) = build_checked_dir(input.to_str().unwrap());
    assert!(!bounded.join("meta.json").exists());
    let manifest = source.join("design.json");
    let design: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();

    std::fs::write(manifest, serde_json::to_vec(&design).unwrap()).unwrap();
    let (_producer, sealed) = build_checked_dir(input.to_str().unwrap());
    assert!(!sealed.join("meta.json").exists());
    std::fs::remove_dir_all(source).unwrap();

    let checked_default = validate_dir(&bounded, &["--require-checked"]);
    let checked = validate_dir(&sealed, &["--require-checked"]);
    assert!(
        checked_default.status.success(),
        "{}",
        text(&checked_default)
    );
    assert!(checked.status.success(), "{}", text(&checked));
    assert_eq!(authority_of(&checked), authority_of(&checked_default));
    let findings = report_findings(&checked);
    assert_eq!(findings, independently_checked_rows(&bounded));
    assert_eq!(findings.len(), 6);
    for row in &findings[..2] {
        let message = row["message"].as_str().unwrap();
        assert!(message.contains("alpha: 3 NICs, zeta: 2 NICs"), "{message}");
        assert!(message.contains("(spare/nic0)"), "{message}");
    }
    assert_eq!(
        findings[2]["details"]["component_sizes"],
        serde_json::json!([20, 19, 18])
    );

    let (seal, mut stored) = crate::common::verified_model(&sealed);
    let row = stored
        .checks
        .iter_mut()
        .find(|row| row["check_name"] == "graph.fabric_only_reachability")
        .unwrap();
    let message = row["message"].as_str().unwrap();
    assert!(message.contains("spare/nic0"));
    row["message"] = message.replace("spare/nic0", "blue[0]/server/nic0").into();
    reseal_physical_finding(&sealed, &seal, &stored.checks);
    let refused = validate_dir(&sealed, &["--require-checked"]);
    assert!(!refused.status.success(), "{}", text(&refused));
    assert!(
        text(&refused).contains(
            "the stored report row graph.fabric_only_reachability differs from the independently recomputed finding"
        ),
        "{}",
        text(&refused)
    );
}

#[test]
fn a_single_cabled_nic_reopens_checked_in_declared_and_inferred_scope() {
    const DESIGN: &str = "module design; wire [15:0] ports; wire uplink;
         rt_leaf16 leaf(.p(ports)); rt_server left(.uplink(uplink));
         rt_fiber #(.LENGTH_MM(2000)) cable(.a(uplink), .b(ports[0])); endmodule";
    const DOMAIN: &str = "create_network_domain fabric
         set_property RT_REACHABILITY_TERMINALS [get_pins {left/uplink}] [get_domains fabric]
";
    let build_case = |constraints| {
        let work = tempfile::tempdir().unwrap();
        let input = stage_example(work.path(), LEAF_SPINE);
        std::fs::write(&input, DESIGN).unwrap();
        std::fs::write(input.with_file_name("constraints.tcl"), constraints).unwrap();
        let (output, graph) = build_checked_dir(input.to_str().unwrap());
        std::fs::remove_dir_all(input.parent().unwrap()).unwrap();
        (output, graph)
    };
    for constraints in [DOMAIN, ""] {
        let (_output, sealed) = build_case(constraints);

        assert!(!sealed.join("meta.json").exists());

        let checked_default = validate_dir(&sealed.join("model.sqlite"), &["--require-checked"]);
        let checked = validate_dir(&sealed, &["--require-checked"]);
        assert!(
            checked_default.status.success(),
            "{}",
            text(&checked_default)
        );
        assert!(checked.status.success(), "{}", text(&checked));
        assert_eq!(authority_of(&checked), authority_of(&checked_default));
        let rows = report_findings(&checked);
        assert_eq!(rows, independently_checked_rows(&sealed));
        assert_eq!(rows.len(), 6);
        for row in &rows[..2] {
            let message = row["message"].as_str().unwrap();
            if constraints.is_empty() {
                assert!(message.ends_with("under the global contract"), "{message}");
            } else {
                assert!(message.contains("no declared domain has two"), "{message}");
                assert!(message.contains("(left/nic0)"), "{message}");
            }
        }
    }
}

#[test]
fn an_uncabled_compute_nic_reopens_checked_from_its_seal() {
    const DESIGN: &str = "examples/designs/fill-in-cpu-node/design.v";
    let build_case = || {
        let root = tempfile::tempdir().unwrap();
        let input = stage_example(root.path(), DESIGN);
        let (output, graph) = build_checked_dir(input.to_str().unwrap());
        std::fs::remove_dir_all(input.parent().unwrap()).unwrap();
        (output, graph)
    };
    let (_output, sealed) = build_case();

    assert!(!sealed.join("meta.json").exists());

    let checked_default = validate_dir(&sealed.join("model.sqlite"), &["--require-checked"]);
    let checked = validate_dir(&sealed, &["--require-checked"]);
    assert!(
        checked_default.status.success(),
        "{}",
        text(&checked_default)
    );
    assert!(checked.status.success(), "{}", text(&checked));
    assert_eq!(authority_of(&checked), authority_of(&checked_default));
    let findings = report_findings(&checked);
    assert_eq!(findings, independently_checked_rows(&sealed));
    assert_eq!(findings.len(), 6);
    for row in &findings[..2] {
        let message = row["message"].as_str().unwrap();
        assert!(
            message.ends_with("1 NIC not cabled, not assessed (Lab/FillIn/machine/host/nic0)"),
            "{message}"
        );
    }
}

#[test]
fn a_sealed_forwarding_only_fabric_reopens_checked() {
    let build_case = || {
        let work = tempfile::tempdir().unwrap();
        let input = stage_example(work.path(), LEAF_SPINE);
        std::fs::write(
            &input,
            "module design;
             wire [15:0] first, second;
             rt_leaf16 left(.p(first)); rt_leaf16 right(.p(second));
             rt_fiber #(.LENGTH_MM(2000)) trunk(.a(first[0]), .b(second[0]));
             endmodule",
        )
        .unwrap();
        std::fs::write(input.with_file_name("constraints.tcl"), "").unwrap();
        let (output, graph) = build_checked_dir(input.to_str().unwrap());
        std::fs::remove_dir_all(input.parent().unwrap()).unwrap();
        (output, graph)
    };
    let (_output, sealed) = build_case();

    assert!(!sealed.join("meta.json").exists());

    let checked_default = validate_dir(&sealed.join("model.sqlite"), &["--require-checked"]);
    let checked = validate_dir(&sealed, &["--require-checked"]);
    assert!(
        checked_default.status.success(),
        "{}",
        text(&checked_default)
    );
    assert!(checked.status.success(), "{}", text(&checked));
    assert_eq!(authority_of(&checked), authority_of(&checked_default));
    let findings = report_findings(&checked);
    assert_eq!(findings, independently_checked_rows(&sealed));
    assert_eq!(findings.len(), 6);
    assert_eq!(
        findings[0]["message"],
        "all 2 switch devices are connected under the global contract (no compute NICs)"
    );
    assert_eq!(
        findings[1]["message"],
        "no compute NIC endpoints; fabric-only NIC reachability does not apply"
    );
}

#[test]
fn forwarding_bridge_reports_match_graph_ir_without_sources() {
    const DOMAIN: &str = "create_network_domain fabric
        set_property RT_REACHABILITY_TERMINALS [concat [get_pins left/uplink] [get_pins right/uplink]] [get_domains fabric]
";
    for (attachment, lost_pairs) in [("left_ports", 0), ("right_ports", 1)] {
        let build_case = || {
            let work = tempfile::tempdir().unwrap();
            let input = stage_example(work.path(), LEAF_SPINE);
            std::fs::write(
                &input,
                format!(
                    "module design;
                     wire [15:0] left_ports, right_ports; wire left_up, right_up;
                     rt_leaf16 leaf_a(.p(left_ports)); rt_leaf16 leaf_b(.p(right_ports));
                     rt_server left(.uplink(left_up)); rt_server right(.uplink(right_up));
                     rt_fiber #(.LENGTH_MM(2000)) edge_a(.a(left_up), .b(left_ports[0]));
                     rt_fiber #(.LENGTH_MM(2000)) edge_b(.a(right_up), .b({attachment}[1]));
                     rt_fiber #(.LENGTH_MM(2000)) trunk(.a(left_ports[2]), .b(right_ports[2]));
                     endmodule"
                ),
            )
            .unwrap();
            std::fs::write(input.with_file_name("constraints.tcl"), DOMAIN).unwrap();
            let (output, graph) = build_checked_dir(input.to_str().unwrap());
            std::fs::remove_dir_all(input.parent().unwrap()).unwrap();
            (output, graph)
        };
        let (_output, sealed) = build_case();

        assert!(!sealed.join("meta.json").exists());

        let checked_default = validate_dir(&sealed.join("model.sqlite"), &["--require-checked"]);
        let checked = validate_dir(&sealed, &["--require-checked"]);
        assert!(
            checked_default.status.success(),
            "{}",
            text(&checked_default)
        );
        assert!(checked.status.success(), "{attachment}: {}", text(&checked));
        assert_eq!(authority_of(&checked), authority_of(&checked_default));
        let findings = report_findings(&checked);
        assert_eq!(findings, independently_checked_rows(&sealed));
        assert_eq!(findings.len(), 6);
        let bridge = &findings[3];
        assert_eq!(bridge["check_name"], "graph.no_bridges");
        assert_eq!(
            bridge["details"]["sample_fabric_bridges"],
            serde_json::json!(["trunk"])
        );
        assert_eq!(
            bridge["details"]["sample_fabric_bridge_lost_required_pairs"],
            serde_json::json!([lost_pairs])
        );
        if lost_pairs > 0 {
            let (seal, mut stored) = crate::common::verified_model(&sealed);
            let row = stored
                .checks
                .iter_mut()
                .find(|row| row["check_name"] == "graph.no_bridges")
                .unwrap();
            row["details"]["sample_fabric_bridge_lost_required_pairs"] = serde_json::json!([2]);
            reseal_physical_finding(&sealed, &seal, &stored.checks);
            let refused = validate_dir(&sealed, &["--require-checked"]);
            assert!(!refused.status.success(), "{}", text(&refused));
            assert!(
                text(&refused).contains(
                    "the stored report row graph.no_bridges differs from the independently recomputed finding"
                ),
                "{}",
                text(&refused)
            );
        }
    }
}

#[test]
fn the_seven_lane_shuffle_findings_reopen_with_checked_authority() {
    let work = tempfile::tempdir().unwrap();
    let input = stage_example(work.path(), "examples/designs/lane-shuffle-800g/design.v");
    let (_producer, graph) = build_checked_dir(input.to_str().unwrap());
    assert!(!graph.join("meta.json").exists());

    let admission = validate_dir(
        &graph,
        &["--require-checked", "--sources", input.to_str().unwrap()],
    );
    assert!(admission.status.success(), "{}", text(&admission));
    assert_eq!(authority_of(&admission)["evidence_level"], "checked");
    std::fs::remove_dir_all(input.parent().unwrap()).unwrap();
    let checked = validate_dir(&graph, &["--require-checked"]);
    assert!(checked.status.success(), "{}", text(&checked));
    assert_eq!(authority_of(&checked), authority_of(&admission));
    let findings = report_findings(&checked);
    let admitted = report_findings(&admission);
    assert_eq!(findings, admitted);
    assert_eq!(findings.len(), 7);
    let fabric = findings
        .iter()
        .find(|row| row["check_name"] == "graph.fabric_only_reachability")
        .unwrap();
    assert_eq!(
        Some(fabric),
        admitted
            .iter()
            .find(|row| row["check_name"] == "graph.fabric_only_reachability")
    );
    assert_eq!(fabric["passed"], true);
    assert!(fabric.get("details").is_none());
    let bridge = findings
        .iter()
        .find(|row| row["check_name"] == "graph.no_bridges")
        .unwrap();
    assert_eq!(
        Some(bridge),
        admitted
            .iter()
            .find(|row| row["check_name"] == "graph.no_bridges")
    );
    assert_eq!(bridge["details"]["shared_risk_segments"], 48);
    let degree = findings
        .iter()
        .find(|row| row["check_name"] == "graph.uniform_degree")
        .unwrap();
    assert_eq!(
        Some(degree),
        admitted
            .iter()
            .find(|row| row["check_name"] == "graph.uniform_degree")
    );
    let bins = &degree["details"]["non_uniform_tiers"][0]["degree_distribution"];
    assert_eq!(
        (bins[0]["count"].as_u64(), bins[1]["count"].as_u64()),
        (Some(128), Some(16))
    );
}

#[test]
fn rack_to_chip_replays_every_checked_finding_without_sources() {
    use fabric_engine::model_store::MODEL_FILE;

    const SOURCE: &str = "examples/designs/rack-to-chip/design.v";
    let expected = source_graph_findings(&root().join(SOURCE));
    assert_eq!(expected.len(), 7);
    assert_eq!(expected[6]["check_name"], "verify.RackPlacementCoverage");
    assert_eq!(
        expected[3]["details"]["endpoint_attachment_cable_bridges"],
        16
    );
    let work = tempfile::tempdir().unwrap();
    let input = stage_example(work.path(), SOURCE);
    let (_producer, model) = build_checked_dir(input.to_str().unwrap());
    let (seal, mut stored) = crate::common::verified_model(&model);
    assert!(seal.graph.is_none());

    assert_eq!(stored.checks, expected);

    let source_checked = validate_dir(
        &model,
        &["--require-checked", "--sources", input.to_str().unwrap()],
    );
    assert!(source_checked.status.success(), "{}", text(&source_checked));
    assert_eq!(authority_of(&source_checked)["evidence_level"], "checked");
    assert_eq!(report_findings(&source_checked), expected);
    std::fs::remove_dir_all(input.parent().unwrap()).unwrap();
    for input in [&model, &model.join(MODEL_FILE)] {
        let ordinary = validate_dir(input, &[]);
        assert!(ordinary.status.success(), "{}", text(&ordinary));
        assert_eq!(report_findings(&ordinary), expected);
        assert_eq!(
            authority_of(&ordinary),
            serde_json::json!({
                "policy":"diagnostic_review", "evidence_level":"checked", "policy_satisfied":true
            })
        );
        let strict = validate_dir(input, &["--require-checked"]);
        assert!(strict.status.success(), "{}", text(&strict));
        assert_eq!(report_findings(&strict), expected);
        assert_eq!(authority_of(&strict), authority_of(&source_checked));
    }

    stored.checks[3]["details"]["endpoint_attachment_cable_bridges"] = 17.into();
    reseal_physical_finding(&model, &seal, &stored.checks);
    for extra in [
        &["--checks", "graph.uniform_degree"][..],
        &["--require-checked", "--checks", "graph.uniform_degree"][..],
    ] {
        let error = validate_dir(&model, extra);
        assert!(!error.status.success(), "{}", text(&error));
        assert!(error.stdout.is_empty(), "{}", text(&error));
        assert!(
            text(&error).contains(
                "the stored report row graph.no_bridges differs from the independently recomputed finding"
            ),
            "{}",
            text(&error)
        );
    }
}

/// Give a forged finding valid outer commitments so the validator has to check its contents.
fn reseal_physical_finding(
    directory: &Path,
    original: &fabric_engine::model_store::Seal,
    checks: &[Value],
) {
    reseal_physical_with(directory, original, |db| {
        let rows: Vec<(i64, String)> = db
            .prepare("select position,result from validation order by position")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(rows.len(), checks.len());
        let mut changes = rows
            .iter()
            .zip(checks)
            .filter(|((_, old), new)| serde_json::from_str::<Value>(old).unwrap() != **new);
        let ((position, _), changed) = changes.next().expect("one changed finding");
        assert!(changes.next().is_none());
        assert_eq!(
            db.execute(
                "update validation set result=? where position=?",
                rusqlite::params![changed.to_string(), position]
            )
            .unwrap(),
            1
        );
    });
}

fn reseal_physical_with(
    directory: &Path,
    original: &fabric_engine::model_store::Seal,
    change: impl FnOnce(&rusqlite::Connection),
) {
    use fabric_engine::model_store::{physical, MODEL_FILE, SEAL_FILE};
    use fabric_trust::native_certificate::write_native_certificate;
    use fabric_trust::native_term_certificate::TERM_IDENTITY_PREFIX;

    let path = directory.join(MODEL_FILE);
    let db = rusqlite::Connection::open(&path).unwrap();
    change(&db);
    drop(db);
    let seal = physical::seal(&path).unwrap();
    assert_ne!(seal.sha256, original.sha256);
    assert_eq!(seal.model_id, format!("sha256:{}", seal.sha256));
    std::fs::write(directory.join(SEAL_FILE), seal.to_json().unwrap()).unwrap();
    let mut certificate = read_native_certificate(directory).unwrap();
    assert_eq!(
        certificate.fabric_identity,
        format!("{TERM_IDENTITY_PREFIX}{}", original.model_id)
    );
    certificate.fabric_identity = format!("{TERM_IDENTITY_PREFIX}{}", seal.model_id);
    write_native_certificate(directory, &certificate).unwrap();
}

#[test]
fn a_saved_wiring_warning_is_checked_with_pin_evidence_and_diagnostic_without_it() {
    const SOURCE: &str = "examples/designs/dual-rail-clos/design-wired-crossed-warning.json";
    let expected = source_graph_findings(&root().join(SOURCE));
    let wiring = expected
        .iter()
        .find(|row| row["details"]["kind"] == "wiring_mismatch")
        .unwrap();
    assert_eq!(wiring["check_name"], "verify.IsolationIndependence");
    assert_eq!(wiring["details"]["contract"], "trunks_a");
    assert_eq!(wiring["severity"], "warning");
    assert_eq!(wiring["passed"], false);

    let work = tempfile::tempdir().unwrap();
    let input = stage_example(work.path(), SOURCE);
    let manifest: Value = serde_json::from_slice(&std::fs::read(&input).unwrap()).unwrap();

    std::fs::write(&input, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let (_producer, model) = build_checked_dir(input.to_str().unwrap());
    let (seal, mut stored) = crate::common::verified_model(&model);
    assert!(seal.graph.is_none());

    let source_checked = validate_dir(
        &model,
        &["--require-checked", "--sources", input.to_str().unwrap()],
    );
    assert!(source_checked.status.success(), "{}", text(&source_checked));
    assert_eq!(authority_of(&source_checked)["evidence_level"], "checked");
    assert_eq!(report_findings(&source_checked), expected);
    std::fs::remove_dir_all(input.parent().unwrap()).unwrap();
    let current = validate_dir(&model, &["--require-checked"]);
    assert!(current.status.success(), "{}", text(&current));
    assert_eq!(authority_of(&current)["evidence_level"], "checked");
    assert_eq!(report_findings(&current), expected);

    // Every mutation starts from the verified original, including the original seal.
    let fork = |name: &str| {
        let copy = work.path().join(name);
        copy_graph(&model, &copy);
        copy
    };
    let forged_report = fork("forged-warning.graph");
    let mut forged = stored.clone();
    let warning = forged
        .checks
        .iter_mut()
        .find(|row| row["details"]["kind"] == "wiring_mismatch")
        .unwrap();
    warning["message"] = "invented wiring warning".into();
    reseal_physical_finding(&forged_report, &seal, &forged.checks);
    let hidden = validate_dir(
        &forged_report,
        &["--require-checked", "--checks", "graph.uniform_degree"],
    );
    assert!(!hidden.status.success(), "{}", text(&hidden));
    assert!(hidden.stdout.is_empty(), "{}", text(&hidden));
    assert!(
        text(&hidden).contains("verify.IsolationIndependence"),
        "{}",
        text(&hidden)
    );

    let update_graph_digest = |directory: &Path| {
        use fabric_trust::native_term_certificate::TERM_GRAPH_PREFIX;
        let (_, saved) = crate::common::verified_model(directory);
        let mut certificate = read_native_certificate(directory).unwrap();
        certificate.graph_digest =
            format!("{TERM_GRAPH_PREFIX}{}", saved.graph.certificate_digest());
        fabric_trust::native_certificate::write_native_certificate(directory, &certificate)
            .unwrap();
    };
    let incomplete = fork("missing-pin-capture.graph");
    reseal_physical_with(&incomplete, &seal, |db| {
        assert_eq!(
            db.execute(
                "delete from definition_assessment where name='wiring_hop_capture'",
                []
            )
            .unwrap(),
            1
        );
    });
    let stale = validate_dir(&incomplete, &["--require-checked"]);
    assert!(!stale.status.success());
    assert!(
        text(&stale).contains("stored graph tables"),
        "{}",
        text(&stale)
    );
    update_graph_digest(&incomplete);
    let broken = validate_dir(
        &incomplete,
        &["--require-checked", "--checks", "graph.uniform_degree"],
    );
    assert!(!broken.status.success(), "{}", text(&broken));
    assert!(broken.stdout.is_empty(), "{}", text(&broken));
    assert!(
        text(&broken).contains("saved wiring rules lack their pin capture"),
        "{}",
        text(&broken)
    );

    // Before wiring range capture this design had no fixed-pin assertions.
    // Its warning preceded independent verification of the selected HDL pins.
    let model = fork("missing-pin-ranges.graph");
    reseal_physical_with(&model, &seal, |db| {
        assert_eq!(
            db.execute(
                "delete from definition_assessment where name='wiring_pin_ranges'",
                []
            )
            .unwrap(),
            1
        );
        assert!(
            db.execute(
                "delete from definition_assessment where name='fixed_port_alias_ranges'",
                []
            )
            .unwrap()
                > 0
        );
    });
    update_graph_digest(&model);
    let (seal, _) = crate::common::verified_model(&model);
    let diagnostic = validate_dir(&model, &[]);
    assert!(diagnostic.status.success(), "{}", text(&diagnostic));
    assert_eq!(
        authority_of(&diagnostic)["evidence_level"],
        "diagnostic_only"
    );
    let findings = report_findings(&diagnostic);
    let (coverage, original) = findings.split_last().unwrap();
    assert_eq!(original, expected);
    assert_eq!(coverage["check_name"], "validate.rederivation");
    let checked = coverage["message"]
        .as_str()
        .unwrap()
        .split_once("; the other checks")
        .unwrap()
        .0;
    assert!(checked.contains("graph.uniform_degree"), "{checked}");
    assert!(
        !checked.contains("verify.IsolationIndependence"),
        "{checked}"
    );
    let strict = validate_dir(&model, &["--require-checked"]);
    assert!(!strict.status.success(), "{}", text(&strict));
    assert_eq!(report_findings(&strict), findings);
    assert_eq!(
        authority_of(&strict),
        serde_json::json!({
            "policy":"require_checked", "evidence_level":"diagnostic_only", "policy_satisfied":false
        })
    );

    let degree = stored
        .checks
        .iter_mut()
        .find(|row| row["check_name"] == "graph.uniform_degree")
        .unwrap();
    degree["message"] = "invented switch degree".into();
    reseal_physical_finding(&model, &seal, &stored.checks);
    let error = validate_dir(
        &model,
        &[
            "--require-checked",
            "--checks",
            "verify.CableLengthFeasibility",
        ],
    );
    assert!(!error.status.success(), "{}", text(&error));
    assert!(error.stdout.is_empty(), "{}", text(&error));
    assert!(
        text(&error).contains(
            "the stored check graph.uniform_degree differs from the check recomputed from the saved terms"
        ),
        "{}",
        text(&error)
    );
}

#[test]
fn saved_nanodc_rederives_uniform_degree_and_rejects_a_resealed_finding() {
    const SOURCE: &str = "examples/designs/nanodc-mixed-media/design.v";
    const CHECK: &str = "graph.uniform_degree";
    let work = tempfile::tempdir().unwrap();
    let flat = flat_checked_oracle(SOURCE);
    let oracle = fabric_validate::graph::word_uniform_degree(
        &fabric_validate::graph::summarize_uniform_degree(&flat.graph()),
    );
    assert!(oracle.passed);
    let expected = serde_json::to_value(oracle).unwrap();

    let input = stage_example(work.path(), SOURCE);
    let (_producer, graph) = build_checked_dir(input.to_str().unwrap());
    let (seal, mut stored) = crate::common::verified_model(&graph);
    assert!(seal.graph.is_none());
    assert!(!graph.join("meta.json").exists());
    std::fs::rename(input.parent().unwrap(), work.path().join("hidden")).unwrap();

    let output = validate_dir(&graph, &[]);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(authority_of(&output)["evidence_level"], "checked");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let rows = report["checks"].as_array().unwrap();
    let degree = rows.iter().find(|row| row["check_name"] == CHECK).unwrap();
    assert_eq!(
        serde_json::to_vec(degree).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
    assert!(rows
        .iter()
        .all(|row| row["check_name"] != "validate.rederivation"));
    let strict = validate_dir(&graph, &["--require-checked"]);
    assert!(strict.status.success(), "{}", text(&strict));
    assert_eq!(authority_of(&strict)["evidence_level"], "checked");

    let false_finding = stored
        .checks
        .iter_mut()
        .find(|row| row["check_name"] == CHECK)
        .unwrap();
    false_finding["message"] = "unverified switch degree".into();
    reseal_physical_finding(&graph, &seal, &stored.checks);
    let rejected = validate_dir(&graph, &[]);
    assert!(!rejected.status.success(), "{}", text(&rejected));
    assert!(rejected.stdout.is_empty(), "{}", text(&rejected));
    assert!(
        text(&rejected).contains("the stored report row graph.uniform_degree differs"),
        "{}",
        text(&rejected)
    );
}

#[test]
fn saved_nanodc_rederives_unlocated_cable_reach_and_rejects_a_resealed_finding() {
    use fabric_verify::structure_cable_diagnostics::{
        summarize_cable_length_feasibility, word_cable_length_feasibility,
    };

    const SOURCE: &str = "examples/designs/nanodc-mixed-media/design.v";
    const CHECK: &str = "verify.CableLengthFeasibility";
    let work = tempfile::tempdir().unwrap();
    let flat = flat_checked_oracle(SOURCE);
    let expected = serde_json::to_value(word_cable_length_feasibility(
        &summarize_cable_length_feasibility(&flat.fabric),
    ))
    .unwrap();
    assert_eq!(expected["details"]["physical_cable_count"], 8);
    assert_eq!(expected["details"]["unknown_stock_cable_count"], 0);
    assert_eq!(expected["details"]["unknown_geometry_cable_count"], 8);
    assert!(expected["message"].as_str().unwrap().contains(
        "'lab/bench/data/rack/trays[0]/data_a' has stock 300 mm and minimum reach unknown (connector lab/bench/data/rack/trays[0]/data_a/a"
    ));

    let input = stage_example(work.path(), SOURCE);
    let (_producer, graph) = build_checked_dir(input.to_str().unwrap());
    let (seal, mut stored) = crate::common::verified_model(&graph);
    assert!(seal.graph.is_none());
    assert!(!graph.join("meta.json").exists());
    std::fs::rename(input.parent().unwrap(), work.path().join("hidden")).unwrap();

    let false_finding = stored
        .checks
        .iter_mut()
        .find(|row| row["check_name"] == CHECK)
        .unwrap();
    assert_eq!(
        serde_json::to_vec(false_finding).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );

    let output = validate_dir(&graph, &[]);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(authority_of(&output)["evidence_level"], "checked");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let rows = report["checks"].as_array().unwrap();
    let reach = rows.iter().find(|row| row["check_name"] == CHECK).unwrap();
    assert_eq!(
        serde_json::to_vec(reach).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
    assert!(rows
        .iter()
        .all(|row| row["check_name"] != "validate.rederivation"));
    let strict = validate_dir(&graph, &["--require-checked"]);
    assert!(strict.status.success(), "{}", text(&strict));
    assert_eq!(authority_of(&strict)["evidence_level"], "checked");

    false_finding["details"]["unknown_stock_cable_count"] = 1.into();
    reseal_physical_finding(&graph, &seal, &stored.checks);
    let rejected = validate_dir(&graph, &[]);
    assert!(!rejected.status.success(), "{}", text(&rejected));
    assert!(rejected.stdout.is_empty(), "{}", text(&rejected));
    assert!(
        text(&rejected).contains("the stored report row verify.CableLengthFeasibility differs"),
        "{}",
        text(&rejected)
    );
}

#[test]
fn saved_cable_reach_orders_generated_indices_like_graph_ir() {
    use fabric_verify::structure_cable_diagnostics::{
        summarize_cable_length_feasibility, word_cable_length_feasibility,
    };

    const SOURCE: &str = "examples/designs/nanodc-mixed-media/design.v";
    const CHECK: &str = "verify.CableLengthFeasibility";
    let work = tempfile::tempdir().unwrap();
    let input = stage_example(work.path(), SOURCE);
    let design = std::fs::read_to_string(&input).unwrap();
    let changed = design
        .replace("i = 0; i < 3; i = i + 1", "i = 2; i <= 10; i = i + 4")
        .replace("down_a[i]", "down_a[(i - 2) / 4]")
        .replace("down_b[i]", "down_b[(i - 2) / 4]");
    assert_ne!(design, changed);
    std::fs::write(&input, changed).unwrap();
    let constraints = input.with_file_name("constraints.tcl");
    let authored = std::fs::read_to_string(&constraints).unwrap();
    let changed = authored.replace(
        "for {set i 0} {$i < 3} {incr i}",
        "for {set i 2} {$i <= 10} {incr i 4}",
    );
    assert_ne!(authored, changed);
    std::fs::write(constraints, changed).unwrap();

    let flat = flat_checked_oracle(input.to_str().unwrap());
    let expected = serde_json::to_value(word_cable_length_feasibility(
        &summarize_cable_length_feasibility(&flat.fabric),
    ))
    .unwrap();
    assert_eq!(expected["details"]["physical_cable_count"], 8);
    assert!(expected["message"]
        .as_str()
        .unwrap()
        .contains("first cable 'lab/bench/data/rack/trays[2]/data_a'"));

    let manifest = input.with_file_name("design.json");
    let document: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();

    std::fs::write(manifest, serde_json::to_vec(&document).unwrap()).unwrap();
    let (_producer, graph) = build_checked_dir(input.to_str().unwrap());
    let (seal, mut stored) = crate::common::verified_model(&graph);
    assert!(seal.graph.is_none());
    let held = stored
        .checks
        .iter_mut()
        .find(|row| row["check_name"] == CHECK)
        .unwrap();
    assert_eq!(
        serde_json::to_vec(held).unwrap(),
        serde_json::to_vec(&expected).unwrap(),
        "sealed finding must match flat: sealed {} vs flat {}",
        held["message"],
        expected["message"]
    );
    std::fs::rename(input.parent().unwrap(), work.path().join("hidden")).unwrap();
    let output = validate_dir(&graph, &["--require-checked"]);
    assert!(output.status.success(), "{}", text(&output));
    assert_eq!(authority_of(&output)["evidence_level"], "checked");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    let reach = report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["check_name"] == CHECK)
        .unwrap();
    assert_eq!(
        serde_json::to_vec(reach).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );

    // Recreate the earlier producer's bytewise witness with a fresh seal and matching certificate identity.
    held["message"] = held["message"]
        .as_str()
        .unwrap()
        .replace("trays[2]", "trays[10]")
        .into();
    reseal_physical_finding(&graph, &seal, &stored.checks);
    let rejected = validate_dir(&graph, &["--require-checked"]);
    assert!(!rejected.status.success(), "{}", text(&rejected));
    assert!(rejected.stdout.is_empty(), "{}", text(&rejected));
    assert!(
        text(&rejected).contains("the stored report row verify.CableLengthFeasibility differs"),
        "{}",
        text(&rejected)
    );
}

#[test]
fn sealed_certificate_rejects_each_forged_claim_before_granting_authority() {
    use fabric_trust::native_term_certificate::TERM_GRAPH_PREFIX;
    use serde_json::json;

    let (_dir, graph) = build_checked_dir(LEAF_SPINE);
    let path = graph.join(NATIVE_CERTIFICATE_PATH);
    let original: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(validate_dir(&graph, &["--require-checked"])
        .status
        .success());
    for (field, forged, expected) in [
        (
            "/format",
            json!("computwin.native-design-certificate.v2"),
            "native certificate format",
        ),
        (
            "/slice_version",
            json!("computwin.native-checked-slice.v2"),
            "native certificate slice format",
        ),
        (
            "/anchor/encoding",
            json!("computwin.binding-anchor.v2"),
            "binding anchor",
        ),
        (
            "/anchor/bindings_digest",
            json!("sha256:00"),
            "certificate bindings digest differs",
        ),
        (
            "/elaboration/tool_version",
            json!("other"),
            "elaboration identity differs",
        ),
        (
            "/fabric_identity",
            json!("computwin.fabric-def.v1:sha256:00"),
            "not a term model identity",
        ),
        (
            "/graph_digest",
            json!(format!("{TERM_GRAPH_PREFIX}sha256:00")),
            "but the stored graph tables are",
        ),
        (
            "/checked_slices",
            json!([]),
            "certificate slice lists differ",
        ),
        (
            "/diagnostic_slices",
            json!(["forged"]),
            "certificate slice lists differ",
        ),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(field).unwrap() = forged;
        std::fs::write(&path, serde_json::to_vec(&changed).unwrap()).unwrap();
        let out = validate_dir(&graph, &["--require-checked"]);
        let diagnostic = text(&out);
        assert!(!out.status.success(), "{field}: {diagnostic}");
        assert!(diagnostic.contains(expected), "{field}: {diagnostic}");
    }
}

#[test]
fn checked_model_with_elaboration_evidence_reopens_with_checked_authority() {
    let dir = tempfile::tempdir().unwrap();
    let source = stage_example(dir.path(), LEAF_SPINE);
    let graph = dir.path().join("checked-evidence.graph");
    let output = cli(&[
        "build",
        source.to_str().unwrap(),
        "-o",
        graph.to_str().unwrap(),
        "--require-checked",
        "--emit-evidence",
    ]);
    assert!(output.status.success(), "{}", text(&output));
    assert!(crate::common::verified_model(&graph).0.graph.is_none());
    std::fs::remove_dir_all(source.parent().unwrap()).unwrap();
    let path = graph.join("elaboration-evidence.json");
    let original = std::fs::read(&path).unwrap();
    let reopened = validate_dir(&graph, &["--require-checked"]);
    assert!(reopened.status.success(), "{}", text(&reopened));
    let authority = authority_of(&reopened);
    assert_eq!(authority["evidence_level"], "checked");
    assert_eq!(authority["policy_satisfied"], true);
    let mut changed: fabric_verilog::elaborate::Evidence =
        serde_json::from_slice(&original).unwrap();
    changed.inputs[0].sha256 = "0".repeat(64);
    let mut extra_whitespace = original.clone();
    extra_whitespace.push(b'\n');
    for (what, bytes) in [
        ("malformed", b"tampered evidence".to_vec()),
        (
            "canonical wrong input digest",
            serde_json::to_vec_pretty(&changed).unwrap(),
        ),
        ("whitespace only", extra_whitespace),
    ] {
        std::fs::write(&path, bytes).unwrap();
        let tampered = validate_dir(&graph, &["--require-checked"]);
        assert!(!tampered.status.success(), "{what}: {}", text(&tampered));
        assert!(
            text(&tampered).contains(
                "elaboration-evidence.json differs from the authenticated elaboration evidence"
            ),
            "{what}: {}",
            text(&tampered)
        );
    }
    std::fs::write(path, original).unwrap();
    let restored = validate_dir(&graph, &["--require-checked"]);
    assert!(restored.status.success(), "{}", text(&restored));
    assert_eq!(authority_of(&restored), authority);
}

#[test]
fn diagnostic_persisted_directory_stays_diagnostic_and_fails_closed() {
    let dir = tempfile::tempdir().unwrap();
    let graph = dir.path().join("d.graph");
    assert!(cli(&["build", LEAF_SPINE, "-o", graph.to_str().unwrap()])
        .status
        .success());
    let out = validate_dir(&graph, &[]);
    assert!(out.status.success(), "{}", text(&out));
    assert_eq!(authority_of(&out)["evidence_level"], "diagnostic_only");
    assert!(!validate_dir(&graph, &["--require-checked"])
        .status
        .success());
    // A certificate copied next to a diagnostic marker earns nothing.
    let (_checked_dir, checked) = build_checked_dir(LEAF_SPINE);
    std::fs::create_dir_all(graph.join("trust")).unwrap();
    std::fs::copy(
        checked.join(NATIVE_CERTIFICATE_PATH),
        graph.join(NATIVE_CERTIFICATE_PATH),
    )
    .unwrap();
    let out = validate_dir(&graph, &["--require-checked"]);
    assert!(!out.status.success(), "{}", text(&out));
}

#[test]
fn inspect_verifies_checked_authority_and_reports_incomplete_model_dir_clearly() {
    fn copy_dir(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            let dst = to.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &dst);
            } else {
                std::fs::copy(entry.path(), dst).unwrap();
            }
        }
    }
    let (_checked_dir, checked) = build_checked_dir(LEAF_SPINE);
    let checked_out = cli(&["inspect", checked.to_str().unwrap()]);
    assert!(checked_out.status.success(), "{}", text(&checked_out));
    let checked_doc: Value = serde_json::from_slice(&checked_out.stdout).unwrap();
    assert_eq!(checked_doc["evidence_level"], "diagnostic_only");

    let sqlite_out = cli(&["inspect", checked.join("model.sqlite").to_str().unwrap()]);
    assert!(sqlite_out.status.success(), "{}", text(&sqlite_out));
    let sqlite_doc: Value = serde_json::from_slice(&sqlite_out.stdout).unwrap();
    assert_eq!(checked_doc, sqlite_doc);

    let tampered_dir = tempfile::tempdir().unwrap();
    let checked_tampered = tampered_dir.path().join("checked-tampered.graph");
    copy_dir(&checked, &checked_tampered);
    std::fs::write(checked_tampered.join("trust/authority.json"), b"{corrupt").unwrap();
    let tampered_out = cli(&["inspect", checked_tampered.to_str().unwrap()]);
    assert!(!tampered_out.status.success(), "{}", text(&tampered_out));

    let diag_dir = tempfile::tempdir().unwrap();
    let diag = diag_dir.path().join("diag.graph");
    assert!(cli(&["build", LEAF_SPINE, "-o", diag.to_str().unwrap()])
        .status
        .success());
    let diag_out = cli(&["inspect", diag.to_str().unwrap()]);
    assert!(diag_out.status.success(), "{}", text(&diag_out));
    let diag_doc: Value = serde_json::from_slice(&diag_out.stdout).unwrap();
    assert_eq!(diag_doc["evidence_level"], "diagnostic_only");

    let missing_sqlite = diag_dir.path().join("missing-sqlite.graph");
    copy_dir(&diag, &missing_sqlite);
    std::fs::remove_file(missing_sqlite.join("model.sqlite")).unwrap();
    let missing_out = cli(&["inspect", missing_sqlite.to_str().unwrap()]);
    assert!(!missing_out.status.success());
    let err = text(&missing_out);
    assert!(
        err.contains("has no sealed term model (model.sqlite)"),
        "expected missing model.sqlite error, got: {err}"
    );
}
