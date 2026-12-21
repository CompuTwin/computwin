use crate::support;
use serde_json::{json, Value};
use std::{fs, io::Write, path::PathBuf};

fn export(name: &str, reply: &Value) {
    // Opt-in evidence for the independent TypeScript decoder; never overwrite a receipt.
    if let Some(dir) = std::env::var_os("MEMDEV_NUMA_EVIDENCE_DIR") {
        let mut out = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(PathBuf::from(dir).join(name))
            .unwrap();
        out.write_all(serde_json::to_string_pretty(reply).unwrap().as_bytes())
            .unwrap();
    }
}

#[test]
fn every_configured_cpu_and_memory_group_has_source_backed_v1_membership() {
    let scratch = tempfile::tempdir().unwrap();
    let model = support::compile_design("numa", scratch.path());
    let expected_digest = support::file_digest(&model);
    let session = support::open_target(&model);
    for (suffix, socket) in [
        ('a', "socket_a"),
        ('b', "socket_a"),
        ('c', "socket_a"),
        ('d', "socket_a"),
        ('e', "socket_b"),
        ('f', "socket_b"),
        ('g', "socket_b"),
        ('h', "socket_b"),
    ] {
        for kind in ["cpu", "memory"] {
            let component = format!("hardware/{kind}_{suffix}");
            let reply = support::session_inspect_reply(
                &session,
                json!({"kind":"internal_component","owner_path":"host","component_id":component}),
            );
            let props = &reply["detail"]["properties"];
            assert_eq!(
                props["configured_numa_domain_id"]["value"],
                format!("domain_{suffix}")
            );
            assert_eq!(props["configured_numa_socket_id"]["value"], socket);
            for key in ["configured_numa_domain_id", "configured_numa_socket_id"] {
                assert_eq!(props[key]["state"], "known");
                let evidence = &reply["detail"]["evidence"]
                    [props[key]["evidence_index"].as_u64().unwrap() as usize];
                assert_eq!(evidence["category"], "derived");
                assert_eq!(evidence["source_refs"][0]["sha256"], json!(expected_digest));
            }
            assert_eq!(
                props["capacity_bytes"],
                json!({"state":"unknown","reason":"not_modeled"})
            );
            assert_eq!(reply["coverage"]["runtime"], "not_observed");
            assert_eq!(reply["authority"]["evidence_level"], "diagnostic_only");
            if component == "hardware/cpu_a" {
                export("numa-cpu.inspect.json", &reply);
            }
        }
    }
    let unknown = support::session_inspect_reply(
        &session,
        json!({"kind":"internal_component","owner_path":"host","component_id":"hardware/nic"}),
    );
    for key in ["configured_numa_domain_id", "configured_numa_socket_id"] {
        assert_eq!(
            unknown["detail"]["properties"][key],
            json!({"state":"unknown","reason":"not_modeled"})
        );
    }
    export("numa-nic.inspect.json", &unknown);
}

#[test]
fn non_numa_components_keep_unknown_membership() {
    let session = support::open_target(&support::fixture("two-host"));
    let components = support::session_list_all(&session, &["internal_component"], json!({}));
    assert!(!components.is_empty());
    for item in components.iter().take(3) {
        let reply = support::session_inspect_reply(&session, item["entity"].clone());
        for key in ["configured_numa_domain_id", "configured_numa_socket_id"] {
            assert_eq!(
                reply["detail"]["properties"][key],
                json!({"state":"unknown","reason":"not_modeled"})
            );
        }
    }
}

#[test]
fn reopened_membership_uses_authored_numa_configuration_without_lexical_inference() {
    let scratch = tempfile::tempdir().unwrap();
    let original_model = support::compile_design("numa", &scratch.path().join("original"));
    let original = support::open_target(&original_model);

    let variant_src = support::copy_design_with_specifications(
        "numa",
        &scratch.path().join("variant-src"),
        |spec| {
            for component in spec["components"].as_array_mut().into_iter().flatten() {
                if let Some(domains) = component
                    .get_mut("numa")
                    .and_then(|n| n.get_mut("domains"))
                    .and_then(Value::as_array_mut)
                {
                    if let Some(first) = domains.first_mut() {
                        first["id"] = json!("authored.renamed/domain");
                        first["socket_id"] = json!("socket_b");
                    }
                    domains.reverse();
                }
            }
        },
    );
    let reopened_model = support::compile_design_at(&variant_src, &scratch.path().join("reopened"));
    let reopened = support::open_target(&reopened_model);

    let reply = support::session_inspect_reply(
        &reopened,
        json!({"kind":"internal_component","owner_path":"host","component_id":"hardware/cpu_a"}),
    );
    let props = &reply["detail"]["properties"];
    assert_eq!(
        props["configured_numa_domain_id"]["value"],
        "authored.renamed/domain"
    );
    assert_eq!(props["configured_numa_socket_id"]["value"], "socket_b");
    assert_eq!(
        reply["detail"]["evidence"][props["configured_numa_domain_id"]["evidence_index"]
            .as_u64()
            .unwrap() as usize]["category"],
        "derived"
    );
    assert_ne!(
        original.snapshot_handle().unwrap().fingerprint,
        reopened.snapshot_handle().unwrap().fingerprint
    );
}

