use super::{physical, SavedReportModel, MODEL_FILE};
use crate::build::port_pools::FACT;
use fabric_model::optical::ConstraintMode;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs, path::Path, sync::Arc};

const ONE_PIN: &str = "set_property RT_PHYSICAL_PORT nic0 [get_pins {left/uplink[0]}]\n";
const LEFT_PINS: &str = concat!(
    "set_property RT_PHYSICAL_PORT nic0 [get_pins {left/uplink[0]}]\n",
    "set_property RT_PHYSICAL_PORT nic1 [get_pins {left/uplink[1]}]\n",
);

fn project(script: &str) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    fs::write(root.join("design.json"), manifest.to_string()).unwrap();
    let domains = concat!(
        "create_network_domain d0\n",
        "set_property RT_REACHABILITY_TERMINALS [concat [get_pins {left/uplink[0]}] [get_pins {right/uplink[0]}]] [get_domains d0]\n",
        "create_network_domain d1\n",
        "set_property RT_REACHABILITY_TERMINALS [concat [get_pins {left/uplink[1]}] [get_pins {right/uplink[1]}]] [get_domains d1]\n",
        "create_network_domain d2\n",
        "set_property RT_REACHABILITY_TERMINALS [concat [get_pins {left/uplink[2]}] [get_pins {right/uplink[2]}]] [get_domains d2]\n",
    );
    fs::write(root.join("constraints.tcl"), format!("{domains}{script}")).unwrap();
    let mut specs: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    let server = &mut specs["components"][0];
    server["interfaces"]["uplink"]["binding"] = json!({
        "kind": "pool", "width": 3, "allowed": ["nic0", "nic1", "nic2"]
    });
    server["terminals"] = json!((0..3)
        .map(|i| json!({
            "id":format!("nic{i}"), "logical_index":i, "connector":"LcDuplex", "modes":["eth100"]
        }))
        .collect::<Vec<_>>());
    fs::write(root.join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        root.join("design.v"),
        r#"(* blackbox, rt_spec = "example.server.v1" *)
module server_left(inout wire [2:0] uplink); endmodule
(* blackbox, rt_spec = "example.server.v1" *)
module server_right(inout wire [2:0] uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module design;
    wire [2:0] a, b;
    server_left left(.uplink(a)); server_right right(.uplink(b));
    fiber cable0(.a(a[0]), .b(b[0]));
    fiber cable1(.a(a[1]), .b(b[1]));
    fiber cable2(.a(a[2]), .b(b[2]));
endmodule
"#,
    )
    .unwrap();
    directory
}

#[test]
fn ranked_port_pool_requires_saved_wiring_and_rejects_wiring_tamper() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let source = root.join("tests/fixtures/verilog/ranked-rack-pool/design.json");
    let archive = tempfile::tempdir().unwrap();
    let built =
        physical::build_archive(&source, archive.path(), ConstraintMode::Strict, false).unwrap();
    let sqlite = archive.path().join(MODEL_FILE);
    let db = physical::open_sealed(&sqlite, &built.seal).unwrap();
    let genuine = physical::load_primary(&db).unwrap();
    assert!(genuine.producer.contains_key(FACT));
    let report = SavedReportModel::from_physical(Arc::new(genuine)).unwrap();
    assert!(report.proves_rack_port_faces());

    // 1. Deleting port_pools::FACT from assessment rejects SavedReportModel::from_physical
    let omitted = archive.path().join("omitted.sqlite");
    fs::copy(&sqlite, &omitted).unwrap();
    {
        let conn = Connection::open(&omitted).unwrap();
        let deleted = conn
            .execute("DELETE FROM assessment WHERE name=?1", [FACT])
            .unwrap();
        assert_eq!(deleted, 1);
    }
    let omitted_seal = physical::seal(&omitted).unwrap();
    let omitted_db = physical::open_sealed(&omitted, &omitted_seal).unwrap();
    let omitted_stored = physical::load_primary(&omitted_db).unwrap();
    let error = SavedReportModel::from_physical(Arc::new(omitted_stored))
        .err()
        .expect("ranked port search missing saved slot wiring must fail");
    assert!(
        format!("{error:#}").contains("ranked port search has no saved slot wiring"),
        "{error:#}"
    );

    // 2. Mutating port_pools::FACT in assessment rejects SavedReportModel::from_physical
    let mutated = archive.path().join("mutated.sqlite");
    fs::copy(&sqlite, &mutated).unwrap();
    {
        let conn = Connection::open(&mutated).unwrap();
        let raw: String = conn
            .query_row("SELECT result FROM assessment WHERE name=?1", [FACT], |r| {
                r.get(0)
            })
            .unwrap();
        let mut wiring: Value = serde_json::from_str(&raw).unwrap();
        let first_pool = wiring
            .as_object_mut()
            .and_then(|m| m.values_mut().next())
            .and_then(Value::as_object_mut)
            .and_then(|m| m.values_mut().next())
            .unwrap();
        first_pool["nets"][0] = json!([99, 0]);
        conn.execute(
            "UPDATE assessment SET result=?1 WHERE name=?2",
            rusqlite::params![wiring.to_string(), FACT],
        )
        .unwrap();
    }
    let mutated_seal = physical::seal(&mutated).unwrap();
    let mutated_db = physical::open_sealed(&mutated, &mutated_seal).unwrap();
    let mutated_rejected = match physical::load_primary(&mutated_db) {
        Err(_) => true,
        Ok(stored) => SavedReportModel::from_physical(Arc::new(stored)).is_err(),
    };
    assert!(mutated_rejected);
}

