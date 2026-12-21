//! Independent persisted-binding mutation helpers. Reidentify valid mutations so
//! semantic tests exercise native admission rather than only digest rejection.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub fn binding_id(specification: &Value, binding: &Value) -> String {
    let mut hash = Sha256::new();
    hash.update(b"computwin.complete-binding.v1\0");
    hash.update(serde_json::to_vec(&json!([specification, binding])).unwrap());
    format!("sha256:{:x}", hash.finalize())
}

pub fn binding_mut<'a>(value: &'a mut Value, path: &str) -> &'a mut Value {
    let id = value["components"][path].as_str().unwrap().to_owned();
    value["component_bindings"]
        .as_object_mut()
        .unwrap()
        .get_mut(&id)
        .unwrap()
}

/// Reidentify every binding, including references, after an intentional mutation.
/// The unchanged original inventory and source remain available to native checks.
pub fn reidentify(value: &mut Value) {
    let old = value["component_bindings"].as_object().unwrap().clone();
    let mut replacements = std::collections::BTreeMap::new();
    let mut bindings = serde_json::Map::new();
    for (id, binding) in old {
        let specification =
            &value["component_specifications"][binding["specification_id"].as_str().unwrap()];
        let replacement = binding_id(specification, &binding);
        replacements.insert(id, replacement.clone());
        assert!(
            bindings.insert(replacement, binding).is_none(),
            "test mutation unexpectedly merged bindings"
        );
    }
    for reference in value["components"].as_object_mut().unwrap().values_mut() {
        *reference = json!(replacements[reference.as_str().unwrap()]);
    }
    value["component_bindings"] = Value::Object(bindings);
}
