#![cfg(feature = "verilog")]
//! RT-ARCH-741 / RT-ARCH-799: who may own a link and what may end a cable.
//!
//! Three rejections were unpinned before this change: an internal component with no computer or
//! switch above it, a link whose ends sit under different computers or switches, and a cable that
//! ends at anything but a computer, switch or panel terminal. They are pinned here, and the tests
//! that follow show the rules that replaced them. The fixtures are illustrative parts, not vendor
//! facts. Each test states the rule it pins.
use fabric_model::internal_topology::ComponentKind as Kind;
use serde_json::{json, Value};
use std::fs;

fn source() -> Value {
    json!({"title": "Illustrative ownership fixture", "reference": "fixture", "revision": "1"})
}

fn interface(terminal: &str) -> Value {
    json!({"direction": "inout", "granularity": "link",
           "binding": {"kind": "fixed", "terminals": [terminal]}, "required": true})
}

fn electrical() -> Value {
    json!([{"id": "e", "protocol": "electrical"}])
}

fn ethernet() -> Value {
    json!([{"id": "eth100", "protocol": "ethernet",
            "rate_bps": {"literal": 100_000_000_000u64}, "lanes": {"literal": 1}}])
}

fn rack_units() -> Value {
    json!({"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}})
}

/// A part with one electrical terminal `p` behind interface `p`.
fn part(id: &str, kind: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": kind, "source": source(),
           "interfaces": {"p": interface("p")},
           "terminals": [{"id": "p", "modes": ["e"]}],
           "modes": electrical(), "facts": {}})
}

/// A two-terminal electrical trace between terminals `a` and `b`.
fn trace(id: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": "internal_link", "source": source(),
           "interfaces": {"a": interface("a"), "b": interface("b")},
           "terminals": [{"id": "a", "modes": ["e"]}, {"id": "b", "modes": ["e"]}],
           "modes": electrical(), "facts": {},
           "internal_link": {"protocol": "electrical", "mode": "e",
                             "topology": "point_to_point", "bidirectional": true}})
}

/// A switch with one Ethernet terminal `t0` behind interface `q`.
fn switch(id: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": "switch", "switch_tier": "leaf",
           "source": source(), "interfaces": {"q": interface("t0")},
           "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth100"],
                          "connector": "LcDuplex"}],
           "modes": ethernet(), "facts": rack_units()})
}

/// A part that owns one Ethernet terminal `s0` and is neither a computer nor a switch.
fn endpoint_part(id: &str, kind: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": kind, "source": source(),
           "interfaces": {"q": interface("s0")},
           "terminals": [{"id": "s0", "modes": ["eth100"], "connector": "LcDuplex"}],
           "modes": ethernet(), "facts": {}})
}

fn fiber(id: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": "cable", "source": source(),
           "interfaces": {"a": interface("a"), "b": interface("b")},
           "terminals": [{"id": "a", "modes": ["eth100"], "connector": "LcDuplex"},
                         {"id": "b", "modes": ["eth100"], "connector": "LcDuplex"}],
           "modes": ethernet(),
           "cable": {"fiber_strands": {"literal": 2}, "medium": "fiber",
                     "positions": {"literal": 2}},
           "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}}})
}

#[derive(Debug)]
struct EndpointModel {
    #[allow(dead_code)]
    fabric: fabric_model::FabricDef,
}

fn compile(components: Vec<Value>, design: &str) -> anyhow::Result<EndpointModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let dir = tempfile::tempdir().unwrap();
    let specs = json!({"format": "computwin.specifications.v1", "components": components});
    fabric_verilog::specification::SpecificationRegistry::from_json(&specs.to_string())
        .expect("fixture specifications must load");
    fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();
    fs::write(dir.path().join("design.v"), design).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": ["devices.json"], "constraints": [],
               "parameters": {}, "parameter_domains": {}, "objectives": []})
        .to_string(),
    )
    .unwrap();
    let archive = tempfile::tempdir()?;
    physical::build_archive_with(
        &dir.path().join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    Ok(EndpointModel {
        fabric: stored.fabric()?,
    })
}

fn error_of(components: Vec<Value>, design: &str) -> String {
    match compile(components, design) {
        Ok(_) => panic!("the design must be rejected"),
        Err(error) => format!("{error:#}"),
    }
}

/// A switch whose only terminal `t0` is electrical, so a trace can join it to another part.
fn electrical_switch(id: &str) -> Value {
    let mut sw = switch(id);
    sw["terminals"][0]["modes"] = json!(["e"]);
    sw["terminals"][0]
        .as_object_mut()
        .unwrap()
        .remove("connector");
    sw["modes"] = electrical();
    sw
}

