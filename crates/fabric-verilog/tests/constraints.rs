use fabric_verilog::constraints::*;
fn limits() -> ConstraintLimits {
    ConstraintLimits {
        enabled_properties: ConstraintProperty::ALL.into_iter().collect(),
        ..ConstraintLimits::default()
    }
}
fn eval(source: &str) -> anyhow::Result<ConstraintSet> {
    evaluate_constraints(
        &[
            ConstraintObject::new("rack/servers[1]/host", ObjectKind::Cell),
            ConstraintObject::new("rack/servers[2]/host", ObjectKind::Cell),
            ConstraintObject::new("rack/servers[1]/host/uplink", ObjectKind::Pin),
            ConstraintObject::new("rack/uplink", ObjectKind::Net),
        ],
        &[ConstraintScript {
            path: "constraints.tcl".into(),
            source: source.into(),
        }],
        &limits(),
    )
}
#[test]
fn real_tcl_preserves_generated_indices_and_instance_isolation() {
    let result=eval("set target [get_cells {rack/servers[1]/host}]\nset_property RT_RACK_U [expr {1 + 2}] $target\nset_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets {rack/uplink}]").unwrap();
    assert_eq!(result.obligations.len(), 2);
    assert!(result
        .obligations
        .iter()
        .any(|v| v.target == "rack/servers[1]/host" && v.value == ConstraintValue::Unsigned(3)));
    assert!(!result
        .obligations
        .iter()
        .any(|v| v.target.contains("servers[2]")));
}

#[test]
fn explicit_patterns_and_singleton_properties_enforce_cardinality() {
    let e = eval("set_property RT_RACK_U 3 [get_cells -glob {rack/*/host}]")
        .unwrap_err()
        .to_string();
    assert!(e.contains("exactly one target"), "{e}");
    let e = eval("set_property RT_RACK_U 3 [get_cells {rack/*/host}]")
        .unwrap_err()
        .to_string();
    assert!(e.contains("at least one target"), "{e}");
    assert_eq!(
        eval("set_property RT_RACK_U 3 [get_cells -regexp {servers\u{005c}[1\u{005c}]}]")
            .unwrap()
            .obligations
            .len(),
        1
    );
}

#[test]
fn exact_selector_lists_explain_the_supported_collection_form() {
    for command in [
        "get_cells",
        "get_ports",
        "get_pins",
        "get_nets",
        "get_domains",
    ] {
        let error = eval(&format!(
            "set pins [{command} {{rack/servers[1]/host/uplink rack/missing}}]"
        ))
        .unwrap_err()
        .to_string();
        assert!(error.contains("constraints.tcl:1"), "{error}");
        assert!(error.contains("one exact selector"), "{error}");
        assert!(error.contains("foreach"), "{error}");
        assert!(error.contains("concat"), "{error}");
    }
    eval("if {[get_pins rack/missing] ne {}} {error unexpected_match}").unwrap();
    eval("if {[get_ports -glob *] ne {} || [get_domains missing] ne {}} {error unexpected_match}")
        .unwrap();
    eval("set pins {}; foreach path {rack/servers[1]/host/uplink rack/missing} {set pins [concat $pins [get_pins $path]]}; if {[llength $pins] != 1} {error lost_pin}").unwrap();
}

#[test]
fn exact_selector_with_spaces_still_matches_a_literal_path() {
    let result = evaluate_constraints(
        &[ConstraintObject::new("rack/a b", ObjectKind::Cell)],
        &[ConstraintScript {
            path: "spaces.tcl".into(),
            source: "set_property RT_RACK_U 3 [get_cells {rack/a b}]".into(),
        }],
        &limits(),
    )
    .unwrap();
    assert_eq!(result.obligations[0].target, "rack/a b");
}

