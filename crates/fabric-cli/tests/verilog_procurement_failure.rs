//! Actual source-free CLI admission, complementing the independent source oracle.
use serde_json::{json, Value};
use std::{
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
#[test]
fn procurement_and_failure_validate_build_and_reopen_without_sources() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (project, computers, switches, racks, optics, panels, connections) in [
        ("procurement-fabric", 16, 12, 16, 672, 12, 64),
        ("failure-demo", 8, 6, 10, 200, 8, 16),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::create_dir(source.join("lib")).unwrap();
        let original = root.join(format!("examples/designs/{project}"));
        // Exercise the actual public manifest/library roots before hermetic copying.
        ok(cli()
            .arg("validate")
            .arg(original.join("design.v"))
            .output()
            .unwrap());
        for file in ["design.v", "constraints.tcl", "specifications.json"] {
            fs::copy(original.join(file), source.join(file)).unwrap();
        }
        for (file, target) in [
            ("libraries/devices/procurement_failure.v", "devices.v"),
            ("libraries/devices/edge_enterprise.v", "shared_devices.v"),
            ("libraries/topologies/edge_enterprise.v", "topologies.v"),
        ] {
            fs::copy(root.join(file), source.join("lib").join(target)).unwrap();
        }
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(original.join("design.json")).unwrap()).unwrap();
        manifest["library_dirs"] = json!(["lib"]);
        manifest["specifications"] = json!(["specifications.json"]);
        fs::write(
            source.join("design.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        let validated: Value = serde_json::from_slice(&ok(cli()
            .arg("validate")
            .arg(source.join("design.v"))
            .args(["--format", "json"])
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(validated["passed"], true);
        assert_eq!(validated["authority"]["evidence_level"], "diagnostic_only");
        let graph = directory.path().join("wiring.graph");
        ok(cli()
            .arg("build")
            .arg(source.join("design.v"))
            .arg("-o")
            .arg(&graph)
            .output()
            .unwrap());
        let (f, expected) = crate::common::inspect_sealed_fixture(&graph);
        let (anchored_seal, _) = crate::common::verified_model(&graph);
        crate::common::assert_source_anchor_rebuilds(&source.join("design.v"), &anchored_seal);
        assert_eq!(
            f["device_rack_placements"].as_object().unwrap().len(),
            computers + switches + panels
        );
        for (key, count) in [
            ("computes", computers),
            ("switches", switches),
            ("racks", racks),
            ("transceivers", optics),
            ("panels", panels),
            ("connections", connections),
            ("connectors", connections * 4),
        ] {
            assert_eq!(f[key].as_array().unwrap().len(), count, "{project} {key}");
        }
        for panel in f["panels"].as_array().unwrap() {
            assert_eq!(
                panel["row_layout"],
                json!({"positions_per_row":24,"row_height_u":1})
            );
            assert!(
                panel["geometry"].is_null()
                    && panel["position_3d"].is_null()
                    && panel["part"].is_null()
            );
            let id = panel["id"].as_str().unwrap();
            assert_eq!(
                f["device_rack_placements"][id]["start_u"],
                if id.contains("/racks[") { 1 } else { 42 }
            );
        }
        for computer in f["computes"].as_array().unwrap() {
            assert_eq!(
                computer["num_nics"],
                if project == "procurement-fabric" {
                    2
                } else {
                    1
                }
            );
            assert_eq!(computer["height_u"], 1);
            assert!(computer["position_3d"].is_null() && computer["part"].is_null());
        }
        fs::remove_dir_all(source).unwrap();
        if project == "procurement-fabric" {
            // Artifact generation consumes the saved model after authoring removal.
            let workspace = directory.path().join("workspace");
            let artifacts = directory.path().join("artifacts");
            ok(cli()
                .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
                .arg("design")
                .arg(&graph)
                .arg("-w")
                .arg(&workspace)
                .output()
                .unwrap());
            ok(cli()
                .arg("render-artifacts")
                .arg("-w")
                .arg(&workspace)
                .arg("-o")
                .arg(&artifacts)
                .output()
                .unwrap());
            let schedule = fs::read_to_string(artifacts.join("cable_schedule.csv")).unwrap();
            assert_eq!(
                schedule.lines().count(),
                129,
                "all128 physical cable segments"
            );
            // RT-ARCH-757 labels v3: one row per cable end (this design has
            // no cable assemblies), every label at most 16 characters.
            let labels = fs::read_to_string(artifacts.join("cable_labels.csv")).unwrap();
            assert_eq!(labels.lines().count(), 257);
            let label_rows = crate::common::csv_maps(&artifacts.join("cable_labels.csv"));
            assert!(
                label_rows.iter().all(|row| row["label"].len() <= 16),
                "{label_rows:?}"
            );
            let manifest: Value = serde_json::from_slice(
                &fs::read(artifacts.join("panels/manifest.v1.json")).unwrap(),
            )
            .unwrap();
            let entries = manifest["entries"].as_array().unwrap();
            assert_eq!(entries.len(), panels);
            let native: fabric_model::FabricDef = serde_json::from_value(f.clone()).unwrap();
            let mut owners = std::collections::BTreeMap::new();
            for (path, ports) in native
                .computes
                .iter()
                .map(|d| (&d.path, &d.ports))
                .chain(native.switches.iter().map(|d| (&d.path, &d.ports)))
            {
                for port in ports {
                    owners.insert(port.path.as_str(), path.as_str());
                }
            }
            for panel in &native.panels {
                for port in panel
                    .front_ports
                    .as_ref()
                    .expect("exact front inventory")
                    .iter()
                    .chain(panel.back_ports.as_ref().expect("exact back inventory"))
                {
                    owners.insert(port.as_str(), panel.id.as_str());
                }
            }
            let mut populated = 0;
            for entry in entries {
                let sheet =
                    fs::read_to_string(artifacts.join(entry["relative_path"].as_str().unwrap()))
                        .unwrap();
                for row in sheet.lines().skip(1) {
                    // These fixture identities contain no CSV delimiters or quotes.
                    // panel, rack, u, zero_based_position, front_terminal,
                    // front_faceplate, front_device, front_port, back_terminal, back_faceplate, back_device, back_port
                    let fields: Vec<_> = row.split(',').collect();
                    assert_eq!(fields.len(), 12);
                    assert_eq!(fields[0], entry["panel_id"].as_str().unwrap(), "{row}");
                    for (owner, port) in [(fields[6], fields[7]), (fields[10], fields[11])] {
                        assert_eq!(owners.get(port).copied(), Some(owner), "{row}");
                        assert!(
                            !owner.is_empty(),
                            "all authored panel terminals are connected"
                        );
                    }
                    populated += 1;
                }
            }
            assert_eq!(populated, 64, "32 compute and32 leaf panel positions");
            let prices =
                root.join("examples/customer-evals/costed_bom_procurement/sample_prices.json");
            ok(cli()
                .arg("costed-bom")
                .arg("-w")
                .arg(&workspace)
                .arg("--price-list")
                .arg(prices)
                .arg("-o")
                .arg(&artifacts)
                .output()
                .unwrap());
            let bom = crate::common::csv_maps(&artifacts.join("costed_bom.csv"));
            let (items, summary): (Vec<_>, Vec<_>) =
                bom.iter().partition(|row| !row["category"].is_empty());
            assert!(!items.is_empty(), "{bom:?}");
            for row in &items {
                assert_eq!(row["price_status"], "unpriced", "{row:?}");
                assert_eq!(row["line_total"], "", "unpriced line total");
                assert_eq!(row["unit_price"], "", "no price inferred from descriptions");
            }
            assert!(
                summary
                    .iter()
                    .all(|row| row["price_status"] != "grand_total"),
                "{bom:?}"
            );
            let unpriced_lines = summary
                .iter()
                .filter(|row| row["price_status"] == "unpriced_lines")
                .map(|row| row["quantity"].clone())
                .collect::<Vec<_>>();
            assert_eq!(unpriced_lines, [items.len().to_string()], "{bom:?}");
        } else {
            let fabric: fabric_model::FabricDef = serde_json::from_value(f.clone()).unwrap();
            let access_port = &fabric.computes[0].ports[0].path;
            let spine_ports: std::collections::BTreeSet<_> = fabric
                .switches
                .iter()
                .filter(|s| s.tier == "spine")
                .flat_map(|s| s.ports.iter().map(|p| p.path.as_str()))
                .collect();
            let access = fabric
                .connections
                .iter()
                .find(|c| &c.src_path == access_port || &c.dst_path == access_port)
                .unwrap();
            let redundant = fabric
                .connections
                .iter()
                .find(|c| {
                    spine_ports.contains(c.src_path.as_str())
                        || spine_ports.contains(c.dst_path.as_str())
                })
                .unwrap();
            for (connection, partition) in [(access, true), (redundant, false)] {
                assert!(!connection.segment_cable_ids.is_empty());
                for cable in &connection.segment_cable_ids {
                    let output = ok(cli()
                        .arg("-v")
                        .arg("simulate")
                        .arg(&graph)
                        .arg("--fail-cable")
                        .arg(cable)
                        .output()
                        .unwrap());
                    let text = String::from_utf8(output).unwrap();
                    assert!(
                        text.contains(&format!(
                            "Splits a previously connected GraphIR component: {partition}"
                        )),
                        "segment {cable}: {text}"
                    );
                }
            }
        }
        let inspected: Value = serde_json::from_slice(&ok(cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("inspect")
            .arg(&graph)
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(inspected, expected);
        let validated: Value = serde_json::from_slice(&ok(cli()
            .env("COMPUTWIN_YOSYS", "/nonexistent/disabled-yosys")
            .arg("validate")
            .arg(&graph)
            .args(["--format", "json"])
            .output()
            .unwrap()))
        .unwrap();
        assert_eq!(validated["passed"], true);
        assert_eq!(validated["authority"]["evidence_level"], "diagnostic_only");
    }
}
