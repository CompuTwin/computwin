#![cfg(feature = "verilog")]
//! Explicit scoped plane identity survives native lowering and source-free reopen.
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path};

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    for (id, kind, fact) in [
        ("scope.row", "row", None),
        (
            "scope.plane",
            "plane",
            Some(json!({"parameter":"IDENTITY"})),
        ),
        (
            "scope.unknown",
            "plane",
            Some(json!({"unknown":"not authored"})),
        ),
        ("scope.absent", "plane", None),
    ] {
        let mut spec = json!({"id":id,"kind":kind,"revision":"1","source":{"title":"Configured plane identity","reference":"fixture","revision":"1"}});
        if let Some(value) = fact {
            spec["facts"] = json!({"logical_plane_ordinal":{"value":value,"unit":"ordinal"}});
        }
        specs["components"].as_array_mut().unwrap().push(spec);
    }
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],"specifications":["devices.json"],"constraints":[]}).to_string(),
    )
    .unwrap();
    let source = fs::read_to_string(fixture.join("design.v"))
        .unwrap()
        .replace("module design;", "module payload;");
    fs::write(dir.path().join("design.v"),format!(r#"{source}
(* rt_spec="scope.plane" *) module plane #(parameter IDENTITY=0); payload endpoints(); endmodule
(* rt_spec="scope.unknown" *) module unknown; endmodule
(* rt_spec="scope.absent" *) module absent; endmodule
(* rt_spec="scope.row" *) module group;
  plane #(.IDENTITY(1)) alpha(); plane #(.IDENTITY(0)) omega();
endmodule
module design; group leaf_scope(); group upper_scope(); unknown plane_77(); absent plane_88(); endmodule
"#)).unwrap();
    dir
}

fn plane_facts(fabric: &fabric_model::FabricDef) -> BTreeMap<String, Option<u32>> {
    fabric
        .graph_hierarchy
        .iter()
        .filter(|n| n.kind == fabric_model::schema::NodeKind::Plane)
        .map(|n| (n.path.clone(), n.logical_plane_ordinal))
        .collect()
}

#[test]
fn authored_plane_identity_survives_scopes_persistence_and_source_free_consumers() {
    let dir = project();
    let model = crate::phys::build(&dir.path().join("design.v")).unwrap();
    let expected = BTreeMap::from([
        ("leaf_scope/alpha".into(), Some(1)),
        ("leaf_scope/omega".into(), Some(0)),
        ("upper_scope/alpha".into(), Some(1)),
        ("upper_scope/omega".into(), Some(0)),
        ("plane_77".into(), None),
        ("plane_88".into(), None),
    ]);
    assert_eq!(plane_facts(&model.fabric), expected);
    fs::remove_dir_all(dir.path()).unwrap();
    let (_stored, reopened) = model.reopen().unwrap();
    assert_eq!(plane_facts(&reopened.fabric), expected);
    let view =
        fabric_engine::materialization::materialize(&reopened.fabric, Default::default()).unwrap();
    assert!(fabric_trust::validate_materialized(&reopened.fabric, &view).is_empty());

    // Tampering a resolved binding without updating its content-addressed id fails load_primary.
    let copy = model.clone_archive();
    {
        let db =
            rusqlite::Connection::open(copy.path().join(fabric_engine::model_store::MODEL_FILE))
                .unwrap();
        let changed = db
            .execute(
                "UPDATE component_binding SET value = replace(value, '\"value\":0', '\"value\":9') WHERE value LIKE '%\"logical_plane_ordinal\"%' AND value LIKE '%\"value\":0%'",
                [],
            )
            .unwrap();
        assert!(changed > 0);
    }
    assert!(fabric_engine::model_store::physical::open_archive(copy.path()).is_err());
    crate::phys::reseal(copy.path());
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(copy.path()).unwrap();
    assert!(
        fabric_engine::model_store::physical::load_primary(&db).is_err(),
        "resolved binding digest must cover ordinal"
    );
}

#[test]
fn omitted_required_plane_parameter_rejects_instead_of_inventing_identity() {
    let dir = project();
    let path = dir.path().join("design.v");
    let source = fs::read_to_string(&path)
        .unwrap()
        .replace("parameter IDENTITY=0", "parameter IDENTITY=-1")
        .replace("plane #(.IDENTITY(0)) omega()", "plane omega()");
    fs::write(path, source).unwrap();
    let error = match crate::phys::build(&dir.path().join("design.v")) {
        Ok(_) => panic!("negative plane ordinal must reject"),
        Err(error) => error,
    };
    let message = format!("{error:#}");
    assert!(
        message.contains("logical_plane_ordinal") && message.contains("nonnegative integer"),
        "{message}"
    );
}

fn verify_plane_ordinal_binding(
    bound: &fabric_verilog::specification::BoundSpecification,
    projected: Option<u32>,
) -> anyhow::Result<()> {
    use fabric_verilog::specification::{ComponentKind, Scalar, Unit};
    let declared = bound.specification.facts.logical_plane_ordinal.as_ref();
    let resolved = bound.facts.get("logical_plane_ordinal");
    if declared.is_none() && resolved.is_none() {
        anyhow::ensure!(
            projected.is_none(),
            "logical_plane_ordinal projected without declaration"
        );
        return Ok(());
    }
    anyhow::ensure!(
        bound.specification.kind == ComponentKind::Plane,
        "logical_plane_ordinal requires a plane specification"
    );
    let (Some(declaration), Some(resolved)) = (declared, resolved) else {
        anyhow::bail!("logical_plane_ordinal declaration and resolved binding disagree");
    };
    anyhow::ensure!(
        declaration.unit == Unit::Ordinal && resolved.unit == Unit::Ordinal,
        "logical_plane_ordinal requires unit Ordinal"
    );
    match &declaration.value {
        Scalar::Literal { literal } => anyhow::ensure!(
            resolved.value == Some(*literal),
            "logical_plane_ordinal binding differs from literal declaration"
        ),
        Scalar::Unknown { unknown } => anyhow::ensure!(
            !unknown.trim().is_empty() && resolved.value.is_none(),
            "logical_plane_ordinal unknown declaration has a known binding"
        ),
        Scalar::Parameter { parameter } => anyhow::ensure!(
            !parameter.trim().is_empty() && resolved.value.is_some(),
            "logical_plane_ordinal parameter declaration lacks a known binding"
        ),
    }
    let expected = resolved
        .value
        .map(|v| {
            u32::try_from(v)
                .map_err(|_| anyhow::anyhow!("logical_plane_ordinal exceeds native u32 range"))
        })
        .transpose()?;
    anyhow::ensure!(
        expected == projected,
        "logical_plane_ordinal hierarchy projection differs from bound value"
    );
    Ok(())
}

#[test]
fn persisted_plane_bindings_reject_semantic_forgery_even_when_reencoded() {
    use fabric_verilog::specification::{BoundQuantity, Unit};
    use std::sync::Arc;
    let dir = project();
    let pristine = crate::phys::build(&dir.path().join("design.v")).unwrap();
    fs::remove_dir_all(dir.path()).unwrap();
    for node in &pristine.fabric.graph_hierarchy {
        if let Some(bound) = pristine.components.get(&node.path) {
            verify_plane_ordinal_binding(bound, node.logical_plane_ordinal).unwrap();
        }
    }
    for mutation in 0..5 {
        let path = match mutation {
            2 | 4 => "plane_77",
            3 => "plane_88",
            _ => "leaf_scope/omega",
        };
        let mut bound_arc = Arc::clone(&pristine.components[path]);
        let bound = Arc::make_mut(&mut bound_arc);
        match mutation {
            0 => bound.facts.get_mut("logical_plane_ordinal").unwrap().unit = Unit::Count,
            1 => {
                bound.facts.remove("logical_plane_ordinal");
            }
            2 | 3 => {
                bound.facts.insert(
                    "logical_plane_ordinal".into(),
                    BoundQuantity {
                        value: Some(4),
                        unit: Unit::Ordinal,
                    },
                );
            }
            4 => {
                bound
                    .specification
                    .facts
                    .logical_plane_ordinal
                    .as_mut()
                    .unwrap()
                    .value = fabric_verilog::specification::Scalar::Unknown {
                    unknown: " ".into(),
                };
            }
            _ => unreachable!(),
        }
        let ordinal = bound
            .facts
            .get("logical_plane_ordinal")
            .and_then(|f| f.value)
            .map(|v| v as u32);
        let result = verify_plane_ordinal_binding(bound, ordinal);
        assert!(
            result.is_err(),
            "accepted reencoded ordinal binding forgery {mutation}"
        );
        assert!(format!("{:#}", result.unwrap_err()).contains("logical_plane_ordinal"));
    }
}

#[test]
fn persisted_plane_bindings_reject_each_typed_rule_by_its_exact_reason() {
    use fabric_verilog::specification::{BoundQuantity, Quantity, Scalar, Unit};
    use std::sync::Arc;
    let dir = project();
    let pristine = crate::phys::build(&dir.path().join("design.v")).unwrap();
    fs::remove_dir_all(dir.path()).unwrap();
    pristine.assert_round_trip();
    let ordinal_fact = |declared: Scalar, bound: Option<u64>| {
        (
            Quantity {
                value: declared,
                unit: Unit::Ordinal,
            },
            BoundQuantity {
                value: bound,
                unit: Unit::Ordinal,
            },
        )
    };
    // (path, declaration, binding, projected ordinal, exact rejection reason)
    let cases = [
        (
            "leaf_scope/omega",
            ordinal_fact(Scalar::Literal { literal: 0 }, Some(3)),
            Some(3),
            "binding differs from literal declaration",
        ),
        (
            "leaf_scope/omega",
            ordinal_fact(
                Scalar::Parameter {
                    parameter: "IDENTITY".into(),
                },
                None,
            ),
            None,
            "parameter declaration lacks a known binding",
        ),
        (
            "leaf_scope/omega",
            ordinal_fact(
                Scalar::Parameter {
                    parameter: "IDENTITY".into(),
                },
                Some(u64::from(u32::MAX) + 1),
            ),
            Some(0),
            "exceeds native u32 range",
        ),
        (
            "leaf_scope",
            ordinal_fact(Scalar::Literal { literal: 1 }, Some(1)),
            None,
            "requires a plane specification",
        ),
    ];
    for (path, (declaration, binding), projected, reason) in cases {
        let mut bound_arc = Arc::clone(&pristine.components[path]);
        let bound = Arc::make_mut(&mut bound_arc);
        bound.specification.facts.logical_plane_ordinal = Some(declaration);
        bound.facts.insert("logical_plane_ordinal".into(), binding);
        let error = verify_plane_ordinal_binding(bound, projected).unwrap_err();
        let message = format!("{error:#}");
        assert!(
            message.contains("logical_plane_ordinal") && message.contains(reason),
            "{path}: expected '{reason}', got {message}"
        );
    }
}
