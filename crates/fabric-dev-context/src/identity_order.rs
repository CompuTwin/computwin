//! The order of entity identities in a listing (v1 contract, RT-ARCH-1040): the entity kind
//! first, then the identity's address fields in natural path order
//! (`fabric_model::path_order::compare_paths`), then the canonical identity's UTF-8 bytes, so the
//! order is total. A depth-first walk of a term model's cells yields this order without sorting.
//!
//! The same order is written in `packages/contracts/src/page_order.ts`,
//! `scripts/development_contract_semantics.py` and `contract_semantics.rs`; they agree on the
//! fixtures of `contracts/development/v1`.

use fabric_model::path_order::compare_paths;
use serde_json::Value;
use std::cmp::Ordering;

/// The identity fields of each kind, in the order they are compared.
fn fields(kind: &str) -> &'static [&'static str] {
    match kind {
        "panel_port" => &["panel_path", "bank", "path"],
        "fabric_port" => &["device_path", "bank", "path"],
        "internal_component" => &["owner_path", "component_id"],
        "internal_port" => &["owner_path", "component_id", "port"],
        "cable" | "service_resource" => &["id"],
        "reachability_domain" => &["name"],
        _ => &["path"],
    }
}

fn text<'a>(value: &'a Value, name: &str) -> &'a str {
    value.get(name).and_then(Value::as_str).unwrap_or("")
}

/// Compare two canonical entity identities (the JSON text of `entity_key`).
pub fn compare_identities(a: &str, b: &str) -> Ordering {
    let parse = |s: &str| serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
    let (x, y) = (parse(a), parse(b));
    let kx = text(&x, "kind");
    let ky = text(&y, "kind");
    kx.as_bytes()
        .cmp(ky.as_bytes())
        .then_with(|| {
            if kx != "service_resource" {
                return Ordering::Equal;
            }
            // Fabric scope before internal scope, then the owner.
            text(&x["scope"], "kind")
                .cmp(text(&y["scope"], "kind"))
                .then_with(|| {
                    compare_paths(
                        text(&x["scope"], "owner_path"),
                        text(&y["scope"], "owner_path"),
                    )
                })
        })
        .then_with(|| {
            fields(kx).iter().fold(Ordering::Equal, |order, name| {
                order.then_with(|| compare_paths(text(&x, name), text(&y, name)))
            })
        })
        .then_with(|| a.as_bytes().cmp(b.as_bytes()))
}

/// Compare two JSON values of a relation identity: strings in natural path order, objects field by
/// field in sorted field order, anything else by its canonical text.
fn compare_values(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::String(x), Value::String(y)) => compare_paths(x, y),
        (Value::Object(x), Value::Object(y)) => {
            let mut left: Vec<_> = x.iter().collect();
            let mut right: Vec<_> = y.iter().collect();
            left.sort_by_key(|(name, _)| *name);
            right.sort_by_key(|(name, _)| *name);
            for (p, q) in left.iter().zip(&right) {
                let order =
                    p.0.as_bytes()
                        .cmp(q.0.as_bytes())
                        .then_with(|| compare_values(p.1, q.1));
                if order.is_ne() {
                    return order;
                }
            }
            left.len().cmp(&right.len())
        }
        _ => a.to_string().cmp(&b.to_string()),
    }
}

/// Compare two canonical relation identities (the JSON text of `relation_identity`): field by
/// field in sorted field order, each string in natural path order (so `link[2]` precedes
/// `link[10]`), then the canonical text's UTF-8 bytes, so the order is total.
pub fn compare_relations(a: &str, b: &str) -> Ordering {
    let parse = |s: &str| serde_json::from_str::<Value>(s).unwrap_or(Value::Null);
    compare_values(&parse(a), &parse(b)).then_with(|| a.as_bytes().cmp(b.as_bytes()))
}

/// A canonical relation identity ordered by [`compare_relations`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelationKey(pub String);

impl Ord for RelationKey {
    fn cmp(&self, other: &Self) -> Ordering {
        compare_relations(&self.0, &other.0)
    }
}

impl PartialOrd for RelationKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// A canonical entity identity ordered by [`compare_identities`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EntityKey(pub String);

impl Ord for EntityKey {
    fn cmp(&self, other: &Self) -> Ordering {
        compare_identities(&self.0, &other.0)
    }
}

impl PartialOrd for EntityKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(path: &str) -> String {
        format!(r#"{{"kind":"device","path":"{path}"}}"#)
    }

    #[test]
    fn natural_order_puts_index_2_before_index_10_and_kind_first() {
        let rack = r#"{"kind":"rack","path":"r1"}"#;
        assert_eq!(
            compare_identities(&device("rack[2]"), &device("rack[10]")),
            Ordering::Less
        );
        assert_eq!(
            compare_identities(&device("a/b"), &device("a")),
            Ordering::Greater
        );
        assert_eq!(compare_identities(&device("z"), rack), Ordering::Less);
        assert_eq!(compare_identities(rack, rack), Ordering::Equal);
    }
}
