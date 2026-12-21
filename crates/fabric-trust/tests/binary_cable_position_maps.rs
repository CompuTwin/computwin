use fabric_model::binary_cable_map::FABRICDEF_ROOT_SEMANTICS;
use fabric_model::codec::{self, DocumentContext};
use fabric_model::{FabricDef, Provenance, Unverified};
use fabric_trust::{fabric_def_identity, validate_fabricdef_root, FabricDefRootSource};
use serde_json::json;

fn fabric() -> FabricDef {
    // Reuse the fixture's physical facts in the current model.
    let mut value: serde_json::Value = serde_json::from_str(include_str!(
        "../../../tests/fixtures/trust/binary-cable-map.json"
    ))
    .unwrap();
    value["format"] = json!("computwin.fabric-def.v1");
    for connection in value["connections"].as_array_mut().unwrap() {
        let positions = connection
            .as_object_mut()
            .unwrap()
            .remove("strands")
            .unwrap();
        connection["positions"] = positions;
    }
    serde_json::from_value(value).unwrap()
}

#[test]
fn mapped_identity_commits_full_map_and_the_receipt_names_the_one_root_semantics() {
    let mapped = fabric();
    let original = fabric_def_identity(&mapped).unwrap();
    for case in ["revision", "specification", "inverse", "owner"] {
        let mut changed = mapped.clone();
        let record = changed
            .binary_cable_position_maps
            .get_mut("fixed-part-instance")
            .unwrap();
        match case {
            "revision" => record.specification_revision = "2".into(),
            "specification" => record.specification_id = "other-part".into(),
            "inverse" => {
                for (strand, position) in record.strands.iter_mut().zip([2, 0, 1, 3, 6, 4, 5, 7]) {
                    strand.b.position = position;
                }
            }
            "owner" => {
                let value = changed
                    .binary_cable_position_maps
                    .remove("fixed-part-instance")
                    .unwrap();
                changed
                    .binary_cable_position_maps
                    .insert("other-instance".into(), value);
            }
            _ => unreachable!(),
        }
        assert_ne!(original, fabric_def_identity(&changed).unwrap(), "{case}");
    }
    assert_eq!(
        FABRICDEF_ROOT_SEMANTICS,
        "computwin.fabricdef-root-semantics.v1"
    );
    for is_mapped in [false, true] {
        let mut subject = mapped.clone();
        if !is_mapped {
            subject.binary_cable_position_maps.clear();
        }
        let witness = validate_fabricdef_root(
            FabricDefRootSource::Generated,
            &crate::binary_cable_position_maps::checked_connector_catalog(),
            Unverified::new(subject, Provenance::with_source("test", "fixed fixture")),
        )
        .unwrap();
        // The root semantics is the same whether or not the model carries binary maps.
        let receipt = format!("{:?}", witness.receipt());
        assert!(
            receipt.contains(FABRICDEF_ROOT_SEMANTICS),
            "mapped={is_mapped}"
        );
    }
}

/// One FabricDef format whatever the capability (RT-ARCH-799, RT-ARCH-810): a model with binary
/// maps and one without are written and read in `computwin.fabric-def.v1`, and any other format
/// is rejected.
#[test]
fn fabric_def_format_is_one_v1_whatever_the_capability() {
    let catalog = checked_connector_catalog();
    for mapped in [false, true] {
        let mut subject = fabric();
        if !mapped {
            subject.binary_cable_position_maps.clear();
        }
        let value = serde_json::to_value(&subject).unwrap();
        assert_eq!(value["format"], "computwin.fabric-def.v1");
        let decoded: FabricDef =
            codec::decode_json_value(value.clone(), DocumentContext::new("fabric_def", "1"))
                .unwrap_or_else(|error| panic!("mapped={mapped}: {error:#}"));
        validate_fabricdef_root(
            FabricDefRootSource::Generated,
            &catalog,
            Unverified::new(decoded, Provenance::with_source("test", "fixed fixture")),
        )
        .unwrap_or_else(|error| panic!("mapped={mapped}: {error:#}"));
        for other in [
            "racktwin.fabric-def.v1",
            "computwin.fabric-def.v2",
            "computwin.fabric-def.v0",
            "",
        ] {
            let mut bad = value.clone();
            bad["format"] = json!(other);
            let error =
                codec::decode_json_value::<FabricDef>(bad, DocumentContext::new("fabric_def", "1"))
                    .expect_err("another format is rejected");
            assert!(
                error.to_string().contains(other),
                "mapped={mapped}, other={other}: {error:#}"
            );
        }
    }
}

