//! Unknown chassis dimensions survive the physical snapshot archive and client capture.
use crate::support;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::fs;

#[test]
fn persisted_numa_models_preserve_unknown_dimensions_through_client_inspection() {
    let root = support::workspace();
    let components_path = root.join("examples/designs/numa/components.v");
    let components_hash = format!("{:x}", Sha256::digest(fs::read(&components_path).unwrap()));
    for project in ["numa", "numa-interleaved"] {
        let dir = tempfile::tempdir().unwrap();
        let source = support::compile_design(project, dir.path());
        let session = support::open_target(&source);
        let deps = support::session_query(&session, "dependencies", json!({})).unwrap();
        assert_eq!(deps["items"].as_array().unwrap().len(), 2);

        let devices = support::session_list_all(&session, &["device"], json!({}));
        assert_eq!(devices.len(), 1);
        assert_eq!(
            devices[0]["entity"],
            json!({"kind": "device", "path": "host"})
        );
        assert!(support::session_list_all(&session, &["rack"], json!({})).is_empty());
        assert!(support::session_list_all(&session, &["cable"], json!({})).is_empty());

        let detail = support::session_inspect(&session, json!({"kind": "device", "path": "host"}));
        for property in [
            "height_u",
            "rack_id",
            "capacity_bytes",
            "configured_gpu_count",
        ] {
            assert_eq!(
                detail["properties"][property]["state"], "unknown",
                "{project}: {property}"
            );
            assert!(detail["properties"][property].get("value").is_none());
        }

        let mut origin_components = 0;
        let mut origin_ports = 0;
        let internals = support::session_list_all(
            &session,
            &["internal_component", "internal_port"],
            json!({}),
        );
        for row in internals {
            let identity = &row["entity"];
            let kind = identity["kind"].as_str().unwrap();
            assert_eq!(identity["owner_path"], "host");
            let component = identity["component_id"].as_str().unwrap();
            let expected_line = if component.starts_with("hardware/cpu_") {
                7
            } else if component.starts_with("hardware/memory_") {
                8
            } else {
                assert_eq!(component, "hardware/nic");
                9
            };
            let detail = support::session_inspect(&session, identity.clone());
            let origin = &detail["producer_origin"];
            assert_eq!(origin["attribution"], "producer");
            assert_eq!(origin["document"]["sha256"], components_hash);
            let expected_path = if project == "numa" {
                "components.v"
            } else {
                "../numa/components.v"
            };
            assert_eq!(origin["document"]["path"], expected_path);
            assert_eq!(origin["span"]["start_line"], expected_line);
            if kind == "internal_component" {
                origin_components += 1;
            } else {
                origin_ports += 1;
            }
        }
        assert_eq!(origin_components, 17);
        assert_eq!(origin_ports, 1);

        for letter in 'a'..='h' {
            let detail = support::session_inspect(
                &session,
                json!({
                    "kind": "internal_component",
                    "owner_path": "host",
                    "component_id": format!("hardware/cpu_{letter}")
                }),
            );
            assert_eq!(detail["properties"]["component_kind"]["value"], "cpu");
            assert_eq!(
                detail["properties"]["configured_numa_domain_id"]["value"],
                format!("domain_{letter}")
            );
        }
    }
}
