use fabric_engine::model_store::{self, Seal, StoredModel};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(args)
        .output()
        .unwrap()
}
fn ok(out: Output) -> Output {
    assert!(
        out.status.success(),
        "stdout:{}\nstderr:{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    out
}
fn project(dir: &Path) {
    fs::create_dir(dir).unwrap();
    for file in ["design.v", "design.json", "devices.json"] {
        fs::copy(
            root().join("tests/fixtures/verilog/direct").join(file),
            dir.join(file),
        )
        .unwrap();
    }
    set_height(dir, 1);
}

fn stage_closed_racks(
    tmp: &Path,
    name: &str,
    module: &str,
    copies: usize,
    change_length: bool,
    rooms: usize,
) -> (PathBuf, fabric_model::FabricDef) {
    stage_closed_racks_with_names(
        tmp,
        name,
        module,
        copies,
        change_length,
        rooms,
        ["link", "first"],
    )
}

fn stage_closed_racks_with_names(
    tmp: &Path,
    name: &str,
    module: &str,
    copies: usize,
    change_length: bool,
    rooms: usize,
    [cable_name, first]: [&str; 2],
) -> (PathBuf, fabric_model::FabricDef) {
    let dir = tmp.join(name);
    project(&dir);
    let manifest = dir.join("design.json");
    let mut input: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    input["constraints"] = json!(["constraints.tcl"]);
    fs::write(manifest, serde_json::to_vec(&input).unwrap()).unwrap();
    let mut tcl = String::from(
            "create_network_domain existing\n\
             set_property RT_REACHABILITY_TERMINALS [concat [get_pins left/uplink] [get_pins right/uplink]] [get_domains existing]\n",
        );
    let source = dir.join("design.v");
    if copies != 0 {
        let original = fs::read_to_string(&source).unwrap();
        let (declarations, top) = original.split_once("module design;\n").unwrap();
        let top = top.strip_suffix("endmodule\n").unwrap();
        let (cable_module, parameter, cable, instance) = if change_length {
            let devices = dir.join("devices.json");
            let mut catalog: Value = serde_json::from_slice(&fs::read(&devices).unwrap()).unwrap();
            let mut adjustable = catalog["components"][1].clone();
            adjustable["id"] = json!("example.adjustable-fiber.v1");
            adjustable["facts"]["length"]["value"] = json!({"parameter": "LENGTH_MM"});
            catalog["components"]
                .as_array_mut()
                .unwrap()
                .push(adjustable);
            fs::write(devices, serde_json::to_vec(&catalog).unwrap()).unwrap();
            (
                    "(* blackbox, rt_spec=\"example.adjustable-fiber.v1\" *) module adjustable_fiber #(parameter LENGTH_MM=1000)(inout wire a,b); endmodule",
                    "#(parameter LENGTH_MM=1000)",
                    "adjustable_fiber #(.LENGTH_MM(LENGTH_MM))",
                    "#(.LENGTH_MM(1000 + 1000*(i == 1)))",
                )
        } else {
            ("", "", "fiber", "")
        };
        let racks = format!("genvar i; for (i=0; i<{copies}; i=i+1) begin: added\n{module} {instance} rack();\nend\n");
        let hierarchy = if rooms == 0 {
            format!("module design;\n{top}\n{racks}endmodule\n")
        } else {
            format!("module room;\n{racks}endmodule\nmodule design;\n{top}\ngenvar g; for (g=0; g<{rooms}; g=g+1) begin: groups\nroom area();\nend\nendmodule\n")
        };
        fs::write(
            &source,
            format!(
                "{declarations}\n{cable_module}\nmodule {module} {parameter};\n\
                     wire a, b;\nserver {first}(.uplink(a));\nserver second(.uplink(b));\n\
                     {cable} {cable_name}(.a(a), .b(b));\nendmodule\n{hierarchy}"
            ),
        )
        .unwrap();
        tcl.push_str(&format!(
                "current_block {module} {{\ncreate_network_domain local\n\
                 set_property RT_REACHABILITY_TERMINALS [concat [get_pins {first}/uplink] [get_pins second/uplink]] [get_domains local]\n}}\n"
            ));
    }
    fs::write(dir.join("constraints.tcl"), tcl).unwrap();
    let archive = tmp.join(format!("{name}.graph"));
    ok(run(&[
        "build",
        source.to_str().unwrap(),
        "-o",
        archive.to_str().unwrap(),
    ]));
    assert!(!archive.join("meta.json").exists());
    let (anchored_seal, saved_model) = crate::common::verified_model(&archive);
    crate::common::assert_source_anchor_rebuilds(&source, &anchored_seal);
    let flat = saved_model.fabric().unwrap();
    fs::remove_dir_all(dir).unwrap();
    (archive, flat)
}

fn compare_closed_rack_models(a: &fabric_model::FabricDef, b: &fabric_model::FabricDef) -> Value {
    use fabric_reconcile::{Evidence, Lens, ReconcileOptions};
    let observed = fabric_reconcile::fabric_to_observed(b, Evidence::import_now("flat")).unwrap();
    serde_json::to_value(fabric_reconcile::reconcile(
        a,
        &observed,
        &ReconcileOptions {
            lens: Lens::Mixed,
            stale_days: 30,
        },
    ))
    .unwrap()
}
fn diff_closed_rack_archives(a: &Path, b: &Path) -> (Value, String) {
    let diff = ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args([
            "diff",
            a.join("model.sqlite").to_str().unwrap(),
            b.to_str().unwrap(),
            "--format",
            "json",
        ])
        .env("B10B_DEBUG", "1")
        .env("COMPUTWIN_STAGE_TIMING", "1")
        .env("COMPUTWIN_YOSYS", "/missing/no-hdl-tool")
        .output()
        .unwrap());
    let stages = String::from_utf8(diff.stderr).unwrap();
    assert!(
        !stages
            .lines()
            .any(|line| line.starts_with("stage_timing flat_")),
        "{stages}"
    );
    (serde_json::from_slice(&diff.stdout).unwrap(), stages)
}

