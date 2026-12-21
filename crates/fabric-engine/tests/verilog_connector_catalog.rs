#![cfg(feature = "verilog")]
//! RT-ARCH-740 / RT-ARCH-799: a design authors its own connector catalog.
//!
//! A specification file may carry a `connectors` array. The design's catalog is the built-in
//! catalog extended by those entries, checked once through the existing checked-catalog
//! machinery, and every connector spelling of the design resolves through it. JTAG and USB
//! connectors are ordinary entries: nothing below special-cases them. The fixtures are
//! illustrative parts, not vendor facts.
use serde_json::{json, Value};
use std::fs;

fn source() -> Value {
    json!({"title": "Illustrative connector-catalog fixture", "reference": "fixture", "revision": "1"})
}

fn interface(terminal: &str) -> Value {
    json!({"direction": "inout", "granularity": "link",
           "binding": {"kind": "fixed", "terminals": [terminal]}, "required": true})
}

fn ethernet() -> Value {
    json!([{"id": "eth1g", "protocol": "ethernet",
            "rate_bps": {"literal": 1_000_000_000u64}, "lanes": {"literal": 1}}])
}

/// A USB-style four-contact pair: the plug mates the receptacle.
fn usb_catalog() -> Value {
    json!([
        {"id": "UsbPlug", "kind": "electrical", "positions": 4, "mates_with": ["UsbReceptacle"],
         "contacts": [{"position": 0, "function": "vbus"}, {"position": 1, "function": "d_minus"},
                      {"position": 2, "function": "d_plus"}, {"position": 3, "function": "ground"}]},
        {"id": "UsbReceptacle", "kind": "electrical", "positions": 4, "mates_with": ["UsbPlug"],
         "contacts": [{"position": 0, "function": "vbus"}, {"position": 1, "function": "d_minus"},
                      {"position": 2, "function": "d_plus"}, {"position": 3, "function": "ground"}]}
    ])
}

/// A switch with one terminal `t0` whose connector is `connector`.
fn switch(id: &str, connector: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": "switch", "switch_tier": "leaf",
           "source": source(), "interfaces": {"q": interface("t0")},
           "terminals": [{"id": "t0", "logical_index": 0, "modes": ["eth1g"],
                          "connector": connector}],
           "modes": ethernet(),
           "facts": {"rack_units": {"value": {"literal": 1}, "unit": "rack_units"}}})
}

/// A part that is neither compute nor network, with one terminal `s0` of `connector`.
fn component(id: &str, connector: &str) -> Value {
    json!({"id": id, "revision": "1", "kind": "component", "source": source(),
           "interfaces": {"q": interface("s0")},
           "terminals": [{"id": "s0", "modes": ["eth1g"], "connector": connector}],
           "modes": ethernet(), "facts": {}})
}

/// A computer exporting its port to the component it carries.
fn computer(id: &str, connector: &str) -> Value {
    let mut host = switch(id, connector);
    host["kind"] = json!("computer");
    host.as_object_mut().unwrap().remove("switch_tier");
    host["interfaces"] = json!({"u": interface("t0")});
    host["terminals"][0]["export"] = json!({"instance": ["k"], "interface": "q", "bit": 0});
    host
}

/// A two-ended cable of `medium` whose ends and class are `connector`.
fn cable(id: &str, medium: &str, connector: &str, positions: u64) -> Value {
    json!({"id": id, "revision": "1", "kind": "cable", "source": source(),
           "interfaces": {"a": interface("a"), "b": interface("b")},
           "terminals": [{"id": "a", "modes": ["eth1g"], "connector": connector},
                         {"id": "b", "modes": ["eth1g"], "connector": connector}],
           "modes": ethernet(),
           "cable": {"medium": medium, "positions": {"literal": positions}},
           "facts": {"length": {"value": {"literal": 1000}, "unit": "millimeters"}}})
}

