//! Lower accepted inventory to editable structural Verilog. Unsupported facts
//! remain in the import record. A partial cable is evidence, never a wire.
use super::{
    dump,
    review::{Object, Objects},
    Files, RECORD,
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn symbol(key: &str) -> String {
    use std::fmt::Write;
    let mut ident = String::from("i_");
    for byte in key.bytes() {
        if byte.is_ascii_alphanumeric() {
            ident.push(byte as char);
        } else {
            write!(&mut ident, "_{byte:02x}").unwrap();
        }
    }
    ident
}

pub(super) fn endpoints(obj: &Object) -> Result<[&str; 2]> {
    let ports = obj
        .fields
        .get("endpoints")
        .and_then(Value::as_array)
        .context("missing cable endpoints")?;
    ensure!(ports.len() == 2, "expected two cable endpoints");
    Ok([
        ports[0].as_str().context("invalid port")?,
        ports[1].as_str().context("invalid port")?,
    ])
}
pub(super) fn missing(obj: &Object, objects: &Objects) -> Result<Vec<String>> {
    let mut gaps = Vec::new();
    for field in [
        "connector",
        "medium",
        "positions",
        "protocol",
        "supported_bps",
    ] {
        if !obj.fields.contains_key(field) {
            gaps.push(field.into());
        }
    }
    for id in endpoints(obj)? {
        if let Some(port) = objects.get(id) {
            for field in ["connector", "protocol", "supported_bps"] {
                if !port.fields.contains_key(field) {
                    gaps.push(format!("{id}.{field}"));
                }
            }
        }
    }
    Ok(gaps)
}

pub(super) fn gaps(objects: &Objects) -> Result<Value> {
    let mut peers = BTreeSet::new();
    for obj in objects.values().filter(|o| o.kind == "cables") {
        peers.extend(endpoints(obj)?);
    }
    let mut result = json!({});
    for (key, obj) in objects {
        let mut unknown = Vec::new();
        match obj.kind.as_str() {
            "interfaces" => {
                for name in ["supported_bps", "negotiated_bps", "transceiver"] {
                    if !obj.fields.contains_key(name) {
                        unknown.push(name.to_owned());
                    }
                }
                if !peers.contains(key.as_str()) {
                    unknown.extend(["cable".to_owned(), "far_end_port".to_owned()]);
                }
            }
            "cables" => {
                unknown = missing(obj, objects)?;
                if !obj.fields.contains_key("length_mm") {
                    unknown.push("length_mm".to_owned());
                }
            }
            _ => continue,
        }
        if !unknown.is_empty() {
            let observations: BTreeSet<_> = obj
                .evidence
                .values()
                .flatten()
                .map(|e| {
                    format!(
                        "{} {}",
                        e["id"].as_str().unwrap_or_default(),
                        e["provenance"].as_str().unwrap_or_default()
                    )
                })
                .collect();
            result[key] = json!({"unknown":unknown,"observations":observations});
        }
    }
    Ok(result)
}

fn modes(port: &Object, prefix: &str) -> Vec<Value> {
    let Some(protocol) = port.fields.get("protocol") else {
        return Vec::new();
    };
    port.fields.get("supported_bps").and_then(Value::as_array).into_iter().flatten()
        .map(|rate|json!({"id":format!("{prefix}rate{rate}"),"protocol":protocol,"rate_bps":{"literal":rate}})).collect()
}

pub(super) fn render(objects: &Objects) -> Result<Files> {
    let mut ports = BTreeMap::<&str, Vec<&str>>::new();
    let mut occupied = BTreeSet::new();
    let mut connected = BTreeSet::new();
    for (key, obj) in objects {
        if obj.kind == "interfaces" {
            let host = obj
                .fields
                .get("host")
                .and_then(Value::as_str)
                .context("missing interface host")?;
            ensure!(
                objects.get(host).is_some_and(|o| o.kind == "hosts"),
                "{key}: select its host too"
            );
            ports.entry(host).or_default().push(key);
        } else if obj.kind == "cables" {
            let ready = missing(obj, objects)?.is_empty();
            for port in endpoints(obj)? {
                ensure!(
                    objects.get(port).is_some_and(|o| o.kind == "interfaces"),
                    "{key}: select endpoint {port} too"
                );
                ensure!(
                    occupied.insert(port),
                    "{port}: two accepted cable endpoints"
                );
                if ready {
                    connected.insert(port);
                }
            }
        }
    }
    let mut components = Vec::new();
    let mut modules = Vec::new();
    let mut instances = Vec::new();
    let mut wires = Vec::new();
    for (key, obj) in objects {
        let ident = symbol(key);
        let id = format!("inventory.{ident}");
        let mut spec = json!({"id":id,"revision":"1","source":{"title":"Accepted inventory observation",
            "reference":format!("{RECORD}#{key}"),"revision":"1"}});
        let mut pins = Vec::new();
        let mut definitions = Vec::new();
        let mut terminals = Vec::new();
        let mut bindings = Vec::new();
        if obj.kind == "hosts" {
            spec["kind"] = json!("computer");
            for &port in ports.get(key.as_str()).into_iter().flatten() {
                let pin = symbol(port);
                let pf = &objects[port];
                let pm = modes(pf, &format!("{pin}_"));
                let mut terminal = json!({"id":pin,"logical_index":terminals.len(),
                    "modes":pm.iter().map(|m| &m["id"]).collect::<Vec<_>>()});
                if let Some(c) = pf.fields.get("connector") {
                    terminal["connector"] = c.clone();
                }
                terminals.push(terminal);
                definitions.extend(pm);
                let net = if connected.contains(port) {
                    format!("w_{pin}")
                } else {
                    String::new()
                };
                bindings.push(format!(".{pin}({net})"));
                pins.push(pin);
            }
        } else if obj.kind == "cables" && missing(obj, objects)?.is_empty() {
            spec["kind"] = json!("cable");
            let fields = &obj.fields;
            spec["cable"] =
                json!({"medium":fields["medium"],"positions":{"literal":fields["positions"]}});
            let length = match fields.get("length_mm") {
                Some(n) => json!({"literal":n}),
                None => json!({"unknown":"Accepted inventory gives no measured length"}),
            };
            spec["facts"] = json!({"length":{"value":length,"unit":"millimeters"}});
            definitions = modes(obj, "");
            let names: Vec<_> = definitions.iter().map(|m| &m["id"]).collect();
            for (pin, port) in ["a", "b"].into_iter().zip(endpoints(obj)?) {
                pins.push(pin.into());
                terminals.push(json!({"id":pin,"modes":names,"connector":fields["connector"]}));
                let net = format!("w_{}", symbol(port));
                wires.push(format!("  wire {net};"));
                bindings.push(format!(".{pin}({net})"));
            }
        } else {
            continue;
        }
        let interfaces:Map<_,_>=pins.iter().map(|p|(p.clone(),
            json!({"direction":"inout","granularity":"link","binding":{"kind":"fixed","terminals":[p]}}))).collect();
        spec["interfaces"] = Value::Object(interfaces);
        spec["terminals"] = Value::Array(terminals);
        spec["modes"] = Value::Array(definitions);
        components.push(spec);
        let args = pins
            .iter()
            .map(|p| format!("inout wire {p}"))
            .collect::<Vec<_>>()
            .join(", ");
        modules.push(format!(
            "(* blackbox, rt_spec=\"{id}\" *) module m_{ident}({args}); endmodule"
        ));
        instances.push(format!("  m_{ident} {ident}({});", bindings.join(", ")));
    }
    modules.push("module design;".into());
    modules.extend(wires);
    modules.extend(instances);
    modules.push("endmodule\n".into());
    let manifest = json!({"format":"computwin.design.v1","top":"design","sources":["design.v"],
        "specifications":["specifications.json"],"constraints":["constraints.tcl"]});
    Ok(Files::from([
        ("design.v".into(), modules.join("\n")),
        (
            "specifications.json".into(),
            dump(&json!({"format":"computwin.specifications.v1","components":components})),
        ),
        ("design.json".into(), dump(&manifest)),
        (
            "constraints.tcl".into(),
            "# Editable project constraints\n".into(),
        ),
    ]))
}