#[test]
fn detached_diff_groups_repeated_routes_under_absent_root_scopes() {
    let tmp = tempfile::tempdir().unwrap();
    let (base, flat_base) = stage_closed_racks(tmp.path(), "base", "unused", 0, false, 0);
    let (changed, flat_changed) =
        stage_closed_racks(tmp.path(), "changed", "added_rack", 4, false, 0);
    let (overlap, flat_overlap) =
        stage_closed_racks(tmp.path(), "overlap", "renamed_rack", 2, false, 0);
    let (geometry, flat_geometry) =
        stage_closed_racks(tmp.path(), "geometry", "geometry_rack", 2, true, 0);
    let archives = [&base, &changed, &overlap, &geometry];
    let before = archives.map(|archive| tree(archive));
    let mut placed_walks = Vec::new();
    for (a, b, fa, fb, first, count, kind) in [
        (
            &base,
            &changed,
            &flat_base,
            &flat_changed,
            0,
            4,
            "Unexpected",
        ),
        (&changed, &base, &flat_changed, &flat_base, 0, 4, "Missing"),
        (
            &overlap,
            &changed,
            &flat_overlap,
            &flat_changed,
            2,
            2,
            "Unexpected",
        ),
        (
            &changed,
            &overlap,
            &flat_changed,
            &flat_overlap,
            2,
            2,
            "Missing",
        ),
    ] {
        let oracle = compare_closed_rack_models(fa, fb);
        let (actual, stages) = diff_closed_rack_archives(a, b);
        assert_eq!(actual["summary"], oracle["summary"], "{stages}");
        let rows = actual["diffs"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "{actual}");
        assert_eq!(rows[0][kind]["run"]["count"], count);
        let source = if kind == "Missing" {
            "desired_src"
        } else {
            "observed_src"
        };
        let target = if kind == "Missing" {
            "desired_dst"
        } else {
            "observed_dst"
        };
        for (ordinal, row) in oracle["diffs"].as_array().unwrap().iter().enumerate() {
            let prefix = format!("added[{}]/rack", first + ordinal);
            assert_eq!(row[kind][source], format!("{prefix}/first/nic0"));
            assert_eq!(row[kind][target], format!("{prefix}/second/nic0"));
        }
        assert_eq!(oracle["diffs"].as_array().unwrap().len(), count);
        for field in [source, target] {
            assert_eq!(rows[0][kind][field], oracle["diffs"][0][kind][field]);
        }
        assert_eq!(rows[0][kind]["run"]["row"], "link");
        assert_eq!(
            rows[0][kind]["run"]["context"],
            json!([format!("added[{first}]"), "rack"])
        );
        assert_eq!(
            rows[0][kind]["description"],
            format!(
                "{} x {count}",
                oracle["diffs"][0][kind]["description"].as_str().unwrap()
            )
        );
        if kind == "Unexpected" {
            assert_eq!(
                rows[0][kind]["cable_id"],
                oracle["diffs"][0][kind]["cable_id"]
            );
        }
        placed_walks.push(
            stages
                .lines()
                .filter(|line| line.starts_with("walk "))
                .map(str::to_owned)
                .collect::<Vec<_>>(),
        );
    }
    assert_eq!(
        placed_walks,
        vec![Vec::<String>::new(); 4],
        "partial root overlap walks no placed routes"
    );

    // The second exact root path has the same terminals and a different
    // length. Comparing only the first shared path would hide this finding.
    let (actual, stages) = diff_closed_rack_archives(&changed, &geometry);
    let oracle = compare_closed_rack_models(&flat_changed, &flat_geometry);
    assert_eq!(
        actual["summary"], oracle["summary"],
        "negative geometry summary: {stages}"
    );
    let rows = actual["diffs"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{actual}");
    let conflict = rows.iter().find_map(|row| row.get("Conflict")).unwrap();
    let missing = rows.iter().find_map(|row| row.get("Missing")).unwrap();
    let oracle_rows = oracle["diffs"].as_array().unwrap();
    let expected_conflict = oracle_rows
        .iter()
        .find_map(|row| row.get("Conflict"))
        .unwrap();
    for field in [
        "desired_src",
        "desired_dst",
        "field",
        "desired_value",
        "observed_value",
        "description",
    ] {
        assert_eq!(conflict[field], expected_conflict[field], "{field}");
    }
    assert_eq!(conflict["desired_src"], "added[1]/rack/first/nic0");
    assert_eq!(conflict["desired_dst"], "added[1]/rack/second/nic0");
    assert_eq!(conflict["field"], "length_m");
    assert_eq!(conflict["desired_value"], "1");
    assert_eq!(conflict["observed_value"], "2");
    assert_eq!(missing["run"]["count"], 2);
    assert_eq!(missing["run"]["context"], json!(["added[2]", "rack"]));
    let expected_missing = oracle_rows
        .iter()
        .find_map(|row| row.get("Missing"))
        .unwrap();
    for field in ["desired_src", "desired_dst"] {
        assert_eq!(missing[field], expected_missing[field]);
    }
    assert!(
        !stages.lines().any(|line| line.starts_with("walk ")),
        "root-owned routes with different peer lengths walked placements: {stages}"
    );
    let (reverse, reverse_stages) = diff_closed_rack_archives(&geometry, &changed);
    let reverse_oracle = compare_closed_rack_models(&flat_geometry, &flat_changed);
    assert_eq!(reverse["summary"], reverse_oracle["summary"]);
    let conflict_of = |report: &Value| {
        report["diffs"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|row| row.get("Conflict"))
            .unwrap()
            .clone()
    };
    let reverse_conflict = conflict_of(&reverse);
    let expected_conflict = conflict_of(&reverse_oracle);
    for field in [
        "desired_src",
        "desired_dst",
        "field",
        "desired_value",
        "observed_value",
        "description",
    ] {
        assert_eq!(reverse_conflict[field], expected_conflict[field], "{field}");
    }
    assert_eq!(reverse_conflict["desired_value"], "2");
    assert_eq!(reverse_conflict["observed_value"], "1");
    let added = reverse["diffs"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|row| row.get("Unexpected"))
        .unwrap();
    assert_eq!(added["run"]["count"], 2);
    assert_eq!(added["observed_src"], "added[2]/rack/first/nic0");
    assert_eq!(added["observed_dst"], "added[2]/rack/second/nic0");
    assert!(
        !reverse_stages.lines().any(|line| line.starts_with("walk ")),
        "{reverse_stages}"
    );
    assert_eq!(before, archives.map(|archive| tree(archive)));
}

#[test]
fn detached_diff_aligns_closed_cables_in_repeated_rooms() {
    let tmp = tempfile::tempdir().unwrap();
    let (one, physical_one) = stage_closed_racks(tmp.path(), "one", "rack_one", 12, false, 3);
    let (two, physical_two) = stage_closed_racks(tmp.path(), "two", "rack_two", 12, true, 3);
    let archives = [&one, &two];
    let before = archives.map(|archive| tree(archive));
    for (a, b, fa, fb) in [
        (&one, &two, &physical_one, &physical_two),
        (&two, &one, &physical_two, &physical_one),
    ] {
        let (report, stages) = diff_closed_rack_archives(a, b);
        let oracle = compare_closed_rack_models(fa, fb);
        assert_eq!(report["summary"], oracle["summary"], "{stages}");
        assert_eq!(report["summary"]["conflicts"], 3);
        let rows = report["diffs"].as_array().unwrap();
        let expected = oracle["diffs"].as_array().unwrap();
        assert_eq!(expected.len(), 3);
        let grouped = a == &two;
        assert_eq!(rows.len(), if grouped { 1 } else { 3 });
        let first = "groups[0]/area/added[1]/rack";
        if grouped {
            let run = &rows[0]["Conflict"]["run"];
            assert_eq!(run["count"], 3);
            assert_eq!(run["row"], "link");
            assert_eq!(
                run["context"],
                json!(["groups[0]", "area", "added[1]", "rack"])
            );
            let seal = Seal::from_json(&fs::read(a.join(model_store::SEAL_FILE)).unwrap()).unwrap();
            let stored = model_store::read_sealed(&a.join(model_store::MODEL_FILE), &seal).unwrap();
            let term = fabric_reconcile::term_delta::identities(&stored.model)
                [run["term"].as_str().unwrap()];
            let start = stored.model.family_ordinal(term, first).unwrap().unwrap();
            for room in 0..3 {
                assert_eq!(
                    stored
                        .model
                        .family_path_at(term, start + room)
                        .unwrap()
                        .unwrap(),
                    format!("groups[{room}]/area/added[1]/rack")
                );
            }
        }
        for (room, entry) in expected.iter().enumerate() {
            let reference = &entry["Conflict"];
            let conflict = &rows[if grouped { 0 } else { room }]["Conflict"];
            let context = format!("groups[{room}]/area/added[1]/rack");
            assert_eq!(reference["desired_src"], format!("{context}/first/nic0"));
            for field in ["field", "desired_value", "observed_value"] {
                assert_eq!(conflict[field], reference[field], "{field}");
            }
            for field in ["desired_src", "desired_dst", "description"] {
                let actual = conflict[field].as_str().unwrap();
                let expanded = if grouped {
                    let value = if field == "description" {
                        actual.strip_suffix(" x 3").unwrap()
                    } else {
                        actual
                    };
                    value.replace(first, &context)
                } else {
                    actual.to_owned()
                };
                assert_eq!(expanded, reference[field].as_str().unwrap(), "{field}");
            }
        }
        assert!(
            !stages.lines().any(|line| line.starts_with("walk ")),
            "nested closed routes walked placements: {stages}"
        );
    }
    assert_eq!(before, archives.map(|archive| tree(archive)));
}

#[test]
fn detached_diff_groups_routes_inside_an_absent_room() {
    compare_missing_racks(12, 2, 1, 12);
}

#[test]
fn detached_diff_counts_absent_racks_inside_shared_rooms() {
    compare_missing_racks(8, 3, 3, 4);
}

fn compare_missing_racks(peer_racks: usize, peer_rooms: usize, absent_runs: usize, run_len: usize) {
    let tmp = tempfile::tempdir().unwrap();
    let (wide, flat_wide) = stage_closed_racks(tmp.path(), "wide", "desired_rack", 12, false, 3);
    let (peer, flat_peer) = stage_closed_racks(
        tmp.path(),
        "peer",
        "observed_rack",
        peer_racks,
        true,
        peer_rooms,
    );
    let archives = [&wide, &peer];
    let before = archives.map(|archive| tree(archive));
    let mut walks = Vec::new();
    for (a, b, fa, fb) in [
        (&wide, &peer, &flat_wide, &flat_peer),
        (&peer, &wide, &flat_peer, &flat_wide),
    ] {
        let (report, stages) = diff_closed_rack_archives(a, b);
        let reference = compare_closed_rack_models(fa, fb);
        assert_eq!(report["summary"], reference["summary"]);
        assert_eq!(report["summary"]["conflicts"], peer_rooms);
        let absent = if a == &wide { "Missing" } else { "Unexpected" };
        let (src, dst) = if a == &wide {
            ("desired_src", "desired_dst")
        } else {
            ("observed_src", "observed_dst")
        };
        let rows = report["diffs"].as_array().unwrap();
        let independent = reference["diffs"].as_array().unwrap();
        let missing: Vec<_> = independent
            .iter()
            .filter_map(|row| row.get(absent))
            .collect();
        let grouped: Vec<_> = rows.iter().filter_map(|row| row.get(absent)).collect();
        assert_eq!(
            (missing.len(), grouped.len()),
            (absent_runs * run_len, absent_runs)
        );
        let seal = Seal::from_json(&fs::read(wide.join(model_store::SEAL_FILE)).unwrap()).unwrap();
        let stored = model_store::read_sealed(&wide.join(model_store::MODEL_FILE), &seal).unwrap();
        let terms = fabric_reconcile::term_delta::identities(&stored.model);
        let mut actual = std::collections::BTreeSet::new();
        for (i, group) in grouped.iter().enumerate() {
            let run = &group["run"];
            assert_eq!(run["count"], run_len);
            assert_eq!(run["row"], "link");
            let term = terms[run["term"].as_str().unwrap()];
            let first = run["context"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect::<Vec<_>>()
                .join("/");
            let (room, rack) = if peer_rooms == 3 {
                (i, peer_racks)
            } else {
                (peer_rooms, 0)
            };
            assert_eq!(first, format!("groups[{room}]/area/added[{rack}]/rack"));
            let start = stored.model.family_ordinal(term, &first).unwrap().unwrap();
            for rank in start..start + run_len as u128 {
                let owner = stored.model.family_path_at(term, rank).unwrap().unwrap();
                actual.insert((
                    group[src].as_str().unwrap().replacen(&first, &owner, 1),
                    group[dst].as_str().unwrap().replacen(&first, &owner, 1),
                ));
            }
        }
        let expected = missing
            .iter()
            .map(|entry| {
                (
                    entry[src].as_str().unwrap().to_owned(),
                    entry[dst].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(actual, expected);
        let conflicts: Vec<_> = rows.iter().filter_map(|row| row.get("Conflict")).collect();
        let expected: Vec<_> = independent
            .iter()
            .filter_map(|row| row.get("Conflict"))
            .collect();
        assert_eq!(expected.len(), peer_rooms);
        let grouped_conflict = a == &peer;
        assert_eq!(
            conflicts.len(),
            if grouped_conflict { 1 } else { peer_rooms }
        );
        if grouped_conflict {
            assert_eq!(conflicts[0]["run"]["count"], peer_rooms);
        }
        for (room, reference) in expected.iter().enumerate() {
            let conflict = conflicts[if grouped_conflict { 0 } else { room }];
            for field in ["desired_value", "observed_value", "field"] {
                assert_eq!(conflict[field], reference[field]);
            }
            for field in ["desired_src", "desired_dst"] {
                let actual = conflict[field].as_str().unwrap();
                let named = if grouped_conflict {
                    actual.replacen("groups[0]", &format!("groups[{room}]"), 1)
                } else {
                    actual.to_owned()
                };
                assert_eq!(named, reference[field].as_str().unwrap());
            }
        }
        walks.extend(
            stages
                .lines()
                .filter(|s| s.starts_with("walk "))
                .map(str::to_owned),
        );
    }
    assert_eq!(before, archives.map(|archive| tree(archive)));
    assert!(
        walks.is_empty(),
        "placed routes walked in nested room comparison: {walks:?}"
    );
}

fn set_height(dir: &Path, height: u32) {
    let p = dir.join("devices.json");
    let mut v: Value = serde_json::from_slice(&fs::read(&p).unwrap()).unwrap();
    v["components"][0]["facts"]["rack_units"] =
        json!({"value":{"literal":height},"unit":"rack_units"});
    fs::write(p, serde_json::to_vec(&v).unwrap()).unwrap();
}
#[derive(Debug, PartialEq)]
struct Saved {
    stored: StoredModel,
    digest: String,
}

impl Saved {
    // The independent, deliberately small flat oracle for this fixture.
    fn fabric(&self) -> fabric_model::FabricDef {
        self.stored.fabric().unwrap()
    }

    fn height(&self) -> Option<u32> {
        self.fabric().computes[0].height_u
    }
}

fn saved(ws: &Path) -> Saved {
    let seal = Seal::from_json(&fs::read(ws.join(SEAL)).expect("native integrity seal")).unwrap();
    let stored = model_store::read_sealed(&ws.join(MODEL), &seal).unwrap();
    Saved {
        stored,
        digest: seal.sha256,
    }
}
fn changes(ws: &str) -> Vec<Value> {
    serde_json::from_slice(&ok(run(&["change", "log", "-w", ws, "--format", "json"])).stdout)
        .unwrap()
}
#[test]
fn native_design_fact_revision_and_revert_preserve_complete_model_without_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source");
    project(&source);
    let workspace = tmp.path().join("ws");
    let ws = workspace.to_str().unwrap();
    let input = source.join("design.v");
    let input = input.to_str().unwrap();
    ok(run(&["design", input, "-w", ws]));
    let first = saved(&workspace);
    let comparison: Value =
        serde_json::from_slice(&ok(run(&["diff", input, input, "--format", "json"])).stdout)
            .unwrap();
    assert_eq!(
        comparison["summary"]["matched"],
        first.fabric().connections.len()
    );
    assert_eq!(comparison["diffs"], json!([]));
    let initial = changes(ws);
    assert_eq!(initial.len(), 1);
    assert_eq!(first.height(), Some(1));
    assert!(!first.stored.bindings.terms.is_empty());
    assert!(first
        .stored
        .sources
        .iter()
        .any(|source| source.path.ends_with("devices.json")));
    ok(run(&["design", input, "-w", ws]));
    assert_eq!(
        changes(ws).len(),
        1,
        "unchanged native inputs must not produce a revision"
    );
    set_height(&source, 2);
    ok(run(&[
        "change",
        "apply",
        "-w",
        ws,
        "-m",
        "height only",
        input,
    ]));
    let second = saved(&workspace);
    assert_eq!(first.fabric().connections, second.fabric().connections);
    assert_eq!(second.height(), Some(2));
    let history = changes(ws);
    assert_eq!(history.len(), 2);
    assert_ne!(history[0]["result_state"], history[1]["result_state"]);
    for field in ["links_added", "links_removed", "links_changed"] {
        assert_eq!(
            history[1]["expected_delta"][field],
            json!([]),
            "fact-only revision has no cable delta"
        );
    }
    fs::remove_dir_all(&source).unwrap();
    let reverted = Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args([
            "change",
            "revert",
            "-w",
            ws,
            history[1]["id"].as_str().unwrap(),
        ])
        .env("COMPUTWIN_YOSYS", "/missing/no-hdl-tool")
        .output()
        .unwrap();
    ok(reverted);
    assert_eq!(
        saved(&workspace),
        first,
        "revert must restore exact native facts and producer metadata"
    );
    let mut owner = fabric_workspace::Workspace::open(&workspace).unwrap();
    let observed: fabric_reconcile::ObservedTopology = serde_json::from_value(
        json!({"name":"empty","gathered_at":"2026-01-01T00:00:00Z","devices":[],"links":[]}),
    )
    .unwrap();
    owner.save_observed(&observed).unwrap();
    ok(run(&["plan", "-w", ws, "--lens", "desired-only"]));
    let plan = owner.load_latest_plan().unwrap().unwrap();
    let flat = first.fabric();
    let connection = &flat.connections[0];
    assert_eq!(plan.plan().summary.missing, 1);
    assert!(matches!(
        &plan.plan().diffs[..],
        [fabric_reconcile::Diff::Missing {
            desired_src, desired_dst, ..
        }] if desired_src == &connection.src_path && desired_dst == &connection.dst_path
    ));
    let artifacts = tmp.path().join("artifacts");
    ok(run(&[
        "artifacts",
        "-w",
        ws,
        "--output",
        artifacts.to_str().unwrap(),
    ]));
    let authority: Value =
        serde_json::from_slice(&fs::read(workspace.join("desired/authority.json")).unwrap())
            .unwrap();
    assert!(!authority.to_string().contains("\"checked\""));
}

fn tree(path: &Path) -> std::collections::BTreeMap<PathBuf, Option<Vec<u8>>> {
    fn walk(
        root: &Path,
        at: &Path,
        out: &mut std::collections::BTreeMap<PathBuf, Option<Vec<u8>>>,
    ) {
        for entry in fs::read_dir(at).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                out.insert(p.strip_prefix(root).unwrap().into(), None);
                walk(root, &p, out);
            } else {
                out.insert(
                    p.strip_prefix(root).unwrap().into(),
                    Some(fs::read(&p).unwrap()),
                );
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(path, path, &mut out);
    out
}
type Tree = std::collections::BTreeMap<PathBuf, Option<Vec<u8>>>;
/// Replace the workspace at `path` with exactly `tree`.
fn restore(path: &Path, tree: &Tree) {
    if path.exists() {
        fs::remove_dir_all(path).unwrap();
    }
    fs::create_dir(path).unwrap();
    for (relative, bytes) in tree {
        let p = path.join(relative);
        if let Some(bytes) = bytes {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, bytes).unwrap();
        } else {
            fs::create_dir_all(p).unwrap();
        }
    }
}
/// The state a crash leaves: tree `later` with the files in `from_earlier`
/// taken from tree `earlier` (absent there means absent) and `removed` gone.
fn crash_tree(earlier: &Tree, later: &Tree, from_earlier: &[&str], removed: &[&str]) -> Tree {
    let mut tree = later.clone();
    for file in from_earlier {
        let key = PathBuf::from(file);
        match earlier.get(&key) {
            Some(bytes) => tree.insert(key, bytes.clone()),
            None => tree.remove(&key),
        };
    }
    for file in removed {
        tree.remove(&PathBuf::from(file));
    }
    tree
}
const MODEL: &str = "desired/model.sqlite";
const SEAL: &str = "desired/trust/model.sqlite.json";
const AUTHORITY: &str = "desired/authority.json";
const META: &str = "workspace.json";
const AUDIT: &str = "audit/log.jsonl";
fn model_bytes(tree: &Tree) -> (Vec<u8>, Vec<u8>) {
    (
        tree[&PathBuf::from(MODEL)].clone().unwrap(),
        tree[&PathBuf::from(SEAL)].clone().unwrap(),
    )
}
fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}
/// Two real revisions of the direct fixture: tree A after `design` at
/// height 1, tree B after `change apply` at height 2 (HEAD-desired = h2).
struct Revisions {
    _tmp: tempfile::TempDir,
    source: PathBuf,
    input: String,
    workspace: PathBuf,
    a: Tree,
    b: Tree,
    first: Saved,
    second: Saved,
}
fn revisions() -> Revisions {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source");
    project(&source);
    let workspace = tmp.path().join("ws");
    let ws = workspace.to_str().unwrap().to_owned();
    let input = source.join("design.v").to_str().unwrap().to_owned();
    ok(run(&["design", &input, "-w", &ws]));
    let (a, first) = (tree(&workspace), saved(&workspace));
    set_height(&source, 2);
    ok(run(&[
        "change", "apply", "-w", &ws, "-m", "height 2", &input,
    ]));
    let (b, second) = (tree(&workspace), saved(&workspace));
    Revisions {
        _tmp: tmp,
        source,
        input,
        workspace,
        a,
        b,
        first,
        second,
    }
}
#[test]
fn invalid_native_source_and_prior_workspace_state_reject_without_mutation() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source");
    project(&source);
    let workspace = tmp.path().join("ws");
    let ws = workspace.to_str().unwrap();
    let input = source.join("design.v");
    let input = input.to_str().unwrap();
    let valid = fs::read(input).unwrap();
    fs::write(input, "invalid HDL").unwrap();
    assert!(!run(&["design", input, "-w", ws]).status.success());
    assert!(!workspace.exists());
    assert!(!run(&["change", "apply", "-w", ws, "-m", "bad", input])
        .status
        .success());
    assert!(!workspace.exists());
    fs::write(input, &valid).unwrap();
    ok(run(&["design", input, "-w", ws]));
    let original = tree(&workspace);
    let genesis = changes(ws)[0]["id"].as_str().unwrap().to_owned();
    for malformed in ["source", "model", "unsealed_edit", "missing_model", "refs"] {
        match malformed {
            "source" => fs::write(input, "invalid HDL").unwrap(),
            "model" => fs::write(workspace.join(MODEL), "{}").unwrap(),
            // A missing seal is recovered only for HEAD's exact document
            // (RT-ARCH-768); one appended byte is not that document.
            "unsealed_edit" => {
                fs::remove_file(workspace.join(SEAL)).unwrap();
                let model = workspace.join(MODEL);
                let mut bytes = fs::read(&model).unwrap();
                bytes.push(b' ');
                fs::write(model, bytes).unwrap();
            }
            // Neither file is an interrupted first save (RT-ARCH-768); a seal
            // without its model is a pair the tool never writes.
            "missing_model" => {
                fs::remove_file(workspace.join(MODEL)).unwrap();
            }
            _ => fs::write(
                workspace.join("timeline/refs.json"),
                "{\"HEAD-desired\":\"unknown\"}\n",
            )
            .unwrap(),
        };
        let before = tree(&workspace);
        assert!(
            !run(&["design", input, "-w", ws]).status.success(),
            "{malformed}"
        );
        assert_eq!(tree(&workspace), before, "{malformed} changed workspace");
        // Every writer checks the prior pair before its timeline commit.
        assert!(
            !run(&["change", "apply", "-w", ws, "-m", "bad", input])
                .status
                .success(),
            "{malformed}: change apply"
        );
        assert_eq!(tree(&workspace), before, "{malformed}: change apply wrote");
        if ["model", "unsealed_edit", "missing_model"].contains(&malformed) {
            assert!(
                !run(&["change", "revert", "-w", ws, &genesis])
                    .status
                    .success(),
                "{malformed}: change revert"
            );
            assert_eq!(tree(&workspace), before, "{malformed}: change revert wrote");
        }
        fs::write(input, &valid).unwrap();
        restore(&workspace, &original);
    }
    set_height(&source, 2);
    ok(run(&["change", "apply", "-w", ws, "-m", "second", input]));
    let history = changes(ws);
    let base = history[1]["base_state"].as_str().unwrap();
    fs::write(
        workspace.join(format!("timeline/objects/sha256/{base}.blob")),
        "corrupt",
    )
    .unwrap();
    let before = tree(&workspace);
    assert!(!run(&[
        "change",
        "revert",
        "-w",
        ws,
        history[1]["id"].as_str().unwrap()
    ])
    .status
    .success());
    assert_eq!(tree(&workspace), before);
}

#[test]
fn divergent_valid_native_state_requires_capture_before_design_change_or_revert() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source");
    project(&source);
    let workspace = tmp.path().join("ws");
    let ws = workspace.to_str().unwrap();
    ok(run(&[
        "design",
        source.join("design.v").to_str().unwrap(),
        "-w",
        ws,
    ]));
    let original = changes(ws);
    let normalized = tmp.path().join("normalized.graph");
    ok(run(&[
        "build",
        source.join("design.v").to_str().unwrap(),
        "-o",
        normalized.to_str().unwrap(),
    ]));
    set_height(&source, 2);
    let divergent = tmp.path().join("divergent.graph");
    ok(run(&[
        "build",
        source.join("design.v").to_str().unwrap(),
        "-o",
        divergent.to_str().unwrap(),
    ]));
    fs::copy(divergent.join("model.sqlite"), workspace.join(MODEL)).unwrap();
    fs::copy(
        divergent.join("trust/model.sqlite.json"),
        workspace.join(SEAL),
    )
    .unwrap();
    let input = normalized.to_str().unwrap();
    hold_divergent_state_until_capture(&workspace, input, &original);
    ok(run(&["design", input, "-w", ws]));
    assert_eq!(changes(ws).len(), original.len() + 2);
}

#[test]
fn a_valid_divergent_term_pair_requires_capture_before_writers() {
    let r = revisions();
    let original = changes(r.workspace.to_str().unwrap());
    let stale = crash_tree(&r.a, &r.b, &[MODEL, SEAL], &[]);
    restore(&r.workspace, &stale);
    assert_eq!(saved(&r.workspace), r.first);
    let desired = r.workspace.join("desired");
    let input = desired.to_str().unwrap();
    let workspace = r.workspace.to_str().unwrap();
    hold_divergent_state_until_capture(&r.workspace, input, &original);
    // The existing normalized model is unchanged after capture.
    ok(run(&["design", input, "-w", workspace]));
    assert_eq!(changes(workspace).len(), original.len() + 1);
    assert_eq!(saved(&r.workspace), r.first);
}

fn hold_divergent_state_until_capture(workspace: &Path, input: &str, original: &[Value]) {
    let ws = workspace.to_str().unwrap();
    for args in [
        vec!["design", input, "-w", ws],
        vec!["change", "apply", "-w", ws, "-m", "uncaptured base", input],
        vec![
            "change",
            "revert",
            "-w",
            ws,
            original[0]["id"].as_str().unwrap(),
        ],
    ] {
        let before = tree(workspace);
        let output = run(&args);
        assert!(
            !output.status.success(),
            "divergent current state must reject {args:?}"
        );
        assert!(String::from_utf8_lossy(&output.stderr).contains("diverges"));
        assert_eq!(
            tree(workspace),
            before,
            "rejection must not mutate workspace"
        );
    }
    ok(run(&["capture", "-w", ws]));
    let captured = changes(ws);
    assert_eq!(captured.len(), original.len() + 1);
    assert_eq!(
        captured.last().unwrap()["base_state"],
        original.last().unwrap()["result_state"]
    );
}

#[test]
fn native_workspace_gather_apply_and_unpriced_bom_use_saved_model_without_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let source = tmp.path().join("source");
    project(&source);
    let workspace = tmp.path().join("ws");
    let ws = workspace.to_str().unwrap();
    ok(run(&[
        "design",
        source.join("design.v").to_str().unwrap(),
        "-w",
        ws,
    ]));
    let model = saved(&workspace);
    let fabric = model.fabric();
    let connection = &fabric.connections[0];
    let owner = |port: &str| {
        fabric
            .computes
            .iter()
            .find(|device| device.ports.iter().any(|p| p.path == port))
            .unwrap()
            .path
            .as_str()
    };
    let csv = tmp.path().join("observed.csv");
    fs::write(&csv, format!(
        "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m\n{},{},{},{},{},LcDuplex,LcDuplex,{},{}\n",
        connection.cable_name.as_ref().unwrap(), owner(&connection.src_path), connection.src_path,
        owner(&connection.dst_path), connection.dst_path, connection.positions, connection.length_nm.unwrap().in_unit(fabric_model::LengthUnit::Meters)
    )).unwrap();
    let devices = tmp.path().join("observed-devices.json");
    fs::write(
        &devices,
        serde_json::to_vec(&json!({
            "format": fabric_model::cutsheet::CUTSHEET_DEVICES_FORMAT,
            "devices": [
                {"name": owner(&connection.src_path), "type": "compute"},
                {"name": owner(&connection.dst_path), "type": "compute"}
            ]
        }))
        .unwrap(),
    )
    .unwrap();
    fs::remove_dir_all(source).unwrap();
    let run_saved = |args: &[&str]| {
        let output = ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(args)
            .env("COMPUTWIN_YOSYS", "/missing/no-hdl-tool")
            .env("COMPUTWIN_STAGE_TIMING", "1")
            .output()
            .unwrap());
        let stages = String::from_utf8_lossy(&output.stderr);
        for line in stages
            .lines()
            .filter(|line| line.starts_with("stage_timing "))
        {
            let stage = line.split_whitespace().nth(1).unwrap();
            assert!(
                !matches!(
                    stage,
                    "flat_hdl_expand"
                        | "flat_fabric_construct"
                        | "flat_fabric_expand_full"
                        | "flat_fabric_expand_stored"
                        | "flat_fabric_view"
                        | "flat_model_list_placements"
                ),
                "saved workspace command {args:?} crossed {stage}"
            );
        }
        output
    };
    run_saved(&[
        "gather",
        csv.to_str().unwrap(),
        "--devices",
        devices.to_str().unwrap(),
        "--medium",
        "fiber",
        "-w",
        ws,
    ]);
    run_saved(&["plan", "-w", ws, "--lens", "desired-only", "--approve"]);
    let owner = fabric_workspace::Workspace::open(&workspace).unwrap();
    let document = owner.load_latest_plan().unwrap().unwrap();
    let plan = document.plan();
    assert_eq!(plan.summary.matched, 1);
    assert_eq!(plan.summary.missing, 0);
    let observed: fabric_reconcile::ObservedTopology =
        owner.load_latest_observed().unwrap().unwrap();
    assert_eq!(observed.links[0].src_port, connection.src_path);
    assert_eq!(observed.links[0].dst_port, connection.dst_path);
    let applied = tmp.path().join("applied");
    run_saved(&[
        "render-artifacts",
        "-w",
        ws,
        "--output",
        applied.to_str().unwrap(),
    ]);
    let mut schedule = csv::Reader::from_path(applied.join("cable_schedule.csv")).unwrap();
    let headers = schedule.headers().unwrap().clone();
    let rows = schedule.records().collect::<Result<Vec<_>, _>>().unwrap();
    assert_eq!(rows.len(), 1);
    for (field, expected) in [
        ("cable_id", connection.cable_name.as_deref().unwrap()),
        ("a_port", connection.src_path.as_str()),
        ("b_port", connection.dst_path.as_str()),
    ] {
        assert_eq!(
            rows[0].get(headers.iter().position(|name| name == field).unwrap()),
            Some(expected),
            "{field}"
        );
    }
    let prices = tmp.path().join("unpriced.json");
    fs::write(&prices, "{\"parts\": []}\n").unwrap();
    let costed = tmp.path().join("costed");
    let output = run_saved(&[
        "costed-bom",
        "-w",
        ws,
        "--parts",
        prices.to_str().unwrap(),
        "--output",
        costed.to_str().unwrap(),
    ]);
    assert!(costed.join("costed_bom.csv").is_file());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unpriced"));
    assert_eq!(
        saved(&workspace),
        model,
        "consumer workflows must retain the exact desired model"
    );
}