const DESIGN: &str = r#"
(* blackbox, rt_spec = "fx.switch.v1" *) module sw(inout wire q); endmodule
(* blackbox, rt_spec = "fx.card.v1" *) module card(inout wire q); endmodule
(* blackbox, rt_spec = "fx.cable.v1" *) module cable(inout wire a, b); endmodule
(* rt_spec = "fx.computer.v1" *)
module host(inout wire u);
    card k(.q(u));
endmodule
module design;
    wire x, y;
    sw s(.q(x));
    host h(.u(y));
    cable c(.a(x), .b(y));
endmodule
"#;

/// The parts of the USB design, with the connector of each end chosen by the caller.
fn parts(switch_connector: &str, cable_medium: &str, cable_connector: &str) -> Vec<Value> {
    vec![
        switch("fx.switch.v1", switch_connector),
        component("fx.card.v1", "UsbReceptacle"),
        computer("fx.computer.v1", "UsbReceptacle"),
        cable("fx.cable.v1", cable_medium, cable_connector, 4),
    ]
}

#[derive(Debug)]
struct CatalogModel {
    fabric: fabric_model::FabricDef,
}

/// Write `files` (name, JSON) as specification files of one design and compile it.
fn compile_files(files: Vec<(&str, Value)>) -> anyhow::Result<CatalogModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;

    let dir = tempfile::tempdir().unwrap();
    for (name, body) in &files {
        fs::write(dir.path().join(name), body.to_string()).unwrap();
    }
    fs::write(dir.path().join("design.v"), DESIGN).unwrap();
    fs::write(
        dir.path().join("design.json"),
        json!({"format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
               "include_dirs": [], "library_dirs": [], "defines": {},
               "specifications": files.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
               "constraints": [], "parameters": {}, "parameter_domains": {},
               "objectives": []})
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
    Ok(CatalogModel {
        fabric: stored.fabric()?,
    })
}

fn file(components: Vec<Value>, connectors: Option<Value>) -> Value {
    let mut body = json!({"format": "computwin.specifications.v1", "components": components});
    if let Some(connectors) = connectors {
        body["connectors"] = connectors;
    }
    body
}

/// The message a design is refused with: a lowering error, or the failed rows of the rule over
/// the built model (`MK7:ConnectorMating`), as `validate` reports them.
fn error_of(files: Vec<(&str, Value)>) -> String {
    match compile_files(files) {
        Ok(model) => {
            let failed: Vec<_> = fabric_verify::conductor_checks::conductor_checks(&model.fabric)
                .into_iter()
                .filter(|row| !row.passed)
                .collect();
            assert!(!failed.is_empty(), "the design must be rejected");
            assert!(
                failed
                    .iter()
                    .all(|row| row.check_name() == "MK7:ConnectorMating"),
                "{:?}",
                failed.iter().map(|row| &row.message).collect::<Vec<_>>()
            );
            failed
                .into_iter()
                .map(|row| row.message)
                .collect::<Vec<_>>()
                .join("; ")
        }
        Err(error) => format!("{error:#}"),
    }
}

