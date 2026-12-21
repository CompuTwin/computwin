#![cfg(feature = "verilog")]
//! RT-ARCH-123: two instances of one HDL module carry different `RT_RACK_U`
//! constraints through real Tcl, lowering and persistence. Edits affect only the
//! named instance, hard clauses survive exactly, and diagnostics name the affected
//! instance, the conflicting clauses, the missing fact or the unsupported property.
use serde_json::{json, Value};
use std::{fs, path::Path};

const FIXTURE: &str = "../../tests/fixtures/verilog/connectivity-identities";
const FIRST: &str = "r/hosts[0]/server";
const SECOND: &str = "r/hosts[1]/server";

fn project(scripts: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
    for name in ["design.v", "devices.json"] {
        fs::copy(source.join(name), dir.path().join(name)).unwrap();
    }
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(source.join("design.json")).unwrap()).unwrap();
    manifest["constraints"] = scripts
        .iter()
        .map(|(name, _)| Value::String((*name).into()))
        .collect();
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    for (name, text) in scripts {
        fs::write(dir.path().join(name), text).unwrap();
    }
    dir
}

fn compile(dir: &tempfile::TempDir) -> anyhow::Result<crate::phys::PhysicalTestBuild> {
    crate::phys::build(&dir.path().join("design.v"))
}

fn placement(compiled: &crate::phys::PhysicalTestBuild, target: &str) -> Value {
    serde_json::to_value(&compiled.fabric.device_rack_placements[target]).unwrap()
}

fn obligation(compiled: &crate::phys::PhysicalTestBuild, target: &str) -> Value {
    let constraints = compiled.constraints();
    let rows: Vec<_> = constraints
        .obligations
        .iter()
        .filter(|o| o.target == target)
        .collect();
    assert_eq!(rows.len(), 1, "{target} carries exactly one clause");
    serde_json::to_value(rows[0]).unwrap()
}

/// Structured diagnostics as the CLI prints them for `validate --format json`.
fn diagnostics(dir: &tempfile::TempDir) -> Value {
    let error = compile(dir).err().expect("the project must reject");
    let value =
        serde_json::to_value(fabric_engine::verilog_diagnostics::authoring_error(&error)).unwrap();
    assert_eq!(value["format"], "computwin.authoring-error.v1");
    assert_eq!(value["authority"]["evidence_level"], "diagnostic_only");
    value
}

fn keys(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, child) in map {
                out.push(key.clone());
                keys(child, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|v| keys(v, out)),
        _ => {}
    }
}

const BOTH: &str = "set_property RT_RACK_U 1 [get_cells {r/hosts[0]/server}]\nset_property RT_RACK_U 5 [get_cells {r/hosts[1]/server}]\n";

