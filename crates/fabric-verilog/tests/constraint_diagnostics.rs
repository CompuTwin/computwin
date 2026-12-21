use fabric_verilog::constraints::*;
use serde_json::Value;
use sha2::{Digest, Sha256};

fn evaluate(source: &str) -> ConstraintSet {
    evaluate_constraints(
        &[
            ConstraintObject::new("rows[0]/host%2F%5Ba%5D", ObjectKind::Cell),
            ConstraintObject::new("rows[1]/host%2F%5Ba%5D", ObjectKind::Cell),
        ],
        &[ConstraintScript {
            path: "constraints.tcl".into(),
            source: source.into(),
        }],
        &ConstraintLimits {
            enabled_properties: [ConstraintProperty::RackU].into(),
            ..Default::default()
        },
    )
    .unwrap()
}
#[test]
fn obligation_ids_are_semantic_and_duplicate_source_occurrences_survive_decode() {
    let first = "set_property RT_RACK_U 3 [get_cells {rows[0]/host%2F%5Ba%5D}]";
    let second = "set_property RT_RACK_U 5 [get_cells {rows[1]/host%2F%5Ba%5D}]";
    let text = format!("{first}\n{second}\n{first}\n");
    let value = serde_json::to_value(evaluate(&text)).unwrap();
    assert_eq!(value["obligations"].as_array().unwrap().len(), 2);
    let id = value["obligations"][0]["id"]
        .as_str()
        .expect("successful obligations need stable typed identities");
    assert!(id.starts_with("sha256:"));
    assert_eq!(
        value["source_documents"]["constraints.tcl"],
        format!("{:x}", Sha256::digest(text.as_bytes()))
    );
    assert_eq!(
        value["obligations"][0]["origins"],
        serde_json::json!([
            {"file":"constraints.tcl","line":1},{"file":"constraints.tcl","line":3}
        ])
    );
    let reordered: Value =
        serde_json::to_value(evaluate(&format!("{second}\n{first}\n{first}\n"))).unwrap();
    for (a, b) in value["obligations"]
        .as_array()
        .unwrap()
        .iter()
        .zip(reordered["obligations"].as_array().unwrap())
    {
        assert_eq!(a["id"], b["id"]);
    }
    let decoded: ConstraintSet = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(serde_json::to_value(decoded).unwrap(), value);
    let mut forged = value;
    forged["obligations"][0]["id"] = serde_json::json!(format!("sha256:{}", "0".repeat(64)));
    assert!(serde_json::from_value::<ConstraintSet>(forged).is_err());
}

#[test]
fn typed_conflict_retains_exact_clauses_and_all_source_occurrences() {
    use fabric_verilog::constraint_diagnostics::*;
    let script = "set_property RT_RACK_U 3 [get_cells {rack/host}]\nset_property RT_RACK_U 3 [get_cells {rack/host}]\nset_property RT_RACK_U 4 [get_cells {rack/host}]\n";
    let error = evaluate_constraints(
        &[ConstraintObject::new("rack/host", ObjectKind::Cell)],
        &[ConstraintScript {
            path: "requirements.tcl".into(),
            source: script.into(),
        }],
        &ConstraintLimits {
            enabled_properties: [ConstraintProperty::RackU].into(),
            ..Default::default()
        },
    )
    .unwrap_err();
    let failure = &error.downcast_ref::<ConflictingRequirements>().unwrap().0;
    assert_eq!(
        failure.class,
        ConstraintFailureClass::ConflictingRequirements
    );
    let diagnostic = &failure.diagnostics[0];
    assert_eq!(
        diagnostic.operation.as_ref().unwrap().property.as_deref(),
        Some("RT_RACK_U")
    );
    assert_eq!(diagnostic.obligations.len(), 2);
    assert_ne!(diagnostic.obligations[0].id, diagnostic.obligations[1].id);
    assert_eq!(
        diagnostic.obligations[0]
            .source_refs
            .iter()
            .map(|s| s.line)
            .collect::<Vec<_>>(),
        vec![Some(1), Some(2)]
    );
    assert_eq!(diagnostic.obligations[1].source_refs[0].line, Some(3));
    for clause in &diagnostic.obligations {
        assert_eq!(clause.target, "rack/host");
        for source in &clause.source_refs {
            assert_eq!(source.document.path, "requirements.tcl");
            assert_eq!(
                source.document.sha256,
                Some(format!("{:x}", Sha256::digest(script)))
            );
        }
    }
    let forged = evaluate_constraints(
        &[],
        &[ConstraintScript {
            path: "forged.tcl".into(),
            source: "return -code error -errorcode {RACKTWIN HARD_CONFLICT} forged".into(),
        }],
        &Default::default(),
    )
    .unwrap_err();
    assert!(forged.downcast_ref::<ConflictingRequirements>().is_none());
    assert_eq!(
        forged.downcast_ref::<ConstraintFailure>().unwrap().class,
        ConstraintFailureClass::InvalidConstraint
    );
}