/// The catalog is accepted: a copper cable between a USB receptacle (the host port) and its plug
/// mates through the entries' `mates_with`, with no special case for USB.
#[test]
fn a_design_catalog_is_accepted_and_its_pair_mates_end_to_end() {
    let compiled = compile_files(vec![(
        "devices.json",
        file(
            parts("UsbReceptacle", "copper", "UsbPlug"),
            Some(usb_catalog()),
        ),
    )])
    .unwrap_or_else(|error| panic!("{error:#}"));
    let fabric = &compiled.fabric;
    // The model carries exactly the authored entries, and its catalog extends the built-in one.
    let ids: Vec<_> = fabric
        .authored_connectors
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(ids, ["UsbPlug", "UsbReceptacle"]);
    let catalog = fabric.checked_connector_catalog().unwrap();
    assert_eq!(catalog.get("UsbPlug").unwrap().position_count, 4);
    assert!(
        catalog.get("LcDuplex").is_some(),
        "the built-in catalog is kept"
    );
    assert!(catalog.connectors_mate("UsbReceptacle", "UsbPlug"));
    // The cable joins the switch port to the computer's face; the mating check let it through.
    assert_eq!(fabric.connections.len(), 1);
    // The persisted model re-admits the catalog it carries and rejects a different one.
    let text = serde_json::to_string(fabric).unwrap();
    let reread: fabric_model::FabricDef = serde_json::from_str(&text).unwrap();
    assert_eq!(reread.authored_connectors, fabric.authored_connectors);
    let mut renamed: Value = serde_json::from_str(&text).unwrap();
    renamed["authored_connectors"][1]["mates_with"] = json!(["Nowhere"]);
    let error = serde_json::from_value::<fabric_model::FabricDef>(renamed)
        .unwrap_err()
        .to_string();
    assert!(error.contains("connector `UsbReceptacle`"), "{error}");
}

/// A design without a `connectors` field is the built-in catalog alone, as every design was.
#[test]
fn a_design_without_connectors_keeps_the_builtin_catalog_and_bytes() {
    let compiled = compile_files(vec![(
        "devices.json",
        file(
            parts("LcDuplex", "fiber", "LcDuplex")
                .into_iter()
                .map(|mut part| {
                    // Optical fixture: the card and computer carry LcDuplex too.
                    for terminal in part["terminals"].as_array_mut().unwrap() {
                        terminal["connector"] = json!("LcDuplex");
                    }
                    if part["kind"] == "cable" {
                        part["cable"]["medium"] = json!("fiber");
                        part["cable"]["positions"] = json!({"literal": 2});
                        part["cable"]["fiber_strands"] = json!({"literal": 2});
                    }
                    part
                })
                .collect(),
            None,
        ),
    )])
    .unwrap_or_else(|error| panic!("{error:#}"));
    let fabric = &compiled.fabric;
    assert!(fabric.authored_connectors.is_empty());
    assert_eq!(
        fabric.checked_connector_catalog().unwrap().selection(),
        fabric_model::connector_geometry::ConnectorCatalogSelection::BuiltIn
    );
    let text = serde_json::to_string(fabric).unwrap();
    assert!(
        !text.contains("authored_connectors"),
        "no new member for an old design"
    );
}

/// An unknown connector type is rejected with a message that says where a name can come from.
#[test]
fn an_unknown_connector_type_names_the_design_catalog() {
    let error = error_of(vec![(
        "devices.json",
        file(parts("UsbReceptacle", "copper", "UsbPlug"), None),
    )]);
    assert!(
        error.contains("uses unknown connector 'UsbPlug'"),
        "{error}"
    );
    assert!(
        error.contains("neither in the built-in connector catalog nor defined in the design's connector catalog"),
        "{error}"
    );
}