#[test]
fn unsupported_tcl_is_reported_before_safe_interpreter_setup() {
    // Exercise the real evaluator guard without depending on an old Tcl being
    // installed. Only the host's version response is substituted.
    let dir = tempfile::tempdir().unwrap();
    let driver = dir.path().join("unsupported.tcl");
    std::fs::write(
        &driver,
        format!(
            "rename info original_info\nproc info {{args}} {{if {{$args eq {{patchlevel}}}} {{return 8.6.13}}; tailcall original_info {{*}}$args}}\n{}",
            include_str!("../src/constraints.tcl")
        ),
    )
    .unwrap();
    let output = std::process::Command::new("tclsh")
        .arg(driver)
        .output()
        .unwrap();
    assert!(!output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("54434c5f554e535550504f52544544\t382e362e3133"),
        "{stdout}"
    );
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.starts_with("unsupported Tcl runtime"), "{stderr}");
}
#[test]
fn unknown_wrong_kind_overflow_and_zero_properties_fail_with_source() {
    for source in [
        "set_property RT_UNKNOWN 3 [get_cells {rack/servers[1]/host}]",
        "set_property RT_RACK_U 3 [get_nets rack/uplink]",
        "set_property RT_REQUIRE_RATE_BPS 18446744073709551616 [get_nets rack/uplink]",
        "set_property RT_REQUIRE_RATE_BPS 0 [get_nets rack/uplink]",
    ] {
        let e = eval(source).unwrap_err().to_string();
        assert!(e.contains("constraints.tcl:"), "{e}");
    }
}
#[test]
fn duplicate_assignments_are_idempotent_but_conflicts_fail_in_both_orders() {
    let a = "set_property RT_RACK_U 3 [get_cells {rack/servers[1]/host}]";
    let b = "set_property RT_RACK_U 4 [get_cells {rack/servers[1]/host}]";
    assert_eq!(eval(&format!("{a}\n{a}")).unwrap().obligations.len(), 1);
    for source in [format!("{a}\n{b}"), format!("{b}\n{a}")] {
        let e = eval(&source).unwrap_err().to_string();
        assert!(e.contains("conflicting RT_RACK_U"), "{e}");
        assert!(e.contains("constraints.tcl:2"), "{e}");
    }
}
#[test]
fn real_tcl_blocks_host_access_loading_randomness_and_command_replacement() {
    for source in [
        "exec id",
        "open /etc/passwd",
        "socket localhost 80",
        "source /etc/passwd",
        "package require Tcl",
        "interp create",
        "clock seconds",
        "after 100",
        "expr {rand()}",
        "proc set_property args {}; set_property BAD value fake",
    ] {
        assert!(eval(source).is_err(), "accepted forbidden {source}");
    }
}
#[test]
fn evaluator_limits_stop_infinite_loops() {
    // Empty bytecode loops need not consume interpreter commands. Bound this
    // hang with an explicit test watchdog, never the generous production default.
    let mut bounded = limits();
    bounded.wall_time = std::time::Duration::from_millis(20);
    let error = evaluate_constraints(
        &[],
        &[ConstraintScript {
            path: "loop.tcl".into(),
            source: "while 1 {}".into(),
        }],
        &bounded,
    )
    .unwrap_err();
    assert!(
        error.is::<fabric_verilog::watchdog::WatchdogExpired>(),
        "{error:#}"
    );
}
#[test]
fn configurable_defaults_can_be_replaced_but_facts_are_immutable() {
    let mut object = ConstraintObject::new("rack/host", ObjectKind::Cell);
    object
        .defaults
        .insert("RT_RACK_U".into(), ConstraintValue::Unsigned(1));
    let scripts = [ConstraintScript {
        path: "placement.tcl".into(),
        source: "set_property RT_RACK_U 3 [get_cells rack/host]".into(),
    }];
    assert!(evaluate_constraints(&[object.clone()], &scripts, &limits())
        .unwrap_err()
        .to_string()
        .contains("not configurable"));
    object.configurable.insert("RT_RACK_U".into());
    assert_eq!(
        evaluate_constraints(&[object.clone()], &scripts, &limits())
            .unwrap()
            .obligations[0]
            .value,
        ConstraintValue::Unsigned(3)
    );
    let result = evaluate_constraints(&[object.clone()], &[], &limits()).unwrap();
    assert!(result.obligations[0].is_default);
    object.defaults.clear();
    object
        .facts
        .insert("RT_RACK_U".into(), ConstraintValue::Unsigned(1));
    assert!(evaluate_constraints(&[object], &scripts, &limits())
        .unwrap_err()
        .to_string()
        .contains("immutable fact"));
}
#[test]
fn values_paths_and_script_names_are_not_host_tcl_code() {
    let path = "rack/[exec touch /tmp/should-not-exist]/;host";
    let object = ConstraintObject::new(path, ObjectKind::Cell);
    let result = evaluate_constraints(
        &[object],
        &[ConstraintScript {
            path: "malicious [exit 9].tcl".into(),
            source: format!("set_property RT_RACK_U 3 [get_cells {{{path}}}]"),
        }],
        &limits(),
    )
    .unwrap();
    assert_eq!(result.obligations[0].target, path);
    assert_eq!(
        result.obligations[0].origins[0].file,
        "malicious [exit 9].tcl"
    );
}
/// RT-ARCH-799: a reference designator is an ordinary text property of one cell. It is
/// registered through the same registry as every other property, applies to a cell only, takes
/// one target and one value, and reads back like any other.
#[test]
fn reference_designator_is_a_text_property_of_one_cell() {
    let result = eval(
        "set_property RT_REFERENCE_DESIGNATOR U1 [get_cells {rack/servers[1]/host}]\n\
         if {[get_property RT_REFERENCE_DESIGNATOR [get_cells {rack/servers[1]/host}]] ne {U1}} {error readback}",
    )
    .unwrap();
    assert_eq!(result.obligations.len(), 1);
    assert_eq!(
        result.obligations[0].property,
        ConstraintProperty::ReferenceDesignator
    );
    assert_eq!(
        result.obligations[0].value,
        ConstraintValue::Text("U1".into())
    );
    assert_eq!(result.obligations[0].target, "rack/servers[1]/host");
    let e =
        eval("set_property RT_REFERENCE_DESIGNATOR U1 [get_pins {rack/servers[1]/host/uplink}]")
            .unwrap_err()
            .to_string();
    assert!(e.contains("does not apply to pin"), "{e}");
    let e = eval("set_property RT_REFERENCE_DESIGNATOR U1 [get_cells -glob {rack/*/host}]")
        .unwrap_err()
        .to_string();
    assert!(e.contains("exactly one target"), "{e}");
    let e = eval("set_property RT_REFERENCE_DESIGNATOR {} [get_cells {rack/servers[1]/host}]")
        .unwrap_err()
        .to_string();
    assert!(e.contains("requires nonempty text"), "{e}");
    let e = eval(
        "set_property RT_REFERENCE_DESIGNATOR U1 [get_cells {rack/servers[1]/host}]\n\
         set_property RT_REFERENCE_DESIGNATOR U2 [get_cells {rack/servers[1]/host}]",
    )
    .unwrap_err()
    .to_string();
    assert!(e.contains("conflicting RT_REFERENCE_DESIGNATOR"), "{e}");
}
#[test]
fn disabled_properties_cannot_create_unenforced_obligations() {
    let result = evaluate_constraints(
        &[ConstraintObject::new("rack/host", ObjectKind::Cell)],
        &[ConstraintScript {
            path: "x.tcl".into(),
            source: "set_property RT_RACK_U 3 [get_cells rack/host]".into(),
        }],
        &ConstraintLimits::default(),
    );
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("no registered native enforcer"));
}
#[test]
fn get_property_reads_defaults_and_changes_and_preserves_ordered_preferences() {
    let result=eval("set_property RT_REQUIRE_RATE_BPS 100000000000 [get_nets rack/uplink]\nif {[get_property RT_REQUIRE_RATE_BPS [get_nets rack/uplink]] != 100000000000} {error rate}\nset_property RT_PREFERRED_MODE {ethernet_400g ethernet_100g} [get_nets rack/uplink]").unwrap();
    assert!(result.obligations.iter().any(|v| v.value
        == ConstraintValue::Alternatives(vec!["ethernet_400g".into(), "ethernet_100g".into()])));
}
#[test]
fn author_cannot_swallow_constraint_errors() {
    let e = eval("catch {set_property RT_UNKNOWN 3 [get_cells {rack/servers[1]/host}]}")
        .unwrap_err()
        .to_string();
    assert!(e.contains("cannot be ignored"), "{e}");
}
#[test]
fn process_memory_budget_blocks_single_command_allocation() {
    let result = eval("string repeat x 1000000000");
    assert!(result.is_err());
}
#[test]
fn assignment_source_line_and_zero_padded_integers_are_preserved() {
    let result =
        eval("# comment\nset_property RT_RACK_U 0009 [get_cells {rack/servers[1]/host}]").unwrap();
    assert_eq!(result.obligations[0].origins[0].line, Some(2));
    assert_eq!(result.obligations[0].value, ConstraintValue::Unsigned(9));
}
#[test]
fn malformed_engine_arguments_cannot_be_swallowed() {
    for source in [
        "catch {get_cells -regexp {[}}",
        "catch {set_property RT_PREFERRED_MODE \"{\" [get_nets rack/uplink]}",
    ] {
        assert!(eval(source).is_err(), "accepted: {source}");
    }
}
#[test]
fn constraints_across_files_accumulate_without_last_writer_wins() {
    let object = ConstraintObject::new("rack/host", ObjectKind::Cell);
    let first = ConstraintScript {
        path: "first.tcl".into(),
        source: "set_property RT_RACK_U 3 [get_cells rack/host]".into(),
    };
    let second = ConstraintScript {
        path: "second.tcl".into(),
        source: "set_property RT_RACK_U 4 [get_cells rack/host]".into(),
    };
    for scripts in [vec![first.clone(), second.clone()], vec![second, first]] {
        let error = evaluate_constraints(&[object.clone()], &scripts, &limits())
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("first.tcl") && error.contains("second.tcl"),
            "{error}"
        );
    }
}
#[test]
fn script_and_output_budgets_are_enforced() {
    let object = ConstraintObject::new("host", ObjectKind::Cell);
    let script = ConstraintScript {
        path: "budget.tcl".into(),
        source: "set_property RT_RACK_U 3 [get_cells host]".into(),
    };
    let mut bounded = limits();
    bounded.max_script_bytes = 1;
    assert!(
        evaluate_constraints(&[object.clone()], &[script.clone()], &bounded)
            .unwrap_err()
            .to_string()
            .contains("byte budget")
    );
    bounded = limits();
    bounded.max_output_bytes = 1;
    assert!(evaluate_constraints(&[object], &[script], &bounded)
        .unwrap_err()
        .to_string()
        .contains("budget"));
}
#[test]
fn registry_declares_units_and_native_enforcement_boundaries() {
    assert_eq!(
        ConstraintProperty::RequireRateBps.descriptor().unit,
        Some("bit/s")
    );
    assert_eq!(
        ConstraintProperty::RackU.descriptor().kinds,
        &[ObjectKind::Cell]
    );
    assert_eq!(
        ConstraintProperty::PhysicalPort.descriptor().phase,
        "binding"
    );
    for property in ConstraintProperty::ALL {
        assert!(!property.descriptor().validator.is_empty());
    }
}
#[test]
fn absent_required_targets_have_machine_readable_failure_class() {
    let missing = eval("set_property RT_RACK_U 3 [get_cells missing]").unwrap_err();
    assert!(
        missing.downcast_ref::<MissingRequiredTarget>().is_some(),
        "{missing:#}"
    );
    let unsupported = eval("set_property RT_UNSUPPORTED 3 [get_cells missing]").unwrap_err();
    assert!(unsupported
        .downcast_ref::<MissingRequiredTarget>()
        .is_none());
    let forged = eval("error fabricated {} {RACKTWIN MISSING_REQUIRED_TARGET}").unwrap_err();
    assert!(forged.downcast_ref::<MissingRequiredTarget>().is_none());
}
#[test]
fn caught_missing_targets_and_conflicts_preserve_failure_classes() {
    let missing = eval("catch {set_property RT_RACK_U 3 [get_cells missing]}").unwrap_err();
    assert!(missing.downcast_ref::<MissingRequiredTarget>().is_some());
    let conflict=eval("set_property RT_RACK_U 3 [get_cells {rack/servers[1]/host}]\nset_property RT_RACK_U 4 [get_cells {rack/servers[1]/host}]").unwrap_err();
    assert!(conflict.downcast_ref::<ConflictingRequirements>().is_some());
    let invalid=eval("catch {set_property RT_RACK_U 3 [get_cells missing]}\ncatch {set_property RT_UNKNOWN 3 [get_cells missing]}").unwrap_err();
    assert!(invalid.downcast_ref::<MissingRequiredTarget>().is_none());
}
#[test]
fn loop_body_assignment_retains_actual_source_line() {
    let result=eval("# comment\nforeach target [get_cells {rack/servers[1]/host}] {\n set_property RT_RACK_U 3 $target\n}").unwrap();
    assert_eq!(result.obligations[0].origins[0].line, Some(3));
}
#[test]
fn allowed_stock_clauses_intersect_without_losing_sources_or_preference_order() {
    let set=eval("set_property RT_ALLOWED_CABLE_STOCK {b a} [get_nets rack/uplink]\nset_property RT_ALLOWED_CABLE_STOCK {b c} [get_nets rack/uplink]\nif {[get_property RT_ALLOWED_CABLE_STOCK [get_nets rack/uplink]] ne {b}} {error intersection}\nset_property RT_PREFERRED_CABLE_STOCK {c b a} [get_nets rack/uplink]").unwrap();
    let clauses = set
        .obligations
        .iter()
        .filter(|o| o.property == ConstraintProperty::AllowedCableStock)
        .collect::<Vec<_>>();
    assert_eq!(clauses.len(), 2);
    assert_eq!(clauses[0].origins[0].line, Some(1));
    assert_eq!(clauses[1].origins[0].line, Some(2));
    assert_eq!(
        clauses[0].value,
        ConstraintValue::Alternatives(vec!["a".into(), "b".into()])
    );
    assert!(set
        .obligations
        .iter()
        .any(|o| o.property == ConstraintProperty::PreferredCableStock
            && o.value == ConstraintValue::Alternatives(vec!["c".into(), "b".into(), "a".into()])));
}
#[test]
fn hard_stock_sets_are_order_independent_and_empty_intersection_is_typed() {
    let set=eval("set_property RT_ALLOWED_CABLE_STOCK {b a} [get_nets rack/uplink]\nset_property RT_ALLOWED_CABLE_STOCK {a b} [get_nets rack/uplink]").unwrap();
    assert_eq!(set.obligations.len(), 1);
    for source in ["set_property RT_ALLOWED_CABLE_STOCK {a} [get_nets rack/uplink]\nset_property RT_ALLOWED_CABLE_STOCK {b} [get_nets rack/uplink]","set_property RT_ALLOWED_CABLE_STOCK {b} [get_nets rack/uplink]\nset_property RT_ALLOWED_CABLE_STOCK {a} [get_nets rack/uplink]"] {let error=eval(source).unwrap_err();assert!(error.downcast_ref::<ConflictingRequirements>().is_some(),"{error:#}");}
}
/// RT-ARCH-766 F8: allowed rack-U and device sets are unordered sets: a
/// reordered restatement is idempotent and records the sorted set, while a
/// different set is still a hard conflict. Preferences keep author order.
#[test]
fn hard_rack_u_and_device_sets_are_order_independent() {
    let cell = "[get_cells {rack/servers[1]/host}]";
    let alternatives = |items: &[&str]| {
        ConstraintValue::Alternatives(items.iter().map(|item| (*item).to_owned()).collect())
    };
    for (property, first, second, sorted) in [
        (
            "RT_ALLOWED_RACK_U",
            "{1 3 5}",
            "{5 3 1}",
            alternatives(&["1", "3", "5"]),
        ),
        (
            "RT_ALLOWED_DEVICES",
            "{x.tor.v1 x.roomy.v1}",
            "{x.roomy.v1 x.tor.v1}",
            alternatives(&["x.roomy.v1", "x.tor.v1"]),
        ),
    ] {
        let set = eval(&format!(
            "set_property {property} {first} {cell}\nset_property {property} {second} {cell}"
        ))
        .unwrap_or_else(|error| panic!("{property}: {error:#}"));
        assert_eq!(set.obligations.len(), 1, "{property}");
        assert_eq!(set.obligations[0].value, sorted, "{property}");
    }
    let error = eval(&format!(
        "set_property RT_ALLOWED_RACK_U {{1 3}} {cell}\nset_property RT_ALLOWED_RACK_U {{1 5}} {cell}"
    ))
    .unwrap_err();
    assert!(
        error.downcast_ref::<ConflictingRequirements>().is_some(),
        "{error:#}"
    );
    let set = eval(&format!(
        "set_property RT_PREFERRED_RACK_U {{5 3 1}} {cell}"
    ))
    .unwrap();
    assert_eq!(set.obligations[0].value, alternatives(&["5", "3", "1"]));
}

