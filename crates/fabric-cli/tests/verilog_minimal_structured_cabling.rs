//! Actual diagnostic workspace workflow and explicit checked-source authority boundary.
use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
#[path = "support/fresh_model.rs"]
mod fresh_model;

fn term_doc(dir: &std::path::Path) -> Value {
    let (_, stored) = fresh_model::load(dir);
    let view = stored.flat_view().unwrap();
    serde_json::json!({
        "fabric": view.fabric,
        "component_bindings": view.component_bindings,
        "power_budgets": {"assessments": stored.disclosures().unwrap().power_budgets},
    })
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
}
fn success(output: Output) -> Vec<u8> {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}
#[test]
fn native_project_earns_checked_authority_and_diagnostic_graph_stays_diagnostic() {
    let tmp = tempfile::tempdir().unwrap();
    let native = root().join("tests/fixtures/verilog/direct/design.v");
    let diagnostic = tmp.path().join("native-diagnostic.graph");
    success(
        cli()
            .arg("build")
            .arg(&native)
            .arg("-o")
            .arg(&diagnostic)
            .output()
            .unwrap(),
    );
    let report: Value = serde_json::from_slice(&success(
        cli()
            .arg("validate")
            .arg(&diagnostic)
            .args(["--format", "json"])
            .output()
            .unwrap(),
    ))
    .unwrap();
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    // RT-ARCH-379 closes the native gap: `--require-checked` now certifies the
    // native project instead of being refused as diagnostic-only.
    let certified = tmp.path().join("native-checked.graph");
    success(
        cli()
            .arg("build")
            .arg(&native)
            .arg("--require-checked")
            .arg("-o")
            .arg(&certified)
            .output()
            .unwrap(),
    );
    assert!(certified.join("trust/native-design.json").is_file());
    let report: Value = serde_json::from_slice(&success(
        cli()
            .arg("validate")
            .arg(&native)
            .args(["--require-checked", "--format", "json"])
            .output()
            .unwrap(),
    ))
    .unwrap();
    assert_eq!(report["authority"]["evidence_level"], "checked");
    assert_eq!(report["authority"]["policy_satisfied"], true);
    // A persisted directory without its source is still diagnostic-only and fails closed.
    let rejection = cli()
        .arg("validate")
        .arg(&diagnostic)
        .args(["--require-checked", "--format", "json"])
        .output()
        .unwrap();
    assert!(!rejection.status.success());
    let report: Value = serde_json::from_slice(&rejection.stdout).unwrap();
    assert_eq!(report["authority"]["evidence_level"], "diagnostic_only");
    assert_eq!(report["authority"]["policy_satisfied"], false);
}