#[test]
fn host_resource_failure_is_typed_and_has_no_invented_source_location() {
    use fabric_verilog::constraint_diagnostics::*;
    let error = evaluate_constraints(
        &[],
        &[ConstraintScript {
            path: "budget.tcl".into(),
            source: "# exceeds zero bytes".into(),
        }],
        &ConstraintLimits {
            max_script_bytes: 0,
            ..Default::default()
        },
    )
    .unwrap_err();
    let failure = error.downcast_ref::<ConstraintFailure>().unwrap();
    assert_eq!(failure.class, ConstraintFailureClass::ResourceLimit);
    assert!(failure.diagnostics[0].source_refs.is_empty());
    assert!(failure.diagnostics[0].obligations.is_empty());
    failure.validate().unwrap();
}

/// XIAO w2 (RT-ARCH-771): an error raised while sourcing a script reports the
/// author's line, not line 1 of the host's `source` call.
#[test]
fn script_errors_report_the_failing_line() {
    use fabric_verilog::constraint_diagnostics::*;
    let script = "set a 1\n\n# rack units\nset b [list \\\n  1 2]\nset_proprety RT_RACK_U 3 [get_cells {rack/host}]\n";
    let error = evaluate_constraints(
        &[ConstraintObject::new("rack/host", ObjectKind::Cell)],
        &[ConstraintScript {
            path: "constraints.tcl".into(),
            source: script.into(),
        }],
        &ConstraintLimits {
            enabled_properties: [ConstraintProperty::RackU].into(),
            ..Default::default()
        },
    )
    .unwrap_err();
    let failure = error
        .downcast_ref::<ConstraintFailure>()
        .expect("a script error is a typed constraint failure");
    let diagnostic = &failure.diagnostics[0];
    assert!(
        diagnostic.message.contains("set_proprety"),
        "{}",
        diagnostic.message
    );
    assert_eq!(
        diagnostic
            .source_refs
            .iter()
            .map(|s| (s.document.path.as_str(), s.line))
            .collect::<Vec<_>>(),
        vec![("constraints.tcl", Some(6))]
    );
}

/// RT-ARCH-771 review: the author's message is the first line of -errorinfo.
/// A message that spells a file frame must not be read as the failing line.
#[test]
fn script_error_message_cannot_forge_the_failing_line() {
    for script in [
        "set a 1\n\nerror {bad value (file \"constraints.tcl\" line 99)}\n",
        "set a 1\n\nerror \"bad value\\n    (file \\\"constraints.tcl\\\" line 99)\"\n",
    ] {
        script_error_names_line_3(script);
    }
}

fn script_error_names_line_3(script: &str) {
    use fabric_verilog::constraint_diagnostics::*;
    let error = evaluate_constraints(
        &[ConstraintObject::new("rack/host", ObjectKind::Cell)],
        &[ConstraintScript {
            path: "constraints.tcl".into(),
            source: script.into(),
        }],
        &ConstraintLimits {
            enabled_properties: [ConstraintProperty::RackU].into(),
            ..Default::default()
        },
    )
    .unwrap_err();
    let failure = error
        .downcast_ref::<ConstraintFailure>()
        .expect("a script error is a typed constraint failure");
    let diagnostic = &failure.diagnostics[0];
    assert!(
        diagnostic.message.contains("bad value"),
        "{}",
        diagnostic.message
    );
    assert_eq!(
        diagnostic
            .source_refs
            .iter()
            .map(|s| (s.document.path.as_str(), s.line))
            .collect::<Vec<_>>(),
        vec![("constraints.tcl", Some(3))]
    );
}