/// RT-ARCH-766 review: rack-U alternatives are integers, so the recorded
/// set is in numeric order (9 before 10), not ASCII order. A non-integer
/// member keeps ASCII order and is reported by the typed U check later.
#[test]
fn hard_rack_u_set_records_numeric_order() {
    let cell = "[get_cells {rack/servers[1]/host}]";
    let set = eval(&format!(
        "set_property RT_ALLOWED_RACK_U {{10 9 1}} {cell}\nset_property RT_ALLOWED_RACK_U {{9 1 10}} {cell}"
    ))
    .unwrap_or_else(|error| panic!("{error:#}"));
    assert_eq!(set.obligations.len(), 1);
    assert_eq!(
        set.obligations[0].value,
        ConstraintValue::Alternatives(vec!["1".into(), "9".into(), "10".into()])
    );
}

#[test]
fn hard_stock_intersection_preserves_both_file_origins() {
    let scripts = [
        ConstraintScript {
            path: "first.tcl".into(),
            source: "set_property RT_ALLOWED_CABLE_STOCK {a b} [get_nets link]".into(),
        },
        ConstraintScript {
            path: "second.tcl".into(),
            source: "set_property RT_ALLOWED_CABLE_STOCK {b c} [get_nets link]".into(),
        },
    ];
    let set = evaluate_constraints(
        &[ConstraintObject::new("link", ObjectKind::Net)],
        &scripts,
        &limits(),
    )
    .unwrap();
    assert_eq!(set.obligations.len(), 2);
    assert_eq!(set.obligations[0].origins[0].file, "first.tcl");
    assert_eq!(set.obligations[1].origins[0].file, "second.tcl");
}

