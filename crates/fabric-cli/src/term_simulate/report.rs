//! A complete JSON document is published only after all requested cuts succeed.
use super::{
    vertex::Selector, CutOutput, DeviceImpact, LocalGraphs, Removed, Result, RoutingPolicy,
    StoredModel,
};
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn survivors(impact: Option<DeviceImpact>) -> Value {
    let (devices, complete, witnessed, expected) = match impact {
        Some(DeviceImpact::Complete(devices)) => (devices, true, None, None),
        Some(DeviceImpact::Partial {
            devices,
            witnessed,
            expected,
        }) => (
            devices,
            false,
            Some(witnessed.to_string()),
            Some(expected.to_string()),
        ),
        None => {
            return json!({ "complete": false, "cut_off": null, "degraded": null,
            "reason": "No complete physical endpoint mapping for this cut" })
        }
    };
    let degraded: BTreeMap<_, _> = devices
        .degraded
        .into_iter()
        .map(|(owner, (lost, kept))| (owner, json!({"lost": lost, "retained": kept})))
        .collect();
    json!({
        "complete": complete, "cut_off": devices.cut_off, "degraded": degraded,
        "witnessed_lost_members": witnessed, "expected_lost_members": expected
    })
}

pub(super) fn scenario(
    stored: &StoredModel,
    graphs: &LocalGraphs,
    output: &CutOutput<'_>,
    impact: Option<DeviceImpact>,
    removed: &Removed,
    routing: RoutingPolicy,
    lost: u128,
    failed_pairs: u128,
) -> Result<Value> {
    // A scope counts physical owners, including internal components. The
    // directly failed parts are the whole devices used by the impact report.
    let selector = Selector::new(graphs, &stored.model)?;
    let kind = |name: &str| selector.owner_kind(name).unwrap_or("unknown");
    let mut scopes = Vec::new();
    let (action, paths, failed, cables): (_, Vec<&str>, &[String], &[String]) = match output {
        CutOutput::Cables { names } => (
            "cable",
            names.iter().map(String::as_str).collect(),
            &[],
            *names,
        ),
        CutOutput::Vertex { name, failed_parts } => ("vertex", vec![*name], *failed_parts, &[]),
        CutOutput::Switches(names) => (
            "scope",
            names.iter().map(String::as_str).collect(),
            *names,
            &[],
        ),
        CutOutput::Scopes {
            units,
            failed_parts,
            cable_names,
            ..
        } => {
            for unit in units {
                let mut by_kind = BTreeMap::<_, Vec<_>>::new();
                for path in &unit.owners {
                    by_kind.entry(kind(path)).or_default().push(path);
                }
                scopes.push(json!({
                    "path": unit.name, "owners_by_kind": by_kind, "owner_count": unit.owners.len(),
                    "passive_part_count": unit.passive_parts, "cable_count": unit.cables
                }));
            }
            (
                "scope",
                units.iter().map(|unit| unit.name).collect(),
                failed_parts,
                cable_names,
            )
        }
    };
    let parts: Vec<_> = failed
        .iter()
        .map(|p| json!({"path": p, "kind": kind(p)}))
        .collect();
    // Decimal strings preserve the full u128 counts in JavaScript clients.
    Ok(json!({
        "action": action, "paths": paths, "routing": routing.name(),
        "scopes": scopes, "failed_parts": parts, "failed_cables": cables,
        "failed_supplied_members": removed.supplied_members,
        "survivors": survivors(impact), "lost_required_pairs": lost.to_string(),
        "failed_endpoint_pairs": failed_pairs.to_string()
    }))
}