/// Entries that list each other as mates but disagree on what a contact carries do not mate: the
/// same rule and message prefix as an unlike pair (a plug the face does not list), with the
/// contact named. A pair that agrees mates. When only one of two listed mates describes its
/// contacts they cannot be compared, and the pair is refused saying so (RT-ARCH-799); when neither
/// describes any, nothing is compared.
#[test]
fn mates_whose_contact_functions_disagree_fail_as_an_unlike_pair_does() {
    let mut swapped = usb_catalog();
    swapped[0]["contacts"][1]["function"] = json!("d_plus");
    swapped[0]["contacts"][2]["function"] = json!("d_minus");
    let error = error_of(vec![(
        "devices.json",
        file(parts("UsbReceptacle", "copper", "UsbPlug"), Some(swapped)),
    )]);
    assert!(
        error.contains("incompatible or missing connector at")
            && error.contains("face connector UsbReceptacle does not mate conductor")
            && error.contains("connector UsbPlug"),
        "{error}"
    );
    assert!(
        error.contains("contact 1 is d_minus on UsbReceptacle but d_plus on UsbPlug"),
        "{error}"
    );
    // One side without a contact table cannot be compared: the pair is refused, and says so.
    let mut bare = usb_catalog();
    bare[0].as_object_mut().unwrap().remove("contacts");
    let error = error_of(vec![(
        "devices.json",
        file(parts("UsbReceptacle", "copper", "UsbPlug"), Some(bare)),
    )]);
    assert!(
        error.contains(
            "contact table missing: UsbReceptacle describes its contacts but UsbPlug describes \
             none, so they cannot be compared"
        ),
        "{error}"
    );
    // Neither side describing contacts compares nothing, and the listing alone decides.
    let mut neither = usb_catalog();
    for entry in neither.as_array_mut().unwrap() {
        entry.as_object_mut().unwrap().remove("contacts");
    }
    compile_files(vec![(
        "devices.json",
        file(parts("UsbReceptacle", "copper", "UsbPlug"), Some(neither)),
    )])
    .unwrap_or_else(|error| panic!("{error:#}"));
    // A contact one side describes and the other does not is a disagreement.
    let mut short = usb_catalog();
    short[0]["contacts"].as_array_mut().unwrap().pop();
    let error = error_of(vec![(
        "devices.json",
        file(parts("UsbReceptacle", "copper", "UsbPlug"), Some(short)),
    )]);
    assert!(
        error.contains("contact 3 is ground on UsbReceptacle but undescribed on UsbPlug"),
        "{error}"
    );
}

/// A connector that is not the cable's own and is not listed as its mate does not mate it. The
/// failure names the face, its connector and the cable's, whether the connectors are authored
/// (here) or built in (the next test).
#[test]
fn an_authored_connector_that_does_not_mate_the_cable_is_rejected() {
    let mut catalog = usb_catalog();
    catalog
        .as_array_mut()
        .unwrap()
        .push(json!({"id": "PowerPlug", "kind": "electrical", "positions": 4}));
    let error = error_of(vec![(
        "devices.json",
        file(parts("UsbReceptacle", "copper", "PowerPlug"), Some(catalog)),
    )]);
    assert!(
        error.contains("incompatible or missing connector at"),
        "{error}"
    );
    assert!(
        error.contains("face connector UsbReceptacle does not mate"),
        "{error}"
    );
    assert!(error.contains("connector PowerPlug"), "{error}");
}

/// Case A7 of the site-to-die reference: a switch port of one fiber connector cannot mate a cable
/// end of another, and the failure names both.
#[test]
fn unlike_built_in_fiber_connectors_do_not_mate_and_the_failure_names_both() {
    let components = vec![
        switch("fx.switch.v1", "Mpo12"),
        component("fx.card.v1", "LcDuplex"),
        computer("fx.computer.v1", "LcDuplex"),
        {
            let mut fiber = cable("fx.cable.v1", "fiber", "LcDuplex", 2);
            fiber["cable"]["fiber_strands"] = json!({"literal": 2});
            fiber
        },
    ];
    let error = error_of(vec![("devices.json", file(components, None))]);
    assert!(
        error.contains("Mpo12") && error.contains("LcDuplex"),
        "{error}"
    );
    assert!(error.contains("does not mate"), "{error}");
}

/// A malformed catalog names its file and its entry.
#[test]
fn a_malformed_catalog_entry_names_the_file_and_the_entry() {
    let mut catalog = usb_catalog();
    catalog[1]["contacts"][2]["position"] = json!(9);
    let error = error_of(vec![
        ("clean.json", file(vec![], None)),
        (
            "devices.json",
            file(parts("UsbReceptacle", "copper", "UsbPlug"), Some(catalog)),
        ),
    ]);
    assert!(
        error.starts_with("devices.json: connector `UsbReceptacle`: contact position 9 is outside the 4 positions"),
        "{error}"
    );
}