#[test]
fn maximum_length_clauses_accumulate_with_sources_in_either_order() {
    for (first, second) in [(2500, 1500), (1500, 2500)] {
        let set = eval(&format!(
            "set_property RT_MAX_LENGTH_MM {first} [get_nets rack/uplink]\nset_property RT_MAX_LENGTH_MM {second} [get_nets rack/uplink]\nif {{[get_property RT_MAX_LENGTH_MM [get_nets rack/uplink]] ne {{1500}}}} {{error maximum}}\n"
        )).unwrap();
        assert_eq!(set.obligations.len(), 2);
        assert_eq!(set.obligations[0].value, ConstraintValue::Unsigned(first));
        assert_eq!(set.obligations[1].value, ConstraintValue::Unsigned(second));
        assert_eq!(set.obligations[0].origins[0].line, Some(1));
        assert_eq!(set.obligations[1].origins[0].line, Some(2));
    }
    let set = eval("set_property RT_MAX_LENGTH_MM 001500 [get_nets rack/uplink]\nset_property RT_MAX_LENGTH_MM 1500 [get_nets rack/uplink]").unwrap();
    assert_eq!(set.obligations.len(), 1);
}

#[test]
fn resource_budget_diagnostics_identify_observed_and_configured_ceiling() {
    let mut bounded = limits();
    bounded.wall_time = std::time::Duration::from_millis(20);
    bounded.command_limit = 1_000_000_000_000;
    let script = ConstraintScript {
        path: "budget.tcl".into(),
        source: "while 1 {}".into(),
    };
    let error = evaluate_constraints(&[], &[script], &bounded)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("time: observed=") && error.contains("configured=20ms"),
        "{error}"
    );
    bounded = limits();
    bounded.max_output_bytes = 1;
    let error = evaluate_constraints(&[], &[], &bounded)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("output: observed=") && error.contains("configured=1 bytes"),
        "{error}"
    );
}

#[test]
fn power_members_are_typed_canonical_cells_and_caps_retain_cumulative_origins() {
    let set = eval(
        r#"
set scope [get_cells {rack/servers[1]/host}]
set members [get_cells -glob {rack/*/host}]
set_property RT_POWER_MEMBERS [lreverse $members] $scope
set_property RT_POWER_MEMBERS $members $scope
set_property RT_POWER_MEMBERS [get_property RT_POWER_MEMBERS $scope] $scope
set_property RT_MAX_POWER_MILLIWATTS 1000 $scope
set_property RT_MAX_POWER_MILLIWATTS 0 $scope
set_property RT_MAX_POWER_MILLIWATTS 1000 $scope
if {[get_property RT_MAX_POWER_MILLIWATTS $scope] != 0} {error wrong_bound}
"#,
    )
    .unwrap();
    assert_eq!(set.obligations.len(), 3);
    let members = set
        .obligations
        .iter()
        .find(|row| row.property == ConstraintProperty::PowerMembers)
        .unwrap();
    assert_eq!(
        members.value,
        ConstraintValue::CellReferences {
            cells: vec!["rack/servers[1]/host".into(), "rack/servers[2]/host".into()]
        }
    );
    let caps: Vec<_> = set
        .obligations
        .iter()
        .filter(|row| row.property == ConstraintProperty::MaxPowerMilliwatts)
        .collect();
    assert_eq!(caps.len(), 2);
    assert_eq!(caps[0].origins[0].line, Some(7));
    assert_eq!(caps[1].origins[0].line, Some(8));
    assert_eq!(
        serde_json::from_value::<ConstraintSet>(serde_json::to_value(&set).unwrap()).unwrap(),
        set
    );
}

#[test]
fn power_members_reject_raw_paths_wrong_kinds_empty_and_duplicate_collections() {
    for value in [
        "{rack/servers[2]/host}",
        "[get_nets rack/uplink]",
        "[get_cells missing]",
        "[concat [get_cells {rack/servers[2]/host}] [get_cells {rack/servers[2]/host}]]",
    ] {
        let error = eval(&format!(
            "set_property RT_POWER_MEMBERS {value} [get_cells {{rack/servers[1]/host}}]"
        ))
        .unwrap_err();
        assert!(error.to_string().contains("constraints.tcl"), "{error:#}");
    }
    for script in [
        "set_property RT_MAX_POWER_MILLIWATTS 1 [get_nets rack/uplink]",
        "set_property RT_MAX_POWER_MILLIWATTS -1 [get_cells {rack/servers[1]/host}]",
        "set_property RT_MAX_POWER_MILLIWATTS 18446744073709551616 [get_cells {rack/servers[1]/host}]",
        "set_property RT_MAX_POWER_MILLIWATTS 1 [get_cells -glob {rack/*/host}]",
    ] { assert!(eval(script).is_err(), "{script}"); }
}

#[test]
fn typed_power_members_defaults_resolve_forward_cell_references() {
    let mut scope = ConstraintObject::new("a_scope", ObjectKind::Cell);
    scope.defaults.insert(
        "RT_POWER_MEMBERS".into(),
        ConstraintValue::CellReferences {
            cells: vec!["z_member".into()],
        },
    );
    let set = evaluate_constraints(
        &[scope, ConstraintObject::new("z_member", ObjectKind::Cell)],
        &[],
        &limits(),
    )
    .unwrap();
    assert_eq!(
        set.obligations[0].value,
        ConstraintValue::CellReferences {
            cells: vec!["z_member".into()]
        }
    );
    assert!(set.obligations[0].is_default);
}

