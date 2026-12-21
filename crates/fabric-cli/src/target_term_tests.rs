//! In-process tests of `target` on a sealed term project (RT-ARCH-833 piece R4a). The law that
//! every answer equals the flat project's is `crates/fabric-dev-context/tests/term_model.rs`;
//! these hold what is the command's own: opening a directory or the model file, the not-found
//! hint from the sealed cells, and operation above the recorded bound.
use crate::target::{one_shot_query, open, with_part_candidates};
use crate::term_graph::{MODEL_FILE, SEAL_FILE};
use crate::term_graph_tests::{design, term_project};
use fabric_dev_context::{service::Cancellation, target_session::TargetSession};
use serde_json::{json, Value};

const SMALL: [&str; 2] = ["lane-shuffle-800g", "striped-row-800g"];
const ARGUMENTS: &str = r#"{"entity":{"kind":"device","path":"spines[0]/spine"}}"#;

/// The words of the not-found answer of `inspect` on `dir`, with the hint.
fn not_found(dir: &std::path::Path) -> String {
    let session = open(dir, false).unwrap();
    let error = one_shot_query(&session, "inspect", ARGUMENTS).unwrap_err();
    format!(
        "{:#}",
        with_part_candidates(error, &session, dir, ARGUMENTS)
    )
}

fn query(session: &TargetSession, operation: &str, mut body: Value) -> Value {
    body["contract_version"] = json!(1);
    body["snapshot"] = serde_json::to_value(session.snapshot_handle().unwrap()).unwrap();
    session
        .query(operation, &body.to_string(), Cancellation::default())
        .unwrap()
        .value()
        .clone()
}

#[test]
fn a_directory_and_the_model_file_both_open_and_answer_identically() {
    for name in SMALL {
        let (_term_root, term) = term_project(&design(name));
        let by_dir = open(&term, false).unwrap();
        let by_file = open(&term.join(MODEL_FILE), false).unwrap();
        let summary = |session: &fabric_dev_context::target_session::TargetSession| {
            let value = session
                .describe(Cancellation::default())
                .unwrap()
                .value()
                .clone();
            value["summary"].clone()
        };
        let (stored, seal) = crate::term_graph::load_for_inspect(&term).unwrap();
        let inspect = crate::term_graph::inspect_document(&stored, &seal).unwrap();
        let expected_devices = inspect["inventory"]["computes"].as_u64().unwrap()
            + inspect["inventory"]["switches"].as_u64().unwrap();
        assert_eq!(summary(&by_dir), summary(&by_file), "{name}");
        assert_eq!(
            summary(&by_dir)["devices"].as_u64().unwrap(),
            expected_devices,
            "{name}"
        );
        assert!(expected_devices > 0, "{name}");
    }
}

#[test]
fn the_not_found_hint_on_a_term_project_matches_ports_candidates() {
    for name in SMALL {
        let (_term_root, term) = term_project(&design(name));
        let dir_words = not_found(&term);
        let file_words = not_found(&term.join(MODEL_FILE));
        assert!(
            dir_words.contains("parts whose path ends with or contains 'spines[0]/spine'"),
            "{name}: {dir_words}"
        );
        let ports_model = crate::ports::term::TermModel::open(&term).unwrap();
        let expected_hint = crate::ports::term_hint_of(&ports_model, "spines[0]/spine");
        assert!(!expected_hint.is_empty(), "{name}");
        assert!(dir_words.ends_with(&expected_hint), "{name}: {dir_words}");
        assert_eq!(dir_words, file_words, "{name}");
    }
}

