//! RT-ARCH-740 and RT-ARCH-744 box: every medium, protocol, port bank, terminal mode and component
//! role the native model gained is served by query contract v1, shown by querying small in-repo
//! designs through the sealed physical snapshot session. Every entity is inspected and every
//! relation is read; each result is converted through the contract's own decoder, so a value
//! outside v1 (a medium, bank or role it does not name) fails here instead of reaching an agent.
use crate::support;
use fabric_dev_context::target_session::TargetSession;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Small in-repo designs that between them use every medium, protocol, port bank and component
/// role of the native model; each is swept entirely (see the inventory in RT-ARCH-740).
const DESIGNS: &[&str] = &[
    "tests/fixtures/verilog/serial-bus/design.v",
    "tests/fixtures/verilog/cord-ends/design.v",
    "tests/fixtures/verilog/switch-tier-instances/design.v",
    "examples/designs/rack-to-chip/design.v",
    "examples/designs/site-to-die/design.v",
];

const ALL_KINDS: &[&str] = &[
    "device",
    "fabric_port",
    "internal_component",
    "internal_port",
    "cable",
    "service_resource",
    "panel",
    "panel_port",
    "rack_equipment",
    "rack",
    "reachability_domain",
];

/// What one design's full query surface served.
#[derive(Default, Debug)]
struct Served {
    entities: usize,
    relations: usize,
    kinds: BTreeSet<String>,
    relation_kinds: BTreeSet<String>,
    media: BTreeSet<String>,
    banks: BTreeSet<String>,
    component_kinds: BTreeSet<String>,
    node_kinds: BTreeSet<String>,
    equipment_roles: BTreeSet<String>,
    connectors: BTreeSet<String>,
    protocols: BTreeSet<String>,
    values: BTreeSet<String>,
    properties: BTreeSet<String>,
}