#[test]
fn reachability_members_remain_typed_pins_and_hop_caps_intersect_with_origins() {
    let set = eval(
        r#"
set domain [get_cells {rack/servers[1]/host}]
set pins [get_pins {rack/servers[1]/host/uplink}]
set_property RT_REACHABILITY_TERMINALS $pins $domain
set_property RT_MAX_HOP_COUNT 12 $domain
set_property RT_MAX_HOP_COUNT 10 $domain
set_property RT_REACHABILITY_TERMINALS [get_property RT_REACHABILITY_TERMINALS $domain] $domain
if {[get_property RT_MAX_HOP_COUNT $domain] != 10} { error {wrong effective upper bound} }
"#,
    )
    .unwrap();
    assert_eq!(
        set.obligations
            .iter()
            .filter(|o| o.property == ConstraintProperty::MaxHopCount)
            .count(),
        2
    );
    assert_eq!(
        set.obligations
            .iter()
            .filter(|o| o.property == ConstraintProperty::ReachabilityTerminals)
            .next()
            .unwrap()
            .value,
        ConstraintValue::PinReferences {
            pins: vec!["rack/servers[1]/host/uplink".into()]
        }
    );
    assert_eq!(
        serde_json::from_value::<ConstraintSet>(serde_json::to_value(&set).unwrap()).unwrap(),
        set
    );
    for value in ["{rack/servers[1]/host/uplink}", "[get_cells {rack/servers[1]/host}]", "[concat [get_pins {rack/servers[1]/host/uplink}] [get_pins {rack/servers[1]/host/uplink}]]"] {
        assert!(eval(&format!("set_property RT_REACHABILITY_TERMINALS {value} [get_cells {{rack/servers[1]/host}}]")).is_err());
    }
}

#[test]
fn millimeter_position_tuples_are_exact_normalized_and_source_bound() {
    let target = "[get_cells {rack/servers[1]/host}]";
    let a = format!("set_property RT_POSITION_MM {{+00600 -02400 -0}} {target}");
    let b = format!("set_property RT_POSITION_MM {{600 -2400 0}} {target}");
    let result = eval(&format!("{a}\n{b}")).unwrap();
    assert_eq!(result.obligations.len(), 1);
    assert_eq!(
        result.obligations[0].value,
        ConstraintValue::PositionMm {
            coordinates: [600, -2400, 0]
        }
    );
    assert_eq!(result.obligations[0].origins.len(), 2);
    for tuple in [
        "0 0",
        "0 0 0 0",
        "0.5 0 0",
        "NaN 0 0",
        "0x10 0 0",
        "4503599627370496 0 0",
        "-4503599627370496 0 0",
    ] {
        let error = eval(&format!("set_property RT_POSITION_MM {{{tuple}}} {target}")).unwrap_err();
        assert!(
            error.to_string().contains("RT_POSITION_MM"),
            "{tuple}: {error:#}"
        );
    }
    for tuple in ["4503599627370495 -4503599627370495 0", "0 0 0"] {
        eval(&format!("set_property RT_POSITION_MM {{{tuple}}} {target}")).unwrap();
    }
    let c = format!("set_property RT_POSITION_MM {{601 -2400 0}} {target}");
    for source in [format!("{a}\n{c}"), format!("{c}\n{a}")] {
        let error = eval(&source).unwrap_err();
        let failure = error
            .downcast_ref::<ConflictingRequirements>()
            .expect("known coordinate conflict");
        let encoded = serde_json::to_value(&failure.0).unwrap().to_string();
        assert!(
            encoded.contains("coordinates") && encoded.contains("601"),
            "{encoded}"
        );
    }
    for source in [
        "set_property RT_POSITION_MM {0 0 0} [get_cells absent]",
        "set_property RT_POSITION_MM {0 0 0} [get_nets rack/uplink]",
        "set_property RT_POSITION_MM {0 0 0} [get_cells -glob rack/*/host]",
    ] {
        assert!(eval(source).is_err(), "{source}");
    }
}

#[test]
fn exact_queries_scale_with_selected_objects_and_preserve_kind_identity() {
    let objects: Vec<_> = (0..30_000)
        .flat_map(|i| {
            [
                ConstraintObject::new(format!("rack{i}"), ObjectKind::Cell),
                ConstraintObject::new(format!("rack{i}"), ObjectKind::Net),
            ]
        })
        .collect();
    let result = evaluate_constraints(
        &objects,
        &[ConstraintScript {
            path: "scale.tcl".into(),
            source:
                "for {set i 0} {$i<1000} {incr i} {set_property RT_RACK_U 1 [get_cells rack$i]}"
                    .into(),
        }],
        &limits(),
    )
    .unwrap();
    assert_eq!(result.obligations.len(), 1000);
    assert!(result
        .obligations
        .iter()
        .all(|o| o.kind == ObjectKind::Cell));
}