/// Pin 1: an internal component with no physical container above it is the root of its own
/// hierarchy and owns what it carries (RT-ARCH-799 slice G2a). Before that slice it had no owner
/// and the message said "internal component c1 has no enclosing physical container to own it". Two
/// bare chips are two roots, so a trace between them joins terminals of different owners.
#[test]
fn two_bare_chips_are_two_roots_and_a_trace_between_them_crosses_ownership() {
    let design = r#"
(* blackbox, rt_spec = "fx.chip.v1" *) module chip(inout wire p); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
module design;
    wire w1, w2;
    chip c1(.p(w1));
    chip c2(.p(w2));
    trace l(.a(w1), .b(w2));
endmodule
"#;
    let error = error_of(
        vec![part("fx.chip.v1", "memory_chip"), trace("fx.trace.v1")],
        design,
    );
    assert!(
        error.contains("internal link endpoint crosses physical ownership at c1"),
        "{error}"
    );
}

/// Pin 2: a link cannot end at a device that its owner does not carry. Here the link sits in a
/// computer and ends at that computer's own terminal, which is a face of the computer and not of
/// anything the computer carries. (Before RT-ARCH-741 the message said "crosses physical
/// computer/switch ownership"; the nested-switch design that used to be rejected here is now
/// accepted, see `a_link_ends_at_the_face_of_a_device_its_owner_carries`.)
#[test]
fn a_link_cannot_end_at_a_face_its_owner_does_not_carry() {
    let design = r#"
(* blackbox, rt_spec = "fx.chip.v1" *) module chip(inout wire p); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* rt_spec = "fx.computer.v1" *)
module outer_computer(inout wire u);
    wire w1;
    chip c1(.p(w1));
    trace l(.a(w1), .b(u));
endmodule
module design;
    wire x;
    outer_computer c(.u(x));
endmodule
"#;
    let mut outer = electrical_switch("fx.computer.v1");
    outer["kind"] = json!("computer");
    outer.as_object_mut().unwrap().remove("switch_tier");
    outer["interfaces"] = json!({"u": {"direction": "inout", "granularity": "link",
        "binding": {"kind": "fixed", "terminals": ["t0"]}, "required": false}});
    let error = error_of(
        vec![
            part("fx.chip.v1", "memory_chip"),
            trace("fx.trace.v1"),
            outer,
        ],
        design,
    );
    assert!(
        error.contains("internal link endpoint crosses physical ownership at c"),
        "{error}"
    );
}

/// A computer carries a switch whose terminal is exported to a chip, and a link inside the
/// computer ends at that terminal. The end is the switch's face (a member of the computer's
/// topology), not the chip inside the switch, whose owner is the switch.
#[test]
fn a_link_ends_at_the_face_of_a_device_its_owner_carries() {
    let design = r#"
(* blackbox, rt_spec = "fx.chip.v1" *) module chip(inout wire p); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* rt_spec = "fx.switch.v1" *)
module inner_switch(inout wire q);
    chip c2(.p(q));
endmodule
(* rt_spec = "fx.computer.v1" *)
module outer_computer(inout wire u);
    wire w1, w2;
    chip c1(.p(w1));
    inner_switch s(.q(w2));
    trace l(.a(w1), .b(w2));
endmodule
module design;
    wire x;
    outer_computer c(.u(x));
endmodule
"#;
    let mut inner = electrical_switch("fx.switch.v1");
    inner["terminals"][0]["export"] = json!({"instance": ["c2"], "interface": "p", "bit": 0});
    let mut outer = electrical_switch("fx.computer.v1");
    outer["kind"] = json!("computer");
    outer.as_object_mut().unwrap().remove("switch_tier");
    outer["interfaces"] = json!({"u": {"direction": "inout", "granularity": "link",
        "binding": {"kind": "fixed", "terminals": ["t0"]}, "required": false}});
    let model = compile(
        vec![
            part("fx.chip.v1", "memory_chip"),
            trace("fx.trace.v1"),
            inner,
            outer,
        ],
        design,
    )
    .unwrap_or_else(|error| panic!("{error:#}"));
    let view = model
        .fabric
        .internal_topology
        .as_ref()
        .expect("internal topology");
    let owned = view
        .instances
        .iter()
        .find(|i| i.owner_path == "c")
        .expect("computer topology");
    let face = owned
        .topology
        .components
        .iter()
        .find(|c| c.id == "s")
        .expect("switch member");
    assert_eq!(
        face.kind,
        fabric_model::internal_topology::ComponentKind::Switch
    );
    assert!(owned
        .topology
        .links
        .iter()
        .any(|l| l.to.component == "s" && l.to.port.as_deref() == Some("t0")));
    let inside = view
        .instances
        .iter()
        .find(|i| i.owner_path == "c/s")
        .expect("switch topology");
    assert!(inside.topology.components.iter().any(|c| c.id == "c2"));
}