#[test]
fn two_instances_of_one_module_are_constrained_independently() {
    let dir = project(&[("constraints.tcl", BOTH)]);
    let compiled = compile(&dir).unwrap_or_else(|e| panic!("{e:#}"));
    assert_eq!(
        placement(&compiled, FIRST),
        json!({"rack_path": "r", "start_u": 1, "height_u": 2})
    );
    assert_eq!(
        placement(&compiled, SECOND),
        json!({"rack_path": "r", "start_u": 5, "height_u": 2})
    );
    assert_eq!(compiled.fabric.device_rack_placements.len(), 2);
    // Exact hard clauses survive lowering with their source lines.
    let first = obligation(&compiled, FIRST);
    let second = obligation(&compiled, SECOND);
    // Typed obligations serialize the registered property variant; the registry
    // maps it to the authored `RT_RACK_U` name.
    assert_eq!(first["property"], "RackU");
    assert_eq!(first["kind"], "cell");
    // ConstraintValue is untagged: unsigned values are exact JSON numbers.
    assert_eq!(first["value"], json!(1));
    assert_eq!(
        first["origins"],
        json!([{"file": "constraints.tcl", "line": 1}])
    );
    assert_eq!(second["value"], json!(5));
    assert_eq!(
        second["origins"],
        json!([{"file": "constraints.tcl", "line": 2}])
    );
    assert_eq!(first["is_default"], false);

    // Editing the second instance's clause leaves the first placement and clause
    // byte-identical; only the named instance moves.
    let edited = project(&[(
        "constraints.tcl",
        &BOTH.replace("RT_RACK_U 5", "RT_RACK_U 7"),
    )]);
    let edited = compile(&edited).unwrap();
    assert_eq!(placement(&edited, FIRST), placement(&compiled, FIRST));
    assert_eq!(obligation(&edited, FIRST), obligation(&compiled, FIRST));
    assert_eq!(placement(&edited, SECOND)["start_u"], 7);
    assert_eq!(obligation(&edited, SECOND)["value"], 7);
    assert_ne!(obligation(&edited, SECOND), obligation(&compiled, SECOND));
    assert_eq!(
        serde_json::to_value(&edited.fabric.connections).unwrap(),
        serde_json::to_value(&compiled.fabric.connections).unwrap(),
        "placement edits never change wiring"
    );

    // Physical rack placement is the only placement in the system model: it has
    // exactly the rack coordinate fields, and no workload or job assignment exists
    // anywhere in the engine output for clients to confuse it with.
    let mut names = Vec::new();
    keys(&serde_json::to_value(&compiled.fabric).unwrap(), &mut names);
    keys(
        &serde_json::to_value(compiled.constraints()).unwrap(),
        &mut names,
    );
    assert!(
        names
            .iter()
            .all(|k| !k.to_ascii_lowercase().contains("workload")),
        "engine output must not carry client workload placement"
    );
    assert_eq!(
        placement(&compiled, FIRST)
            .as_object()
            .unwrap()
            .keys()
            .collect::<Vec<_>>(),
        ["height_u", "rack_path", "start_u"]
    );

    // Persistence retains both placements exactly and rejects a moved one.
    let (reopened_stored, restored) = compiled.reopen().unwrap();
    assert_eq!(
        serde_json::to_value(&restored.fabric.device_rack_placements).unwrap(),
        serde_json::to_value(&compiled.fabric.device_rack_placements).unwrap()
    );
    assert_eq!(
        reopened_stored.producer["constraint_evaluation"],
        compiled.stored.producer["constraint_evaluation"]
    );
    let copy = compiled.clone_archive();
    {
        let db =
            rusqlite::Connection::open(copy.path().join(fabric_engine::model_store::MODEL_FILE))
                .unwrap();
        let changed = db
            .execute(
                "UPDATE authored_clause SET value = '9' WHERE rule = 'RT_RACK_U' AND target = ?1",
                [SECOND],
            )
            .unwrap();
        assert!(changed >= 1, "persisted model carries the placement clause");
    }
    assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
    crate::phys::reseal(copy.path());
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
    fabric_engine::model_store::physical::load_primary(&db)
        .err()
        .expect("a persisted placement that contradicts its clause must reject");
}

