use fabric_model::CableMedium;
#[test]
fn network_specific_medium_spellings_are_rejected() {
    for old in ["copper_dac", "copper_nvlink"] {
        assert!(serde_json::from_str::<CableMedium>(&format!("\"{old}\"")).is_err());
    }
}

#[test]
fn pre_medium_fabric_definition_is_rejected() {
    let mut value = serde_json::to_value(fabric_model::FabricDef::default()).unwrap();
    value.as_object_mut().unwrap().remove("format");
    assert!(serde_json::from_value::<fabric_model::FabricDef>(value).is_err());
}

#[test]
fn only_the_one_fabric_definition_format_is_read() {
    let current = serde_json::to_value(fabric_model::FabricDef::default()).unwrap();
    assert_eq!(current["format"], "computwin.fabric-def.v1");
    serde_json::from_value::<fabric_model::FabricDef>(current.clone()).unwrap();
    // Any other token is rejected with the common message naming the format found and the
    // format accepted; nothing is migrated.
    for other in [
        "racktwin.fabric-def.v1",
        "computwin.fabric-def.v2",
        "computwin.fabric-def.v0",
        "computwin.fabric-def.v99",
        "v1",
        "",
    ] {
        let mut value = current.clone();
        value["format"] = other.into();
        let error = serde_json::from_value::<fabric_model::FabricDef>(value)
            .unwrap_err()
            .to_string();
        assert!(!error.contains("unknown variant"), "{other}: {error}");
        assert!(
            error.contains(&format!(
                "unsupported FabricDef format: found {other}, accepted computwin.fabric-def.v1"
            )),
            "{other}: {error}"
        );
        assert_eq!(
            fabric_model::FabricDefFormat::admit(other),
            Err(fabric_model::FabricDefFormatError {
                found: other.into(),
                accepted: "computwin.fabric-def.v1",
            })
        );
    }
}