#[test]
fn minimal_structured_cabling_source_free_workspace_exports_exact_physical_routes() {
    use std::collections::{BTreeMap, BTreeSet};
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source");
    fs::create_dir(&source).unwrap();
    fs::create_dir(source.join("lib")).unwrap();
    let original = root().join("examples/designs/minimal-structured-cabling");
    for file in ["design.v", "constraints.tcl"] {
        fs::copy(original.join(file), source.join(file)).unwrap();
    }
    fs::copy(
        root().join("libraries/devices/minimal_structured_cabling.v"),
        source.join("lib/minimal_structured_cabling.v"),
    )
    .unwrap();
    fs::copy(
        root().join("specifications/configured/minimal-structured-cabling.json"),
        source.join("spec.json"),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = serde_json::json!(["lib"]);
    manifest["specifications"] = serde_json::json!(["spec.json"]);
    fs::write(
        source.join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    let validation: Value = serde_json::from_slice(&success(
        cli()
            .arg("validate")
            .arg(source.join("design.v"))
            .args(["--format", "json"])
            .output()
            .unwrap(),
    ))
    .unwrap();
    assert_eq!(validation["passed"], true);
    assert_eq!(validation["authority"]["evidence_level"], "diagnostic_only");
    let graph = tmp.path().join("minimal.graph");
    success(
        cli()
            .arg("build")
            .arg(source.join("design.v"))
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap(),
    );
    let model = term_doc(&graph);
    let model_bytes = fs::read(graph.join("model.sqlite")).unwrap();
    let before: Value =
        serde_json::from_slice(&success(cli().arg("inspect").arg(&graph).output().unwrap()))
            .unwrap();
    let f = &model["fabric"];
    for (key, count) in [
        ("computes", 4),
        ("switches", 3),
        ("racks", 5),
        ("panels", 4),
        ("connections", 8),
        ("connectors", 32),
        ("transceivers", 100),
    ] {
        assert_eq!(f[key].as_array().unwrap().len(), count, "{key}");
    }
    assert!(f["transceivers"]
        .as_array()
        .unwrap()
        .iter()
        .all(|t| t["part"].is_null() && t["catalog_ref"] == "sfp_25g_lc"));
    assert!(f["panels"]
        .as_array()
        .unwrap()
        .iter()
        .all(|p| p["geometry"].is_null()
            && p["position_3d"].is_null()
            && p["row_layout"] == serde_json::json!({"positions_per_row":48,"row_height_u":1})));
    let workspace = tmp.path().join("workspace");
    success(
        cli()
            .arg("design")
            .arg(source.join("design.v"))
            .arg("-w")
            .arg(&workspace)
            .output()
            .unwrap(),
    );
    let desired = fs::read(workspace.join("desired/model.sqlite")).unwrap();
    assert_eq!(
        term_doc(&workspace.join("desired"))["fabric"],
        model["fabric"]
    );
    fs::remove_dir_all(source).unwrap();
    let run = |args: &[&str]| {
        success(
            cli()
                .env("COMPUTWIN_YOSYS", "/missing/disabled-yosys")
                .args(args)
                .output()
                .unwrap(),
        )
    };
    let inspected: Value =
        serde_json::from_slice(&run(&["inspect", graph.to_str().unwrap()])).unwrap();
    assert_eq!(inspected, before);
    assert_eq!(term_doc(&graph), model);
    assert_eq!(fs::read(graph.join("model.sqlite")).unwrap(), model_bytes);
    let validation: Value = serde_json::from_slice(&run(&[
        "validate",
        graph.to_str().unwrap(),
        "--format",
        "json",
    ]))
    .unwrap();
    assert_eq!(validation["passed"], true);
    assert_eq!(validation["authority"]["evidence_level"], "diagnostic_only");
    let apply = tmp.path().join("applied");
    run(&[
        "render-artifacts",
        "-w",
        workspace.to_str().unwrap(),
        "-o",
        apply.to_str().unwrap(),
    ]);
    let review = tmp.path().join("review");
    run(&[
        "artifacts",
        "-w",
        workspace.to_str().unwrap(),
        "-o",
        review.to_str().unwrap(),
    ]);
    assert_eq!(
        fs::read(workspace.join("desired/model.sqlite")).unwrap(),
        desired
    );
    // Explicit original source pairing table, independent of native routes and exported labels.
    let row = "DC/HALL/rows[0]/row";
    let mut expected = BTreeSet::new();
    let mut panel_neighbors: BTreeMap<String, BTreeMap<usize, [String; 4]>> = BTreeMap::new();
    let mut segment = |a: String, b: String, mm: u64| {
        let mut endpoints = [a, b];
        endpoints.sort();
        assert!(expected.insert((endpoints, mm)));
    };
    for r in 0..2 {
        let rack = format!("{row}/racks[{r}]/rack");
        for n in 0..2 {
            let node = format!("{rack}/nodes[{n}]/node");
            let leafrack = format!("{row}/leaves[{n}]/rack");
            let panel = format!("{rack}/panel");
            let leafpanel = format!("{leafrack}/panel_scope/panel");
            segment(format!("{node}/nic0"), format!("{panel}/f{n}"), 1000);
            segment(format!("{panel}/b{n}"), format!("{leafpanel}/b{r}"), 5000);
            segment(
                format!("{leafpanel}/f{r}"),
                format!("{leafrack}/leaf/p{r}"),
                1000,
            );
            panel_neighbors.entry(panel.clone()).or_default().insert(
                n,
                [
                    node.clone(),
                    format!("{node}/nic0"),
                    leafpanel.clone(),
                    format!("{leafpanel}/b{r}"),
                ],
            );
            panel_neighbors
                .entry(leafpanel.clone())
                .or_default()
                .insert(
                    r,
                    [
                        format!("{leafrack}/leaf"),
                        format!("{leafrack}/leaf/p{r}"),
                        panel.clone(),
                        format!("{panel}/b{n}"),
                    ],
                );
        }
    }
    for l in 0..2 {
        for p in 0..2 {
            segment(
                format!("{row}/leaves[{l}]/rack/leaf/p{}", 16 + p),
                format!("DC/HALL/spine_row/rack/spine/p{}", l * 2 + p),
                10000,
            );
        }
    }
    for output in [&apply, &review] {
        let authority: Value =
            serde_json::from_slice(&fs::read(output.join("authority.json")).unwrap()).unwrap();
        assert_eq!(authority["evidence_level"], "diagnostic_only");
        let schedule = fs::read_to_string(output.join("cable_schedule.csv")).unwrap();
        let mut actual = BTreeSet::new();
        let mut ids = BTreeSet::new();
        for row in schedule.lines().skip(1) {
            let fields: Vec<_> = row.split(',').collect();
            assert_eq!(fields.len(), 18, "fixture has no CSV quoted fields: {row}");
            assert!(ids.insert(fields[0]));
            assert_eq!(fields[5], "LcDuplex");
            assert_eq!(fields[6], "LcDuplex");
            assert_eq!(fields[7], "2");
            for (owner, port) in [(fields[1], fields[2]), (fields[3], fields[4])] {
                assert_eq!(port.rsplit_once('/').unwrap().0, owner);
            }
            let mut ends = [fields[2].to_owned(), fields[4].to_owned()];
            ends.sort();
            assert!(actual.insert((
                ends,
                (fields[8].parse::<f64>().unwrap() * 1000.).round() as u64
            )));
        }
        assert_eq!(actual, expected);
        let bom_text = fs::read_to_string(output.join("bom.csv")).unwrap();
        assert!(
            bom_text.starts_with(
                "category,description,specification,part_status,manufacturer,part_number,\
                 model,vendor,sku,uom,role,connector_a,connector_b,medium,strands,length_m,form_factor,\
                 capacity_gbps,height_u,quantity\n"
            ),
            "{bom_text}"
        );
        let bom = crate::common::csv_maps(&output.join("bom.csv"));
        assert_eq!(
            crate::common::category_quantity(&bom, "compute"),
            4,
            "{bom:?}"
        );
        let role_quantity = |role: &str| {
            bom.iter()
                .filter(|row| row["category"] == "switch" && row["role"] == role)
                .map(|row| row["quantity"].parse::<u64>().unwrap())
                .sum::<u64>()
        };
        assert_eq!(role_quantity("leaf"), 2, "{bom:?}");
        assert_eq!(role_quantity("spine"), 1, "{bom:?}");
        assert!(
            bom.iter().any(|row| row["category"] == "cable"
                && row["medium"] == "fiber"
                && !row["connector_a"].is_empty()),
            "{bom:?}"
        );
        assert!(
            bom.iter()
                .any(|row| row["category"] == "patch_panel_chassis" && row["quantity"] != "0"),
            "{bom:?}"
        );
    }
    // RT-ARCH-757 labels v3: one row per cable end, labels at most 16 chars.
    assert_eq!(
        fs::read_to_string(apply.join("cable_labels.csv"))
            .unwrap()
            .lines()
            .count(),
        33
    );
    assert!(crate::common::csv_maps(&apply.join("cable_labels.csv"))
        .iter()
        .all(|row| row["label"].len() <= 16));
    // Manifest carries exact panel identity; filenames are deliberately opaque.
    let manifest: Value =
        serde_json::from_slice(&fs::read(apply.join("panels/manifest.v1.json")).unwrap()).unwrap();
    let entries = manifest["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 4);
    for entry in entries {
        let id = entry["panel_id"].as_str().unwrap();
        let bytes = fs::read(apply.join(entry["relative_path"].as_str().unwrap())).unwrap();
        let table = std::str::from_utf8(&bytes).unwrap();
        let mut actual = BTreeMap::new();
        for row in table.lines().skip(1) {
            // panel, rack, u, zero_based_position, front_terminal,
            // front_faceplate, front_device, front_port, back_terminal, back_faceplate,
            // back_device, back_port
            let cells: Vec<_> = row.split(',').collect();
            assert_eq!(cells.len(), 12);
            assert_eq!(cells[0], id, "{row}");
            actual.insert(
                cells[3].parse::<usize>().unwrap(),
                [
                    cells[6].into(),
                    cells[7].into(),
                    cells[10].into(),
                    cells[11].into(),
                ],
            );
        }
        assert_eq!(actual, panel_neighbors[id]);
    }
}