fn stage_striped_row(staged: &Path) -> PathBuf {
    let project = staged.join("examples/designs/striped-row-800g");
    fs::create_dir_all(&project).unwrap();
    let repo = root();
    for file in ["design.v", "design.json", "components.v", "constraints.tcl"] {
        fs::copy(
            repo.join("examples/designs/striped-row-800g").join(file),
            project.join(file),
        )
        .unwrap();
    }
    let vendor = "specifications/configured/striped-row-800g.json";
    fs::create_dir_all(staged.join(vendor).parent().unwrap()).unwrap();
    fs::copy(repo.join(vendor), staged.join(vendor)).unwrap();
    project
}

fn vary_spine_rack_positions(project: &Path) {
    let tcl = project.join("constraints.tcl");
    let original = fs::read_to_string(&tcl).unwrap();
    let local_u =
        "        set_property RT_RACK_U [expr {1+2*$s}] [get_cells [format {spines[%d]/frame} $s]]";
    let root_scope = "# The site: plane P over both rows.";
    assert_eq!(original.matches(local_u).count(), 1);
    assert_eq!(original.matches(root_scope).count(), 1);
    let root_assignments = r#"
set_property RT_RACK_U 21 [get_cells -regexp {^site/halls\[0\]/hall/planes\[0\]/rack/spines\[0\]/frame$}]
set_property RT_RACK_U 21 [get_cells -regexp {^site/halls\[0\]/hall/planes\[2\]/rack/spines\[0\]/frame$}]
"#;
    fs::write(
        tcl,
        original
            .replacen(
                local_u,
                &format!("        if {{$s>0}} {{{}}}", local_u.trim()),
                1,
            )
            .replacen(root_scope, &format!("{root_assignments}{root_scope}"), 1),
    )
    .unwrap();
}