#[test]
fn configured_cache_geometry_survives_source_free_inspection() {
    let scratch = tempfile::tempdir().unwrap();
    let src =
        support::copy_design_with_specifications("numa", &scratch.path().join("src"), |spec| {
            for owner in spec["components"].as_array_mut().unwrap() {
                if let Some(numa) = owner.get_mut("numa") {
                    numa["caches"] = json!([
                        {"id":"private/a","level":1,"kind":"data",
                        "cpu":[["hardware","cpu_a"]],"capacity_bytes":131072,
                        "line_bytes":128,"sets":256,"ways":4},
                        {"id":"shared.0","level":2,"kind":"unified",
                        "cpu":[["hardware","cpu_a"],["hardware","cpu_b"]],
                        "capacity_bytes":9007199254740993_u64},
                        {"id":"private/b","level":1,"kind":"instruction",
                        "cpu":[["hardware","cpu_b"]],"line_bytes":64}
                    ]);
                }
            }
        });
    let model = support::compile_design_at(&src, &scratch.path().join("out"));
    fs::remove_dir_all(src).unwrap();
    let digest = support::file_digest(&model);
    let session = support::open_target(&model);
    let inspect = |name: &str| {
        let reply = support::session_inspect_reply(
            &session,
            json!({"kind":"internal_component","owner_path":"host",
                   "component_id":format!("hardware/{name}")}),
        );
        assert_eq!(
            reply["detail"]["evidence"][0]["source_refs"][0]["sha256"],
            digest
        );
        reply["detail"]["properties"].clone()
    };
    let a = inspect("cpu_a");
    assert_eq!(a["configured_cache_count"]["value"], 2.0);
    assert_eq!(a["configured_cache_0_id"]["value"], "private/a");
    assert_eq!(a["configured_cache_0_kind"]["value"], "data");
    assert_eq!(a["configured_cache_0_level"]["value"], 1.0);
    assert_eq!(a["configured_cache_0_cpu_count"]["value"], 1.0);
    assert_eq!(
        a["configured_cache_0_line_bytes"],
        json!({"state":"known","value":"128","unit":"bytes","evidence_index":0})
    );
    assert_eq!(a["configured_cache_0_capacity_bytes"]["value"], "131072");
    assert_eq!(a["configured_cache_0_sets"]["value"], "256");
    assert_eq!(a["configured_cache_0_ways"]["value"], "4");
    let b = inspect("cpu_b");
    assert_eq!(b["configured_cache_count"]["value"], 2.0);
    assert_eq!(b["configured_cache_1_kind"]["value"], "instruction");
    assert_eq!(b["configured_cache_1_line_bytes"]["value"], "64");
    for (props, index) in [(&a, 1), (&b, 0)] {
        let key = |suffix: &str| format!("configured_cache_{index}_{suffix}");
        assert_eq!(props[key("id")]["value"], "shared.0");
        assert_eq!(props[key("kind")]["value"], "unified");
        assert_eq!(props[key("level")]["value"], 2.0);
        assert_eq!(props[key("cpu_count")]["value"], 2.0);
        assert_eq!(props[key("capacity_bytes")]["value"], "9007199254740993");
        for field in ["line_bytes", "sets", "ways"] {
            assert_eq!(
                props[key(field)],
                json!({"state":"unknown","reason":"not_modeled"})
            );
        }
    }
    for unrelated in ["cpu_c", "memory_a", "nic"] {
        assert!(inspect(unrelated).get("configured_cache_count").is_none());
    }
}