/// An entry that does not decode (an unknown field) is named with its file and position.
#[test]
fn an_undecodable_entry_names_the_file_position_and_entry() {
    let mut catalog = usb_catalog();
    catalog[0]["colour"] = json!("grey");
    let error = error_of(vec![(
        "devices.json",
        file(parts("UsbReceptacle", "copper", "UsbPlug"), Some(catalog)),
    )]);
    assert!(error.starts_with("devices.json:"), "{error}");
    assert!(
        error.contains(": connector `UsbPlug`: unknown field `colour`"),
        "{error}"
    );
}

/// An entry may not redefine a built-in connector differently, and a dangling `mates_with` or a
/// name defined in two files names the entry and the file that wrote it.
#[test]
fn conflicting_and_dangling_entries_name_their_entry_and_file() {
    let redefine = json!([{"id": "LcDuplex", "kind": "optical", "positions": 4}]);
    let error = error_of(vec![("devices.json", file(vec![], Some(redefine)))]);
    assert!(
        error.starts_with(
            "devices.json: connector `LcDuplex`: redefines a built-in connector differently"
        ),
        "{error}"
    );

    let dangling = json!([{"id": "UsbPlug", "kind": "electrical", "positions": 4,
                           "mates_with": ["UsbReceptacle"]}]);
    let error = error_of(vec![
        ("clean.json", file(vec![], None)),
        ("devices.json", file(vec![], Some(dangling))),
    ]);
    assert!(
        error.starts_with("devices.json: connector `UsbPlug`: mates_with `UsbReceptacle`"),
        "{error}"
    );

    let error = error_of(vec![
        ("a.json", file(vec![], Some(usb_catalog()))),
        ("b.json", file(vec![], Some(usb_catalog()))),
    ]);
    assert!(
        error.starts_with(
            "b.json: connector `UsbPlug`: is defined in more than one specification file"
        ),
        "{error}"
    );

    let case = json!([{"id": "lcduplex", "kind": "optical", "positions": 2}]);
    let error = error_of(vec![("devices.json", file(vec![], Some(case)))]);
    assert!(
        error.contains("differs from `LcDuplex` only in case"),
        "{error}"
    );
}

/// A built-in name may be repeated when the entry is exactly the built-in profile.
#[test]
fn repeating_a_builtin_connector_exactly_is_not_a_conflict() {
    let builtin = fabric_model::breakout::default_connector_catalog();
    let lc = &builtin["LcDuplex"];
    let same = json!([{"id": "LcDuplex", "kind": "optical", "positions": lc.position_count,
                       "active_pairs": lc.active_pairs}]);
    let error = error_of(vec![("devices.json", file(vec![], Some(same)))]);
    // The design is otherwise empty, so it stops later; the catalog itself was accepted.
    assert!(!error.contains("connector `LcDuplex`"), "{error}");
}

/// A cord whose two ends differ: end `a` is `end_a`, end `b` is `end_b` (RT-ARCH-974).
fn cord(id: &str, end_a: &str, end_b: &str, positions: u64) -> Value {
    let mut part = cable(id, "copper", end_a, positions);
    part["terminals"][1]["connector"] = json!(end_b);
    part
}

/// The USB design with a cord whose ends differ: `switch_face` meets the cord's end `a` and
/// `host_face` (the computer's face and the card it carries) meets end `b`.
fn cord_parts(switch_face: &str, host_face: &str, end_a: &str, end_b: &str) -> Vec<Value> {
    vec![
        switch("fx.switch.v1", switch_face),
        component("fx.card.v1", host_face),
        computer("fx.computer.v1", host_face),
        cord("fx.cable.v1", end_a, end_b, 4),
    ]
}