#[test]
fn a_target_opens_and_answers_above_the_model_bound() {
    for name in SMALL {
        let (_root, term) = term_project(&design(name));
        let expected_hint = not_found(&term);
        for input in [term.clone(), term.join(MODEL_FILE)] {
            let session = open(&input, false).unwrap();
            let page = query(&session, "list", json!({"kinds":["device"],"page_size":1}));
            let entity = &page["items"][0]["entity"];
            assert_eq!(entity["kind"], "device");
            let detail = query(&session, "inspect", json!({"entity":entity}));
            assert_eq!(detail["detail"]["entity"], *entity);
            let connections = query(
                &session,
                "connections",
                json!({"entity":entity,"direction":"both"}),
            );
            assert_eq!(connections["status"], "ok");
            assert_eq!(
                not_found(&input),
                expected_hint,
                "{name}: {}",
                input.display()
            );
        }
    }
}

/// The term target reads the sealed model directly. Its session creates no side index and
/// preserves the same model the validator checked.
#[test]
fn validate_holds_after_a_term_target_session_served_queries() {
    use crate::cli::ValidateFormat;
    use crate::cmd::{cmd_validate, AuthorityPolicy};
    let (_root, dir) = term_project(&design(SMALL[0]));
    let validate = || {
        cmd_validate(
            &dir,
            None,
            &[],
            ValidateFormat::Text,
            None,
            AuthorityPolicy::DiagnosticReview,
            Default::default(),
            None,
        )
    };
    validate().unwrap();
    let session = open(&dir, false).unwrap();
    let page = query(&session, "list", json!({"kinds":["device"],"page_size":1}));
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert!(!dir.join("query-index").exists());
    validate().unwrap();
}

/// The 200MW design: a term project, `target` opened on it, one paged list and one inspect, with
/// every count derived by formula from the design's dimensions (the formulas of
/// `hyperscale_inventory.rs`, as RT-ARCH-833 piece R2's inventory test uses them). It needs about
/// 10 GB: it runs on the cluster, never on the workstation. The stage costs are printed, not
/// asserted.
#[test]
fn the_200mw_term_project_opens_in_target_and_answers_by_formula() {
    use crate::term_graph_tests::{dimension, formulas, peak_mib};
    let design = design("hyperscale-200mw");
    let text = std::fs::read_to_string(&design).unwrap();
    let dimensions = formulas::Mw200 {
        rows: dimension(&text, "ROWS"),
        racks: dimension(&text, "RACKS"),
        leaf_racks: dimension(&text, "LEAF_RACKS"),
        uplinks: dimension(&text, "UPLINKS"),
        spines: dimension(&text, "SPINES"),
        nics: dimension(&text, "NICS"),
    };
    let formula = |table: &str| {
        formulas::mw200(&dimensions)
            .into_iter()
            .find(|(name, _)| *name == table)
            .unwrap()
            .1
    };
    let stage = |label: &str, started: std::time::Instant| {
        eprintln!(
            "stage_cost {label} seconds={:.1} peak_mib={}",
            started.elapsed().as_secs_f64(),
            peak_mib()
        );
    };
    let started = std::time::Instant::now();
    let (_root, project) = term_project(&design);
    stage("term_project", started);
    let started = std::time::Instant::now();
    let session = open(&project, false).unwrap();
    stage("target_open_cold", started);
    let query = |operation: &str, mut body: serde_json::Value| {
        body["contract_version"] = serde_json::json!(1);
        body["snapshot"] = serde_json::to_value(session.snapshot_handle().unwrap()).unwrap();
        session
            .query(operation, &body.to_string(), Cancellation::default())
            .unwrap()
            .value()
            .clone()
    };
    // A paged list: the first page is full, more remain, the total is the formula.
    let started = std::time::Instant::now();
    let page = query(
        "list",
        serde_json::json!({"kinds": ["device"], "page_size": 100}),
    );
    stage("list_device_page", started);
    assert_eq!(page["items"].as_array().unwrap().len(), 100);
    assert!(page["next_cursor"].is_string());
    assert_eq!(
        page["total_count"].as_u64().unwrap() as u128,
        formula("computes") + formula("switches")
    );
    let total = |kind: &str| {
        query("list", serde_json::json!({"kinds": [kind], "page_size": 1}))["total_count"]
            .as_u64()
            .unwrap() as u128
    };
    assert_eq!(total("rack"), formula("racks"));
    assert_eq!(total("panel"), formula("panels"));
    assert_eq!(total("cable"), formula("connectors") / 2);
    // One inspect of the first device of the page.
    let started = std::time::Instant::now();
    let entity = page["items"][0]["entity"].clone();
    let detail = query("inspect", serde_json::json!({"entity": entity.clone()}));
    stage("inspect_device", started);
    assert_eq!(detail["status"], "ok");
    assert!(
        detail
            .to_string()
            .contains(entity["path"].as_str().unwrap()),
        "{detail}"
    );
    // The second page continues the first.
    let next = query(
        "list",
        serde_json::json!({"kinds": ["device"], "page_size": 100, "cursor": page["next_cursor"]}),
    );
    assert_eq!(next["items"].as_array().unwrap().len(), 100);
    assert_ne!(next["items"][0], page["items"][0]);
    drop(session);
    // A second open reads the same sealed term project.
    let started = std::time::Instant::now();
    let _warm = open(&project, false).unwrap();
    stage("target_open_warm", started);
    assert!(!project.join("query-index").exists());
}