#[test]
fn indexed_queries_preserve_patterns_literal_names_and_dynamic_domain_order() {
    let result = eval(r#"
if {[get_cells {rack/servers[1]/host}] ne [get_cells -regexp {^rack/servers\[1\]/host$}]} {error {exact/regexp mismatch}}
if {[get_cells -glob {rack/*/host}] ne [concat [get_cells {rack/servers[1]/host}] [get_cells {rack/servers[2]/host}]]} {error {pattern order mismatch}}
set second [create_network_domain {plane[2]}]
set first [create_network_domain {plane[1]}]
if {[get_domains {plane[2]}] ne $second} {error {literal domain identity mismatch}}
if {[get_domains -glob {plane*}] ne [concat $second $first]} {error {dynamic domain insertion order mismatch}}
if {[get_domains -regexp {^plane\[[12]\]$}] ne [concat $second $first]} {error {dynamic regexp order mismatch}}
set_property RT_REACHABILITY_TERMINALS [get_pins {rack/servers[1]/host/uplink}] $second
set_property RT_REACHABILITY_TERMINALS [get_pins {rack/servers[1]/host/uplink}] $first
"#).unwrap();
    assert_eq!(result.domains.len(), 2);
    assert_eq!(result.obligations.len(), 2);
}

#[test]
fn large_typed_inventory_fits_existing_budgets_without_executable_object_rows() {
    let objects: Vec<_> = (0..240_000)
        .flat_map(|i| {
            let path =
                format!("compute_budget/rows[0]/row/computes[0]/unit/generated[{i}]/terminal");
            [
                ConstraintObject::new(path.clone(), ObjectKind::Cell),
                ConstraintObject::new(path, ObjectKind::Net),
            ]
        })
        .collect();
    let result = evaluate_constraints(
        &objects,
        &[ConstraintScript {
            path: "inventory.tcl".into(),
            source: "set_property RT_RACK_U 1 [get_cells {compute_budget/rows[0]/row/computes[0]/unit/generated[239999]/terminal}]".into(),
        }],
        &limits(),
    ).unwrap();
    assert_eq!(result.obligations.len(), 1);
    assert_eq!(result.obligations[0].kind, ObjectKind::Cell);
}

#[test]
fn compact_inventory_keeps_data_inert_and_rejects_noncanonical_handles() {
    let path = "rack/{odd}\n[error not_executable]; ü";
    let result = evaluate_constraints(
        &[ConstraintObject::new(path, ObjectKind::Cell)],
        &[ConstraintScript {
            path: "literal.tcl".into(),
            source: format!("set_property RT_RACK_U 1 [get_cells {{{path}}}]"),
        }],
        &limits(),
    )
    .unwrap();
    assert_eq!(result.obligations[0].target, path);
    let duplicate = evaluate_constraints(
        &[
            ConstraintObject::new(path, ObjectKind::Cell),
            ConstraintObject::new(path, ObjectKind::Cell),
        ],
        &[],
        &limits(),
    )
    .unwrap_err();
    assert!(duplicate
        .to_string()
        .contains("duplicate constraint object"));
    for handle in ["o00", "o-1", "o999999999999999999999999999", "d0", "o4"] {
        let error = eval(&format!("set_property RT_RACK_U 1 {handle}")).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("invalid constraint collection handle"),
            "{error}"
        );
    }
}

#[test]
fn million_object_inventory_preserves_all_kinds_at_original_limits() {
    // Match the observed Azure object/unique-path cardinalities independently
    // of its topology. Pins share paths with nets; cells have distinct paths.
    let path = |i| format!("azure/rows[0]/rack[0]/unit/terminals[{i}]/terminal");
    let mut objects = Vec::with_capacity(1_068_228);
    for i in 0..52_805 {
        objects.push(ConstraintObject::new(
            format!("cell/{}", path(i)),
            ObjectKind::Cell,
        ));
    }
    for i in 0..435_633 {
        objects.push(ConstraintObject::new(path(i), ObjectKind::Pin));
    }
    for i in 0..579_790 {
        objects.push(ConstraintObject::new(path(i), ObjectKind::Net));
    }
    let source = format!(
        r#"
set c [get_cells {{{cell}}}]
set p [get_pins {{{pin}}}]
set n [get_nets {{{net}}}]
if {{[llength $c] != 1 || [llength $p] != 1 || [llength $n] != 1}} {{error missing}}
if {{[get_cells -regexp {{terminals\[52804\]/terminal$}}] ne $c}} {{error cell_regexp}}
if {{[get_pins -regexp {{terminals\[435632\]/terminal$}}] ne $p}} {{error pin_regexp}}
if {{[get_nets -glob {{*579789*}}] ne $n}} {{error net_glob}}
if {{[get_ports -glob *] ne {{}} || [get_nets absent] ne {{}}}} {{error absent}}
set_property RT_RACK_U 3 $c
set_property RT_PHYSICAL_PORT exact_pin $p
set_property RT_REQUIRE_RATE_BPS 400000000000 $n
set d [create_network_domain z_last]
set first [create_network_domain a_first]
if {{$d ne {{d1068228}} || $first ne {{d1068229}}}} {{error domain_handles}}
if {{[get_domains a_first] ne $first || [get_domains -glob *] ne [list $d $first]}} {{error domain_order}}
set_property RT_REACHABILITY_TERMINALS $p $first
set_property RT_REACHABILITY_TERMINALS $p $d
"#,
        cell = format!("cell/{}", path(52_804)),
        pin = path(435_632),
        net = path(579_789)
    );
    let result = evaluate_constraints(
        &objects,
        &[ConstraintScript {
            path: "million-inventory.tcl".into(),
            source,
        }],
        // Deterministic limits (commands, memory, output, script bytes) stay at
        // their defaults. Wall time is a liveness backstop (RT-ARCH-143): this
        // Azure-scale inventory needs 1.83-1.94 s of Tcl on the gate host, so it
        // uses the Azure project's authored measured `constraint_seconds`.
        &ConstraintLimits {
            wall_time: std::time::Duration::from_secs(8),
            ..limits()
        },
    )
    .unwrap();
    assert_eq!(result.obligations.len(), 5);
    assert_eq!(result.domains.len(), 2);
    for clause in &result.obligations {
        assert!(!clause.origins.is_empty());
        for origin in &clause.origins {
            assert_eq!(origin.file, "million-inventory.tcl");
        }
    }
}

#[test]
fn compact_queries_preserve_utf8_order_and_original_handles() {
    let paths = [
        "a",
        "a\0b",
        "a/é",
        "a/\u{e000}",
        "a/😀",
        "a/z",
        "é",
        "\u{e000}",
        "😀",
    ];
    let mut objects: Vec<_> = [
        ObjectKind::Cell,
        ObjectKind::Port,
        ObjectKind::Pin,
        ObjectKind::Net,
    ]
    .into_iter()
    .flat_map(|kind| {
        paths
            .iter()
            .map(move |path| ConstraintObject::new(*path, kind))
    })
    .collect();
    // Deliberately oppose producer storage order, then independently calculate
    // the documented typed transport order and exact original handles.
    objects.reverse();
    let mut sorted = objects.clone();
    sorted.sort_by(|a, b| (a.kind, &a.path).cmp(&(b.kind, &b.path)));
    let mut source = String::new();
    for (ordinal, object) in sorted.iter().enumerate() {
        let command = match object.kind {
            ObjectKind::Cell => "get_cells",
            ObjectKind::Port => "get_ports",
            ObjectKind::Pin => "get_pins",
            ObjectKind::Net => "get_nets",
            ObjectKind::Domain
            | ObjectKind::Plane
            | ObjectKind::Contract
            | ObjectKind::WiringRule => unreachable!(),
        };
        source.push_str(&format!(
            "set p {{{}}}\nif {{[{command} $p] ne \"o{ordinal}\"}} {{error wrong_handle_{ordinal}}}\n",
            object.path
        ));
    }
    for (kind, command) in [
        (ObjectKind::Cell, "get_cells"),
        (ObjectKind::Port, "get_ports"),
        (ObjectKind::Pin, "get_pins"),
        (ObjectKind::Net, "get_nets"),
    ] {
        let handles = sorted
            .iter()
            .enumerate()
            .filter(|(_, o)| o.kind == kind)
            .map(|(i, _)| format!("o{i}"))
            .collect::<Vec<_>>()
            .join(" ");
        source.push_str(&format!("if {{[{command} -glob *] ne {{{handles}}}}} {{error utf8_glob}}\nif {{[{command} -regexp .] ne {{{handles}}}}} {{error utf8_regexp}}\n"));
    }
    source.push_str("set z [create_network_domain z]\nset a [create_network_domain a]\nif {[get_domains a] ne $a || [get_domains -regexp {^[az]$}] ne [list $z $a]} {error dynamic_order}\nset_property RT_REACHABILITY_TERMINALS [get_pins a] $a\nset_property RT_REACHABILITY_TERMINALS [get_pins a] $z\n");
    evaluate_constraints(
        &objects,
        &[ConstraintScript {
            path: "utf8-order.tcl".into(),
            source,
        }],
        &limits(),
    )
    .unwrap();
}

#[test]
fn inventory_list_transport_preserves_hostile_identifiers_in_distinct_kinds() {
    let path = "rack/\"quote\"/\\slash\\\n\r\t\u{000b}\u{000c}\0/{unbalanced/[error injected];$env(HOME)/ü";
    // Construct the selector through deterministic character values, so the
    // test itself does not interpolate the hostile data as authored Tcl code.
    let format = "%c".repeat(path.chars().count());
    let values = path
        .chars()
        .map(|c| (c as u32).to_string())
        .collect::<Vec<_>>()
        .join(" ");
    let source = format!("set p [format {{{format}}} {values}]\nset_property RT_RACK_U 1 [get_cells $p]\nset_property RT_REQUIRE_RATE_BPS 400000000000 [get_nets $p]");
    let result = evaluate_constraints(
        &[
            ConstraintObject::new(path, ObjectKind::Cell),
            ConstraintObject::new(path, ObjectKind::Net),
        ],
        &[ConstraintScript {
            path: "hostile.tcl".into(),
            source,
        }],
        &limits(),
    )
    .unwrap();
    assert_eq!(result.obligations.len(), 2);
    for clause in result.obligations {
        assert_eq!(clause.target, path);
    }
}

fn run_tcl_driver(driver: &std::path::Path) -> (bool, String, String) {
    let script = std::fs::read_to_string(driver).unwrap();
    let out = fabric_tcl_sys::eval_script(
        &script,
        std::time::Duration::from_secs(30),
        16 * 1024 * 1024,
        0,
        |_| None,
    );
    (out.exit_code == 0, out.stdout, out.stderr)
}

#[test]
fn inert_inventory_loader_rejects_malformed_data_without_executing_it() {
    let dir = tempfile::tempdir().unwrap();
    let snapshot = dir.path().join("objects.data");
    let driver = dir.path().join("driver.tcl");
    let encoded_path = snapshot
        .to_str()
        .unwrap()
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    std::fs::write(&driver, format!("{}\nload_objects [decode {{{encoded_path}}}]\nif {{[query cell {{rack/unit}}] ne {{o0}} || [query net {{rack/unit}}] ne {{o1}}}} {{error {{incorrect typed handles}}}}\n", include_str!("../src/constraints.tcl"))).unwrap();
    std::fs::write(
        &snapshot,
        "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n2\ncell 0\nnet 0\n",
    )
    .unwrap();
    let (ok, _, stderr) = run_tcl_driver(&driver);
    assert!(ok, "{stderr}");
    // The malformed cases exercise the loader itself, without a later query
    // assertion accidentally turning silently accepted data into a test error.
    std::fs::write(
        &driver,
        format!(
            "{}\nload_objects [decode {{{encoded_path}}}]\nputs LOADED\n",
            include_str!("../src/constraints.tcl")
        ),
    )
    .unwrap();
    for invalid in [
        "wrong-version\n\"rack/unit\"\n1\ncell 0\n",
        "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n2\ncell 0\n",
        "computwin.constraint-inventory.v2\n\"rack/unit\"\n1\ncell 0\n",
        "computwin.constraint-inventory.v1\n-1\n",
        "computwin.constraint-inventory.v1\n1\n\n0\n",
        "computwin.constraint-inventory.v1\n1\n\"a\" \"b\"\n0\n",
        "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n2\nnet 0 cell 0\n",
        "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n0\ncell 0\n",
        "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n-1\n",
        "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n1\n\n",
        "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n1\ncell 0\nnet 0\n",
        "computwin.constraint-inventory.v1\n1\n\"unterminated\n1\ncell 0\n",
        "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n1\ncell\n",
        "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n1\nunsupported 0\n",
        "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n1\ncell -1\n",
        "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n1\ncell 1\n",
        "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n1\ncell [error injected]\n",
        "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n1\ncell 0\nextra\n",
    ] {
        std::fs::write(&snapshot, invalid).unwrap();
        let (ok, _, stderr) = run_tcl_driver(&driver);
        assert!(!ok, "accepted malformed inventory: {invalid:?}");
        assert!(!stderr.starts_with("injected\n"));
    }
    // Count correctness alone must not admit an unbounded transient row list.
    std::fs::write(
        &snapshot,
        format!(
            "computwin.constraint-inventory.v1\n1\n\"rack/unit\"\n4097\n{}\n",
            "cell 0 ".repeat(4097)
        ),
    )
    .unwrap();
    assert!(!run_tcl_driver(&driver).0);
    std::fs::write(
        &snapshot,
        format!(
            "computwin.constraint-inventory.v1\n4097\n{}\n0\n",
            "\"x\" ".repeat(4097)
        ),
    )
    .unwrap();
    assert!(!run_tcl_driver(&driver).0);
    std::fs::write(&snapshot, "computwin.constraint-inventory.v1\n0\n0\n").unwrap();
    assert!(run_tcl_driver(&driver).0);
}

#[test]
fn constraint_inventory_v1_is_read_and_any_other_header_is_rejected_with_the_common_message() {
    assert_eq!(INVENTORY_ENCODING, "computwin.constraint-inventory.v1");
    assert!(include_str!("../src/constraints.tcl")
        .contains(&format!("version ne {{{INVENTORY_ENCODING}}}")));
    let dir = tempfile::tempdir().unwrap();
    let snapshot = dir.path().join("objects.data");
    let driver = dir.path().join("driver.tcl");
    let encoded_path = snapshot
        .to_str()
        .unwrap()
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    std::fs::write(
        &driver,
        format!(
            "{}\nload_objects [decode {{{encoded_path}}}]\nputs LOADED\n",
            include_str!("../src/constraints.tcl")
        ),
    )
    .unwrap();
    let body = "1\n\"rack/unit\"\n2\ncell 0\nnet 0\n";
    let current = format!("{INVENTORY_ENCODING}\n{body}");
    std::fs::write(&snapshot, &current).unwrap();
    let (ok, _, stderr) = run_tcl_driver(&driver);
    assert!(ok, "{stderr}");
    for found in [
        "computwin.constraint-inventory.v2",
        "computwin.constraint-inventory.v0",
        "racktwin.constraint-inventory.v1",
        "",
    ] {
        std::fs::write(&snapshot, format!("{found}\n{body}")).unwrap();
        let (ok, _, stderr) = run_tcl_driver(&driver);
        assert!(!ok, "inventory header {found:?} was accepted");
        assert!(
            stderr.contains(&format!(
                "unsupported constraint inventory format: found {found}, accepted {INVENTORY_ENCODING}"
            )),
            "{stderr}"
        );
    }
}

/// The loader reads the rows of a chunk with one pattern match and one maximum, and takes the
/// check of each ordinal for any row that is not plain: a bad ordinal at the first, a middle and
/// the last position of the snapshot is refused with the one text it always was, and a good
/// snapshot loads the paths in row order.
#[test]
fn constraint_inventory_loader_names_a_bad_ordinal_at_any_position() {
    let dir = tempfile::tempdir().unwrap();
    let snapshot = dir.path().join("objects.data");
    let driver = dir.path().join("driver.tcl");
    let encoded_path = snapshot
        .to_str()
        .unwrap()
        .bytes()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    std::fs::write(
        &driver,
        format!(
            "{}\nload_objects [decode {{{encoded_path}}}]\nputs \"CELL [dict get $query_paths cell]\"\nputs \"NET [dict get $query_paths net]\"\nputs \"BASES [dict get $query_bases cell] [dict get $query_bases net] $input_object_count\"\n",
            include_str!("../src/constraints.tcl")
        ),
    )
    .unwrap();
    let run = |rows: &[&str]| {
        let total: usize = rows
            .iter()
            .map(|row| row.split_whitespace().count() - 1)
            .sum();
        let body = format!(
            "{INVENTORY_ENCODING}\n4\n\"a\" \"b\" \"c\" \"d\" \n{total}\n{}\n",
            rows.join("\n")
        );
        std::fs::write(&snapshot, body).unwrap();
        run_tcl_driver(&driver)
    };
    let (ok, text, stderr) = run(&["cell 3 2 ", "cell 1 0 ", "net 0 3 "]);
    assert!(ok, "{stderr}");
    assert!(text.contains("CELL d c b a"), "{text}");
    assert!(text.contains("NET a d"), "{text}");
    assert!(text.contains("BASES 0 4 6"), "{text}");
    for bad in ["x", "-1", "4", "1.5", "99999999999999999999"] {
        let at = |first: &str, middle: &str, last: &str| {
            vec![
                format!("cell {first} 2 "),
                format!("cell 1 {middle} "),
                format!("net 0 {last} "),
            ]
        };
        for rows in [at(bad, "0", "3"), at("3", bad, "3"), at("3", "0", bad)] {
            let rows = rows.iter().map(String::as_str).collect::<Vec<_>>();
            let (ok, _, stderr) = run(&rows);
            assert!(!ok, "{bad:?} in {rows:?} was accepted");
            assert!(
                stderr.contains("invalid constraint inventory path ordinal"),
                "{bad:?} in {rows:?}: {stderr}"
            );
        }
    }
}

#[test]
fn sibling_order_is_a_nonnegative_authored_single_cell_pin() {
    let script = "set_property RT_SIBLING_ORDER 0 [get_cells {rack/servers[1]/host}]";
    let set = eval(script).unwrap();
    assert_eq!(set.obligations.len(), 1);
    assert_eq!(
        set.obligations[0].property,
        ConstraintProperty::SiblingOrder
    );
    assert_eq!(set.obligations[0].value, ConstraintValue::Unsigned(0));
    assert_eq!(set.obligations[0].origins[0].line, Some(1));
    assert!(!set.obligations[0].is_default);
    for value in ["-1", "0.5", "18446744073709551616"] {
        let error = eval(&format!(
            "set_property RT_SIBLING_ORDER {value} [get_cells {{rack/servers[1]/host}}]"
        ))
        .unwrap_err();
        assert!(format!("{error:#}").contains("RT_SIBLING_ORDER"));
    }
    assert!(eval("set_property RT_SIBLING_ORDER 0 [get_cells -glob {rack/*/host}]").is_err());
    assert!(eval("set_property RT_SIBLING_ORDER 0 [get_nets rack/uplink]").is_err());
}

#[test]
fn real_tcl_output_budget_is_an_inclusive_exact_byte_limit() {
    // The empty protocol consists only of hex("VERSION"), TAB,
    // hex(Tcl patchlevel), LF: 14 + 1 + 2*version_bytes + 1.
    // This independent wire count catches a dropped limit check or >= instead
    // of > at the inclusive boundary without a topology-size assumption.
    let reference = evaluate_constraints(&[], &[], &limits()).unwrap();
    assert!(!reference.tcl_version.is_empty());
    assert!(reference.tcl_version.is_ascii());
    let output_bytes = 16 + 2 * reference.tcl_version.len();
    for budget in [output_bytes - 1, output_bytes, output_bytes + 1] {
        let mut bounded = limits();
        bounded.max_output_bytes = budget;
        let result = evaluate_constraints(&[], &[], &bounded);
        if budget < output_bytes {
            let error = result
                .err()
                .expect("N-1 bytes must reject the complete record");
            let failure = error
                .downcast_ref::<fabric_verilog::constraint_diagnostics::ConstraintFailure>()
                .expect("output limit is a typed constraint failure");
            assert_eq!(
                failure.class,
                fabric_verilog::constraint_diagnostics::ConstraintFailureClass::ResourceLimit
            );
            let text = error.to_string();
            assert!(
                text.contains(&format!("output: observed={output_bytes} bytes")),
                "{text}"
            );
            assert!(
                text.contains(&format!("configured={budget} bytes")),
                "{text}"
            );
        } else {
            let set = result.unwrap_or_else(|error| panic!("budget {budget}: {error:#}"));
            assert_eq!(set.tcl_version, reference.tcl_version);
            assert!(set.obligations.is_empty());
        }
    }
    eprintln!(
        "real Tcl {}: exact output {output_bytes} bytes; N-1 rejects, N/N+1 admit",
        reference.tcl_version
    );
}

#[test]
fn tiny_constraint_watchdog_is_not_a_design_budget_rejection() {
    let script = ConstraintScript {
        path: "finite.tcl".into(),
        source: "set n 0; for {set i 0} {$i < 200} {incr i} {incr n}".into(),
    };
    for seconds in [300, 600] {
        let mut sufficient = limits();
        sufficient.wall_time = std::time::Duration::from_secs(seconds);
        evaluate_constraints(&[], &[script.clone()], &sufficient).unwrap();
    }
    // A nonterminating child cannot win a race with the parent's first poll.
    let mut tiny = limits();
    tiny.wall_time = std::time::Duration::from_millis(20);
    tiny.command_limit = 1_000_000_000_000;
    let error = evaluate_constraints(
        &[],
        &[ConstraintScript {
            path: "hang.tcl".into(),
            source: "while 1 {}".into(),
        }],
        &tiny,
    )
    .unwrap_err();
    assert!(
        error.is::<fabric_verilog::watchdog::WatchdogExpired>(),
        "{error:#}"
    );
    assert!(
        error
            .downcast_ref::<fabric_verilog::constraint_diagnostics::ConstraintFailure>()
            .is_none(),
        "{error:#}"
    );
}

#[test]
fn command_budget_verdict_is_independent_of_watchdog_setting() {
    use fabric_verilog::constraint_diagnostics::{ConstraintFailure, ConstraintFailureClass};
    for seconds in [300, 600] {
        let mut bounded = limits();
        bounded.wall_time = std::time::Duration::from_secs(seconds);
        bounded.command_limit = 10;
        let error = evaluate_constraints(
            &[],
            &[ConstraintScript {
                path: "commands.tcl".into(),
                source: "for {set i 0} {$i < 200} {incr i} {set n $i}".into(),
            }],
            &bounded,
        )
        .unwrap_err();
        assert_eq!(
            error.downcast_ref::<ConstraintFailure>().unwrap().class,
            ConstraintFailureClass::ResourceLimit
        );
        assert!(!error.is::<fabric_verilog::watchdog::WatchdogExpired>());
    }
}
