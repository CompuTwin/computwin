//! RT-ARCH-817: `build` and `validate` take `--constraints strict|warn`. An over-budget fiber link
//! fails the build under `strict` (the default) and is recorded as a warning under `warn`, which
//! `inspect` serves; a design that closes builds the same under both. Proven on the two-stage lane
//! shuffle design with its trunk lengthened past the optic's reach.
use serde_json::{json, Value};
use std::{fs, path::Path, process::Command};

fn computwin(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_computwin"))
        .args(args)
        .env_remove("RUST_LOG")
        .output()
        .unwrap()
}

fn saved_resolution(directory: &Path) -> Value {
    let (_, db) = fabric_engine::model_store::physical::open_archive(directory).unwrap();
    let text: String = db
        .query_row(
            "SELECT result FROM assessment WHERE name='resolution'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// Replace the candidate evidence in the published database and renew its byte-bound identity.
fn replace_resolution(directory: &Path, resolution: &Value) {
    use fabric_engine::model_store::{physical, MODEL_FILE, SEAL_FILE};
    let file = directory.join(MODEL_FILE);
    let db = rusqlite::Connection::open(&file).unwrap();
    assert_eq!(
        db.execute(
            "UPDATE assessment SET result=? WHERE name='resolution'",
            [resolution.to_string()]
        )
        .unwrap(),
        1
    );
    drop(db);
    fs::write(
        directory.join(SEAL_FILE),
        physical::seal(&file).unwrap().to_json().unwrap(),
    )
    .unwrap();
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The proof design in a temporary directory, its trunk `trunk_mm` long.
fn design(trunk_mm: u64) -> tempfile::TempDir {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let temp = tempfile::tempdir().unwrap();
    copy_dir(
        &root.join("examples/designs/lane-shuffle-two-stage"),
        temp.path(),
    );
    let text = fs::read_to_string(temp.path().join("design.v")).unwrap();
    fs::write(
        temp.path().join("design.v"),
        text.replace(
            "LENGTH_MM(400000)) trunk(",
            &format!("LENGTH_MM({trunk_mm})) trunk("),
        ),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_str(&fs::read_to_string(temp.path().join("design.json")).unwrap())
            .unwrap();
    manifest["specifications"] = serde_json::json!(["spec.json"]);
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    fs::copy(
        root.join("specifications/configured/lane-shuffle-two-stage.json"),
        temp.path().join("spec.json"),
    )
    .unwrap();
    temp
}

#[test]
fn strict_is_the_default_and_fails_the_build_with_the_finding() {
    let temp = design(500_000);
    let out = temp.path().join("out.graph");
    let design = temp.path().join("design.json");
    for flags in [&[][..], &["--constraints", "strict"][..]] {
        let mut args = vec![
            "build",
            design.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ];
        args.extend(flags);
        let output = computwin(&args);
        assert!(!output.status.success(), "{flags:?}");
        let error = stderr(&output);
        assert!(error.contains("is over budget"), "{error}");
        assert!(error.contains("exceeds the reach"), "{error}");
        assert!(
            error.contains("--constraints warn"),
            "the way out is named: {error}"
        );
        assert!(!out.exists(), "no graph is published for a failed build");
    }
}

#[test]
fn warn_builds_records_the_warning_and_inspect_serves_it() {
    let temp = design(500_000);
    let out = temp.path().join("out.graph");
    let design = temp.path().join("design.json");
    let output = computwin(&[
        "build",
        design.to_str().unwrap(),
        "-o",
        out.to_str().unwrap(),
        "--constraints",
        "warn",
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = stdout(&output);
    assert!(text.contains("Constraints: warn"), "{text}");
    assert!(text.contains("warning: optical link"), "{text}");
    assert!(text.contains("is over budget"), "{text}");
    // The persisted model carries the mode and the over-budget class, never a passing row for it.
    let inspect = computwin(&["inspect", out.to_str().unwrap()]);
    assert!(inspect.status.success(), "{}", stderr(&inspect));
    let model: Value = serde_json::from_str(&stdout(&inspect)).unwrap();
    assert_eq!(model["optical_budgets"]["constraints"], "warn");
    let classes = model["optical_budgets"]["classes"].as_array().unwrap();
    let leaf_spine: Vec<_> = classes
        .iter()
        .filter(|c| c["from"]["specification"] == "lane-shuffle.leaf.v1")
        .collect();
    assert_eq!(leaf_spine.len(), 1);
    assert_eq!(leaf_spine[0]["state"], "over_budget");
    assert!(leaf_spine[0]["reach_margin_nm"].as_i64().unwrap() < 0);
    // The computer to leaf links state no loss facts: unknown, never passing.
    assert!(classes.iter().any(
        |c| c["from"]["specification"] == "lane-shuffle.computer.v1" && c["state"] == "unknown"
    ));
    // The built graph validates and reports the mode it was built under.
    let validate = computwin(&["validate", out.to_str().unwrap()]);
    assert!(validate.status.success(), "{}", stderr(&validate));
}

#[test]
fn validate_takes_the_same_option() {
    let temp = design(500_000);
    let design = temp.path().join("design.json");
    let design = design.to_str().unwrap();
    let strict = computwin(&["validate", design]);
    assert!(!strict.status.success());
    assert!(
        stderr(&strict).contains("is over budget"),
        "{}",
        stderr(&strict)
    );
    let warn = computwin(&["validate", design, "--constraints", "warn"]);
    assert!(warn.status.success(), "{}", stderr(&warn));
    let text = stdout(&warn);
    assert!(text.contains("Constraints: warn"), "{text}");
    assert!(text.contains("warning: optical link"), "{text}");
    // JSON carries the finding as `optical_findings`; its stdout alone is the document.
    let json = computwin(&[
        "validate",
        design,
        "--constraints",
        "warn",
        "--format",
        "json",
    ]);
    assert!(json.status.success(), "{}", stderr(&json));
    let report: Value = serde_json::from_str(&stdout(&json)).unwrap();
    let findings = report["optical_findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["state"], "over_budget");
}

#[test]
fn a_design_that_closes_builds_the_same_under_both_modes_and_says_nothing_of_warn() {
    let temp = design(400_000);
    let design = temp.path().join("design.json");
    let design = design.to_str().unwrap();
    for flags in [&[][..], &["--constraints", "warn"][..]] {
        let mut args = vec!["validate", design];
        args.extend(flags);
        let output = computwin(&args);
        assert!(output.status.success(), "{flags:?}: {}", stderr(&output));
        let text = stdout(&output);
        assert!(!text.contains("warning: optical link"), "{text}");
    }
}

#[test]
fn the_option_is_in_the_help_and_refuses_an_unknown_value() {
    for command in ["build", "validate"] {
        let help = computwin(&[command, "--help"]);
        let text = stdout(&help);
        assert!(text.contains("--constraints"), "{command}: {text}");
        assert!(
            text.contains("strict") && text.contains("warn"),
            "{command}: {text}"
        );
    }
    let refused = computwin(&["validate", "x.json", "--constraints", "lenient"]);
    assert_eq!(refused.status.code(), Some(2));
}

/// The proof design with its specification edited by `edit`.
fn design_with(edit: impl Fn(&mut Value)) -> tempfile::TempDir {
    let temp = design(400_000);
    let path = temp.path().join("spec.json");
    let mut spec: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    edit(&mut spec);
    fs::write(&path, serde_json::to_vec(&spec).unwrap()).unwrap();
    temp
}

fn component<'a>(spec: &'a mut Value, name: &str) -> &'a mut Value {
    let id = format!("lane-shuffle.{name}.v1");
    spec["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == id)
        .unwrap()
}

/// RT-ARCH-817, fiber type and polarity: a wrong fiber type and a wrong polarity fail `strict`
/// and are warnings under `warn`, in `validate` text, in `validate --format json`, and in the
/// model `build` persists and `inspect` serves.
#[test]
fn a_wrong_fiber_type_and_a_wrong_polarity_fail_strict_and_warn_under_warn() {
    type Edit = fn(&mut Value);
    let cases: [(&str, Edit, &str, &str, &str, &str); 2] = [
        (
            "polarity",
            |s| component(s, "shuffle")["panel"]["fiber_map"] = serde_json::json!("straight"),
            "wrong polarity",
            "the transmitter meets a transmitter",
            "polarity",
            "wrong",
        ),
        (
            "fiber",
            |s| {
                component(s, "spine")["modes"][0]["fiber_type"] = serde_json::json!("multimode");
            },
            "wrong fiber type",
            "requires",
            "fiber",
            "mismatch",
        ),
    ];
    for (what, edit, finding, detail, field, verdict) in cases {
        let temp = design_with(edit);
        let design = temp.path().join("design.json");
        let design = design.to_str().unwrap();
        // Strict, the default, fails and names the way out.
        for command in ["validate", "build"] {
            let out = temp.path().join("out.graph");
            let mut args = vec![command, design];
            if command == "build" {
                args.extend(["-o", out.to_str().unwrap()]);
            }
            let strict = computwin(&args);
            assert!(!strict.status.success(), "{what} {command}");
            let error = stderr(&strict);
            assert!(error.contains(finding), "{what}: {error}");
            assert!(error.contains("--constraints warn"), "{what}: {error}");
            assert!(!out.exists(), "{what}: no graph for a failed build");
        }
        // Warn: the same finding is a warning, and the document carries it.
        let warn = computwin(&["validate", design, "--constraints", "warn"]);
        assert!(warn.status.success(), "{what}: {}", stderr(&warn));
        let text = stdout(&warn);
        assert!(text.contains("warning: optical link"), "{what}: {text}");
        assert!(text.contains(finding), "{what}: {text}");
        assert!(text.contains(detail), "{what}: {text}");
        let json = computwin(&[
            "validate",
            design,
            "--constraints",
            "warn",
            "--format",
            "json",
        ]);
        assert!(json.status.success(), "{what}: {}", stderr(&json));
        let report: Value = serde_json::from_str(&stdout(&json)).unwrap();
        let findings = report["optical_findings"].as_array().unwrap();
        assert_eq!(findings.len(), 1, "{what}");
        assert_eq!(findings[0][field], verdict, "{what}");
        // The built model records it and `inspect` serves it; it reopens under warn.
        let out = temp.path().join("warn.graph");
        let build = computwin(&[
            "build",
            design,
            "-o",
            out.to_str().unwrap(),
            "--constraints",
            "warn",
        ]);
        assert!(build.status.success(), "{what}: {}", stderr(&build));
        let inspect = computwin(&["inspect", out.to_str().unwrap()]);
        assert!(inspect.status.success(), "{what}: {}", stderr(&inspect));
        let model: Value = serde_json::from_str(&stdout(&inspect)).unwrap();
        assert_eq!(model["optical_budgets"]["constraints"], "warn");
        let classes = model["optical_budgets"]["classes"].as_array().unwrap();
        assert!(
            classes.iter().any(
                |c| c["from"]["specification"] == "lane-shuffle.leaf.v1" && c[field] == verdict
            ),
            "{what}"
        );
        let validate = computwin(&["validate", out.to_str().unwrap()]);
        assert!(validate.status.success(), "{what}: {}", stderr(&validate));
    }
}

#[test]
fn r6_caveat2_cli_build_and_inspect_parity() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut specs: Value = serde_json::from_str(
        &fs::read_to_string(root.join("tests/fixtures/verilog/ranked-route-stock/devices.json"))
            .unwrap(),
    )
    .unwrap();
    let source = serde_json::json!({"title":"Fixture","reference":"fixture","revision":"1"});
    let comps = specs["components"].as_array_mut().unwrap();
    comps.push(serde_json::json!({
        "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
        "facts":{"rack_units":{"value":{"literal":10},"unit":"rack_units"}}
    }));
    for c in comps.iter_mut() {
        if c["id"] == "example.server.v1" {
            c["facts"] =
                serde_json::json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
            c["terminals"][0]["modes"] = serde_json::json!(["eth100", "eth200"]);
            c["modes"] = serde_json::json!([
                {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
            ]);
        }
        if c["id"] == "example.stock-a.v1" || c["id"] == "example.stock-b.v1" {
            c["terminals"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .for_each(|t| {
                    t["modes"] = serde_json::json!(["eth100", "eth200"]);
                });
            c["modes"] = serde_json::json!([
                {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
            ]);
        }
    }
    let mut sw = comps
        .iter()
        .find(|c| c["id"] == "example.server.v1")
        .unwrap()
        .clone();
    sw["id"] = serde_json::json!("example.sw-iso.v1");
    sw["kind"] = serde_json::json!("switch");
    sw["switch_tier"] = serde_json::json!("leaf");
    sw["interfaces"] = serde_json::json!({
        "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
        "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}}
    });
    let hdl = r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, sa, sa_out, ra);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra;
  rack_mod r0(.la(la), .sa(sa), .sa_out(sa_out), .ra(ra));
  cable_a c_la(.a(la), .b(sa));
  link_req c_ra(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#;

    // Case 1: Repro 1 (RT_REQUIRE_MODE on pool cable c_la + Port + Mode + Stock)
    {
        let mut s1 = specs.clone();
        s1["components"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "id": "example.sw-iso.v1",
                "revision": sw["revision"],
                "kind": "switch",
                "switch_tier": "leaf",
                "source": sw["source"],
                "modes": sw["modes"],
                "facts": sw["facts"],
                "interfaces": sw["interfaces"],
                "terminals": [
                    {"id":"pa0","logical_index":0,"modes":["eth200"],"connector":"LcDuplex"},
                    {"id":"pa1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"},
                    {"id":"pa_out","logical_index":2,"modes":["eth100","eth200"],"connector":"LcDuplex"}
                ]
            }));
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), s1.to_string()).unwrap();
        fs::write(dir.path().join("design.v"), hdl).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
             set_property RT_ALLOWED_CABLE_STOCK {example.stock-a.v1 example.stock-b.v1} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_MODE {eth200 eth100} [get_nets site/sa_out]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            serde_json::json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_PORT", "RT_PREFERRED_MODE"]
            })
            .to_string(),
        )
        .unwrap();
        let out = dir.path().join("out.graph");
        let build = computwin(&[
            "build",
            entry.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ]);
        assert!(build.status.success(), "{}", stderr(&build));
        let inspect = computwin(&["inspect", out.to_str().unwrap()]);
        assert!(inspect.status.success(), "{}", stderr(&inspect));
    }

    // Case 2: Repro 5 (3-obj Port + Mode + Stock with c_ra < sa)
    {
        let mut s2 = specs;
        s2["components"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "id": "example.sw-iso.v1",
                "revision": sw["revision"],
                "kind": "switch",
                "switch_tier": "leaf",
                "source": sw["source"],
                "modes": sw["modes"],
                "facts": sw["facts"],
                "interfaces": sw["interfaces"],
                "terminals": [
                    {"id":"pa0","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
                    {"id":"pa1","logical_index":1,"modes":["eth200"],"connector":"LcDuplex"},
                    {"id":"pa_out","logical_index":2,"modes":["eth100","eth200"],"connector":"LcDuplex"}
                ]
            }));
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), s2.to_string()).unwrap();
        fs::write(dir.path().join("design.v"), hdl).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PREFERRED_MODE {eth200 eth100} [get_nets site/sa]\n\
             set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_ALLOWED_CABLE_STOCK {example.stock-a.v1 example.stock-b.v1} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_CABLE_STOCK {example.stock-a.v1 example.stock-b.v1} [get_cells site/c_ra]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            serde_json::json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_MODE", "RT_PREFERRED_PORT", "RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let out = dir.path().join("out.graph");
        let build = computwin(&[
            "build",
            entry.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ]);
        assert!(build.status.success(), "{}", stderr(&build));
        let inspect = computwin(&["inspect", out.to_str().unwrap()]);
        assert!(inspect.status.success(), "{}", stderr(&inspect));
    }
}

