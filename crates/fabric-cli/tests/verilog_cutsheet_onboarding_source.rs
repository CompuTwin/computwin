//! Actual getting-started 06 and cut-sheet native authoring, then source-free
//! saved-model inspection, validation and artifact workflows.
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    process::{Command, Output},
};

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn ok(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

struct Expected {
    project: &'static str,
    counts: [(&'static str, usize); 7],
    domains: usize,
    optics: &'static [(&'static str, u64)],
    lengths: &'static [(u64, usize)],
}

fn project_builds_and_reopens_without_sources(expected: Expected) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let directory = tempfile::tempdir().unwrap();
    let source = directory.path().join("source");
    fs::create_dir_all(source.join("lib")).unwrap();
    let original = root.join("examples/designs").join(expected.project);
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    let mut sources = vec![json!("design.v")];
    for library in manifest["sources"].as_array().unwrap().iter().skip(1) {
        let path = original.join(library.as_str().unwrap());
        // Device and topology directories are flattened with their directory name.
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        fs::copy(&path, source.join("lib").join(&name)).unwrap();
        sources.push(json!(format!("lib/{name}")));
    }
    manifest["sources"] = json!(sources);
    fs::copy(
        original.join(manifest["specifications"][0].as_str().unwrap()),
        source.join("specifications.json"),
    )
    .unwrap();
    manifest["specifications"] = json!(["specifications.json"]);
    fs::write(
        source.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();

    let report: Value = serde_json::from_slice(&ok(cli()
        .arg("validate")
        .arg(source.join("design.v"))
        .args(["--format", "json"])
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(report["passed"], true);
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    let graph = directory.path().join("model.graph");
    ok(cli()
        .arg("build")
        .arg(source.join("design.v"))
        .arg("-o")
        .arg(&graph)
        .output()
        .unwrap());
    let (f, built) = crate::common::inspect_sealed_fixture(&graph);
    for (field, count) in expected.counts {
        assert_eq!(f[field].as_array().unwrap().len(), count, "{field}");
    }
    assert!(f["internal_topology"]
        .get("logical_links")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty));
    // An empty domain contract is omitted from the persisted model.
    assert_eq!(
        f.get("required_reachability_domains")
            .map_or(0, |domains| domains.as_object().unwrap().len()),
        expected.domains
    );
    let mut optics = BTreeMap::<String, u64>::new();
    for optic in f["transceivers"].as_array().unwrap() {
        assert!(optic["part"].is_null());
        *optics
            .entry(optic["catalog_ref"].as_str().unwrap().into())
            .or_default() += 1;
    }
    assert_eq!(
        optics,
        expected
            .optics
            .iter()
            .map(|(k, v)| (k.to_string(), *v))
            .collect()
    );
    for computer in f["computes"].as_array().unwrap() {
        assert!(computer["part"].is_null() && computer["position_3d"].is_null());
    }

    let workspace = directory.path().join("workspace");
    ok(cli()
        .arg("design")
        .arg(source.join("design.v"))
        .arg("-w")
        .arg(&workspace)
        .output()
        .unwrap());
    let desired_path = workspace
        .join("desired")
        .join(fabric_engine::model_store::MODEL_FILE);
    let desired = fs::read(&desired_path).unwrap();
    assert_eq!(
        desired,
        fs::read(graph.join(fabric_engine::model_store::MODEL_FILE)).unwrap()
    );
    fs::remove_dir_all(&source).unwrap();
    assert!(!source.exists());
    let reopened: Value = serde_json::from_slice(&ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("inspect")
        .arg(&graph)
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(reopened, built);
    let report: Value = serde_json::from_slice(&ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("validate")
        .arg(&graph)
        .args(["--format", "json"])
        .output()
        .unwrap()))
    .unwrap();
    assert_eq!(report["passed"], true);
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    // The saved physical cable inventory and stock lengths survive without the
    // sources: every connection segment is a configured cable and vice versa.
    let (_, stored) = crate::common::verified_model(&graph);
    let mut configured = BTreeMap::new();
    fabric_engine::build::routes::for_each_cable_placement(&stored.model, &mut |cable| {
        let nm = cable.cable_type.length_nm.unwrap().nm();
        assert_eq!(nm % 1_000_000, 0, "{nm} nm is not whole mm");
        assert!(configured.insert(cable.path, nm / 1_000_000).is_none());
        Ok(())
    })
    .unwrap();
    let mut segments = std::collections::BTreeSet::new();
    for connection in f["connections"].as_array().unwrap() {
        for segment in connection["segment_cable_ids"].as_array().unwrap() {
            segments.insert(segment.as_str().unwrap().to_owned());
        }
    }
    assert_eq!(segments, configured.keys().cloned().collect());
    let mut lengths = BTreeMap::new();
    for class in fabric_engine::term_graph::link_configurations(&stored).unwrap() {
        let nm = class.length_nm.unwrap();
        assert_eq!(nm % 1_000_000, 0, "{nm} nm is not whole mm");
        *lengths.entry(nm / 1_000_000).or_insert(0usize) += usize::try_from(class.cables).unwrap();
    }
    assert_eq!(lengths, expected.lengths.iter().copied().collect());

    // Construction artifacts are produced from the saved model alone.
    let artifacts = directory.path().join("artifacts");
    ok(cli()
        .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
        .arg("artifacts")
        .arg("-w")
        .arg(&workspace)
        .arg("-o")
        .arg(&artifacts)
        .output()
        .unwrap());
    assert_eq!(fs::read(&desired_path).unwrap(), desired);
    // The schedule is exactly the saved configured cable inventory: one row
    // per configured cable, with its saved stock length.
    let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
    let mut scheduled = BTreeMap::new();
    let mut ids = std::collections::BTreeSet::new();
    for row in schedule.lines().skip(1) {
        let cells: Vec<_> = row.split(',').collect();
        assert_eq!(cells.len(), 18, "{row}");
        assert!(ids.insert(cells[0].to_owned()), "duplicate cable {row}");
        let length = (cells[8].parse::<f64>().unwrap() * 1000.).round() as u64;
        assert_eq!(configured.get(cells[0]), Some(&length), "{row}");
        *scheduled.entry(length).or_insert(0usize) += 1;
    }
    assert_eq!(ids.len(), configured.len());
    assert_eq!(scheduled, lengths);
}

#[test]
fn gs06_checked_resolved_project_builds_and_reopens_without_sources() {
    project_builds_and_reopens_without_sources(Expected {
        project: "onboarding-checked-resolved",
        counts: [
            ("computes", 2),
            ("switches", 3),
            ("racks", 5),
            ("panels", 0),
            ("connections", 4),
            ("transceivers", 8),
            ("connectors", 8),
        ],
        domains: 0,
        optics: &[("optic", 8)],
        lengths: &[(2000, 2), (4000, 2)],
    });
}

#[test]
fn cutsheet_co_constraints_project_builds_and_reopens_without_sources() {
    project_builds_and_reopens_without_sources(Expected {
        project: "cutsheet-co-constraints",
        counts: [
            ("computes", 4),
            ("switches", 4),
            ("racks", 6),
            ("panels", 0),
            ("connections", 8),
            ("transceivers", 16),
            ("connectors", 16),
        ],
        domains: 0,
        optics: &[("sfp_100g_lc", 16)],
        lengths: &[(3000, 4), (18000, 4)],
    });
}

#[test]
fn cutsheet_sample_infer_project_builds_and_reopens_without_sources() {
    project_builds_and_reopens_without_sources(Expected {
        project: "cutsheet-sample-infer",
        counts: [
            ("computes", 8),
            ("switches", 2),
            ("racks", 3),
            ("panels", 2),
            ("connections", 16),
            ("transceivers", 72),
            ("connectors", 64),
        ],
        domains: 0,
        optics: &[("osfp_400g_mpo12", 72)],
        lengths: &[(1000, 16), (3000, 8), (6000, 8)],
    });
}

#[test]
fn observed_links_keep_the_site_to_die_assembly_endpoints() {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/designs/site-to-die/design.v");
    let (_archive, _seal, stored) = crate::common::build_physical_archive(&source);
    let mut fabric = stored.fabric().unwrap();
    let observed = fabric_reconcile::fabric_to_observed(
        &fabric,
        fabric_reconcile::Evidence::synthetic_now("site-to-die"),
    )
    .unwrap();
    assert_eq!(observed.links.len(), 18);
    assert_eq!(observed.links.len(), fabric.connections.len());
    let mut common_types = BTreeMap::new();
    for (link, connection) in observed.links.iter().zip(&fabric.connections) {
        assert_eq!(
            (&link.src_port, &link.dst_port),
            (&connection.src_path, &connection.dst_path)
        );
        assert_eq!(link.medium, Some(connection.medium));
        assert_eq!(link.cable_id, connection.cable_name);
        assert_eq!(
            link.length_m,
            connection.length_nm.map(fabric_model::Length::meters)
        );
        *common_types
            .entry(link.connector_type.as_deref())
            .or_insert(0) += 1;
    }
    assert_eq!(
        common_types,
        BTreeMap::from([(None, 9), (Some("LcDuplex"), 5), (Some("UsbC4Plug"), 4)])
    );
    let utility = observed
        .links
        .iter()
        .find(|link| link.cable_id.as_deref() == Some("SITE/utility"))
        .unwrap();
    assert_eq!(
        (utility.src_device.as_str(), utility.src_port.as_str()),
        ("SITE", "SITE/feed/out")
    );
    assert_eq!(
        (utility.dst_device.as_str(), utility.dst_port.as_str()),
        ("SITE", "SITE/ups/feed")
    );
    assert_eq!(utility.medium, Some(fabric_model::CableMedium::Copper));
    assert_eq!(utility.connector_type, None);
    let plan = fabric_reconcile::reconcile_with_link_scope(
        &fabric,
        &observed,
        &Default::default(),
        fabric_reconcile::ReconcileLinkScope::All,
    );
    assert_eq!(plan.summary.matched, 18);
    assert!(plan.diffs.is_empty());

    // A face with the same capacity as the true C19 socket does not mate
    // with this C20 plug. The matching cable ID alone is insufficient.
    let cord = "SITE/hall/feeds[0]/ups_to_pdu";
    let end = fabric
        .end_faces
        .iter_mut()
        .find(|face| face.conductor == cord && face.at == "SITE/ups/out0")
        .unwrap();
    assert_eq!(
        (end.own.as_str(), end.face.as_deref()),
        ("IecC20", Some("IecC19"))
    );
    end.face = Some("IecC13".into());
    let conflict = format!(
        "connection '{cord}' has conflicting endpoint connector types 'IecC20' and 'IecC19'"
    );
    let error = fabric_reconcile::fabric_to_observed(
        &fabric,
        fabric_reconcile::Evidence::synthetic_now("cross-mated site-to-die end"),
    )
    .unwrap_err();
    assert_eq!(error.to_string(), conflict);

    let end = fabric
        .end_faces
        .iter_mut()
        .find(|face| face.conductor == cord && face.at == "SITE/ups/out0")
        .unwrap();
    end.face = Some("IecC19".into());
    let mut extra = fabric
        .connectors
        .iter()
        .find(|connector| connector.mate_key.as_deref() == Some(cord))
        .unwrap()
        .clone();
    extra.id = fabric_model::connector_id::ConnectorId::Opaque("extra-cord-end".into());
    extra.authored_cable_id = None;
    extra.bind_port = None;
    fabric.connectors.push(extra);
    let error = fabric_reconcile::fabric_to_observed(
        &fabric,
        fabric_reconcile::Evidence::synthetic_now("third site-to-die mate"),
    )
    .unwrap_err();
    assert_eq!(error.to_string(), conflict);
}
