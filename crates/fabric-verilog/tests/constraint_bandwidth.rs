use fabric_verilog::constraints::*;

fn eval(script: &str) -> anyhow::Result<ConstraintSet> {
    evaluate_constraints(
        &[
            ConstraintObject::new("boundary", ObjectKind::Cell),
            ConstraintObject::new("boundary/down/p[0]", ObjectKind::Pin),
            ConstraintObject::new("boundary/up/p[0]", ObjectKind::Pin),
        ],
        &[ConstraintScript {
            path: "bandwidth.tcl".into(),
            source: script.into(),
        }],
        &ConstraintLimits {
            enabled_properties: ConstraintProperty::ALL.into_iter().collect(),
            ..Default::default()
        },
    )
}

#[test]
fn exact_rational_collection_values_are_canonical_and_origins_retained() {
    let value = eval(
        r#"
set_property RT_BANDWIDTH_DOWNLINKS [get_pins {boundary/down/p[0]}] [get_cells boundary]
set_property RT_BANDWIDTH_UPLINKS [get_pins {boundary/up/p[0]}] [get_cells boundary]
set_property RT_MAX_OVERSUBSCRIPTION {6 4} [get_cells boundary]
set_property RT_MAX_OVERSUBSCRIPTION {3 2} [get_cells boundary]
if {[get_property RT_MAX_OVERSUBSCRIPTION [get_cells boundary]] ne {3 2}} { error noncanonical }
"#,
    )
    .expect("explicit configured bandwidth sets and exact rational bound must be registered");
    assert_eq!(value.obligations.len(), 3);
    let ratio = value
        .obligations
        .iter()
        .find(|v| v.property.name() == "RT_MAX_OVERSUBSCRIPTION")
        .unwrap();
    assert_eq!(ratio.origins.len(), 2);
    assert_eq!(
        serde_json::to_value(&ratio.value).unwrap(),
        serde_json::json!({"numerator":3,"denominator":2})
    );
}

#[test]
fn malformed_ratios_and_wrong_collection_kinds_are_rejected() {
    for input in [
        "0 1",
        "1 0",
        "-1 2",
        "1.5 1",
        "1",
        "1 2 3",
        "18446744073709551616 1",
    ] {
        let error = eval(&format!(
            "set_property RT_MAX_OVERSUBSCRIPTION {{{input}}} [get_cells boundary]"
        ))
        .unwrap_err();
        assert!(
            !format!("{error:#}").contains("unsupported property"),
            "registry must implement the type before malformed control: {error:#}"
        );
    }
    for script in [
        "set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_pins {boundary/up/p[0]}]",
        "set_property RT_BANDWIDTH_UPLINKS [get_cells boundary] [get_cells boundary]",
        "set_property RT_BANDWIDTH_DOWNLINKS [concat [get_pins {boundary/up/p[0]}] [get_pins {boundary/up/p[0]}]] [get_cells boundary]",
    ] { assert!(eval(script).is_err(),"{script}"); }
}

#[test]
fn repeated_upper_ratios_intersect_exactly_and_keep_distinct_clauses() {
    let set=eval(r#"
set_property RT_MAX_OVERSUBSCRIPTION {6 4} [get_cells boundary]
set_property RT_MAX_OVERSUBSCRIPTION {1 1} [get_cells boundary]
set_property RT_MAX_OVERSUBSCRIPTION {3 2} [get_cells boundary]
if {[get_property RT_MAX_OVERSUBSCRIPTION [get_cells boundary]] ne {1 1}} {error wrong_effective_bound}
"#).unwrap();
    assert_eq!(set.obligations.len(), 2);
    assert_eq!(
        set.obligations
            .iter()
            .map(|o| o.origins.len())
            .sum::<usize>(),
        3
    );
}