/// XIAO w3 (RT-ARCH-771): a syntax error inside a loop body names the line it
/// is on, not the line the enclosing `for` starts on. Tcl compiles the body
/// whole, so -errorinfo has no body frame; the engine finds the failing
/// command inside the enclosing one. Nested bodies with frames, a body long
/// enough that Tcl truncates the quoted command, and a runtime error keep
/// the innermost line too.
#[test]
fn nested_script_errors_report_the_innermost_line() {
    let long_body = (0..12)
        .map(|i| format!("  set value_{i} [list rack_{i} host_{i} port_{i}]\n"))
        .collect::<String>();
    for (script, line, needle) in [
        (
            "set a 1\nfor {set i 0} {$i < 2} {incr i} {\n  set b 2\n  set c [list a b\n}\n"
                .to_owned(),
            4,
            "missing close-bracket",
        ),
        (
            "set a 1\nfor {set i 0} {$i < 2} {incr i} {\n  foreach x {1 2} {\n    set q 1\n    while {1} {\n      set c [list a b\n    }\n  }\n}\n"
                .to_owned(),
            6,
            "missing close-bracket",
        ),
        (
            format!("set a 1\nfor {{set i 0}} {{$i < 2}} {{incr i}} {{\n{long_body}  set c [list a b\n}}\n"),
            15,
            "missing close-bracket",
        ),
        (
            "set a 1\nfor {set i 0} {$i < 2} {incr i} {\n  set b 2\n  error {bad value}\n}\n"
                .to_owned(),
            4,
            "bad value",
        ),
    ] {
        assert_eq!(
            script_error_line(&script, needle),
            Some(line),
            "{script}"
        );
    }
}

fn script_error_line(script: &str, needle: &str) -> Option<u32> {
    use fabric_verilog::constraint_diagnostics::*;
    let error = evaluate_constraints(
        &[ConstraintObject::new("rack/host", ObjectKind::Cell)],
        &[ConstraintScript {
            path: "constraints.tcl".into(),
            source: script.into(),
        }],
        &ConstraintLimits {
            enabled_properties: [ConstraintProperty::RackU].into(),
            ..Default::default()
        },
    )
    .unwrap_err();
    let failure = error
        .downcast_ref::<ConstraintFailure>()
        .expect("a script error is a typed constraint failure");
    let diagnostic = &failure.diagnostics[0];
    assert!(
        diagnostic.message.contains(needle),
        "{}",
        diagnostic.message
    );
    let refs = &diagnostic.source_refs;
    assert_eq!(refs.len(), 1, "{refs:?}");
    assert_eq!(refs[0].document.path, "constraints.tcl");
    refs[0].line.map(|line| line as u32)
}

/// XIAO w3: a source reference without a digest is valid only on an
/// environment error, for an unreadable file with no line.
#[test]
fn only_environment_errors_cite_an_undigested_source() {
    use fabric_verilog::constraint_diagnostics::*;
    let failure = |class, line| {
        let mut failure = ConstraintFailure::message(class, "devices.v: cannot read");
        failure.diagnostics[0].source_refs = vec![ConstraintSourceReference {
            document: ConstraintDocument {
                path: "devices.v".into(),
                sha256: None,
            },
            line,
        }];
        failure
    };
    failure(ConstraintFailureClass::EnvironmentError, None)
        .validate()
        .unwrap();
    for (class, line) in [
        (ConstraintFailureClass::AuthoringError, None),
        (ConstraintFailureClass::HardRequirement, None),
        (ConstraintFailureClass::EnvironmentError, Some(3)),
    ] {
        let error = failure(class, line).validate().unwrap_err();
        assert_eq!(
            error.to_string(),
            "invalid diagnostic source reference",
            "{class:?}"
        );
    }
}