fn walk(value: &Value, served: &mut Served) {
    match value {
        Value::Object(map) => {
            for (key, inner) in map {
                let text = inner
                    .as_str()
                    .or_else(|| inner.get("value").and_then(Value::as_str));
                if let Some(text) = text {
                    let set = match key.as_str() {
                        "medium" => Some(&mut served.media),
                        "bank" => Some(&mut served.banks),
                        "component_kind" => Some(&mut served.component_kinds),
                        "node_kind" => Some(&mut served.node_kinds),
                        "equipment_role" => Some(&mut served.equipment_roles),
                        "connector" | "connector_type" => Some(&mut served.connectors),
                        "protocol" => Some(&mut served.protocols),
                        _ => None,
                    };
                    if let Some(set) = set {
                        set.insert(text.into());
                    }
                    served.values.insert(format!("{key}={text}"));
                }
                walk(inner, served);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| walk(item, served)),
        _ => {}
    }
}

struct Opened {
    _dir: tempfile::TempDir,
    session: TargetSession,
}

fn open(design: &str) -> Opened {
    let dir = tempfile::tempdir().unwrap();
    let model = support::compile_project(&support::workspace().join(design), dir.path());
    let session = support::open_target(&model);
    Opened { _dir: dir, session }
}

fn inspect(opened: &Opened, reference: Value) -> Value {
    support::session_inspect(&opened.session, reference)
}

fn serve(design: &str) -> Served {
    let opened = open(design);
    let mut served = Served::default();
    let entities = support::session_list_all(&opened.session, ALL_KINDS, json!({}));
    for item in entities {
        let reference = item["entity"].clone();
        let detail =
            support::session_query(&opened.session, "inspect", json!({"entity": reference}))
                .unwrap_or_else(|error| panic!("{design}: inspect {reference}: {error}"))["detail"]
                .clone();
        let kind = detail["entity"]["kind"].as_str().unwrap().to_string();
        served.kinds.insert(kind.clone());
        if let Some(properties) = detail["properties"].as_object() {
            for name in properties.keys() {
                served.properties.insert(format!("{kind}.{name}"));
            }
        }
        let wanted: &[&str] = match kind.as_str() {
            "fabric_port" | "internal_port" => &["connector", "modes"],
            "cable" => &["connector_a", "connector_b"],
            _ => &[],
        };
        for name in wanted {
            assert!(
                detail["properties"].get(name).is_some(),
                "{design}: {kind} {:?} serves no `{name}` property",
                detail["entity"]
            );
        }
        walk(&detail, &mut served);
        served.entities += 1;
    }
    for relation in support::session_export_records(&opened.session, &["relation"]) {
        served
            .relation_kinds
            .insert(relation["kind"].as_str().unwrap().into());
        walk(&relation, &mut served);
        served.relations += 1;
    }
    served
}

fn known(detail: &Value, name: &str) -> Value {
    let property = &detail["properties"][name];
    assert_eq!(property["state"], "known", "{name}: {property}");
    property["value"].clone()
}

/// RT-ARCH-744 protocols and RT-ARCH-740/974 connectors: a terminal serves its connector and its
/// modes (name and protocol, as the specification states them), a cable serves the connector of
/// each end, under open identifiers.
#[test]
fn a_serial_bus_serves_its_protocols_and_connectors() {
    let opened = open("tests/fixtures/verilog/serial-bus/design.v");
    for (terminal, connector, protocol) in [
        ("uart", "Jst3", "uart"),
        ("i2c", "Jst4", "i2c"),
        ("spi", "Jst4", "spi"),
        ("i2s", "Jst4", "i2s"),
        ("sd", "Jst4", "sd"),
    ] {
        let port = inspect(
            &opened,
            json!({"kind":"fabric_port","device_path":"a","bank":"ports","path":format!("a/t_{terminal}")}),
        );
        assert_eq!(known(&port, "connector"), json!(connector));
        assert_eq!(
            known(&port, "modes"),
            json!([{"name":protocol,"protocol":protocol}])
        );
    }
    let internal = inspect(
        &opened,
        json!({"kind":"internal_port","owner_path":"b","component_id":"k","port":"t_uart"}),
    );
    assert_eq!(known(&internal, "connector"), json!("Jst3"));
    assert_eq!(
        known(&internal, "modes"),
        json!([{"name":"uart","protocol":"uart"}])
    );
    let cable = inspect(&opened, json!({"kind":"cable","id":"c0"}));
    assert_eq!(known(&cable, "connector_a"), json!("Jst3"));
    assert_eq!(known(&cable, "connector_b"), json!("Jst3"));
}

/// RT-ARCH-974: a cord's two ends state their own connectors.
#[test]
fn a_cord_serves_the_connector_of_each_end() {
    let opened = open("tests/fixtures/verilog/cord-ends/design.v");
    let cable = inspect(&opened, json!({"kind":"cable","id":"c"}));
    assert_eq!(known(&cable, "connector_a"), json!("UsbPlug"));
    assert_eq!(known(&cable, "connector_b"), json!("UsbReceptacle"));
}

/// The details of every internal component of `kind` in `design`.
fn components_of_kind(design: &str, kind: &str) -> Vec<Value> {
    let opened = open(design);
    support::session_list_all(&opened.session, &["internal_component"], json!({}))
        .into_iter()
        .map(|row| inspect(&opened, row["entity"].clone()))
        .filter(|detail| detail["properties"]["component_kind"]["value"] == kind)
        .collect()
}

/// RT-ARCH-802: a part that forwards says so (`logical_forwarding`), whatever its kind.
#[test]
fn a_forwarding_part_serves_its_forwarding() {
    for (design, kind) in [
        ("examples/designs/rack-to-chip/design.v", "pcie_switch"),
        ("examples/designs/site-to-die/design.v", "connector_cage"),
    ] {
        let parts = components_of_kind(design, kind);
        assert!(!parts.is_empty(), "{design} has a {kind}");
        for part in parts {
            assert_eq!(
                known(&part, "logical_forwarding"),
                json!("all_ports"),
                "{design} {kind}"
            );
        }
    }
}

#[test]
fn every_design_is_served_whole() {
    let mut all = Served::default();
    for design in DESIGNS {
        let served = serve(design);
        assert!(served.entities > 0 && served.relations > 0, "{design}");
        all.media.extend(served.media);
        all.protocols.extend(served.protocols);
        all.connectors.extend(served.connectors);
        all.banks.extend(served.banks);
        all.relation_kinds.extend(served.relation_kinds);
        all.kinds.extend(served.kinds);
    }
    for medium in ["fiber", "copper"] {
        assert!(all.media.contains(medium), "cable medium {medium}");
    }
    for protocol in [
        "uart",
        "i2c",
        "spi",
        "i2s",
        "sd",
        "jtag",
        "usb",
        "power",
        "electrical",
        "ethernet",
        "pcie",
        "ddr",
        "cpu_interconnect",
    ] {
        assert!(all.protocols.contains(protocol), "protocol {protocol}");
    }
    for connector in [
        "Jst3",
        "Jst4",
        "UsbPlug",
        "UsbReceptacle",
        "IecC13",
        "IecC14",
        "LcDuplex",
    ] {
        assert!(all.connectors.contains(connector), "connector {connector}");
    }
    assert!(all.banks.contains("ports"));
    for kind in [
        "physical_cable",
        "fabric_link",
        "fabric_binding",
        "internal_link",
    ] {
        assert!(all.relation_kinds.contains(kind), "relation {kind}");
    }
    assert!(all.kinds.contains("reachability_domain"));
}