#[test]
fn spine_rack_variants_keep_every_declared_cable_in_saved_inspection() {
    use fabric_model::normalized::Table;
    use std::collections::BTreeMap;

    let tmp = tempfile::tempdir().unwrap();
    let authored = tmp.path().join("authored");
    let project = stage_striped_row(&authored);
    vary_spine_rack_positions(&project);

    let source = project.join("design.v");
    let output = tmp.path().join("spines.graph");
    ok(run(&[
        "build",
        source.to_str().unwrap(),
        "-o",
        output.to_str().unwrap(),
    ]));
    let (anchored_seal, _) = crate::common::verified_model(&output);
    crate::common::assert_source_anchor_rebuilds(&source, &anchored_seal);
    fs::remove_dir_all(authored).unwrap();

    let sqlite = output.join(model_store::MODEL_FILE);
    let seal_path = output.join(model_store::SEAL_FILE);
    let bytes = fs::read(&sqlite).unwrap();
    let seal_bytes = fs::read(&seal_path).unwrap();
    let seal = Seal::from_json(&seal_bytes).unwrap();
    assert!(seal.graph.is_none());
    let stored = model_store::read_sealed(&sqlite, &seal).unwrap();
    let mut expected = BTreeMap::new();
    for cable in fabric_engine::term_graph::link_configurations(&stored).unwrap() {
        *expected
            .entry((cable.mode, cable.rate_bps, cable.length_nm))
            .or_insert(0u128) += cable.cables;
    }
    // Eight planes each use six spine-frame patches of length three meters.
    assert_eq!(
        expected
            .iter()
            .filter_map(|((_, _, length), count)| (*length == Some(3_000_000_000)).then_some(count))
            .sum::<u128>(),
        48,
    );
    let total_configured_cables: usize = expected.values().map(|&n| n as usize).sum();
    assert!(stored.model.terms.values().any(|term| {
        term.variant_of.is_some_and(|base| {
            stored
                .model
                .rows
                .keys()
                .any(|row| row.term == base && row.table == Table::Cables)
        })
    }));

    for input in [&output, &sqlite] {
        let inspected = ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["inspect", input.to_str().unwrap()])
            .env("COMPUTWIN_YOSYS", "/missing/no-hdl-tool")
            .output()
            .unwrap());
        let report: Value = serde_json::from_slice(&inspected.stdout).unwrap();
        let mut actual = BTreeMap::new();
        for class in report["producer_facts"]["link_configurations"]
            .as_array()
            .unwrap()
        {
            let key = (
                class["mode"].as_str().unwrap().to_owned(),
                class["rate_bps"].as_u64(),
                class["length_nm"].as_u64(),
            );
            assert!(actual
                .insert(
                    key,
                    class["count"].as_str().unwrap().parse::<u128>().unwrap()
                )
                .is_none());
        }
        assert_eq!(actual, expected);
    }
    assert_eq!(fs::read(&sqlite).unwrap(), bytes);
    assert_eq!(fs::read(&seal_path).unwrap(), seal_bytes);

    let (owner, cable) = stored
        .model
        .rows
        .iter()
        .find(|(key, _)| key.table == Table::Cables)
        .unwrap();
    let cell = cable["cell"].as_u64().unwrap();
    let ty = stored.model.cells_of(owner.term)[cell as usize].child;
    let spec = stored.term_specification(ty).unwrap();
    let mode = spec["modes"][0]["id"].as_str().unwrap();
    let impossible = total_configured_cables + 1;
    let excessive = json!({"regions":[{"cable_type":ty.0,"axes":[impossible],
        "path":[[cell,[0]]],"mode":mode}],"unconnected":null});
    let db = rusqlite::Connection::open(&sqlite).unwrap();
    db.execute(
        "insert or replace into definition_assessment values(?,'cable_mode_choices',?)",
        rusqlite::params![owner.term.0, excessive.to_string()],
    )
    .unwrap();
    drop(db);
    let forged = model_store::physical::seal(&sqlite).unwrap();
    fs::write(&seal_path, forged.to_json().unwrap()).unwrap();
    let inspected = ok(run(&["inspect", sqlite.to_str().unwrap()]));
    let report: Value = serde_json::from_slice(&inspected.stdout).unwrap();
    assert!(report["producer_facts"]["link_configurations"].is_null());
    let error = report["producer_facts_unavailable"]["link_configurations"]
        .as_str()
        .unwrap();
    assert!(error.contains("cables on closed paths"), "{error}");
}