#[test]
fn hard_pool_first_candidate_win_replays_authored_port_bindings_and_rejects_tamper() {
    for (idx, script) in [ONE_PIN, LEFT_PINS].into_iter().enumerate() {
        let source = project(script);
        let entry = source.path().join("design.v");
        let detached = tempfile::tempdir().unwrap();
        let built = physical::build_archive(&entry, detached.path(), ConstraintMode::Strict, false)
            .unwrap();
        source.close().unwrap();
        let sqlite = detached.path().join(MODEL_FILE);
        let db = physical::open_sealed(&sqlite, &built.seal).unwrap();
        let genuine = physical::load_primary(&db).unwrap();
        let candidates = genuine.producer["resolution"]["candidates"]
            .as_array()
            .expect("resolution candidates array");
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0]["feasible"], json!(true));
        let ports = candidates[0]["ports"]
            .as_array()
            .expect("selected port bindings");
        assert_eq!(ports.len(), 6);
        assert!(ports.iter().any(|p| p["owner"] == "left"
            && p["interface"] == "uplink"
            && p["position"] == 0
            && p["terminal"] == "nic0"
            && p["pinned"] == true));
        if idx == 1 {
            assert!(ports.iter().any(|p| p["owner"] == "left"
                && p["interface"] == "uplink"
                && p["position"] == 1
                && p["terminal"] == "nic1"
                && p["pinned"] == true));
        }
        assert!(genuine.producer.contains_key(FACT));
        let replay = physical::replay_authored_clauses(&db).unwrap();
        assert_eq!(replay.verified_port_clauses, idx + 1);

        let wrong = detached.path().join("tampered_port.sqlite");
        fs::copy(&sqlite, &wrong).unwrap();
        {
            let conn = Connection::open(&wrong).unwrap();
            let updated = conn
                .execute(
                    "UPDATE physical_port SET terminal='nic2' WHERE owner='server_left' AND pin='uplink[0]'",
                    [],
                )
                .unwrap();
            assert_eq!(updated, 1);
        }
        let seal = physical::seal(&wrong).unwrap();
        let reopened = physical::open_sealed(&wrong, &seal).unwrap();
        let err = physical::replay_authored_clauses(&reopened).err().unwrap();
        assert!(format!("{err:#}").contains("[RT_PHYSICAL_PORT]"), "{err:#}");
    }
}

#[test]
fn replay_authored_clauses_matches_port_pools_for_one_bit_vectors_and_escaped_names() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let mut specs: Value =
        serde_json::from_slice(&fs::read(fixture.join("devices.json")).unwrap()).unwrap();
    let server = &mut specs["components"][0];
    server["interfaces"] = json!({
        "p0": {"direction": "inout", "granularity": "link", "binding": {"kind": "pool", "width": 1, "allowed": ["nic0", "nic1", "nic2", "nic3"]}, "required": true},
        "p3": {"direction": "inout", "granularity": "link", "binding": {"kind": "pool", "width": 1, "allowed": ["nic0", "nic1", "nic2", "nic3"]}, "required": true},
        "uplink.a": {"direction": "inout", "granularity": "link", "binding": {"kind": "pool", "width": 1, "allowed": ["nic0", "nic1", "nic2", "nic3"]}, "required": true},
        "uplink.b": {"direction": "inout", "granularity": "link", "binding": {"kind": "pool", "width": 1, "allowed": ["nic0", "nic1", "nic2", "nic3"]}, "required": true},
    });
    server["terminals"] = json!([
        {"id": "nic0", "logical_index": 0, "connector": "LcDuplex", "modes": ["eth100"]},
        {"id": "nic1", "logical_index": 1, "connector": "LcDuplex", "modes": ["eth100"]},
        {"id": "nic2", "logical_index": 2, "connector": "LcDuplex", "modes": ["eth100"]},
        {"id": "nic3", "logical_index": 3, "connector": "LcDuplex", "modes": ["eth100"]},
    ]);
    fs::write(root.join("devices.json"), specs.to_string()).unwrap();
    fs::write(
        root.join("design.json"),
        json!({
            "format": "computwin.design.v1",
            "top": "design",
            "sources": ["design.v"],
            "specifications": ["devices.json"],
            "constraints": ["constraints.tcl"]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join("design.v"),
        r#"
(* blackbox, rt_spec = "example.server.v1" *)
module srv(
    inout wire [0:0] p0,
    inout wire [3:3] p3,
    inout wire \uplink.a ,
    inout wire [3:3] \uplink.b
);
endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module design(inout wire [3:3] ext);
    wire a0, a3, aa, ab;
    wire b0, b3, ba;
    srv left(.p0(a0), .p3(a3), .\uplink.a (aa), .\uplink.b (ab));
    srv right(.p0(b0), .p3(b3), .\uplink.a (ba), .\uplink.b (ext));
    fiber f0(.a(a0), .b(b0));
    fiber f1(.a(a3), .b(b3));
    fiber f2(.a(aa), .b(ba));
    fiber f3(.a(ab), .b(ext));
endmodule
"#,
    )
    .unwrap();
    fs::write(
        root.join("constraints.tcl"),
        r#"
create_network_domain d0
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {left/p0[0]}] [get_pins {right/p0}]] [get_domains d0]
create_network_domain d1
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {left/p3}] [get_pins {right/p3[3]}]] [get_domains d1]
create_network_domain d2
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {left/uplink%2Ea}] [get_pins {right/uplink%2Ea}]] [get_domains d2]
create_network_domain d3
set_property RT_REACHABILITY_TERMINALS [concat [get_pins {left/uplink%2Eb}] [get_pins {right/uplink%2Eb[3]}]] [get_domains d3]
set_property RT_PHYSICAL_PORT nic0 [get_pins {left/p0[0]}]
set_property RT_PHYSICAL_PORT nic1 [get_pins {left/p3}]
set_property RT_PHYSICAL_PORT nic2 [get_pins {left/uplink%2Ea[0]}]
set_property RT_PHYSICAL_PORT nic3 [get_pins {left/uplink%2Eb}]
set_property RT_PHYSICAL_PORT nic0 [get_pins {right/p0}]
set_property RT_PHYSICAL_PORT nic1 [get_pins {right/p3[3]}]
set_property RT_PHYSICAL_PORT nic2 [get_pins {right/uplink%2Ea}]
set_property RT_PHYSICAL_PORT nic3 [get_ports ext]
"#,
    )
    .unwrap();
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(
        &root.join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let sqlite = archive.path().join(MODEL_FILE);
    let db = physical::open_sealed(&sqlite, &built.seal).unwrap();
    let replay = physical::replay_authored_clauses(&db).unwrap();
    assert_eq!(replay.verified_port_clauses, 8);
}

