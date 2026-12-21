//! Real native warnings retain declaration attribution without original HDL access.
use crate::support;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::fs;

#[test]
fn native_cable_warning_projects_exact_declaration_without_promoting_authority() {
    for cables in [1, 2] {
        let project = tempfile::tempdir().unwrap();
        let fixture = support::workspace().join("tests/fixtures/verilog/direct");
        fs::copy(
            fixture.join("devices.json"),
            project.path().join("devices.json"),
        )
        .unwrap();
        let mut manifest: Value =
            serde_json::from_slice(&fs::read(fixture.join("design.json")).unwrap()).unwrap();
        if cables > 1 {
            let mut tcl = String::new();
            for n in 0..cables {
                tcl.push_str(&format!(
                    "set_property RT_REACHABILITY_TERMINALS [concat [get_pins {{rows[{n}]/left/uplink}}] [get_pins {{rows[{n}]/right/uplink}}]] [create_network_domain \"row{n}\"]\n"
                ));
            }
            fs::write(project.path().join("constraints.tcl"), tcl).unwrap();
            manifest["constraints"] = json!(["constraints.tcl"]);
        }
        fs::write(
            project.path().join("design.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        // Exceed the warning display's 160-character first-example truncation.
        let patch_name = format!("patch.{}", "wire".repeat(45));
        let source = format!(
            r#"(* blackbox, rt_spec = "example.server.v1" *)
module server(inout wire uplink); endmodule
(* blackbox, rt_spec = "example.fiber.v1" *)
module fiber(inout wire a, b); endmodule
module design;
  genvar n; for(n=0;n<{cables};n=n+1) begin: rows
    wire left_end, right_end;
    server left(.uplink(left_end));
    server right(.uplink(right_end));
    fiber \{patch_name} (.a(left_end), .b(right_end));
  end
endmodule
"#
        );
        let path = project.path().join("design.v");
        fs::write(&path, &source).unwrap();
        let hash = format!("{:x}", Sha256::digest(source.as_bytes()));
        let original_path = path.canonicalize().unwrap();
        let archive = tempfile::tempdir().unwrap();
        let model_sqlite = support::compile_project(&path, archive.path());
        drop(project);
        assert!(!original_path.exists());

        // Verify the physical snapshot serves the cable's producer origin without HDL files.
        let term_session = support::open_target(&model_sqlite);
        let cable_id = format!("rows[0]/patch%2E{}", "wire".repeat(45));
        let cable_detail =
            support::session_inspect(&term_session, json!({"kind": "cable", "id": cable_id}));
        assert_eq!(
            cable_detail["producer_origin"]["document"]["path"],
            "design.v"
        );
        assert_eq!(cable_detail["producer_origin"]["document"]["sha256"], hash);
        assert_eq!(cable_detail["producer_origin"]["span"]["start_line"], 10);

        let page = support::session_query(
            &term_session,
            "validate",
            json!({"policy": "diagnostic_review", "page_size": 100}),
        )
        .unwrap();
        assert!(page["next_cursor"].is_null());
        assert_eq!(page["authority"]["evidence_level"], "diagnostic_only");
        let warning = page["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["check_name"] == "verify.CableLengthFeasibility")
            .unwrap();
        assert_eq!(warning["passed"], false);
        assert_eq!(warning["severity"], "info");
    }
}