pub(crate) fn authored_repeated_domains() -> (tempfile::TempDir, std::path::PathBuf) {
    use std::fs;
    use std::path::Path;

    let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/checked-separated-nic-domains");
    let inputs = tempfile::tempdir().unwrap();
    let source = inputs.path().join("design.v");
    let mut verilog = fs::read_to_string(fixture.join("design.v"))
        .unwrap()
        .replacen("module design;", "module pod;", 1);
    // Declare the pods out of order, with generate indices whose spelling and numeric order
    // differ. The public domain identity contains their escaped hierarchy paths.
    verilog.push_str(
        "\nmodule design; genvar i; generate for (i=10;i>=1;i=i-8) begin : pods\n\
         pod pod0(); end endgenerate endmodule\n",
    );
    fs::write(&source, verilog).unwrap();
    let constraints = fs::read_to_string(fixture.join("constraints.tcl")).unwrap();
    fs::write(
        inputs.path().join("constraints.tcl"),
        format!("current_block pod {{\n{constraints}\n}}\n"),
    )
    .unwrap();
    fs::write(
        inputs.path().join("design.json"),
        json!({
            "format":"computwin.design.v1","top":"design","sources":["design.v"],
            "library_dirs":["bundled:libraries/devices"],
            "specifications":["bundled:specifications/illustrative.json"],
            "constraints":["constraints.tcl"],
        })
        .to_string(),
    )
    .unwrap();
    (inputs, source)
}

pub(crate) fn authored_repeated_domains_with_boundary() -> (tempfile::TempDir, std::path::PathBuf) {
    let (inputs, source) = authored_repeated_domains();
    let verilog = std::fs::read_to_string(&source).unwrap();
    let pod = verilog.split_once("module design;").unwrap().0;
    let pod = pod
        .replacen("module pod;", "module pod(inout wire outside);", 1)
        .replacen("endmodule", "assign outside = ports_b[3]; endmodule", 1);
    std::fs::write(
        &source,
        format!(
            r#"{pod}
module design;
  wire [15:0] ext_a, ext_b;
  wire a, b;
  pod pod_a(.outside(a));
  pod pod_b(.outside(b));
  rt_leaf16 leaf_a(.p(ext_a));
  rt_leaf16 leaf_b(.p(ext_b));
  rt_fiber #(.LENGTH_MM(2000)) added_a(.a(a),.b(ext_a[0]));
  rt_fiber #(.LENGTH_MM(2000)) added_b(.a(b),.b(ext_b[0]));
endmodule
"#
        ),
    )
    .unwrap();
    (inputs, source)
}

