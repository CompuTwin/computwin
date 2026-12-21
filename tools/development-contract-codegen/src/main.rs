//! Generate Rust shapes from the locally bundled contract schema.

use std::{env, fs, io};
use typify::{TypeSpace, TypeSpaceSettings};

fn merge_object_branch(base: &serde_json::Value, branch: &serde_json::Value) -> serde_json::Value {
    let mut result = base.clone();
    let result = result.as_object_mut().unwrap();
    for (key, value) in branch.as_object().expect("object oneOf branch") {
        match key.as_str() {
            "properties" => {
                let properties = result
                    .entry(key.clone())
                    .or_insert_with(|| serde_json::json!({}));
                for (name, property) in value.as_object().unwrap() {
                    let previous = properties
                        .get(name)
                        .cloned()
                        .unwrap_or_else(|| serde_json::json!({}));
                    let merged = match (previous, property) {
                        (
                            serde_json::Value::Object(mut parent),
                            serde_json::Value::Object(child),
                        ) => {
                            parent.extend(child.clone());
                            serde_json::Value::Object(parent)
                        }
                        (_, child) => child.clone(),
                    };
                    properties
                        .as_object_mut()
                        .unwrap()
                        .insert(name.clone(), merged);
                }
            }
            "required" => {
                let required = result
                    .entry(key.clone())
                    .or_insert_with(|| serde_json::json!([]));
                for name in value.as_array().unwrap() {
                    if !required.as_array().unwrap().contains(name) {
                        required.as_array_mut().unwrap().push(name.clone());
                    }
                }
            }
            _ => {
                result.insert(key.clone(), value.clone());
            }
        }
    }
    serde_json::Value::Object(result.clone())
}

fn preserve_output_fields(value: &mut serde_json::Value) {
    // Distribute object constraints before Typify's union conversion. Directly
    // feeding properties+oneOf makes Source's intent/materialized variants
    // uninhabited in Typify 0.8; independent corpus round trips catch that loss.
    if value.get("properties").is_some() && value.get("oneOf").is_some() {
        let mut base = value.clone();
        let object = base.as_object_mut().unwrap();
        let branches = object.remove("oneOf").unwrap();
        let title = object.remove("title");
        let expanded: Vec<_> = branches
            .as_array()
            .unwrap()
            .iter()
            .map(|branch| merge_object_branch(&base, branch))
            .collect();
        *value = serde_json::json!({"oneOf": expanded});
        if let Some(title) = title {
            value.as_object_mut().unwrap().insert("title".into(), title);
        }
    }
    match value {
        serde_json::Value::Array(items) => items.iter_mut().for_each(preserve_output_fields),
        serde_json::Value::Object(object) => {
            // Draft-07 const has the same value semantics as a singleton enum.
            // Typify needs the latter and an explicit scalar type to retain
            // discriminants instead of emitting opaque serde_json::Value tags.
            if let Some(value) = object.remove("const") {
                object.insert("enum".into(), serde_json::Value::Array(vec![value]));
            }
            if !object.contains_key("type") {
                if let Some(serde_json::Value::Array(values)) = object.get("enum") {
                    let kind = if values.iter().all(serde_json::Value::is_string) {
                        Some("string")
                    } else if values.iter().all(|v| v.is_i64() || v.is_u64()) {
                        Some("integer")
                    } else if values.iter().all(serde_json::Value::is_number) {
                        Some("number")
                    } else if values.iter().all(serde_json::Value::is_boolean) {
                        Some("boolean")
                    } else {
                        None
                    };
                    if let Some(kind) = kind {
                        object.insert("type".into(), kind.into());
                    }
                }
            }
            // These constrain values, including conditional required fields.
            // They belong to the authoritative runtime validator. Typify 0.8
            // cannot represent them; this projection is only a shape model.
            for key in [
                "if",
                "then",
                "else",
                "not",
                "dependentRequired",
                "propertyNames",
            ] {
                object.remove(key);
            }
            if object.get("additionalProperties") == Some(&serde_json::Value::Bool(true)) {
                // An empty schema has the same JSON Schema meaning as true.
                // Typify emits a flattened map for it, retaining output additions.
                object.insert("additionalProperties".into(), serde_json::json!({}));
            }
            object.values_mut().for_each(preserve_output_fields);
        }
        _ => {}
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args().skip(1);
    let input = args.next().ok_or("expected input schema path")?;
    let output = args.next().ok_or("expected output Rust path")?;
    if args.next().is_some() {
        return Err("unexpected extra arguments".into());
    }
    let mut schema: serde_json::Value = serde_json::from_slice(&fs::read(input)?)?;
    preserve_output_fields(&mut schema);
    let schema: schemars::schema::RootSchema = serde_json::from_value(schema)?;
    let settings = TypeSpaceSettings::default();
    let mut types = TypeSpace::new(&settings);
    types.add_ref_types(schema.definitions)?;
    fs::write(output, types.to_stream().to_string()).map_err(io::Error::from)?;
    Ok(())
}