#[test]
fn detached_variant_plan_and_work_orders_exclude_observations_without_listing_placements() {
    check_variant_plan(
        vary_node_rack_positions,
        false,
        2,
        [
            "site/rows[0]/row/node_racks[0]/rack/nodes[0]/node/",
            "site/rows[0]/row/node_racks[1]/rack/nodes[0]/node/",
        ],
    );
}

#[test]
fn workspace_plan_reads_inherited_spine_rack_cables() {
    check_spine_variant_plan(false);
}

#[test]
fn workspace_plan_groups_explicit_spine_rack_cables() {
    check_spine_variant_plan(true);
}

fn check_spine_variant_plan(explicit: bool) {
    check_variant_plan(
        vary_spine_rack_positions,
        explicit,
        14,
        [
            "site/halls[0]/hall/planes[0]/rack/",
            "site/halls[0]/hall/planes[1]/rack/",
        ],
    );
}

fn vary_node_rack_positions(project: &Path) {
    let tcl = project.join("constraints.tcl");
    let original = fs::read_to_string(&tcl).unwrap();
    let local_u =
        "        set_property RT_RACK_U [expr {1+2*$n}] [get_cells [format {nodes[%d]/node} $n]]";
    let root_scope = "# The site: plane P over both rows.";
    assert_eq!(original.matches(local_u).count(), 1);
    assert_eq!(original.matches(root_scope).count(), 1);
    let root_assignments = r#"
set_property RT_RACK_U 21 [get_cells -regexp {^site/rows\[0\]/row/node_racks\[0\]/rack/nodes\[0\]/node$}]
set_property RT_RACK_U 21 [get_cells -regexp {^site/rows\[1\]/row/node_racks\[0\]/rack/nodes\[0\]/node$}]
"#;
    fs::write(
        tcl,
        original
            .replacen(
                local_u,
                &format!("        if {{$n>0}} {{{}}}", local_u.trim()),
                1,
            )
            .replacen(root_scope, &format!("{root_assignments}{root_scope}"), 1),
    )
    .unwrap();
}