#[test]
fn bug_a_b_c_cli_build_and_inspect() {
    let base_specs: Value =
        serde_json::from_str(include_str!("../../../specifications/illustrative.json")).unwrap();
    let base_specs = || {
        let mut specs = base_specs.clone();
        let source = serde_json::json!({"title":"Fixture","reference":"fixture","revision":"1"});
        let comps = specs["components"].as_array_mut().unwrap();
        let rack = serde_json::json!({
            "id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
            "facts":{"rack_units":{"value":{"literal":12},"unit":"rack_units"}}
        });
        let sw_base = comps
            .iter()
            .find(|c| c["id"] == "illustrative.spine16.v1")
            .cloned()
            .unwrap();
        let srv_base = comps
            .iter()
            .find(|c| c["id"] == "illustrative.server.v1")
            .cloned()
            .unwrap();
        let cable_base = comps
            .iter()
            .find(|c| c["id"] == "illustrative.fiber.v1")
            .cloned()
            .unwrap();
        let mut srv = srv_base.clone();
        srv["id"] = serde_json::json!("example.server.v1");
        srv["facts"] =
            serde_json::json!({"rack_units":{"value":{"literal":2},"unit":"rack_units"}});
        srv["modes"] = serde_json::json!([
            {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
            {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
        ]);
        srv["terminals"][0]["modes"] = serde_json::json!(["eth100", "eth200"]);

        let mut sw = sw_base;
        sw["id"] = serde_json::json!("example.sw-iso.v1");
        sw["kind"] = serde_json::json!("switch");
        sw["switch_tier"] = serde_json::json!("leaf");
        sw["modes"] = srv["modes"].clone();
        sw["interfaces"] = serde_json::json!({
            "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
            "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}}
        });
        sw["terminals"] = serde_json::json!([
            {"id":"pa0","logical_index":0,"modes":["eth200"],"connector":"LcDuplex"},
            {"id":"pa1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa_out","logical_index":2,"modes":["eth100","eth200"],"connector":"LcDuplex"}
        ]);

        let mut stock_a = cable_base.clone();
        stock_a["id"] = serde_json::json!("example.stock-a.v1");
        stock_a["modes"] = srv["modes"].clone();
        stock_a["terminals"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .for_each(|t| t["modes"] = serde_json::json!(["eth100", "eth200"]));
        stock_a["facts"]["length"] =
            serde_json::json!({"value":{"literal":5000},"unit":"millimeters"});

        let mut stock_b = stock_a.clone();
        stock_b["id"] = serde_json::json!("example.stock-b.v1");
        stock_b["facts"]["length"] =
            serde_json::json!({"value":{"literal":9000},"unit":"millimeters"});

        let link_req = serde_json::json!({
            "id":"example.link.v1","revision":"1","kind":"link_request","source":source,"modes":[],
            "interfaces":{
                "a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]},"required":true},
                "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]},"required":true}
            },
            "terminals":[{"id":"a","modes":[]},{"id":"b","modes":[]}]
        });

        let site = serde_json::json!({
            "id":"example.site.v1","revision":"1","kind":"datacenter","source":source,
            "physical_context":{
                "facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]},
                "pathways":[{"id":"tray","name":"Tray","room":"room","segments":[
                    {"id":"a0x","from":"l0","to":"m0","polyline":[[1,2,1],[3,2,1]]},
                    {"id":"a0y","from":"m0","to":"r0","polyline":[[3,2,1],[5,2,1]]},
                    {"id":"b0x","from":"l0","to":"m1","polyline":[[1,2,1],[1,2,3]]},
                    {"id":"b0y","from":"m1","to":"n1","polyline":[[1,2,3],[5,2,3]]},
                    {"id":"b0z","from":"n1","to":"r0","polyline":[[5,2,3],[5,2,1]]}
                ]}],
                "route_policies":[{"id":"fixed","objective":"manual"}]
            }
        });

        specs["components"] = serde_json::json!([rack, srv, sw, stock_a, stock_b, link_req, site]);
        specs
    };

    // Bug A: Net + Cell stock with RT_PREFERRED_MODE + RT_PREFERRED_PORT + RT_PREFERRED_CABLE_STOCK
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), base_specs().to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra;
  server left_a(.uplink(la));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out));
  server right_a(.uplink(ra));
  cable_a c_la(.a(la), .b(sa));
  link_req a_link(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PREFERRED_MODE {eth200 eth100} [get_nets site/sa]\n\
             set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/sw_a/p_a]\n\
             set_property RT_PREFERRED_CABLE_STOCK {example.stock-b.v1 example.stock-a.v1} [get_nets site/la]\n\
             set_property RT_ALLOWED_CABLE_STOCK {example.stock-a.v1 example.stock-b.v1} [get_cells site/a_link]\n\
             set_property RT_PREFERRED_CABLE_STOCK {example.stock-b.v1 example.stock-a.v1} [get_cells site/a_link]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            serde_json::json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives":["RT_PREFERRED_MODE","RT_PREFERRED_PORT","RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        let out = dir.path().join("out.graph");
        let build = computwin(&[
            "build",
            entry.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ]);
        assert!(build.status.success(), "{}", stderr(&build));
        let inspect = computwin(&["inspect", out.to_str().unwrap()]);
        assert!(inspect.status.success(), "{}", stderr(&inspect));
    }

    // Bug B: 5-obj RT_REQUIRE_MODE + short fixed-route stock length
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), base_specs().to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, sa, sa_out, ra);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra;
  rack_mod r0(.la(la), .sa(sa), .sa_out(sa_out), .ra(ra));
  cable_a c_la(.a(la), .b(sa));
  link_req c_ra(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
             set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/sa_out]\n\
             set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_ALLOWED_RACK_U {1 3} [get_cells site/r0/left_a]\n\
             set_property RT_PREFERRED_RACK_U {3 1} [get_cells site/r0/left_a]\n\
             set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
             set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
             set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/r0/sw_a/p_a_out]\n\
             set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/r0/right_a/uplink]\n\
             set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
             set_property RT_REQUIRED_ROUTE {{a0x a0y} {b0x b0y b0z}} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells site/c_ra]\n\
             set_property RT_ALLOWED_CABLE_STOCK {example.stock-a.v1 example.stock-b.v1} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_CABLE_STOCK {example.stock-a.v1 example.stock-b.v1} [get_cells site/c_ra]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            serde_json::json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives":[
                    "RT_PREFERRED_PORT",
                    "RT_PREFERRED_MODE",
                    "RT_PREFERRED_RACK_U",
                    "RT_PREFERRED_ROUTE",
                    "RT_PREFERRED_CABLE_STOCK"
                ]
            })
            .to_string(),
        )
        .unwrap();
        let out = dir.path().join("out.graph");
        let build = computwin(&[
            "build",
            entry.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ]);
        assert!(build.status.success(), "{}", stderr(&build));
        let inspect = computwin(&["inspect", out.to_str().unwrap()]);
        assert!(inspect.status.success(), "{}", stderr(&inspect));
    }

    // Bug C: 2-level NicController inside Computer with differing modes and NO RT_PREFERRED_PORT Tcl clause (Strict & Warn)
    {
        let mut specs = base_specs();
        let comps = specs["components"].as_array_mut().unwrap();
        for c in comps.iter_mut() {
            if c["id"] == "example.server.v1" {
                c["source"]["title"] = serde_json::json!("Configured server");
                c["modes"] = serde_json::json!([
                    {
                        "id":"eth100","protocol":"ethernet",
                        "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                        "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
                    }
                ]);
                c["terminals"][0]["modes"] = serde_json::json!(["eth100"]);
            }
            if c["id"] == "example.stock-a.v1" || c["id"] == "example.stock-b.v1" {
                c["source"]["title"] = serde_json::json!("Configured cable");
                c["cable"]["attenuation"] = serde_json::json!({
                    "value":{"literal":500000},"unit":"millidecibels_per_kilometer"
                });
            }
        }
        let mut nic = comps[1].clone();
        nic["id"] = serde_json::json!("example.nic-pool.v1");
        nic["kind"] = serde_json::json!("nic_controller");
        nic["modes"] = serde_json::json!([
            {
                "id":"eth100_low","protocol":"ethernet",
                "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                "max_channel_insertion_loss":{"value":{"literal":500},"unit":"millidecibels"}
            },
            {
                "id":"eth100","protocol":"ethernet",
                "rate_bps":{"literal":100000000000u64},"lanes":{"literal":1},
                "max_channel_insertion_loss":{"value":{"literal":5000},"unit":"millidecibels"}
            }
        ]);
        nic["interfaces"] = serde_json::json!({
            "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["n0","n1"]}}
        });
        nic["terminals"] = serde_json::json!([
            {"id":"n0","logical_index":0,"modes":["eth100_low"],"connector":"LcDuplex"},
            {"id":"n1","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"}
        ]);
        nic.as_object_mut().unwrap().remove("facts");

        let mut host = comps[1].clone();
        host["id"] = serde_json::json!("example.host-wrap.v1");
        host["interfaces"] = serde_json::json!({
            "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["u_exp"]}}
        });
        host["terminals"] = serde_json::json!([{
            "id":"u_exp","logical_index":0,"modes":["eth100"],"connector":"LcDuplex",
            "export":{"instance":["riser","nic"],"interface":"uplink","bit":0}
        }]);

        let mut sw = comps[2].clone();
        sw["id"] = serde_json::json!("example.sw-fixed.v1");
        sw["interfaces"] = serde_json::json!({
            "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_in"]}},
            "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["pa_out"]}}
        });
        sw["terminals"] = serde_json::json!([
            {"id":"pa_in","logical_index":0,"modes":["eth100"],"connector":"LcDuplex"},
            {"id":"pa_out","logical_index":1,"modes":["eth100"],"connector":"LcDuplex"}
        ]);
        comps.extend([nic, host, sw]);

        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(
            dir.path().join("design.v"),
            r#"
(* blackbox, rt_spec = "example.nic-pool.v1" *) module nic_ctrl(inout wire uplink); endmodule
module riser_mod(inout wire uplink);
  nic_ctrl nic(.uplink(uplink));
endmodule
(* rt_spec = "example.host-wrap.v1" *) module host_wrap(inout wire uplink);
  riser_mod riser(.uplink(uplink));
endmodule
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-fixed.v1" *) module sw_fixed(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire ha, sa, sa_out, ra;
  host_wrap h0(.uplink(ha));
  sw_fixed sw_a(.p_a(sa), .p_a_out(sa_out));
  server r1(.uplink(ra));
  cable_a c_la(.a(ha), .b(sa));
  link_req c_ra(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#,
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PREFERRED_MODE {eth100} [get_nets site/sa_out]\n\
             set_property RT_ALLOWED_CABLE_STOCK {example.stock-a.v1 example.stock-b.v1} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_CABLE_STOCK {example.stock-a.v1 example.stock-b.v1} [get_cells site/c_ra]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            serde_json::json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives":["RT_PREFERRED_MODE","RT_PREFERRED_PORT","RT_PREFERRED_CABLE_STOCK"]
            })
            .to_string(),
        )
        .unwrap();
        for mode in ["strict", "warn"] {
            let out = dir.path().join(format!("out_{mode}.graph"));
            let build = computwin(&[
                "build",
                entry.to_str().unwrap(),
                "--constraints",
                mode,
                "-o",
                out.to_str().unwrap(),
            ]);
            assert!(build.status.success(), "{mode}: {}", stderr(&build));
            let inspect = computwin(&["inspect", out.to_str().unwrap()]);
            assert!(inspect.status.success(), "{mode}: {}", stderr(&inspect));
        }
    }

    // B1 (5-obj RackU overlap + stock + route) & B2b (4-obj Mode + Rack + Route + Stock) CLI build && inspect,
    // plus tamper test confirming `computwin inspect` rejects forged non-winner `rack_placement`.
    {
        let mut specs = base_specs();
        for c in specs["components"].as_array_mut().unwrap().iter_mut() {
            if c["id"] == "example.server.v1" || c["id"] == "example.sw-iso.v1" {
                c["modes"] = serde_json::json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
                if c["id"] == "example.server.v1" {
                    c["terminals"][0]["modes"] = serde_json::json!(["eth100", "eth200"]);
                } else {
                    c["terminals"][0]["modes"] = serde_json::json!(["eth200"]);
                    c["terminals"][1]["modes"] = serde_json::json!(["eth100"]);
                    c["terminals"][2]["modes"] = serde_json::json!(["eth100", "eth200"]);
                }
            }
            if c["id"] == "example.stock-a.v1" || c["id"] == "example.stock-b.v1" {
                c["modes"] = serde_json::json!([
                    {"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100000000000u64},"lanes":{"literal":1}},
                    {"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200000000000u64},"lanes":{"literal":1}}
                ]);
                c["terminals"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .for_each(|t| {
                        t["modes"] = serde_json::json!(["eth100", "eth200"]);
                    });
            }
        }
        let hdl = r#"
(* blackbox, rt_spec = "example.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.sw-iso.v1" *) module sw_iso(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "example.link.v1" *) module link_req(inout wire a, b); endmodule
(* blackbox, rt_spec = "example.stock-a.v1" *) module cable_a(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, sa, sa_out, ra);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
  sw_iso sw_a(.p_a(sa), .p_a_out(sa_out));
endmodule
(* rt_spec = "example.site.v1" *) module site;
  wire la, sa, sa_out, ra;
  rack_mod r0(.la(la), .sa(sa), .sa_out(sa_out), .ra(ra));
  cable_a c_la(.a(la), .b(sa));
  link_req c_ra(.a(sa_out), .b(ra));
endmodule
module design; site site(); endmodule
"#;

        for is_b1 in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
            fs::write(dir.path().join("design.v"), hdl).unwrap();
            let tcl = if is_b1 {
                "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
                 set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/sa_out]\n\
                 set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {5 1} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {5 1} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{a0x a0y} {b0x b0y b0z}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {example.stock-a.v1 example.stock-b.v1} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {example.stock-a.v1 example.stock-b.v1} [get_cells site/c_ra]\n"
            } else {
                "set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/sa_out]\n\
                 set_property RT_PHYSICAL_PORT pa1 [get_pins site/r0/sw_a/p_a]\n\
                 set_property RT_ALLOWED_RACK_U {5 1} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {5 1} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {1000 2000 1000} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {5000 2000 1000} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{a0x a0y} {b0x b0y b0z}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{b0x b0y b0z} {a0x a0y}} [get_cells site/c_ra]\n\
                 set_property RT_ALLOWED_CABLE_STOCK {example.stock-a.v1 example.stock-b.v1} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_CABLE_STOCK {example.stock-a.v1 example.stock-b.v1} [get_cells site/c_ra]\n"
            };
            fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
            let objectives = if is_b1 {
                serde_json::json!([
                    "RT_PREFERRED_PORT",
                    "RT_PREFERRED_MODE",
                    "RT_PREFERRED_RACK_U",
                    "RT_PREFERRED_ROUTE",
                    "RT_PREFERRED_CABLE_STOCK"
                ])
            } else {
                serde_json::json!([
                    "RT_PREFERRED_MODE",
                    "RT_PREFERRED_RACK_U",
                    "RT_PREFERRED_ROUTE",
                    "RT_PREFERRED_CABLE_STOCK"
                ])
            };
            let entry = dir.path().join("design.json");
            fs::write(
                &entry,
                serde_json::json!({
                    "format":"computwin.design.v1","top":"design","sources":["design.v"],
                    "specifications":["devices.json"],"constraints":["constraints.tcl"],
                    "objectives": objectives
                })
                .to_string(),
            )
            .unwrap();
            let out = dir.path().join("out.graph");
            let build = computwin(&[
                "build",
                entry.to_str().unwrap(),
                "-o",
                out.to_str().unwrap(),
            ]);
            assert!(build.status.success(), "is_b1={is_b1}: {}", stderr(&build));
            let inspect = computwin(&["inspect", out.to_str().unwrap()]);
            assert!(
                inspect.status.success(),
                "is_b1={is_b1}: {}",
                stderr(&inspect)
            );

            // Forge valid non-winner (`start_u=1`) to infeasible with fake `rack_placement` -> `inspect` must fail!
            let mut resolution = saved_resolution(&out);
            let cands = resolution["candidates"].as_array().unwrap();
            let winner_ranks =
                cands.iter().find(|c| c["feasible"] == true).unwrap()["objective_ranks"].clone();
            let non_winner_idx = cands
                .iter()
                .position(|c| c["feasible"] == true && c["objective_ranks"] != winner_ranks)
                .unwrap();
            {
                let target = &mut resolution["candidates"][non_winner_idx];
                target["feasible"] = serde_json::json!(false);
                target["objective_ranks"] = Value::Null;
                target["rejection"] = serde_json::json!("forged rack overlap");
                target["constraint_failure"] = serde_json::json!({
                    "class": "resource_limit",
                    "diagnostics": [{
                        "code": "resource_limit",
                        "message": "forged rack overlap",
                        "source_refs": [],
                        "obligations": [],
                        "rack_placement": {"rack":{"path":"site/r0","specification_id":"fx.rack.v1","capacity_u":12},"devices":[]}
                    }]
                });
            }
            replace_resolution(&out, &resolution);
            let rejected = computwin(&["inspect", out.to_str().unwrap()]);
            assert!(
                !rejected.status.success(),
                "is_b1={is_b1}: inspect unexpectedly passed forged non-winner rack_placement!"
            );
        }
    }
}