/// A cable has a connector per end (RT-ARCH-974): a cord with a plug on one end and a receptacle on
/// the other mates each face end by end, and its two connector rows carry the two spellings.
#[test]
fn a_cord_with_two_different_ends_mates_each_face_end_by_end() {
    let compiled = compile_files(vec![(
        "devices.json",
        file(
            cord_parts("UsbReceptacle", "UsbPlug", "UsbPlug", "UsbReceptacle"),
            Some(usb_catalog()),
        ),
    )])
    .unwrap_or_else(|error| panic!("{error:#}"));
    let mut ends: Vec<_> = compiled
        .fabric
        .connectors
        .iter()
        .filter(|connector| connector.authored_cable_id.is_some())
        .map(|connector| (connector.id.to_string(), connector.connector_type.clone()))
        .collect();
    ends.sort();
    assert_eq!(
        ends.iter().map(|(_, ty)| ty.as_str()).collect::<Vec<_>>(),
        ["UsbPlug", "UsbReceptacle"],
        "{ends:?}"
    );
    assert!(
        ends[0].0.ends_with("/a") && ends[1].0.ends_with("/b"),
        "{ends:?}"
    );
}

/// The same cord the wrong way round (its plug end on a plug face) is refused by the mating rule
/// with the message naming the end, and the rule's identifier is the one of every other scale.
#[test]
fn a_cord_plugged_the_wrong_way_round_is_refused_with_the_end_named() {
    let error = error_of(vec![(
        "devices.json",
        file(
            cord_parts("UsbPlug", "UsbPlug", "UsbPlug", "UsbReceptacle"),
            Some(usb_catalog()),
        ),
    )]);
    assert!(
        error.contains("face connector UsbPlug does not mate conductor")
            && error.contains("c end a connector UsbPlug"),
        "{error}"
    );
    // One row: the other end meets its own mate.
    assert_eq!(
        error.matches("does not mate conductor").count(),
        1,
        "{error}"
    );
}

/// An entry that lists `mates_with` states its whole mating set: it mates its own spelling only if
/// it lists itself (a genderless connector); an entry that lists no mates mates its equal spelling.
#[test]
fn an_entry_mates_its_own_spelling_only_if_it_lists_itself_or_lists_no_mate() {
    let catalog = |mates: Value| {
        json!([{"id": "Hdr3", "kind": "electrical", "positions": 4, "mates_with": mates,
                "contacts": [{"position": 0, "function": "vbus"}, {"position": 1, "function": "d_minus"},
                             {"position": 2, "function": "d_plus"}, {"position": 3, "function": "ground"}]},
               {"id": "Hdr3s", "kind": "electrical", "positions": 4, "mates_with": ["Hdr3"],
                "contacts": [{"position": 0, "function": "vbus"}, {"position": 1, "function": "d_minus"},
                             {"position": 2, "function": "d_plus"}, {"position": 3, "function": "ground"}]}])
    };
    let design = |catalog: Value| {
        error_of(vec![(
            "devices.json",
            file(cord_parts("Hdr3", "Hdr3", "Hdr3", "Hdr3"), Some(catalog)),
        )])
    };
    // Lists another entry and not itself: Hdr3 does not mate Hdr3.
    let error = design(catalog(json!(["Hdr3s"])));
    assert!(
        error.contains("face connector Hdr3 does not mate conductor"),
        "{error}"
    );
    // Lists itself: genderless, it mates its own spelling.
    let compiled = compile_files(vec![(
        "devices.json",
        file(
            cord_parts("Hdr3", "Hdr3", "Hdr3", "Hdr3"),
            Some(catalog(json!(["Hdr3", "Hdr3s"]))),
        ),
    )]);
    assert!(compiled.is_ok(), "{:#}", compiled.err().unwrap());
    // Lists no mate (and no other entry lists it): it mates its equal spelling, as LC does.
    let mut alone = catalog(json!([]));
    alone[1]["mates_with"] = json!([]);
    let compiled = compile_files(vec![(
        "devices.json",
        file(cord_parts("Hdr3", "Hdr3", "Hdr3", "Hdr3"), Some(alone)),
    )]);
    assert!(compiled.is_ok(), "{:#}", compiled.err().unwrap());
}
