//! CPU cache instances reference the selected, owner-local CPU population.
use fabric_design::specification::SpecificationRegistry;
use serde_json::{json, Value};

fn bind(caches: Value) -> Result<Value, String> {
    let spec = json!({
        "format": "computwin.specifications.v1",
        "components": [{"id":"host","revision":"1","kind":"computer",
            "source":{"title":"fixture","reference":"test","revision":"1"},
            "numa":{"sockets":[{"id":"s"}], "domains":[{"id":"n","socket_id":"s",
                    "cpu":[{"path":["a"]},{"path":["b"]}]}], "caches":caches}}]
    });
    let registry = SpecificationRegistry::from_json(&spec.to_string()).map_err(|e| e.0)?;
    let bound = registry
        .bind("host", &Default::default(), &Default::default())
        .map_err(|e| e.0)?;
    Ok(serde_json::to_value(bound.specification).unwrap()["numa"]["caches"].clone())
}

#[test]
fn owner_stores_one_shared_instance_with_optional_geometry() {
    let cache = json!({"id":"one","kind":"unified","level":3,"cpu":[["a"],["b"]],"line_bytes":64});
    let result = bind(json!([cache])).unwrap();
    assert_eq!(result[0]["cpu"], cache["cpu"]);
    assert_eq!(result[0]["line_bytes"], 64);
    assert!(result[0]["capacity_bytes"].is_null());
    for members in [json!([]), json!([["absent"]]), json!([["a"], ["a"]])] {
        let mut bad = cache.clone();
        bad["cpu"] = members;
        assert!(bind(json!([bad])).is_err());
    }
    assert!(bind(json!([cache, cache])).is_err());
    assert!(bind(json!([])).unwrap().is_null());
}