#[test]
fn iter9_cli_findings_1_2_4_and_cross_axis_tamper_inspect() {
    use serde_json::json;
    let source =
        json!({"title":"Configured Iter9 CLI fixture","reference":"fixture","revision":"1"});
    let mode100 = json!({"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100_000_000_000_u64},"lanes":{"literal":1}});
    let mode200 = json!({"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200_000_000_000_u64},"lanes":{"literal":1}});
    let specs_base = |diff_atten: bool| {
        let mut stock_b = json!({
            "id":"fx.stock-b.v1","revision":"1","kind":"cable","source":source,
            "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                          "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
            "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                         {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}],
            "modes":[mode100.clone(), mode200.clone()],
            "cable":{"medium":"fiber","positions":{"literal":2}},
            "facts":{"length":{"value":{"literal":5000},"unit":"millimeters"}}
        });
        if diff_atten {
            stock_b["cable"]["attenuation"] =
                json!({"value":{"literal":500},"unit":"millidecibels_per_kilometer"});
        }
        json!({
            "format": "computwin.specifications.v1",
            "components": [
                {"id":"fx.site.v1","revision":"1","kind":"datacenter","source":source,
                 "physical_context":{
                     "facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]},
                     "pathways":[{"id":"tray","name":"Tray","room":"room","segments":[
                         {"id":"a0x","from":"l0","to":"m0","polyline":[[1,2,1],[3,2,1]]},
                         {"id":"a0y","from":"m0","to":"r0","polyline":[[3,2,1],[5,2,1]]},
                         {"id":"b0x","from":"l0","to":"m1","polyline":[[1,2,1],[1,2,3]]},
                         {"id":"b0y","from":"m1","to":"n1","polyline":[[1,2,3],[5,2,3]]},
                         {"id":"b0z","from":"n1","to":"r0","polyline":[[5,2,3],[5,2,1]]}
                     ]}],
                     "route_policies":[{"id":"fixed","objective":"manual"}]
                 }},
                {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
                 "facts":{"rack_units":{"value":{"literal":12},"unit":"rack_units"}}},
                {"id":"fx.server.v1","revision":"1","kind":"computer","source":source,
                 "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
                 "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]}],
                 "modes":[mode100.clone(), mode200.clone()],
                 "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
                {"id":"fx.sw.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,
                 "interfaces":{
                     "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
                     "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p_out"]}}
                 },
                 "terminals":[
                     {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth200"]},
                     {"id":"pa1","logical_index":1,"connector":"LcDuplex","modes":["eth100"]},
                     {"id":"p_out","logical_index":2,"connector":"LcDuplex","modes":["eth100","eth200"]}
                 ],
                 "modes":[mode100.clone(), mode200.clone()],
                 "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
                {"id":"fx.link.v1","revision":"1","kind":"link_request","source":source,"modes":[],
                 "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]},"required":true},
                               "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]},"required":true}},
                 "terminals":[{"id":"a","modes":[]},
                              {"id":"b","modes":[]}]},
                {"id":"fx.stock-a.v1","revision":"1","kind":"cable","source":source,
                 "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                               "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
                 "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                              {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}],
                 "modes":[mode100.clone(), mode200.clone()],
                 "cable":{"medium":"fiber","positions":{"literal":2}},
                 "facts":{"length":{"value":{"literal":9000},"unit":"millimeters"}}},
                stock_b
            ]
        })
    };
    let hdl = r#"
(* blackbox, rt_spec = "fx.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "fx.sw.v1" *) module sw(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "fx.stock-a.v1" *) module cable_fixed(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.link.v1" *) module link_req(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, ra, sa, sao);
  server left_a(.uplink(la));
  server right_a(.uplink(ra));
  sw sw_a(.p_a(sa), .p_a_out(sao));
endmodule
(* rt_spec = "fx.site.v1" *) module site;
  wire la, ra, sa, sao;
  rack_mod r0(.la(la), .ra(ra), .sa(sa), .sao(sao));
  cable_fixed c_sa(.a(la), .b(sa));
  link_req c_ra(.a(sao), .b(ra));
endmodule
module design; site site(); endmodule
"#;

    // 1. Finding 2 (no port_faces_nm 2-obj [Rack, Route]), Finding 4 (5-obj differing attenuation), Finding 1 (4-obj + RT_REQUIRE_MODE)
    for (tag, diff_atten, objectives, extra_tcl) in [
        (
            "finding2_no_faces",
            false,
            json!(["RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE"]),
            "set_property RT_PHYSICAL_PORT pa1 [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.stock-a.v1} [get_cells site/c_ra]\n",
        ),
        (
            "finding4_diff_attenuation",
            true,
            json!(["RT_PREFERRED_PORT", "RT_PREFERRED_MODE", "RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]),
            "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
             set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/sao]\n\
             set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.stock-a.v1 fx.stock-b.v1} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.stock-a.v1 fx.stock-b.v1} [get_cells site/c_ra]\n",
        ),
        (
            "finding1_4obj_require_mode",
            false,
            json!(["RT_PREFERRED_PORT", "RT_PREFERRED_RACK_U", "RT_PREFERRED_ROUTE", "RT_PREFERRED_CABLE_STOCK"]),
            "set_property RT_REQUIRE_MODE eth100 [get_nets site/sa]\n\
             set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.stock-a.v1 fx.stock-b.v1} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.stock-a.v1 fx.stock-b.v1} [get_cells site/c_ra]\n",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs_base(diff_atten).to_string()).unwrap();
        fs::write(dir.path().join("design.v"), hdl).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "{extra_tcl}\
                 set_property RT_ALLOWED_RACK_U {{1 3}} [get_cells site/r0/left_a]\n\
                 set_property RT_PREFERRED_RACK_U {{3 1}} [get_cells site/r0/left_a]\n\
                 set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2000 1000}} [get_pins site/r0/sw_a/p_a_out]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{5000 2000 1000}} [get_pins site/r0/right_a/uplink]\n\
                 set_property RT_ROUTE_POLICY fixed [get_cells site/c_ra]\n\
                 set_property RT_REQUIRED_ROUTE {{{{a0x a0y}} {{b0x b0y b0z}}}} [get_cells site/c_ra]\n\
                 set_property RT_PREFERRED_ROUTE {{{{b0x b0y b0z}} {{a0x a0y}}}} [get_cells site/c_ra]\n"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": objectives
            })
            .to_string(),
        )
        .unwrap();
        let out = dir.path().join("out.graph");
        let build = computwin(&["build", entry.to_str().unwrap(), "-o", out.to_str().unwrap()]);
        assert!(build.status.success(), "{tag}: {}", stderr(&build));
        let inspect = computwin(&["inspect", out.to_str().unwrap()]);
        assert!(inspect.status.success(), "{tag}: {}", stderr(&inspect));
    }

    // 2. CLI inspect tamper rejection on 2-obj [Stock, Rack] with schema-valid fake reach & generic error
    {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("devices.json"),
            specs_base(false).to_string(),
        )
        .unwrap();
        fs::write(dir.path().join("design.v"), hdl).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            "set_property RT_PHYSICAL_PORT pa1 [get_pins site/r0/sw_a/p_a]\n\
             set_property RT_ALLOWED_RACK_U {1 2} [get_cells site/r0/left_a]\n\
             set_property RT_PREFERRED_RACK_U {2 1} [get_cells site/r0/left_a]\n\
             set_property RT_RACK_U 5 [get_cells site/r0/right_a]\n\
             set_property RT_RACK_U 8 [get_cells site/r0/sw_a]\n\
             set_property RT_ALLOWED_CABLE_STOCK {fx.stock-a.v1 fx.stock-b.v1} [get_cells site/c_ra]\n\
             set_property RT_PREFERRED_CABLE_STOCK {fx.stock-b.v1 fx.stock-a.v1} [get_cells site/c_ra]\n",
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": ["RT_PREFERRED_CABLE_STOCK", "RT_PREFERRED_RACK_U"]
            })
            .to_string(),
        )
        .unwrap();
        let out = dir.path().join("out.graph");
        let build = computwin(&[
            "build",
            entry.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ]);
        assert!(
            build.status.success(),
            "2obj_Stock_Rack: {}",
            stderr(&build)
        );
        let original = saved_resolution(&out);
        let cands = original["candidates"].as_array().unwrap();
        let winner_ranks =
            cands.iter().find(|c| c["feasible"] == true).unwrap()["objective_ranks"].clone();
        let non_winner_idx = cands
            .iter()
            .position(|c| c["feasible"] == true && c["objective_ranks"] != winner_ranks)
            .unwrap();
        for forged_msg in [
            "physical reach exceeds 5m cable on site/c_ra",
            "arbitrary forged non-rack rejection",
        ] {
            let mut resolution = original.clone();
            let target = &mut resolution["candidates"][non_winner_idx];
            target["feasible"] = serde_json::json!(false);
            target["objective_ranks"] = Value::Null;
            target["rejection"] = serde_json::json!(forged_msg);
            target["constraint_failure"] = serde_json::json!({
                "class": "resource_limit",
                "diagnostics": [{
                    "code": "resource_limit",
                    "message": forged_msg,
                    "source_refs": [],
                    "obligations": []
                }]
            });
            replace_resolution(&out, &resolution);
            let rejected = computwin(&["inspect", out.to_str().unwrap()]);
            assert!(
                !rejected.status.success(),
                "2obj_Stock_Rack inspect unexpectedly passed forged `{forged_msg}`!"
            );
        }
    }
}