#[test]
fn repeated_domain_classes_interleave_in_target_page_order() {
    let (inputs, source) = authored_repeated_domains();
    let (_term_root, term) = term_project(&source);
    assert!(term.join(MODEL_FILE).is_file() && term.join(SEAL_FILE).is_file());
    drop(inputs);
    assert!(!source.exists());

    let saved = open(&term.join(MODEL_FILE), false).unwrap();
    let by_dir = open(&term, false).unwrap();
    let collected = |session, size| {
        let mut rows = Vec::new();
        let mut cursor = Value::Null;
        loop {
            let mut args = json!({"kinds":["reachability_domain"],"page_size":size});
            if !cursor.is_null() {
                args["cursor"] = cursor;
            }
            let page = query(session, "list", args);
            assert_eq!(page["total_count"], 4);
            for row in page["items"].as_array().unwrap() {
                let detail = query(session, "inspect", json!({"entity":row["entity"]}));
                let members = detail["detail"]["members"].as_array().unwrap();
                assert_eq!(members.len() as u64, row["member_count"].as_u64().unwrap());
                rows.push(json!({
                    "entity":row["entity"],"label":row["label"],
                    "member_count":row["member_count"],"members":members,
                }));
            }
            cursor = page["next_cursor"].clone();
            if cursor.is_null() {
                break;
            }
            assert!(rows.len() < 4, "a cursor after the final domain");
        }
        rows
    };
    let before = fabric_engine::model_store::flat_expansions_on_this_thread();
    let expected = collected(&by_dir, 4);
    assert_eq!(expected.len(), 4);
    assert_eq!(
        expected
            .iter()
            .map(|row| row["member_count"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [3, 2, 3, 2]
    );
    let labels: Vec<&str> = expected
        .iter()
        .map(|row| row["label"].as_str().unwrap())
        .collect();
    assert_eq!(
        labels,
        [
            "domain:pods%5B10%5D%2Fpod0%3Aalpha",
            "domain:pods%5B10%5D%2Fpod0%3Azeta",
            "domain:pods%5B2%5D%2Fpod0%3Aalpha",
            "domain:pods%5B2%5D%2Fpod0%3Azeta",
        ]
    );
    for size in [1, 2, 4] {
        assert_eq!(collected(&saved, size), expected, "page size {size}");
    }
    assert_eq!(
        fabric_engine::model_store::flat_expansions_on_this_thread(),
        before,
    );
}

#[test]
fn a_missing_target_keeps_the_session_error_when_its_publication_changes() {
    use crate::target_error;
    use fabric_dev_context::generated::RtCommonErrorResultErrorCode as ErrorCode;

    let (_first, original) = term_project(&design("xiao-uart-cluster"));
    let (_second, next) = term_project(&design("lane-shuffle-800g"));
    assert!(not_found(&next).contains("parts whose path ends with or contains"));
    let component = r#"{"entity":{"kind":"internal_component","owner_path":"spines[0]","component_id":"spine"}}"#;
    let cases = [ARGUMENTS, component].map(|arguments| {
        let session = open(&original, false).unwrap();
        let missing = one_shot_query(&session, "inspect", arguments).unwrap_err();
        assert_eq!(target_error::code(&missing), ErrorCode::EntityNotFound);
        (session, missing, arguments)
    });

    // Replace the publication after the queries and before their optional suggestions.
    let retired = original.with_file_name("retired");
    std::fs::rename(&original, &retired).unwrap();
    std::fs::rename(next, &original).unwrap();
    for (session, missing, arguments) in cases {
        let error = with_part_candidates(missing, &session, &original, arguments);
        let stale = session.verify_current(Cancellation::default()).unwrap_err();
        assert_eq!(target_error::code(&stale), ErrorCode::StaleSnapshot);
        assert_eq!(
            target_error::code(&error),
            ErrorCode::StaleSnapshot,
            "{error:#}"
        );
        assert!(!error.to_string().contains("plane/halls[0]"));
    }
}
