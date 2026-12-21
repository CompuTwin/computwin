use fabric_verilog::constraints::*;

fn eval(source: &str) -> anyhow::Result<ConstraintSet> {
    evaluate_constraints(
        &[
            ConstraintObject::new("DC/cable", ObjectKind::Cell),
            ConstraintObject::new("DC/device/port", ObjectKind::Pin),
            ConstraintObject::new("DC/wire", ObjectKind::Net),
        ],
        &[ConstraintScript {
            path: "physical.tcl".into(),
            source: source.into(),
        }],
        &ConstraintLimits {
            enabled_properties: ConstraintProperty::ALL.into_iter().collect(),
            ..Default::default()
        },
    )
}

#[test]
fn physical_route_properties_preserve_world_coordinates_and_directed_segment_order() {
    eval("set_property RT_POSITION_MM {1 2 3} [get_cells DC/cable]").unwrap();
    let source = "set_property RT_CONNECTOR_POSITION_MM {-1200 2175 800} [get_pins DC/device/port]\nset_property RT_ROUTE_POLICY fixed [get_cells DC/cable]\nset_property RT_ROUTE_SEGMENTS {z_segment a_segment} [get_cells DC/cable]";
    let clauses = eval(source).unwrap();
    assert_eq!(clauses.obligations.len(), 3);
    assert!(clauses
        .obligations
        .iter()
        .any(|v| v.property.name() == "RT_CONNECTOR_POSITION_MM"
            && v.value
                == ConstraintValue::PositionNm {
                    coordinates_nm: [-1_200_000_000, 2_175_000_000, 800_000_000]
                }));
    assert!(clauses
        .obligations
        .iter()
        .any(|v| v.property.name() == "RT_ROUTE_SEGMENTS"
            && v.value
                == ConstraintValue::Alternatives(vec!["z_segment".into(), "a_segment".into()])));
    for source in [
        "set_property RT_CONNECTOR_POSITION_MM {1 2 3} [get_cells DC/cable]",
        "set_property RT_CONNECTOR_POSITION_MM {1 2} [get_pins DC/device/port]",
        "set_property RT_CONNECTOR_POSITION_MM {1 2 3.0000001} [get_pins DC/device/port]",
        "set_property RT_ROUTE_POLICY fixed [get_nets DC/wire]",
        "set_property RT_ROUTE_SEGMENTS {} [get_cells DC/cable]",
        "set_property RT_ROUTE_SEGMENTS {same same} [get_cells DC/cable]",
    ] {
        let error = eval(source).unwrap_err().to_string();
        assert!(error.contains("physical.tcl:"), "{error}");
    }
}

#[test]
fn connector_position_accepts_exact_decimal_millimeters_as_nanometers() {
    let clauses =
        eval("set_property RT_CONNECTOR_POSITION_MM {1 2 3.5} [get_pins DC/device/port]").unwrap();
    assert_eq!(
        clauses.obligations[0].value,
        ConstraintValue::PositionNm {
            coordinates_nm: [1_000_000, 2_000_000, 3_500_000]
        }
    );
}
