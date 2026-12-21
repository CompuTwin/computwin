//! Real frontend output crosses the same tool-free structural contract as offline readers.
use fabric_design::{
    attachments::{Attachments, PortBit},
    root::{StructuralRoot, ROOT_FORMAT},
};
use fabric_verilog::{elaborate::Elaborator, project::Project};
use std::fs;

#[test]
fn real_parameterized_hierarchy_roundtrips_without_frontend_drivers() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(
        dir.path().join("design.v"),
        r#"
(* blackbox,rt_spec="test.endpoint.v1" *) module endpoint(inout wire [1:0] p); endmodule
module bank #(parameter N=2)(inout wire [N*2-1:0] p);
    genvar i;
    for(i=0;i<N;i=i+1) begin:slots
        endpoint unit(.p(p[i*2+:2]));
    end
    endpoint \literal.dot[0] (.p());
endmodule
module design #(parameter N=2);
    wire [N*2-1:0] attached;
    bank #(.N(N)) group(.p(attached));
endmodule
"#,
    )
    .unwrap();
    fs::write(dir.path().join("design.json"),r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"parameters":{"N":2}}"#).unwrap();
    let design = Elaborator::default()
        .elaborate(
            &Project::load(dir.path().join("design.v")).unwrap(),
            &Default::default(),
        )
        .unwrap();
    // Compile-time identity: frontend and offline imports denote one authoritative Rust type.
    let portable: fabric_design::ir::ElaboratedDesign = design;
    let root = StructuralRoot {
        format: ROOT_FORMAT.into(),
        design: portable,
    };
    let bytes = serde_json::to_vec(&root).unwrap();
    fs::remove_dir_all(dir.path()).unwrap();
    let loaded = StructuralRoot::decode(&bytes).unwrap();
    assert_eq!(
        serde_json::to_value(&loaded).unwrap(),
        serde_json::to_value(&root).unwrap()
    );
    let paths: Vec<_> = loaded
        .design
        .instances
        .iter()
        .map(|i| i.path.canonical())
        .collect();
    assert_eq!(paths.len(), 4);
    assert!(paths.contains(&"group/slots[0]/unit".to_owned()));
    assert!(paths.contains(&"group/slots[1]/unit".to_owned()));
    assert!(paths.contains(&"group/literal%2Edot%5B0%5D".to_owned()));
    let attachments = Attachments::from_root(&loaded).unwrap();
    let port = |name: &str, ordinal| PortBit {
        instance: loaded
            .design
            .instances
            .iter()
            .find(|i| i.path.canonical() == name)
            .unwrap()
            .path
            .clone(),
        port: "p".into(),
        ordinal,
    };
    assert!(attachments
        .connected(&port("group", 0), &port("group/slots[0]/unit", 0))
        .unwrap());
    assert!(attachments
        .connected(&port("group", 2), &port("group/slots[1]/unit", 0))
        .unwrap());
    assert!(!attachments
        .connected(&port("group", 0), &port("group/slots[1]/unit", 0))
        .unwrap());
    assert!(!attachments
        .connected(&port("group", 0), &port("group/literal%2Edot%5B0%5D", 0))
        .unwrap());
    let mut missing = serde_json::to_value(&root).unwrap();
    missing["design"]["instances"].as_array_mut().unwrap().pop();
    assert!(StructuralRoot::decode(&serde_json::to_vec(&missing).unwrap()).is_err());
}

#[test]
fn design_manifest_v1_is_read_and_any_other_format_is_rejected_with_the_common_message() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("design.v"), "module design; endmodule\n").unwrap();
    let path = dir.path().join("design.json");
    let manifest =
        |format: &str| format!(r#"{{"format":"{format}","top":"design","sources":["design.v"]}}"#);
    fs::write(&path, manifest("computwin.design.v1")).unwrap();
    assert!(Project::load(&path).is_ok());
    for found in [
        "computwin.design.v2",
        "computwin.design.v0",
        "racktwin.design.v1",
        "",
    ] {
        fs::write(&path, manifest(found)).unwrap();
        let error = Project::load(&path).unwrap_err().to_string();
        assert!(
            error.contains(&format!(
                "unsupported design manifest format: found {found}, accepted computwin.design.v1"
            )),
            "{error}"
        );
    }
}