#[test]
fn conflicting_clauses_name_the_instance_and_both_sources_in_either_order() {
    let a = (
        "a.tcl",
        "set_property RT_RACK_U 1 [get_cells {r/hosts[0]/server}]\n",
    );
    let b = (
        "b.tcl",
        "# second file\nset_property RT_RACK_U 2 [get_cells {r/hosts[0]/server}]\n",
    );
    for order in [[a, b], [b, a]] {
        let report = diagnostics(&project(&order));
        assert_eq!(report["outcome"], "rejected");
        assert_eq!(report["class"], "infeasible");
        let diagnostic = &report["diagnostics"][0];
        assert_eq!(diagnostic["code"], "conflicting_requirements");
        let message = diagnostic["message"].as_str().unwrap();
        assert!(
            message.contains("conflicting RT_RACK_U") && message.contains(FIRST),
            "{message}"
        );
        let clauses = diagnostic["obligations"].as_array().unwrap();
        assert_eq!(clauses.len(), 2);
        let mut sources: Vec<(String, u64, u64)> = clauses
            .iter()
            .map(|c| {
                assert_eq!(c["target"], FIRST);
                assert_eq!(c["property"], "RT_RACK_U");
                (
                    c["source_refs"][0]["document"]["path"]
                        .as_str()
                        .unwrap()
                        .to_owned(),
                    c["source_refs"][0]["line"].as_u64().unwrap_or_else(|| {
                        panic!("clause without source line: {c} in {diagnostic}")
                    }),
                    c["value"].as_u64().expect("unsigned clause value"),
                )
            })
            .collect();
        sources.sort();
        assert_eq!(
            sources,
            [("a.tcl".to_owned(), 1, 1), ("b.tcl".to_owned(), 2, 2)]
        );
    }
    // The same clause twice is idempotent, not a conflict.
    let twice = project(&[a, ("again.tcl", a.1)]);
    let compiled = compile(&twice).unwrap();
    assert_eq!(compiled.constraints().obligations.len(), 1);
    assert_eq!(
        obligation(&compiled, FIRST)["origins"],
        json!([{"file": "a.tcl", "line": 1}, {"file": "again.tcl", "line": 1}])
    );
}

#[test]
fn hard_capacity_failure_names_instance_rack_and_clause() {
    let dir = project(&[(
        "constraints.tcl",
        "set_property RT_RACK_U 42 [get_cells {r/hosts[1]/server}]\n",
    )]);
    let report = diagnostics(&dir);
    assert_eq!(report["class"], "infeasible");
    let diagnostic = &report["diagnostics"][0];
    assert_eq!(diagnostic["code"], "hard_requirement");
    let message = diagnostic["message"].as_str().unwrap();
    assert!(
        message.contains(&format!(
            "{SECOND} occupies U42..U43, exceeding r capacity 42"
        )),
        "{message}"
    );
    // RT-ARCH-337: each entry names its authored HDL declaration by
    // project-relative path (never a host path), the captured digest of that
    // document and the line that opens the instance declaration.
    let source = fs::read(dir.path().join("design.v")).unwrap();
    let declared = |text: &str| -> Value {
        let lines: Vec<_> = std::str::from_utf8(&source)
            .unwrap()
            .lines()
            .enumerate()
            .filter(|(_, line)| line.contains(text))
            .map(|(index, _)| index + 1)
            .collect();
        assert_eq!(lines.len(), 1, "{text} is declared once");
        json!({
            "document": {
                "path": "design.v",
                "sha256": format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&source)),
            },
            "line": lines[0],
        })
    };
    // The generated `server` (fixture line 17) inside `rack2 r` (line 25).
    assert_eq!(declared("server server(.uplink(up[i]));")["line"], 17);
    assert_eq!(declared("rack2 r(.up(r_up));")["line"], 25);
    assert_eq!(
        diagnostic["rack_placement"]["rack"],
        json!({"path": "r", "specification_id": "fixture.rack.v1", "capacity_u": 42,
               "declaration": declared("rack2 r(.up(r_up));")})
    );
    assert_eq!(
        diagnostic["rack_placement"]["devices"],
        json!([{"path": SECOND, "specification_id": "fixture.server.v1", "start_u": 42, "height_u": 2,
                "declaration": declared("server server(.uplink(up[i]));")}])
    );
    assert_eq!(diagnostic["obligations"].as_array().unwrap().len(), 1);
    assert_eq!(
        diagnostic["obligations"][0]["source_refs"],
        json!([{"document": {"path": "constraints.tcl", "sha256": diagnostic["obligations"][0]["source_refs"][0]["document"]["sha256"]}, "line": 1}])
    );
    assert_eq!(
        diagnostic["obligations"][0]["source_refs"][0]["document"]["sha256"]
            .as_str()
            .unwrap()
            .len(),
        64
    );
}