fn check_variant_plan(vary: fn(&Path), explicit: bool, variant_count: u128, prefixes: [&str; 2]) {
    use fabric_reconcile::{Diff, Evidence, Lens, ReconcileLinkScope, ReconcileOptions};

    let tmp = tempfile::tempdir().unwrap();
    let staged = tmp.path().join("authored");
    let project = stage_striped_row(&staged);
    let source = project.join("design.v");
    let original = tmp.path().join("original.graph");
    ok(run(&[
        "build",
        source.to_str().unwrap(),
        "-o",
        original.to_str().unwrap(),
    ]));
    let (_, original_stored) = crate::common::verified_model(&original);
    let original_flat = original_stored.fabric().unwrap();
    vary(&project);
    let (_varied_archive, _varied_seal, varied_stored) =
        crate::common::build_physical_archive(&source);
    let flat = varied_stored.fabric().unwrap();
    let mut observations =
        fabric_reconcile::fabric_to_observed(&flat, Evidence::import_now("observed")).unwrap();
    let links = std::mem::take(&mut observations.links);
    for prefix in prefixes {
        observations.links.push(
            links
                .iter()
                .find(|link| link.src_port.starts_with(prefix) || link.dst_port.starts_with(prefix))
                .unwrap()
                .clone(),
        );
    }
    let expected = fabric_reconcile::reconcile_with_link_scope(
        &flat,
        &observations,
        &ReconcileOptions {
            lens: Lens::DesiredOnly,
            stale_days: 30,
        },
        ReconcileLinkScope::ExternalOnly,
    );
    let reference =
        fabric_reconcile::fabric_to_observed(&original_flat, Evidence::import_now("original"))
            .unwrap();
    let equivalent = fabric_reconcile::reconcile_with_link_scope(
        &flat,
        &reference,
        &ReconcileOptions {
            lens: Lens::Mixed,
            stale_days: 30,
        },
        ReconcileLinkScope::ExternalOnly,
    );
    assert_eq!(equivalent.summary.matched, 384);
    assert!(equivalent.diffs.is_empty());
    assert_eq!(expected.summary.total_desired, 384);
    assert_eq!(expected.summary.matched, 2);
    assert_eq!(expected.summary.missing, 382);

    let archive = tmp.path().join("ranked.graph");
    ok(run(&[
        "build",
        source.to_str().unwrap(),
        "-o",
        archive.to_str().unwrap(),
    ]));
    if explicit {
        let sqlite = archive.join(model_store::MODEL_FILE);
        let seal_path = archive.join(model_store::SEAL_FILE);
        let db = rusqlite::Connection::open(&sqlite).unwrap();
        let inserted = db
            .execute(
                "INSERT INTO physical_fact (term, collection, key, value)
                 SELECT v.term, f.collection, f.key, f.value
                 FROM physical_fact f
                 JOIN (SELECT DISTINCT base, term FROM variant) v ON v.base = f.term
                 WHERE f.collection = 'cables'",
                [],
            )
            .unwrap();
        assert_eq!(inserted, 2);
        drop(db);
        let seal = model_store::physical::seal(&sqlite).unwrap();
        fs::write(seal_path, seal.to_json().unwrap()).unwrap();
    }
    assert!(!archive.join("meta.json").exists());
    fs::remove_dir_all(staged).unwrap();
    let archive_before = tree(&archive);
    let workspace = tmp.path().join("workspace");
    let ws = workspace.to_str().unwrap();
    let offline = |args: &[&str]| {
        ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(args)
            .env("COMPUTWIN_STAGE_TIMING", "1")
            .env("COMPUTWIN_YOSYS", "/missing/no-hdl-tool")
            .output()
            .unwrap())
    };
    offline(&[
        "design",
        archive.join("model.sqlite").to_str().unwrap(),
        "-w",
        ws,
    ]);
    let held = saved(&workspace);
    let model = &held.stored.model;
    assert_eq!(model.variant_contexts.len(), 1);
    let variant = *model.variant_contexts.keys().next().unwrap();
    assert_eq!(model.variant_count(variant), variant_count);
    let has_cables = |term| {
        model
            .rows
            .keys()
            .any(|row| row.term == term && row.table == fabric_model::normalized::Table::Cables)
    };
    assert_eq!(has_cables(variant), explicit);
    let base = model.terms[&variant].variant_of.unwrap();
    if has_cables(base) {
        for (left, right) in [
            (&archive, &archive),
            (&original, &archive),
            (&archive, &original),
        ] {
            for lens in ["desired-only", "observed-only", "mixed"] {
                let output = offline(&[
                    "diff",
                    left.to_str().unwrap(),
                    right.to_str().unwrap(),
                    "--lens",
                    lens,
                    "--format",
                    "json",
                ]);
                let same: Value = serde_json::from_slice(&output.stdout).unwrap();
                assert_eq!(
                    same["summary"],
                    serde_json::to_value(&equivalent.summary).unwrap(),
                    "{lens}: {same}"
                );
                assert_eq!(same["diffs"].as_array().unwrap().len(), 0);
            }
        }
    }
    let mut owner = fabric_workspace::Workspace::open(&workspace).unwrap();
    owner.save_observed(&observations).unwrap();
    let output = offline(&["plan", "-w", ws, "--lens", "desired-only", "--approve"]);
    let words = String::from_utf8(output.stderr).unwrap();
    let plan = owner.load_latest_plan().unwrap().unwrap();
    assert_eq!(plan.plan().summary, expected.summary);
    if explicit {
        let identity = fabric_reconcile::term_delta::term_identity(model, variant);
        assert!(
            plan.plan().diffs.iter().any(|diff| matches!(diff,
                Diff::Missing { run: Some(run), .. } if run.term == identity && run.count > 1
            )),
            "the plan did not group the explicit variant cable rows"
        );
    }
    assert!(plan
        .plan()
        .diffs
        .iter()
        .any(|row| matches!(row, Diff::Missing { run: Some(_), .. })));
    assert!(
        !words.contains("stage_timing workspace_variant_paths_listed "),
        "{words}"
    );
    assert!(
        !words
            .lines()
            .any(|line| line.starts_with("stage_timing flat_")),
        "{words}"
    );

    let export = tmp.path().join("artifacts");
    let output = export.to_str().unwrap();
    offline(&["artifacts", "-w", ws, "--work-orders", "--output", output]);
    offline(&["verify-artifacts", output, "-w", ws]);
    let want = expected
        .diffs
        .iter()
        .map(|diff| match diff {
            Diff::Missing {
                desired_src,
                desired_dst,
                ..
            } => (desired_src.as_str(), desired_dst.as_str()),
            _ => panic!("the independent plan has only installation orders"),
        })
        .collect::<Vec<_>>();
    let mut csv = csv::Reader::from_path(export.join("work_orders.csv")).unwrap();
    let headers = csv.headers().unwrap().clone();
    let field = |name| headers.iter().position(|field| field == name).unwrap();
    let (from, to) = (field("source"), field("destination"));
    let rows = csv.records().collect::<Result<Vec<_>, _>>().unwrap();
    assert!(rows.iter().map(|row| (&row[from], &row[to])).eq(want));
    assert_eq!(saved(&workspace), held);
    assert_eq!(tree(&archive), archive_before);
}