#[test]
fn replay_authored_clauses_resolves_pin_targeted_and_nested_hierarchy_wrappers() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/verilog/direct");
    let specs = fs::read_to_string(fixture.join("devices.json")).unwrap();
    fs::write(root.join("devices.json"), specs).unwrap();
    fs::write(
        root.join("design.json"),
        json!({
            "format": "computwin.design.v1",
            "top": "design",
            "sources": ["design.v"],
            "specifications": ["devices.json"],
            "constraints": ["constraints.tcl"]
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        root.join("design.v"),
        r#"
(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module inner_wrap(inout wire [3:3] q);
    server s(.uplink(q));
endmodule
module outer_wrap(inout wire [3:3] p);
    inner_wrap iw(.q(p));
endmodule
module design(inout wire [3:3] ext);
    wire peer;
    outer_wrap ow(.p(ext));
    server right(.uplink(peer));
    fiber cable(.a(ext), .b(peer));
endmodule
"#,
    )
    .unwrap();
    fs::write(
        root.join("constraints.tcl"),
        r#"
create_network_domain fabric
set_property RT_REACHABILITY_TERMINALS [concat [get_pins ow/iw/s/uplink] [get_pins right/uplink]] [get_domains fabric]
"#,
    )
    .unwrap();
    let archive = tempfile::tempdir().unwrap();
    let _built = physical::build_archive(
        &root.join("design.v"),
        archive.path(),
        ConstraintMode::Strict,
        false,
    )
    .unwrap();
    let sqlite = archive.path().join(MODEL_FILE);
    for (target, expected_ok) in [
        ("ext", true),
        ("ext[3]", true),
        ("ow/p", true),
        ("ow/p[3]", true),
        ("ow/iw/q", true),
        ("ow/iw/q[3]", true),
        ("ow/p[0]", false),
        ("missing/p", false),
    ] {
        let copy = archive
            .path()
            .join(format!("{}.sqlite", target.replace('/', "_")));
        fs::copy(&sqlite, &copy).unwrap();
        {
            let conn = Connection::open(&copy).unwrap();
            conn.execute(
                "INSERT INTO authored_clause(owner, target, rule, value, sets, location) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                rusqlite::params![
                    "design",
                    target,
                    "RT_PHYSICAL_PORT",
                    "\"nic0\"",
                    "[]",
                    "constraints.tcl:1"
                ],
            )
            .unwrap();
        }
        let seal = physical::seal(&copy).unwrap();
        let reopened = physical::open_sealed(&copy, &seal).unwrap();
        let res = physical::replay_authored_clauses(&reopened);
        if expected_ok {
            let replay = res.unwrap_or_else(|e| panic!("expected {target} to resolve: {e:#}"));
            assert_eq!(replay.verified_port_clauses, 1, "{target}");
        } else {
            assert!(res.is_err(), "expected {target} to fail replay");
        }
    }
}