#[test]
fn independent_materialized_contract_rejects_coherent_map_and_strand_substitution() {
    let source = fabric();
    let view = fabric_engine::materialization::materialize(&source, Default::default()).unwrap();
    assert!(fabric_trust::validate_materialized(&source, &view).is_empty());
    let mut forged = view.clone();
    for strand in &mut forged.strands {
        strand.end_b.position = strand.end_a.position;
    }
    for record in forged.binary_cable_position_maps.values_mut() {
        for strand in &mut record.strands {
            strand.b.position = strand.a.position;
        }
    }
    assert_ne!(
        fabric_trust::materialized_view_digest(&view).unwrap(),
        fabric_trust::materialized_view_digest(&forged).unwrap()
    );
    assert!(!fabric_trust::validate_materialized(&source, &forged).is_empty());
    forged = view.clone();
    forged.binary_cable_position_maps.clear();
    assert!(!fabric_trust::validate_materialized(&source, &forged).is_empty());
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}

fn stand_ins() -> std::collections::BTreeMap<String, Vec<fabric_model::StandInFact>> {
    [(
        "spine".to_owned(),
        vec![fabric_model::StandInFact {
            specification_id: "fixture.spine.v1".into(),
            selector: "/terminals/0/connector".into(),
            fact: "/terminals/0/connector".into(),
            display: "terminals[p0].connector".into(),
            authored: json!("LcDuplex"),
            actual: "2.54 mm header".into(),
            reason: "no header connector in the catalog".into(),
        }],
    )]
    .into()
}

fn omissions() -> std::collections::BTreeMap<String, Vec<fabric_model::OmittedPart>> {
    [(
        "spine".to_owned(),
        vec![fabric_model::OmittedPart {
            specification_id: "fixture.spine.v1".into(),
            part: "microSD card".into(),
            quantity: 1,
            reason: "an assembly must end on a device face".into(),
        }],
    )]
    .into()
}

#[test]
fn stand_ins_and_envelopes_are_written_in_the_one_format_and_every_other_is_rejected() {
    // RT-ARCH-799: stand-ins, omissions, an enveloped rack (RT-ARCH-754) and binary maps do not
    // select a FabricDef format; there is one format (`computwin.fabric-def.v1`).
    let catalog = checked_connector_catalog();
    for enveloped in [false, true] {
        for (marked, omitted) in [(false, false), (true, false), (false, true), (true, true)] {
            for mapped in [false, true] {
                for version in 0..=22 {
                    let mut subject = fabric();
                    if !mapped {
                        subject.binary_cable_position_maps.clear();
                    }
                    if marked {
                        subject.component_stand_ins = stand_ins();
                    }
                    if omitted {
                        subject.component_omissions = omissions();
                    }
                    if enveloped {
                        subject.racks.push(enveloped_rack());
                    }
                    let mut value = serde_json::to_value(&subject).unwrap();
                    value["format"] = json!(format!("computwin.fabric-def.v{version}"));
                    let result = codec::decode_json_value::<FabricDef>(
                        value,
                        DocumentContext::new("fabric_def", "1"),
                    )
                    .map_err(|error| error.to_string())
                    .and_then(|decoded| {
                        validate_fabricdef_root(
                            FabricDefRootSource::Generated,
                            &catalog,
                            Unverified::new(
                                decoded,
                                Provenance::with_source("test", "fixed fixture"),
                            ),
                        )
                        .map_err(|error| error.to_string())
                    });
                    let marked = marked || omitted;
                    assert_eq!(
                        result.is_ok(),
                        version == 1,
                        "enveloped={enveloped}, mapped={mapped}, marked={marked}, version={version}: {result:?}",
                        result = result.as_ref().err()
                    );
                }
            }
        }
    }
}

/// One rack outside the typed hierarchy with an authored envelope.
fn enveloped_rack() -> fabric_model::RackDef {
    let dimension = |value| std::num::NonZeroU64::new(value).unwrap();
    fabric_model::RackDef {
        id: "loose-rack".into(),
        row: None,
        position: None,
        position_3d: None,
        rack_type: "rack".into(),
        template: None,
        part: None,
        rotation_udeg: None,
        orientation: None,
        envelope_mm: Some(fabric_model::RackEnvelopeMm {
            width_mm: dimension(600),
            depth_mm: dimension(1000),
            height_mm: dimension(2000),
        }),
    }
}

#[test]
fn stand_ins_enter_the_digest_only_when_present() {
    let digest = |fabric: &FabricDef| fabric_def_identity(fabric).expect("digest");
    let plain = fabric();
    let mut marked = fabric();
    marked.component_stand_ins = stand_ins();
    let mut empty = fabric();
    empty.component_stand_ins.clear();
    assert_eq!(digest(&plain), digest(&empty));
    assert_ne!(digest(&plain), digest(&marked));
    let mut reworded = marked.clone();
    reworded.component_stand_ins.get_mut("spine").unwrap()[0].actual = "IDC header".into();
    assert_ne!(digest(&marked), digest(&reworded));
    let mut omitted = fabric();
    omitted.component_omissions = omissions();
    assert_ne!(digest(&plain), digest(&omitted));
    let mut recounted = omitted.clone();
    recounted.component_omissions.get_mut("spine").unwrap()[0].quantity = 2;
    assert_ne!(digest(&omitted), digest(&recounted));
}