/// RT-ARCH-768: a save is recorded in the timeline (HEAD-desired) before the
/// model and then its seal are replaced. Every interrupted point is either
/// recovered from HEAD-desired or, for a stale pair, resolved by capture.
#[test]
fn interrupted_desired_saves_never_wedge_the_workspace() {
    let r = revisions();
    let ws = r.workspace.to_str().unwrap();
    let input = r.input.as_str();
    let history = changes(ws);
    // Torn: the model rename of the h2 save landed, its seal rename did not.
    let torn = crash_tree(&r.a, &r.b, &[SEAL, META, AUDIT, AUTHORITY], &[]);
    restore(&r.workspace, &torn);
    let out = ok(run(&["capture", "-w", ws]));
    assert!(stderr(&out).contains("no change"), "{}", stderr(&out));
    assert!(tree(&r.workspace) == torn, "capture of a torn pair wrote");
    restore(&r.workspace, &torn);
    let observed: fabric_reconcile::ObservedTopology = serde_json::from_value(
        json!({"name":"empty","gathered_at":"2026-01-01T00:00:00Z","devices":[],"links":[]}),
    )
    .unwrap();
    fabric_workspace::Workspace::open(&r.workspace)
        .unwrap()
        .save_observed(&observed)
        .unwrap();
    ok(run(&["plan", "-w", ws, "--lens", "desired-only"]));
    restore(&r.workspace, &torn);
    let artifacts = r.workspace.with_extension("artifacts");
    ok(run(&[
        "artifacts",
        "-w",
        ws,
        "--output",
        artifacts.to_str().unwrap(),
    ]));
    restore(&r.workspace, &torn);
    ok(run(&["design", input, "-w", ws]));
    assert_eq!(changes(ws).len(), 2);
    assert_eq!(saved(&r.workspace), r.second);
    restore(&r.workspace, &torn);
    set_height(&r.source, 3);
    ok(run(&["change", "apply", "-w", ws, "-m", "height 3", input]));
    let applied = changes(ws);
    assert_eq!(applied.len(), 3);
    assert_eq!(applied[2]["base_state"], history[1]["result_state"]);
    assert_eq!(saved(&r.workspace).height(), Some(3));
    set_height(&r.source, 2);
    restore(&r.workspace, &torn);
    ok(run(&[
        "change",
        "revert",
        "-w",
        ws,
        history[1]["id"].as_str().unwrap(),
    ]));
    assert_eq!(saved(&r.workspace), r.first);

    // Unsealed first save: the model landed; the seal and the files written
    // after it did not.
    restore(
        &r.workspace,
        &crash_tree(&r.a, &r.a, &[], &[SEAL, AUTHORITY, AUDIT]),
    );
    set_height(&r.source, 1);
    ok(run(&["design", input, "-w", ws]));
    assert_eq!(changes(ws).len(), 1);
    assert!(model_bytes(&tree(&r.workspace)) == model_bytes(&r.a));

    // Stale: a later save stopped before its model rename. The previous
    // pair is valid but diverges from HEAD-desired until capture records it.
    let stale = crash_tree(&r.a, &r.b, &[MODEL, SEAL, META, AUDIT, AUTHORITY], &[]);
    restore(&r.workspace, &stale);
    set_height(&r.source, 2);
    let out = run(&["design", input, "-w", ws]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("diverges"), "{}", stderr(&out));
    assert!(tree(&r.workspace) == stale, "a rejected design wrote");
    let stale_artifacts = r.workspace.with_extension("stale-artifacts");
    ok(run(&[
        "artifacts",
        "-w",
        ws,
        "--output",
        stale_artifacts.to_str().unwrap(),
    ]));
    ok(run(&["capture", "-w", ws]));
    assert_eq!(changes(ws).len(), 3);
    ok(run(&["design", input, "-w", ws]));
    assert_eq!(changes(ws).len(), 4);
}

/// RT-ARCH-768: change apply commits its revision, writes the model, then
/// fails on the seal; the next design repairs the pair from HEAD-desired.
#[test]
fn a_failed_seal_write_during_change_apply_recovers_on_the_next_design() {
    let r = revisions();
    let ws = r.workspace.to_str().unwrap();
    restore(&r.workspace, &r.b);
    set_height(&r.source, 3);
    let trust = r.workspace.join("desired/trust");
    fs::remove_dir_all(&trust).unwrap();
    fs::write(&trust, b"not a directory").unwrap();
    assert!(
        !run(&["change", "apply", "-w", ws, "-m", "height 3", &r.input])
            .status
            .success()
    );
    assert_eq!(changes(ws).len(), 3, "the timeline commits before the pair");
    fs::remove_file(&trust).unwrap();
    ok(run(&["design", &r.input, "-w", ws]));
    assert_eq!(changes(ws).len(), 3);
    assert_eq!(saved(&r.workspace).height(), Some(3));
}

/// RT-ARCH-768: a first save stopped after its timeline commit and before
/// the model was written reads HEAD-desired instead of wedging.
#[test]
fn first_save_interrupted_before_the_model_never_wedges_the_workspace() {
    let r = revisions();
    let ws = r.workspace.to_str().unwrap();
    let pairless = crash_tree(&r.a, &r.a, &[], &[MODEL, SEAL, AUTHORITY, AUDIT]);
    let h1 = changes(ws)[0]["result_state"].clone();
    restore(&r.workspace, &pairless);
    set_height(&r.source, 1);
    ok(run(&["design", &r.input, "-w", ws]));
    assert_eq!(changes(ws).len(), 1);
    assert!(model_bytes(&tree(&r.workspace)) == model_bytes(&r.a));
    restore(&r.workspace, &pairless);
    set_height(&r.source, 2);
    ok(run(&[
        "change", "apply", "-w", ws, "-m", "height 2", &r.input,
    ]));
    let applied = changes(ws);
    assert_eq!(applied.len(), 2);
    assert_eq!(applied[1]["base_state"], h1);
    restore(&r.workspace, &pairless);
    ok(run(&["capture", "-w", ws]));
    assert!(
        tree(&r.workspace) == pairless,
        "capture of a pairless workspace wrote"
    );
    let artifacts = r.workspace.with_extension("artifacts");
    ok(run(&[
        "artifacts",
        "-w",
        ws,
        "--output",
        artifacts.to_str().unwrap(),
    ]));
}

#[test]
fn detached_term_baseline_delta_summarizes_the_same_links_as_flat() {
    let scratch = tempfile::tempdir().unwrap();
    let source = scratch.path().join("source");
    project(&source);
    let manifest = source.join("design.json");
    let project_doc: Value = serde_json::from_slice(&fs::read(&manifest).unwrap()).unwrap();
    fs::write(&manifest, serde_json::to_vec(&project_doc).unwrap()).unwrap();
    let term_dir_ws = scratch.path().join("term-dir.workspace");
    let term_file_ws = scratch.path().join("term-file.workspace");
    let offline = |args: &[&str]| {
        ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(args)
            .env("COMPUTWIN_YOSYS", "/disabled/source-free-yosys")
            .output()
            .unwrap())
    };
    let path = |path: &Path| path.to_string_lossy().into_owned();
    let mut models = Vec::new();
    for length in [1000, 2000] {
        let specifications = source.join("devices.json");
        let mut data: Value = serde_json::from_slice(&fs::read(&specifications).unwrap()).unwrap();
        data["components"][1]["facts"]["length"]["value"]["literal"] = length.into();
        fs::write(&specifications, serde_json::to_vec(&data).unwrap()).unwrap();
        let graph = scratch.path().join(format!("term-{length}.graph"));
        ok(run(&["build", &path(&manifest), "-o", &path(&graph)]));
        assert!(!graph.join("meta.json").exists());
        let (anchored_seal, stored) = crate::common::verified_model(&graph);
        crate::common::assert_source_anchor_rebuilds(&manifest, &anchored_seal);
        let fabric = stored.fabric().unwrap();
        assert_eq!(fabric.connections.len(), 1);
        assert_eq!(
            fabric.connections[0].length_nm.unwrap().meters(),
            f64::from(length) / 1000.0
        );
        models.push((path(&graph), path(&graph.join("model.sqlite"))));
    }
    fs::remove_dir_all(&source).unwrap();

    for (ws, before, after) in [
        (path(&term_dir_ws), &models[0].0, &models[1].0),
        (path(&term_file_ws), &models[0].1, &models[1].1),
    ] {
        offline(&["design", before, "-w", &ws]);
        let desired = Path::new(&ws).join("desired/model.sqlite");
        let baseline_bytes = fs::read(&desired).unwrap();
        offline(&["baseline", "-w", &ws, "HEAD-desired"]);
        let baseline = offline(&["baseline", "-w", &ws]).stdout;
        offline(&[
            "change",
            "apply",
            "-w",
            &ws,
            "-m",
            "new stock length",
            after,
        ]);
        let delta = |args: &[&str]| {
            let mut command = vec![
                "delta",
                "-w",
                &ws,
                "--from",
                "baseline",
                "--to",
                "HEAD-desired",
            ];
            command.extend_from_slice(args);
            String::from_utf8(offline(&command).stdout).unwrap()
        };
        let json: Value = serde_json::from_str(&delta(&["--format", "json"])).unwrap();
        let structural = &json["structural"];
        let represented = structural["links_changed"].as_array().unwrap().len() as u64
            + structural["runs_changed"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|run| run["count"].as_u64().unwrap())
                .sum::<u64>();
        assert_eq!(represented, 1, "{json}");
        assert_eq!(delta(&[]), "+0 links, -0 links, ~1 links\n");
        let history: Vec<Value> = serde_json::from_slice(
            &offline(&["change", "log", "-w", &ws, "--format", "json"]).stdout,
        )
        .unwrap();
        assert_eq!(history.len(), 2);
        let revision = history[1]["id"].as_str().unwrap();
        offline(&["change", "revert", "-w", &ws, revision]);
        assert_eq!(delta(&[]), "+0 links, -0 links, ~0 links\n");
        assert_eq!(offline(&["baseline", "-w", &ws]).stdout, baseline);
        assert_eq!(fs::read(desired).unwrap(), baseline_bytes);
    }
}

