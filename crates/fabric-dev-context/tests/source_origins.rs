//! Authored source attribution survives a persisted physical snapshot, without reading HDL.
use crate::support;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;

fn project() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let fixture = support::workspace().join("tests/fixtures/verilog/direct");
    fs::copy(
        fixture.join("devices.json"),
        dir.path().join("devices.json"),
    )
    .unwrap();
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
    manifest["constraints"] = json!(["constraints.tcl"]);
    fs::write(
        dir.path().join("design.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    fs::write(
        dir.path().join("constraints.tcl"),
        "set_property RT_REACHABILITY_TERMINALS [concat [get_pins {rows[0]/left%2F%5Ba%5D%2Ex/uplink}] [get_pins {rows[0]/right/uplink}]] [create_network_domain \"row0\"]\n\
         set_property RT_REACHABILITY_TERMINALS [concat [get_pins {rows[1]/left%2F%5Ba%5D%2Ex/uplink}] [get_pins {rows[1]/right/uplink}]] [create_network_domain \"row1\"]\n",
    )
    .unwrap();
    fs::write(
        dir.path().join("design.v"),
        r#"(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module design;
  genvar n; for(n=0;n<2;n=n+1) begin: rows
    wire left_end, right_end;
    server \left/[a].x (.uplink(left_end));
    server right(.uplink(right_end));
    fiber \patch.wire (.a(left_end), .b(right_end));
  end
endmodule
"#,
    )
    .unwrap();
    dir
}

#[test]
fn generated_and_escaped_instances_retain_interned_original_source_locations() {
    let project = project();
    let path = project.path().join("design.v");
    let hash = format!("{:x}", Sha256::digest(fs::read(&path).unwrap()));
    let moved = tempfile::tempdir().unwrap();
    let model = support::compile_project(&path, moved.path());
    drop(project);
    assert!(
        !path.exists(),
        "client must not depend on authored source availability"
    );

    let (_seal, db) = fabric_engine::model_store::physical::open_archive(moved.path()).unwrap();
    let stored = fabric_engine::model_store::physical::load_primary(&db).unwrap();
    let native = serde_json::to_value(stored.fabric().unwrap()).unwrap();
    let origins = &native["source_origins"];
    assert!(
        origins.is_object(),
        "native output must retain producer source origins"
    );
    let docs = origins["documents"].as_array().unwrap();
    let verilog_doc_idx = docs
        .iter()
        .position(|d| d["path"] == "design.v")
        .expect("design.v in source_origins.documents");
    assert_eq!(docs[verilog_doc_idx]["sha256"], hash);
    // Producer documents are recorded relative to the project root, never as host paths.
    assert!(docs
        .iter()
        .all(|d| !d["path"].as_str().unwrap().starts_with('/')));
    assert!(origins["locations"].as_array().unwrap().len() >= 3);
    for row in 0..2 {
        for (kind, suffix, line) in [
            ("devices", "left%2F%5Ba%5D%2Ex", 8),
            ("devices", "right", 9),
            ("cables", "patch%2Ewire", 10),
        ] {
            let id = format!("rows[{row}]/{suffix}");
            let index = origins[kind][&id].as_u64().unwrap() as usize;
            assert_eq!(
                origins["locations"][index]["document"].as_u64(),
                Some(verilog_doc_idx as u64)
            );
            assert_eq!(origins["locations"][index]["span"]["start_line"], line);
        }
    }

    let model_digest = support::file_digest(&model);
    let session = support::open_target(&model);
    let deps = support::session_query(&session, "dependencies", json!({})).unwrap();
    assert_eq!(deps["items"].as_array().unwrap().len(), 2);

    let items = support::session_list_all(&session, &["device", "fabric_port", "cable"], json!({}));
    assert_eq!(items.len(), 10);
    for item in items {
        let identity = &item["entity"];
        let detail = support::session_inspect(&session, identity.clone());
        let origin = &detail["producer_origin"];
        assert_eq!(origin["attribution"], "producer");
        assert_eq!(origin["document"]["sha256"], hash);
        assert_eq!(origin["document"]["path"], "design.v");
        let origin_evidence =
            &detail["evidence"][origin["evidence_index"].as_u64().unwrap() as usize];
        assert_eq!(origin_evidence["category"], "derived");
        let refs = origin_evidence["source_refs"].as_array().unwrap();
        assert!(!refs.is_empty());
        for source in refs {
            assert_eq!(source["sha256"], model_digest);
            assert!(!source["uri"].as_str().unwrap().contains("design.v"));
        }
        let device = identity["device_path"]
            .as_str()
            .or_else(|| identity["path"].as_str())
            .unwrap_or("");
        let expected_line = if identity["kind"] == "cable" {
            10
        } else if device.ends_with("left%2F%5Ba%5D%2Ex") {
            8
        } else {
            9
        };
        assert_eq!(origin["span"]["start_line"].as_u64(), Some(expected_line));
    }
}
