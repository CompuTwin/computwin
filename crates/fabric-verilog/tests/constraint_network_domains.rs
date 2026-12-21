use fabric_verilog::constraints::*;

fn evaluate(script: &str) -> anyhow::Result<ConstraintSet> {
    evaluate_constraints(
        &[
            ConstraintObject::new("net", ObjectKind::Cell),
            ConstraintObject::new("net/a/p[0]", ObjectKind::Pin),
            ConstraintObject::new("net/b/p[0]", ObjectKind::Pin),
        ],
        &[ConstraintScript {
            path: "domains.tcl".into(),
            source: script.into(),
        }],
        &ConstraintLimits {
            enabled_properties: ConstraintProperty::ALL.into_iter().collect(),
            ..Default::default()
        },
    )
}

#[test]
fn real_tcl_creates_typed_network_domains_with_definition_and_clause_origins() {
    let set = evaluate(
        r#"
create_network_domain plane0
set_property RT_REACHABILITY_TERMINALS [get_pins -glob {net/*}] [get_domains plane0]
set_property RT_MAX_HOP_COUNT 12 [get_domains plane0]
"#,
    )
    .expect("named domain commands must be available in the restricted real interpreter");
    assert_eq!(set.obligations.len(), 2);
    let value = serde_json::to_value(set).unwrap();
    assert_eq!(value["domains"]["plane0"]["name"], "plane0");
    assert_eq!(
        value["domains"]["plane0"]["origins"][0]["file"],
        "domains.tcl"
    );
    assert_eq!(value["obligations"][0]["kind"], "domain");
}

#[test]
fn nearby_existing_pin_and_cell_collection_control_is_valid() {
    let set =
        evaluate("set_property RT_REACHABILITY_TERMINALS [get_pins -glob {net/*}] [get_cells net]")
            .unwrap();
    assert_eq!(set.obligations.len(), 1);
}

#[test]
fn invalid_declarations_and_unregistered_domains_fail_closed() {
    for (script, message) in [
        ("create_network_domain {}", "empty network domain"),
        (
            "create_network_domain p; create_network_domain p",
            "duplicate network domain",
        ),
        ("create_network_domain p", "unused network domain"),
        (
            "set_property RT_MAX_HOP_COUNT 12 [get_domains absent]",
            "requires at least one target",
        ),
    ] {
        let error = evaluate(script).unwrap_err().to_string();
        assert!(error.contains(message), "{script}: {error}");
    }
}

#[test]
fn declaration_identity_and_origins_are_independently_preserved() {
    let script = "create_network_domain net\nset_property RT_REACHABILITY_TERMINALS [get_pins -glob {net/*}] [get_domains net]";
    let set = evaluate(script).unwrap();
    let reordered = evaluate(&format!("\n{script}")).unwrap();
    assert_eq!(set.domains["net"].id(), reordered.domains["net"].id());
    let mut encoded = serde_json::to_value(&set).unwrap();
    encoded["domains"]["net"]["name"] = "changed".into();
    assert!(serde_json::from_value::<ConstraintSet>(encoded).is_err());
    let mut mutation = set.clone();
    mutation.domains.get_mut("net").unwrap().origins[0].file = "not_captured.tcl".into();
    assert!(mutation.validate_source_origins().is_err());
    mutation = set;
    mutation.domains.clear();
    assert!(mutation.validate_source_origins().is_err());
}

#[test]
fn disabled_domain_registry_cannot_create_unenforced_objects() {
    let error = evaluate_constraints(
        &[],
        &[ConstraintScript {
            path: "test.tcl".into(),
            source: "create_network_domain plane0".into(),
        }],
        &ConstraintLimits::default(),
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("no registered native enforcer"), "{error}");
}

#[test]
fn plane_contract_properties_are_typed_plane_and_contract_objects() {
    let script = "create_network_domain plane0\nset_property RT_REACHABILITY_TERMINALS [get_pins -glob {net/*}] [get_domains plane0]\nset_property RT_PLANE_FROM_DOMAIN [get_domains plane0] [create_plane plane0]\nset c [create_contract planes]\nset_property RT_CONTRACT_PLANES [get_planes -glob {plane*}] $c\nset_property RT_CONTRACT_DISJOINT {switch cable} $c";
    let set = evaluate(script).unwrap();
    let from_domain = set
        .obligations
        .iter()
        .find(|o| o.property == ConstraintProperty::PlaneFromDomain)
        .unwrap();
    assert_eq!(from_domain.kind, ObjectKind::Plane);
    for (property, kind) in [
        (ConstraintProperty::ContractPlanes, ObjectKind::Contract),
        (ConstraintProperty::ContractDisjoint, ObjectKind::Contract),
    ] {
        let obligation = set
            .obligations
            .iter()
            .find(|o| o.property == property)
            .unwrap();
        assert_eq!(obligation.kind, kind);
    }
    for invalid in [
        script.replace(
            "RT_PLANE_FROM_DOMAIN [get_domains plane0]",
            "RT_PLANE_FROM_DOMAIN plane0",
        ),
        script.replace(
            "RT_PLANE_FROM_DOMAIN [get_domains plane0]",
            "RT_PLANE_FROM_DOMAIN [get_cells net]",
        ),
        script.replace(
            "RT_CONTRACT_PLANES [get_planes -glob {plane*}] $c",
            "RT_CONTRACT_PLANES [get_domains plane0] $c",
        ),
        script.replace(
            "RT_CONTRACT_DISJOINT {switch cable} $c",
            "RT_CONTRACT_DISJOINT {switch cable} [get_cells net]",
        ),
    ] {
        assert!(evaluate(&invalid).is_err(), "{invalid}");
    }
}

#[test]
fn cable_failure_proof_requires_a_positive_budget_and_a_named_domain() {
    let script = "create_network_domain net\nset_property RT_REACHABILITY_TERMINALS [get_pins -glob {net/*}] [get_domains net]";
    let with = |value, target| {
        evaluate(&format!(
            "{script}\nset_property RT_PROVE_CABLE_FAILURES {value} [{target}]"
        ))
    };
    let set = with("3", "get_domains net").unwrap();
    let proof = set
        .obligations
        .iter()
        .find(|o| o.property.name() == "RT_PROVE_CABLE_FAILURES")
        .unwrap();
    assert_eq!(proof.value, ConstraintValue::Unsigned(3));
    assert_eq!(proof.kind, ObjectKind::Domain);
    assert_eq!(proof.origins[0].line, Some(3));
    for (budget, target) in [
        ("0", "get_domains net"),
        ("-1", "get_domains net"),
        ("1", "get_cells net"),
        ("1", "get_domains other"),
    ] {
        assert!(with(budget, target).is_err(), "{budget} on {target}");
    }
}
