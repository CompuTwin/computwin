use fabric_model::{FabricDef, Provenance, Unverified};

#[test]
fn mapped_cycle_and_explicit_identity_reject_schedule_before_any_output() {
    for mapped in [false, true] {
        for identity in [false, true] {
            let mut value: serde_json::Value = serde_json::from_str(include_str!(
                "../../../tests/fixtures/trust/binary-cable-map.json"
            ))
            .unwrap();
            // Preserve the historical physical facts in the current strict envelope.
            value["format"] = serde_json::json!("computwin.fabric-def.v1");
            for connection in value["connections"].as_array_mut().unwrap() {
                let positions = connection
                    .as_object_mut()
                    .unwrap()
                    .remove("strands")
                    .unwrap();
                connection["positions"] = positions;
            }
            let mut fabric: FabricDef = serde_json::from_value(value).unwrap();
            if !mapped {
                fabric.binary_cable_position_maps.clear();
            }
            if identity {
                for map in fabric.binary_cable_position_maps.values_mut() {
                    for strand in &mut map.strands {
                        strand.b.position = strand.a.position;
                    }
                }
            }
            let view =
                fabric_engine::materialization::materialize(&fabric, Default::default()).unwrap();
            let source = fabric_trust::validate_fabricdef_root(
                fabric_trust::FabricDefRootSource::Generated,
                &crate::binary_cable_mapping_boundary::checked_connector_catalog(),
                Unverified::new(fabric, Provenance::with_source("test", "explicit cable")),
            )
            .unwrap();
            let view = fabric_trust::validate_materialized_view(
                &source,
                Unverified::new(view, Provenance::with_source("test", "materialized")),
            )
            .unwrap();
            let directory = tempfile::tempdir().unwrap();
            let output = directory.path().join("outputs");
            let result =
                fabric_artifacts::generate_artifacts(&view, None, &output, &Default::default());
            if mapped {
                let error = result.unwrap_err().to_string();
                assert!(
                    error.contains("fixed-part-instance") && error.contains("position map"),
                    "{error}"
                );
                assert!(
                    !output.exists(),
                    "unsupported exact map export must not publish partial artifact sets"
                );
                let result = fabric_artifacts::generate_validated_cable_schedule(&view, &output);
                assert!(result.is_err());
                assert!(!output.exists());
            } else {
                result.unwrap();
                assert!(output.join("cable_schedule.csv").exists());
            }
        }
    }
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