#[test]
fn detached_diff_pairs_renamed_closed_cables_by_exact_endpoint() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, flat_a) = stage_closed_racks_with_names(
        tmp.path(),
        "a",
        "rack",
        5,
        false,
        4,
        ["original_cable", "first"],
    );
    let (b, flat_b) = stage_closed_racks_with_names(
        tmp.path(),
        "b",
        "rack",
        5,
        true,
        4,
        ["renamed_cable", "first"],
    );
    let (changed, flat_changed) = stage_closed_racks_with_names(
        tmp.path(),
        "changed",
        "rack",
        5,
        true,
        4,
        ["renamed_cable", "relocated"],
    );
    let sources = [&a, &b, &changed];
    let before = sources.map(|archive| tree(archive));

    for (a, b, fa, fb) in [(&a, &b, &flat_a, &flat_b), (&b, &a, &flat_b, &flat_a)] {
        let (actual, stages) = diff_closed_rack_archives(a, b);
        let expected = compare_closed_rack_models(fa, fb);
        assert_eq!(actual["summary"], expected["summary"], "{stages}");
        assert_eq!(actual["summary"]["matched"], 17);
        assert_eq!(actual["summary"]["conflicts"], 4);
        let seal = Seal::from_json(&fs::read(a.join(model_store::SEAL_FILE)).unwrap()).unwrap();
        let stored = model_store::read_sealed(&a.join(model_store::MODEL_FILE), &seal).unwrap();
        let identities = fabric_reconcile::term_delta::identities(&stored.model);
        let mut expanded = Vec::new();
        for row in actual["diffs"].as_array().unwrap() {
            let conflict = row["Conflict"].as_object().unwrap();
            let Some(run) = conflict.get("run").filter(|run| !run.is_null()) else {
                expanded.push(row.clone());
                continue;
            };
            let count = run["count"].as_u64().unwrap();
            let term = identities[run["term"].as_str().unwrap()];
            let first = run["context"]
                .as_array()
                .unwrap()
                .iter()
                .map(|piece| piece.as_str().unwrap())
                .collect::<Vec<_>>()
                .join("/");
            let ordinal = stored.model.family_ordinal(term, &first).unwrap().unwrap();
            for i in 0..count {
                let context = stored
                    .model
                    .family_path_at(term, ordinal + u128::from(i))
                    .unwrap()
                    .unwrap();
                let mut item = conflict.clone();
                item.remove("run");
                for field in ["desired_src", "desired_dst", "description"] {
                    let text = item[field].as_str().unwrap();
                    let text = if field == "description" {
                        text.strip_suffix(&format!(" x {count}")).unwrap()
                    } else {
                        text
                    };
                    let text = text.replace(&first, &context);
                    item.insert(field.to_owned(), json!(text));
                }
                expanded.push(json!({"Conflict":item}));
            }
        }
        for (actual, expected) in expanded.iter().zip(expected["diffs"].as_array().unwrap()) {
            for field in [
                "desired_src",
                "desired_dst",
                "description",
                "field",
                "desired_value",
                "observed_value",
            ] {
                assert_eq!(
                    actual["Conflict"][field], expected["Conflict"][field],
                    "{field}: {stages}"
                );
            }
        }
        assert_eq!(expanded.len(), 4);
        assert!(
            !stages.lines().any(|line| line.starts_with("walk ")),
            "renamed closed counterpart walked placements: {stages}"
        );
    }

    let (actual, _) = diff_closed_rack_archives(&a, &changed);
    let expected = compare_closed_rack_models(&flat_a, &flat_changed);
    assert_eq!(actual["summary"], expected["summary"]);
    assert_eq!(actual["summary"]["missing"], 20);
    assert_eq!(actual["summary"]["unexpected"], 20);
    assert_eq!(actual["summary"]["conflicts"], 0);
    assert_eq!(before, sources.map(|archive| tree(archive)));
}

#[test]
fn desired_history_uses_the_legacy_vacant_bytes_without_building_a_flat_state() {
    use fabric_workspace::timeline::{canonical, change, TimelineStore};

    let tmp = tempfile::tempdir().unwrap();
    let (first, first_flat) = stage_closed_racks(tmp.path(), "original", "rack", 0, false, 0);
    let (second, second_flat) = stage_closed_racks(tmp.path(), "next", "rack", 2, false, 0);
    let workspace = tmp.path().join("genesis.workspace");
    let ws = workspace.to_str().unwrap();
    let empty = canonical::EMPTY_DESIRED_SNAPSHOT_BYTES;
    let id = canonical::state_bytes_id(empty);
    let checked = |args: &[&str]| {
        let output = ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(args)
            .env("COMPUTWIN_YOSYS", "/missing/no-hdl-tool")
            .env("COMPUTWIN_STAGE_TIMING", "1")
            .output()
            .unwrap());
        String::from_utf8(output.stderr).unwrap()
    };
    let mut stages = vec![checked(&["design", first.to_str().unwrap(), "-w", ws])];
    let store = TimelineStore::read_only(&workspace);
    let initial = change::load_changes(&store).unwrap().pop().unwrap();
    assert_eq!(initial.base_state, id);
    assert_eq!(store.get_blob(&initial.base_state).unwrap(), empty);
    let first_delta = change::load_expected_delta(&store, &initial).unwrap();
    assert_eq!(
        first_delta
            .runs_added
            .iter()
            .map(|run| run.count)
            .sum::<u64>(),
        first_flat.connections.len() as u64
    );

    stages.push(checked(&[
        "change",
        "apply",
        "-w",
        ws,
        "-m",
        "next",
        second.to_str().unwrap(),
    ]));
    let next = change::load_changes(&store).unwrap().pop().unwrap();
    assert_eq!(next.parent.as_deref(), Some(initial.id.as_str()));
    assert_eq!(next.base_state, initial.result_state);
    assert_eq!(store.get_blob(&initial.base_state).unwrap(), empty);
    stages.push(checked(&["capture", "-w", ws]));
    assert_eq!(change::load_changes(&store).unwrap().len(), 2);

    let text_log = String::from_utf8(
        ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["change", "log", "-w", ws])
            .env("COMPUTWIN_YOSYS", "/missing/no-hdl-tool")
            .output()
            .unwrap())
        .stdout,
    )
    .unwrap();
    let next_delta = change::load_expected_delta(&store, &next).unwrap();
    assert_eq!(
        next_delta.changed_count(),
        next.expected_delta.links_changed
    );
    let expected_genesis = format!("(+{} -0 ~0)", first_flat.connections.len());
    let expected_next = format!(
        "(+{} -0 ~{})",
        second_flat.connections.len() - first_flat.connections.len(),
        next_delta.changed_count(),
    );
    assert!(
        text_log.contains(&expected_genesis) && text_log.contains(&expected_next),
        "text change log must show non-zero term-model delta counts:\n{text_log}"
    );

    fs::rename(
        workspace.join("timeline"),
        tmp.path().join("original.timeline"),
    )
    .unwrap();
    stages.push(checked(&["capture", "-w", ws]));
    let captured = change::load_changes(&store).unwrap().pop().unwrap();
    assert_eq!(captured.base_state, id);
    assert_eq!(captured.result_state, next.result_state);
    assert_eq!(store.get_blob(&captured.base_state).unwrap(), empty);
    let captured_delta = change::load_expected_delta(&store, &captured).unwrap();
    assert_eq!(
        captured_delta
            .runs_added
            .iter()
            .map(|run| run.count)
            .sum::<u64>(),
        second_flat.connections.len() as u64
    );

    for (command, log) in ["design", "change apply", "capture", "initial capture"]
        .into_iter()
        .zip(stages)
    {
        assert!(
            !log.contains("stage_timing flat_workspace_empty_state "),
            "{command} built the legacy empty state: {log}"
        );
    }

    let captured_log = String::from_utf8(
        ok(Command::new(env!("CARGO_BIN_EXE_computwin"))
            .args(["change", "log", "-w", ws])
            .env("COMPUTWIN_YOSYS", "/missing/no-hdl-tool")
            .output()
            .unwrap())
        .stdout,
    )
    .unwrap();
    assert!(
        captured_log.contains(&format!("(+{} -0 ~0)", second_flat.connections.len())),
        "captured change log must show non-zero term-model delta counts:\n{captured_log}"
    );
}