#[test]
fn iter10_cli_rack_reach_fixed_pool_build_inspect_and_tamper() {
    use serde_json::json;
    let source = json!({"title":"Iter10 CLI RackReach fixed pool fixture","reference":"fixture","revision":"1"});
    let mode100 = json!({"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100_000_000_000_u64},"lanes":{"literal":1}});
    let mode200 = json!({"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200_000_000_000_u64},"lanes":{"literal":1}});
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {"id":"fx.site.v1","revision":"1","kind":"datacenter","source":source,"modes":[],
             "physical_context":{"facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]},"pathways":[],"route_policies":[]}},
            {"id":"fx.row.v1","revision":"1","kind":"row","source":source,"modes":[],"rack_facing":"+z"},
            {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
             "facts":{
                 "rack_units":{"value":{"literal":12},"unit":"rack_units"},
                 "width":{"value":{"literal":600},"unit":"millimeters"},
                 "depth":{"value":{"literal":1000},"unit":"millimeters"},
                 "height":{"value":{"literal":600},"unit":"millimeters"}
             },
             "rack_geometry":{"u_pitch_mm":"44.45","u_origin_mm":"0"}},
            {"id":"fx.server.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100.clone(), mode200.clone()],
             "port_geometry":[{"face":"front","terminals":["nic0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}],
             "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"fx.server_nic.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"],
                           "export":{"instance":["nic"],"interface":"p","bit":0}}],
             "modes":[mode100.clone(), mode200.clone()],
             "port_geometry":[{"face":"front","terminals":["nic0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}],
             "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"fx.server_no_face.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100.clone(), mode200.clone()],
             "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"fx.sw.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,
             "interfaces":{
                 "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
                 "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p_out"]}}
             },
             "terminals":[
                 {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"pa1","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"p_out","logical_index":2,"connector":"LcDuplex","modes":["eth100","eth200"]}
             ],
             "modes":[mode100.clone(), mode200.clone()],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.cable_sa.v1","revision":"1","kind":"cable","source":source,
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                          {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100.clone(), mode200.clone()],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":9000},"unit":"millimeters"}}},
            {"id":"fx.cable_ra.v1","revision":"1","kind":"cable","source":source,
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                          {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100, mode200],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":115},"unit":"millimeters"}}}
        ]
    });
    let hdl = r#"
(* blackbox, rt_spec = "fx.server.v1" *) module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "fx.server_no_face.v1" *) module server_no_face(inout wire uplink); endmodule
(* blackbox, rt_spec = "fx.sw.v1" *) module sw(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "fx.cable_sa.v1" *) module cable_sa(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.cable_ra.v1" *) module cable_ra(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, ra, sa, sao);
  server_no_face left_a(.uplink(la));
  server right_a(.uplink(ra));
  sw sw_a(.p_a(sa), .p_a_out(sao));
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod(inout wire la, ra, sa, sao);
  rack_mod r0(.la(la), .ra(ra), .sa(sa), .sao(sao));
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  wire la, ra, sa, sao;
  row_mod row(.la(la), .ra(ra), .sa(sa), .sao(sao));
  cable_sa c_sa(.a(la), .b(sa));
  cable_ra c_ra(.a(sao), .b(ra));
endmodule
module design; site_mod site(); endmodule
"#;

    for (tag, objectives, extra_tcl) in [
        (
            "3obj_port_rack_mode",
            json!([
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_RACK_U",
                "RT_PREFERRED_MODE"
            ]),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
             set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/sao]\n",
        ),
        (
            "1obj_rack_physical_port",
            json!(["RT_PREFERRED_RACK_U"]),
            "set_property RT_PHYSICAL_PORT pa1 [get_pins site/row/r0/sw_a/p_a]\n",
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        fs::write(dir.path().join("design.v"), hdl).unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_ROW [get_cells site/row] [get_cells site/row/r0]\n\
                 set_property RT_POSITION_MM {{1000 2000 1000}} [get_cells site/row/r0]\n\
                 set_property RT_CONNECTOR_POSITION_MM {{1000 2010 1600}} [get_pins site/row/r0/sw_a/p_a_out]\n\
                 set_property RT_RACK_U 6 [get_cells site/row/r0/left_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/row/r0/sw_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 2 3}} [get_cells site/row/r0/right_a]\n\
                 set_property RT_PREFERRED_RACK_U {{3 2 1}} [get_cells site/row/r0/right_a]\n\
                 {extra_tcl}"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": objectives
            })
            .to_string(),
        )
        .unwrap();

        let out = dir.path().join("out.graph");
        let build = computwin(&[
            "build",
            entry.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ]);
        assert!(build.status.success(), "{tag} build: {}", stderr(&build));
        let inspect = computwin(&["inspect", out.to_str().unwrap()]);
        assert!(
            inspect.status.success(),
            "{tag} inspect: {}",
            stderr(&inspect)
        );

        let original = saved_resolution(&out);
        let cands = original["candidates"].as_array().unwrap();
        let winner_ranks =
            cands.iter().find(|c| c["feasible"] == true).unwrap()["objective_ranks"].clone();
        let feasible_non_winner_idx = cands
            .iter()
            .position(|c| c["feasible"] == true && c["objective_ranks"] != winner_ranks)
            .unwrap();
        let reach_rejected_idx = cands
            .iter()
            .position(|c| {
                c["feasible"] == false
                    && c["rejection"]
                        .as_str()
                        .is_some_and(|r| r.starts_with("physical reach "))
            })
            .unwrap();

        // 1. Forge "physical reach ..." on feasible non-winner.
        {
            let mut resolution = original.clone();
            let target = &mut resolution["candidates"][feasible_non_winner_idx];
            target["feasible"] = json!(false);
            target["objective_ranks"] = Value::Null;
            target["rejection"] = json!("physical reach site/c_ra: forged reach failure");
            target["constraint_failure"] = json!({
                "class": "resource_limit",
                "diagnostics": [{
                    "code": "resource_limit",
                    "message": "physical reach site/c_ra: forged reach failure",
                    "source_refs": [],
                    "obligations": []
                }]
            });
            replace_resolution(&out, &resolution);
            let rejected = computwin(&["inspect", out.to_str().unwrap()]);
            assert!(
                !rejected.status.success(),
                "{tag}: inspect unexpectedly passed forged physical reach on non-winner"
            );
        }

        // 2. Flip rejected candidate to feasible: true.
        {
            let mut resolution = original.clone();
            let target = &mut resolution["candidates"][reach_rejected_idx];
            target["feasible"] = json!(true);
            target["objective_ranks"] = winner_ranks.clone();
            target["rejection"] = Value::Null;
            target["constraint_failure"] = Value::Null;
            replace_resolution(&out, &resolution);
            let rejected = computwin(&["inspect", out.to_str().unwrap()]);
            assert!(
                !rejected.status.success(),
                "{tag}: inspect unexpectedly passed feasible: true on reach-rejected candidate"
            );
        }

        // 3. Swap rejected candidate's rejection to RT_REQUIRE_MODE / resource_limit.
        {
            let mut resolution = original.clone();
            let target = &mut resolution["candidates"][reach_rejected_idx];
            target["rejection"] = json!("RT_REQUIRE_MODE eth200 on site/sao failed");
            target["constraint_failure"] = json!({
                "class": "resource_limit",
                "diagnostics": [{
                    "code": "resource_limit",
                    "message": "RT_REQUIRE_MODE eth200 on site/sao failed",
                    "source_refs": [],
                    "obligations": []
                }]
            });
            replace_resolution(&out, &resolution);
            let rejected = computwin(&["inspect", out.to_str().unwrap()]);
            assert!(
                !rejected.status.success(),
                "{tag}: inspect unexpectedly passed swapped rejection on reach-rejected candidate"
            );
        }
    }
}

#[test]
fn iter11_cli_unused_port_geometry_and_direct_pool_reach_build_inspect_and_tamper() {
    let source = json!({"title":"Iter11 CLI fixture","reference":"fixture","revision":"1"});
    let mode100 = json!({"id":"eth100","protocol":"ethernet","rate_bps":{"literal":100_000_000_000_u64},"lanes":{"literal":1}});
    let mode200 = json!({"id":"eth200","protocol":"ethernet","rate_bps":{"literal":200_000_000_000_u64},"lanes":{"literal":1}});
    let specs = json!({
        "format": "computwin.specifications.v1",
        "components": [
            {"id":"fx.site.v1","revision":"1","kind":"datacenter","source":source,"modes":[],
             "physical_context":{"facility":{"units":"m","rooms":[{"id":"room","bounds":{"min":[0,0,0],"max":[10,4,10]}}]},"pathways":[],"route_policies":[]}},
            {"id":"fx.row.v1","revision":"1","kind":"row","source":source,"modes":[],"rack_facing":"+z"},
            {"id":"fx.rack.v1","revision":"1","kind":"rack","source":source,"modes":[],
             "facts":{
                 "rack_units":{"value":{"literal":12},"unit":"rack_units"},
                 "width":{"value":{"literal":600},"unit":"millimeters"},
                 "depth":{"value":{"literal":1000},"unit":"millimeters"},
                 "height":{"value":{"literal":600},"unit":"millimeters"}
             },
             "rack_geometry":{"u_pitch_mm":"44.45","u_origin_mm":"0"}},
            {"id":"fx.server.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100.clone(), mode200.clone()],
             "port_geometry":[{"face":"front","terminals":["nic0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}],
             "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"fx.server_nic.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"],
                           "export":{"instance":["nic"],"interface":"p","bit":0}}],
             "modes":[mode100.clone(), mode200.clone()],
             "port_geometry":[{"face":"front","terminals":["nic0"],"x_mm":"0","y_mm":"10","x_pitch_mm":"0"}],
             "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"fx.server_unused.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,
             "interfaces":{
                 "uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}},
                 "aux":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic1"]}}
             },
             "terminals":[
                 {"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"nic1","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}
             ],
             "modes":[mode100.clone(), mode200.clone()],
             "port_geometry":[{"face":"front","terminals":["nic0","nic1"],"x_mm":"0","y_mm":"10","x_pitch_mm":"20"}],
             "facts":{"rack_units":{"value":{"literal":2},"unit":"rack_units"}}},
            {"id":"fx.server_no_face.v1","revision":"1","kind":"computer","source":source,
             "interfaces":{"uplink":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["nic0"]}}},
             "terminals":[{"id":"nic0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100.clone(), mode200.clone()],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.pkg.v1","revision":"1","kind":"cpu_package","source":source,"modes":[],"facts":{}},
            {"id":"fx.nic_ctrl.v1","revision":"1","kind":"nic_controller","source":source,
             "interfaces":{"p":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p"]}}},
             "terminals":[{"id":"p","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100.clone(), mode200.clone()],
             "facts":{}},
            {"id":"fx.sw_faced.v1","revision":"1","kind":"switch","switch_tier":"leaf","source":source,
             "interfaces":{
                 "p_a":{"direction":"inout","granularity":"link","binding":{"kind":"pool","width":1,"allowed":["pa0","pa1"]}},
                 "p_a_out":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["p_out"]}}
             },
             "terminals":[
                 {"id":"pa0","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"pa1","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]},
                 {"id":"p_out","logical_index":2,"connector":"LcDuplex","modes":["eth100","eth200"]}
             ],
             "modes":[mode100.clone(), mode200.clone()],
             "port_geometry":[{"face":"front","terminals":["pa0","pa1","p_out"],"x_mm":"0","y_mm":"10","x_pitch_mm":"20"}],
             "facts":{"rack_units":{"value":{"literal":1},"unit":"rack_units"}}},
            {"id":"fx.cable_sa.v1","revision":"1","kind":"cable","source":source,
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                          {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100.clone(), mode200.clone()],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":9000},"unit":"millimeters"}}},
            {"id":"fx.cable_ra.v1","revision":"1","kind":"cable","source":source,
             "interfaces":{"a":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["a"]}},
                           "b":{"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":["b"]}}},
             "terminals":[{"id":"a","logical_index":0,"connector":"LcDuplex","modes":["eth100","eth200"]},
                          {"id":"b","logical_index":1,"connector":"LcDuplex","modes":["eth100","eth200"]}],
             "modes":[mode100, mode200],
             "cable":{"medium":"fiber","positions":{"literal":2}},
             "facts":{"length":{"value":{"literal":115},"unit":"millimeters"}}}
        ]
    });

    // (tag, objectives, extra_tcl, right_kind, exact_p_out)
    // right_kind: 0 = leaf, 1 = pkg, 2 = nic_ctrl, 3 = unused_aux
    let cases = [
        (
            "unused_port_geometry_terminal",
            json!([
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_RACK_U",
                "RT_PREFERRED_MODE"
            ]),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
             set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/sao]\n",
            3u8,
            true,
        ),
        (
            "3obj_leaf_direct_pool_reach",
            json!([
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_RACK_U",
                "RT_PREFERRED_MODE"
            ]),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
             set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/ra]\n",
            0,
            false,
        ),
        (
            "3obj_non_leaf_pkg_direct_pool_reach",
            json!([
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_RACK_U",
                "RT_PREFERRED_MODE"
            ]),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
             set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/ra]\n",
            1,
            false,
        ),
        (
            "3obj_non_leaf_nic_ctrl_direct_pool_reach",
            json!([
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_RACK_U",
                "RT_PREFERRED_MODE"
            ]),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
             set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/la]\n",
            2,
            false,
        ),
        (
            "3obj_unused_aux_direct_pool_reach",
            json!([
                "RT_PREFERRED_PORT",
                "RT_PREFERRED_RACK_U",
                "RT_PREFERRED_MODE"
            ]),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n\
             set_property RT_PREFERRED_MODE {eth100 eth200} [get_nets site/ra]\n",
            3,
            false,
        ),
        (
            "1obj_rack_only_face_reach",
            json!(["RT_PREFERRED_RACK_U"]),
            "set_property RT_PHYSICAL_PORT pa1 [get_pins site/row/r0/sw_a/p_a]\n",
            0,
            false,
        ),
        (
            "2obj_rack_port_non_leaf_direct_pool_reach",
            json!(["RT_PREFERRED_RACK_U", "RT_PREFERRED_PORT"]),
            "set_property RT_PREFERRED_PORT {pa0 pa1} [get_pins site/row/r0/sw_a/p_a]\n",
            1,
            false,
        ),
    ];

    for (tag, objectives, extra_tcl, right_kind, exact_p_out) in cases {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
        let (right_spec, right_body, right_ports, right_conn) = match right_kind {
            0 => ("fx.server.v1", "", "inout wire uplink", ".uplink(ra)"),
            1 => (
                "fx.server.v1",
                "pkg cpu();",
                "inout wire uplink",
                ".uplink(ra)",
            ),
            2 => (
                "fx.server_nic.v1",
                "nic_ctrl nic(.p(uplink));",
                "inout wire uplink",
                ".uplink(ra)",
            ),
            _ => (
                "fx.server_unused.v1",
                "",
                "inout wire uplink, aux",
                ".uplink(ra), .aux()",
            ),
        };
        let (sa_port, ra_port, exact_tcl) = if exact_p_out {
            (
                "sa",
                "sao",
                "set_property RT_CONNECTOR_POSITION_MM {1000 2010 1600} [get_pins site/row/r0/sw_a/p_a_out]\n",
            )
        } else {
            ("sao", "sa", "")
        };
        fs::write(
            dir.path().join("design.v"),
            format!(
                r#"(* blackbox, rt_spec = "fx.pkg.v1" *) module pkg; endmodule
(* blackbox, rt_spec = "fx.nic_ctrl.v1" *) module nic_ctrl(inout wire p); endmodule
(* rt_spec = "{right_spec}" *) module server({right_ports}); {right_body} endmodule
(* blackbox, rt_spec = "fx.server_no_face.v1" *) module server_no_face(inout wire uplink); endmodule
(* blackbox, rt_spec = "fx.sw_faced.v1" *) module sw(inout wire p_a, p_a_out); endmodule
(* blackbox, rt_spec = "fx.cable_sa.v1" *) module cable_sa(inout wire a, b); endmodule
(* blackbox, rt_spec = "fx.cable_ra.v1" *) module cable_ra(inout wire a, b); endmodule
(* rt_spec = "fx.rack.v1" *) module rack_mod(inout wire la, ra, sa, sao);
  server_no_face left_a(.uplink(la));
  server right_a({right_conn});
  sw sw_a(.p_a(sa), .p_a_out(sao));
endmodule
(* rt_spec = "fx.row.v1" *) module row_mod(inout wire la, ra, sa, sao);
  rack_mod r0(.la(la), .ra(ra), .sa(sa), .sao(sao));
endmodule
(* rt_spec = "fx.site.v1" *) module site_mod;
  wire la, ra, sa, sao;
  row_mod row(.la(la), .ra(ra), .sa(sa), .sao(sao));
  cable_sa c_sa(.a(la), .b({sa_port}));
  cable_ra c_ra(.a({ra_port}), .b(ra));
endmodule
module design; site_mod site(); endmodule
"#
            ),
        )
        .unwrap();
        fs::write(
            dir.path().join("constraints.tcl"),
            format!(
                "set_property RT_ROW [get_cells site/row] [get_cells site/row/r0]\n\
                 set_property RT_POSITION_MM {{1000 2000 1000}} [get_cells site/row/r0]\n\
                 {exact_tcl}\
                 set_property RT_RACK_U 9 [get_cells site/row/r0/left_a]\n\
                 set_property RT_RACK_U 8 [get_cells site/row/r0/sw_a]\n\
                 set_property RT_ALLOWED_RACK_U {{1 3 6}} [get_cells site/row/r0/right_a]\n\
                 set_property RT_PREFERRED_RACK_U {{6 3 1}} [get_cells site/row/r0/right_a]\n\
                 {extra_tcl}"
            ),
        )
        .unwrap();
        let entry = dir.path().join("design.json");
        fs::write(
            &entry,
            json!({
                "format":"computwin.design.v1","top":"design","sources":["design.v"],
                "specifications":["devices.json"],"constraints":["constraints.tcl"],
                "objectives": objectives
            })
            .to_string(),
        )
        .unwrap();

        let out = dir.path().join("out.graph");
        let build = computwin(&[
            "build",
            entry.to_str().unwrap(),
            "-o",
            out.to_str().unwrap(),
        ]);
        assert!(build.status.success(), "{tag} build: {}", stderr(&build));
        let inspect = computwin(&["inspect", out.to_str().unwrap()]);
        assert!(
            inspect.status.success(),
            "{tag} inspect: {}",
            stderr(&inspect)
        );

        let original = saved_resolution(&out);
        let cands = original["candidates"].as_array().unwrap();
        let winner_ranks =
            cands.iter().find(|c| c["feasible"] == true).unwrap()["objective_ranks"].clone();
        let reach_rejected_idx = cands
            .iter()
            .position(|c| {
                c["feasible"] == false
                    && c["rejection"]
                        .as_str()
                        .is_some_and(|r| r.starts_with("physical reach "))
            })
            .unwrap();
        assert!(
            cands.iter().any(|c| c["feasible"] == false),
            "{tag}: expected reach rejections"
        );

        if let Some(feasible_non_winner_idx) = cands
            .iter()
            .position(|c| c["feasible"] == true && c["objective_ranks"] != winner_ranks)
        {
            let mut resolution = original.clone();
            let target = &mut resolution["candidates"][feasible_non_winner_idx];
            target["feasible"] = json!(false);
            target["objective_ranks"] = Value::Null;
            target["rejection"] = json!("physical reach site/c_ra: forged reach failure");
            target["constraint_failure"] = json!({
                "class": "resource_limit",
                "diagnostics": [{
                    "code": "resource_limit",
                    "message": "physical reach site/c_ra: forged reach failure",
                    "source_refs": [],
                    "obligations": []
                }]
            });
            replace_resolution(&out, &resolution);
            let rejected = computwin(&["inspect", out.to_str().unwrap()]);
            assert!(
                !rejected.status.success(),
                "{tag}: inspect unexpectedly passed forged physical reach on non-winner"
            );
        }

        {
            let mut resolution = original.clone();
            let target = &mut resolution["candidates"][reach_rejected_idx];
            target["feasible"] = json!(true);
            target["objective_ranks"] = winner_ranks.clone();
            target["rejection"] = Value::Null;
            target["constraint_failure"] = Value::Null;
            replace_resolution(&out, &resolution);
            let rejected = computwin(&["inspect", out.to_str().unwrap()]);
            assert!(
                !rejected.status.success(),
                "{tag}: inspect unexpectedly passed feasible: true on reach-rejected candidate"
            );
        }

        {
            let mut resolution = original.clone();
            let target = &mut resolution["candidates"][reach_rejected_idx];
            target["rejection"] = json!("RT_REQUIRE_MODE eth200 on site/ra failed");
            target["constraint_failure"] = json!({
                "class": "resource_limit",
                "diagnostics": [{
                    "code": "resource_limit",
                    "message": "RT_REQUIRE_MODE eth200 on site/ra failed",
                    "source_refs": [],
                    "obligations": []
                }]
            });
            replace_resolution(&out, &resolution);
            let rejected = computwin(&["inspect", out.to_str().unwrap()]);
            assert!(
                !rejected.status.success(),
                "{tag}: inspect unexpectedly passed swapped rejection on reach-rejected candidate"
            );
        }

        {
            let db = rusqlite::Connection::open(out.join("model.sqlite")).unwrap();
            let changed = db
                .execute(
                    "UPDATE physical_fact SET value=json_set(value,'$.y_nm',99000000)
                 WHERE collection='port_faces' AND (key='nic0' OR key LIKE '%/nic0')",
                    [],
                )
                .unwrap();
            assert!(changed > 0);
            drop(db);
            replace_resolution(&out, &original);
            let rejected = computwin(&["inspect", out.to_str().unwrap()]);
            assert!(
                !rejected.status.success(),
                "{tag}: inspect unexpectedly passed mutated PortFaces"
            );
        }
    }
}