/// Pin 3, replaced by RT-ARCH-799: a cable end that is a storage device terminal used to have no
/// external device port. A cable now ends at a terminal of any part, owned by the container
/// that carries it (the storage device is the root of its own hierarchy here), so the same design
/// lowers and the cable joins the switch port to the device's terminal. The cases of that
/// generalization are in `verilog_terminal_ends.rs`.
#[test]
fn a_cable_ends_at_a_storage_device_terminal() {
    let design = r#"
(* blackbox, rt_spec = "fx.switch.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "fx.store.v1" *) module store(inout wire q); endmodule
(* blackbox, rt_spec = "fx.fiber.v1" *) module fiber(inout wire a, b); endmodule
module design;
    wire x, y;
    sw s(.q(x));
    store d(.q(y));
    fiber cable(.a(x), .b(y));
endmodule
"#;
    let model = compile(
        vec![
            switch("fx.switch.v1"),
            endpoint_part("fx.store.v1", "storage_device"),
            fiber("fx.fiber.v1"),
        ],
        design,
    )
    .unwrap_or_else(|error| panic!("{error:#}"));
    let ends: std::collections::BTreeSet<_> = model
        .fabric
        .connections
        .iter()
        .flat_map(|c| [c.src_path.as_str(), c.dst_path.as_str()])
        .collect();
    assert_eq!(ends, ["d/s0", "s/t0"].into());
}

fn container(id: &str, kind: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": kind, "source": source(),
           "interfaces": {}, "terminals": [], "modes": [], "facts": {}})
}

/// A board directly in a rack, with no computer anywhere, owns a link between two parts it
/// carries. The owner is the rack (the nearest node of the physical hierarchy above the board);
/// the topology names the board as the parts' physical parent.
#[test]
fn a_board_in_a_rack_owns_a_link_between_the_parts_it_carries() {
    let design = r#"
(* blackbox, rt_spec = "fx.chip.v1" *) module chip(inout wire p); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire w1, w2;
    chip c1(.p(w1));
    chip c2(.p(w2));
    trace l(.a(w1), .b(w2));
endmodule
(* rt_spec = "fx.rack.v1" *)
module rack;
    board b();
endmodule
module design;
    rack r();
endmodule
"#;
    let model = compile(
        vec![
            container("fx.rack.v1", "rack"),
            container("fx.board.v1", "board"),
            part("fx.chip.v1", "memory_chip"),
            trace("fx.trace.v1"),
        ],
        design,
    )
    .unwrap_or_else(|error| panic!("{error:#}"));
    let view = model
        .fabric
        .internal_topology
        .as_ref()
        .expect("internal topology");
    assert_eq!(view.instances.len(), 1);
    let instance = &view.instances[0];
    assert_eq!(instance.owner_path, "r");
    let parents: std::collections::BTreeMap<_, _> = instance
        .topology
        .components
        .iter()
        .map(|c| (c.id.as_str(), c.parent_component.as_deref()))
        .collect();
    assert_eq!(parents.get("b/c1"), Some(&Some("b")));
    assert_eq!(parents.get("b/c2"), Some(&Some("b")));
    let ends: Vec<_> = instance
        .topology
        .links
        .iter()
        .map(|l| {
            (
                l.from.component.as_str(),
                l.to.component.as_str(),
                l.medium.as_str(),
            )
        })
        .collect();
    assert_eq!(ends.len(), 2, "{ends:?}");
    assert!(ends.iter().all(|(from, to, medium)| {
        *medium == "electrical"
            && ["b/l", "b/c1", "b/c2"].contains(from)
            && ["b/c1", "b/c2", "b/l"].contains(to)
    }));
}