#[test]
fn missing_fact_is_incomplete_input_named_by_instance_not_infeasibility() {
    let dir = project(&[("constraints.tcl", BOTH)]);
    let path = dir.path().join("devices.json");
    let mut specs: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let server = specs["components"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|c| c["id"] == "fixture.server.v1")
        .unwrap();
    server["facts"]
        .as_object_mut()
        .unwrap()
        .remove("rack_units");
    fs::write(&path, serde_json::to_vec(&specs).unwrap()).unwrap();
    let report = diagnostics(&dir);
    assert_eq!(report["outcome"], "failed");
    assert_eq!(report["class"], "incomplete_facts");
    let message = report["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        message.contains("missing rack_units fact at r/hosts[0]/server"),
        "{message}"
    );
    assert_eq!(report["diagnostics"][0]["code"], "incomplete_facts");
}

#[test]
fn unsupported_property_is_rejected_by_name_with_its_source_line() {
    let dir = project(&[(
        "constraints.tcl",
        "# CompuTwin has no such registered property.\nset_property RT_CLIENT_WORKLOAD 3 [get_cells {r/hosts[0]/server}]\n",
    )]);
    let error = format!("{:#}", compile(&dir).unwrap_err());
    assert!(
        error.contains("unsupported property RT_CLIENT_WORKLOAD")
            && error.contains("constraints.tcl:2"),
        "{error}"
    );
    let report = diagnostics(&dir);
    assert_eq!(report["class"], "invalid_constraint", "{report}");
    assert_eq!(report["outcome"], "failed");
    let diagnostic = &report["diagnostics"][0];
    let message = diagnostic["message"].as_str().unwrap();
    assert!(
        message.contains("unsupported property RT_CLIENT_WORKLOAD"),
        "{message}"
    );
    let located = message.contains("constraints.tcl:2")
        || (diagnostic["source_refs"][0]["document"]["path"] == "constraints.tcl"
            && diagnostic["source_refs"][0]["line"] == 2);
    assert!(located, "{diagnostic}");
}

/// Physical requirements with no authoritative native validator yet (route
/// fill/load/bend and bundle semantics wait on RT-ARCH-135; clearances on a
/// clearance model) are rejected by name and line, never read as preferences
/// or silently dropped. Each name is checked absent from the registry first, so
/// the oracle cannot pass for a property that has since been implemented.
#[test]
fn unsupported_physical_requirements_are_rejected_by_name() {
    use fabric_verilog::constraints::ConstraintProperty;
    for property in [
        "RT_MIN_BEND_RADIUS_MM",
        "RT_MAX_PATHWAY_FILL_PERCENT",
        "RT_MAX_PATHWAY_LOAD_MG_PER_M",
        "RT_CABLE_BUNDLE",
        "RT_CLEARANCE_MM",
    ] {
        assert!(
            ConstraintProperty::ALL.iter().all(|p| p.name() != property),
            "{property} is registered; replace this oracle with its validator test"
        );
        let dir = project(&[(
            "constraints.tcl",
            &format!(
                "# unsupported\nset_property {property} 1 [get_cells {{r/hosts[0]/server}}]\n"
            ),
        )]);
        let report = diagnostics(&dir);
        assert_eq!(report["class"], "invalid_constraint", "{report}");
        let diagnostic = &report["diagnostics"][0];
        let message = diagnostic["message"].as_str().unwrap();
        assert!(
            message.contains(&format!("unsupported property {property}")),
            "{message}"
        );
        let located = message.contains("constraints.tcl:2")
            || (diagnostic["source_refs"][0]["document"]["path"] == "constraints.tcl"
                && diagnostic["source_refs"][0]["line"] == 2);
        assert!(located, "{diagnostic}");
    }
}
