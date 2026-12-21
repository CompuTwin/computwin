//! RT-ARCH-764: persisted fabric-design enums reject keys their variant does
//! not declare. Plain serde ignores unknown struct-variant keys without
//! `deny_unknown_fields`, and drains every key of an internally tagged unit
//! variant, so payload-free variants are empty struct variants.
use fabric_design::constraints::ConstraintValue;
use fabric_design::hierarchy::HierarchyOrderProvenance;
use fabric_design::identity::PathSegment;
use serde_json::{json, Value};

fn rejects<T: serde::de::DeserializeOwned>(value: Value) {
    assert!(
        serde_json::from_value::<T>(value.clone()).is_err(),
        "accepted {value}"
    );
}

fn accepts<T: serde::de::DeserializeOwned + serde::Serialize>(value: Value) {
    let decoded: T =
        serde_json::from_value(value.clone()).unwrap_or_else(|error| panic!("{value}: {error}"));
    assert_eq!(serde_json::to_value(decoded).unwrap(), value);
}

#[test]
fn persisted_design_enums_reject_unknown_variant_keys() {
    for value in [
        json!({"kind": "instance", "name": "a"}),
        json!({"kind": "generate", "name": "g", "index": 3}),
    ] {
        accepts::<PathSegment>(value.clone());
        let mut extra = value;
        extra["extra"] = json!(1);
        rejects::<PathSegment>(extra);
    }
    for value in [
        json!({"numerator": 1, "denominator": 2}),
        json!({"coordinates": [1, 2, 3]}),
        json!({"pins": ["p"]}),
        json!({"cells": ["c"]}),
    ] {
        accepts::<ConstraintValue>(value.clone());
        let mut extra = value;
        extra["extra"] = json!(1);
        rejects::<ConstraintValue>(extra);
    }
    accepts::<HierarchyOrderProvenance>(json!({"kind": "selected"}));
    rejects::<HierarchyOrderProvenance>(json!({"kind": "selected", "extra": 1}));
    assert_eq!(
        serde_json::to_value(HierarchyOrderProvenance::Selected {}).unwrap(),
        json!({"kind": "selected"})
    );
}