/// One board in a rack carries two switches and the trace between their terminals. The board's
/// nearest hierarchy node, the rack, owns the trace; each switch is a member of the rack's
/// topology, so the trace ends at the face of a device and not at a part inside it.
#[test]
fn a_board_owns_a_link_between_two_switches_it_carries() {
    let design = r#"
(* blackbox, rt_spec = "fx.switch.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "fx.trace.v1" *) module trace(inout wire a, b); endmodule
(* rt_spec = "fx.board.v1" *)
module board;
    wire x, y;
    sw left(.q(x));
    sw right(.q(y));
    trace l(.a(x), .b(y));
endmodule
(* rt_spec = "fx.rack.v1" *)
module rack;
    board b();
endmodule
module design;
    rack r();
endmodule
"#;
    let model = compile(
        vec![
            container("fx.rack.v1", "rack"),
            container("fx.board.v1", "board"),
            electrical_switch("fx.switch.v1"),
            trace("fx.trace.v1"),
        ],
        design,
    )
    .unwrap_or_else(|error| panic!("{error:#}"));
    let view = model
        .fabric
        .internal_topology
        .as_ref()
        .expect("internal topology");
    assert_eq!(view.instances.len(), 1);
    let instance = &view.instances[0];
    assert_eq!(instance.owner_path, "r");
    let ids: Vec<_> = instance
        .topology
        .components
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert!(
        ids.contains(&"b/left") && ids.contains(&"b/right") && ids.contains(&"b/l"),
        "{ids:?}"
    );
    let joined: std::collections::BTreeSet<_> = instance
        .topology
        .links
        .iter()
        .filter(|l| l.from.component == "b/l")
        .map(|l| (l.to.component.as_str(), l.to.port.as_deref()))
        .collect();
    assert_eq!(
        joined,
        [("b/left", Some("t0")), ("b/right", Some("t0"))]
            .into_iter()
            .collect()
    );
    let left = instance
        .topology
        .components
        .iter()
        .find(|c| c.id == "b/left")
        .unwrap();
    assert_eq!(
        left.kind,
        fabric_model::internal_topology::ComponentKind::Switch
    );
    assert_eq!(left.parent_component.as_deref(), Some("b"));
}

/// A cable runs from a switch port to a terminal of a generic `component`: the computer exports
/// its port to the component, so the cable ends at the computer's face and the model binds that
/// face to the component's terminal. The component is not a NIC, an ASIC or an NVLink GPU, which
/// the binding rule used to require.
#[test]
fn a_cable_runs_from_a_switch_port_to_a_component_terminal() {
    let design = r#"
(* blackbox, rt_spec = "fx.switch.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "fx.card.v1" *) module card(inout wire q); endmodule
(* blackbox, rt_spec = "fx.fiber.v1" *) module fiber(inout wire a, b); endmodule
(* rt_spec = "fx.computer.v1" *)
module host(inout wire u);
    card k(.q(u));
endmodule
module design;
    wire x, y;
    sw s(.q(x));
    host h(.u(y));
    fiber cable(.a(x), .b(y));
endmodule
"#;
    let mut host = switch("fx.computer.v1");
    host["kind"] = json!("computer");
    host.as_object_mut().unwrap().remove("switch_tier");
    host["interfaces"] = json!({"u": interface("t0")});
    host["terminals"][0]["export"] = json!({"instance": ["k"], "interface": "q", "bit": 0});
    // The same cable ends the same way at any kind of part; only `component` is generic.
    for (kind, expected) in [
        ("component", Kind::Component),
        ("storage_device", Kind::StorageDevice),
        ("connector", Kind::Connector),
    ] {
        let model = compile(
            vec![
                switch("fx.switch.v1"),
                endpoint_part("fx.card.v1", kind),
                host.clone(),
                fiber("fx.fiber.v1"),
            ],
            design,
        )
        .unwrap_or_else(|error| panic!("{kind}: {error:#}"));
        let ends: Vec<_> = model
            .fabric
            .connections
            .iter()
            .map(|c| (c.src_path.as_str(), c.dst_path.as_str()))
            .collect();
        assert_eq!(ends.len(), 1, "{kind}: {ends:?}");
        assert!(
            ends.contains(&("s/t0", "h/t0")) || ends.contains(&("h/t0", "s/t0")),
            "{kind}: {ends:?}"
        );
        let view = model
            .fabric
            .internal_topology
            .as_ref()
            .expect("internal topology");
        let host = view
            .instances
            .iter()
            .find(|i| i.owner_path == "h")
            .expect("host topology");
        let card = host
            .topology
            .components
            .iter()
            .find(|c| c.id == "k")
            .expect("part");
        assert_eq!(card.kind, expected, "{kind}");
        assert_eq!(host.bindings.len(), 1, "{kind}");
        assert_eq!(host.bindings[0].endpoint.component, "k", "{kind}");
        assert_eq!(
            host.bindings[0].endpoint.port.as_deref(),
            Some("s0"),
            "{kind}"
        );
    }
}
