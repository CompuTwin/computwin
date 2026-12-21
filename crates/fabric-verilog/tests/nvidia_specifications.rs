use fabric_verilog::specification::*;
use std::{collections::BTreeMap, fs, path::PathBuf};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn catalog() -> SpecificationRegistry {
    let mut registry = SpecificationRegistry::from_json(
        &fs::read_to_string(root().join("specifications/illustrative.json")).unwrap(),
    )
    .unwrap();
    let vendor = root().join("specifications/nvidia/nvl72.json");
    if vendor.exists() {
        registry
            .merge(SpecificationRegistry::from_json(&fs::read_to_string(vendor).unwrap()).unwrap())
            .unwrap();
    }
    registry
}

fn ports(width: usize) -> BTreeMap<String, HdlPort> {
    BTreeMap::from([(
        "nvlink".into(),
        HdlPort {
            direction: PortDirection::Inout,
            width,
        },
    )])
}

#[test]
fn grace_package_core_count_is_sourced_without_inventing_internal_core_instances() {
    let registry = catalog();
    let evidence: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(root().join("specifications/nvidia/nvl72.sources.json")).unwrap(),
    )
    .unwrap();
    for product in ["gb200", "gb300"] {
        let id = format!("nvidia.{product}.grace_cpu.v1");
        let bound = registry
            .bind(&id, &BTreeMap::new(), &BTreeMap::new())
            .unwrap();
        assert_eq!(bound.specification.kind, ComponentKind::CpuPackage);
        assert_eq!(
            bound.facts.get("core_count").and_then(|q| q.value),
            Some(72)
        );
        assert!(!bound.specification.inventory_complete);
        assert!(bound.specification.terminals.is_empty());
        assert!(bound
            .facts
            .get("capacity")
            .is_none_or(|q| q.value.is_none()));
        let record = &evidence["components"][&id]["fact_sources"]["core_count"];
        assert_eq!(record["source"], "grace_cpu");
        assert_eq!(record["section"], "Introduction");
        assert_eq!(record["value"], 72);
        assert_eq!(record["unit"], "count");
    }
    let source = &evidence["sources"]["grace_cpu"];
    assert_eq!(
        source["url"],
        "https://docs.nvidia.com/dccpu/grace-perf-tuning-guide/index.html"
    );
    assert_eq!(source["document_revision"], "2026-10-14");
    assert_eq!(source["retrieved"], "2026-10-16");
    assert_eq!(source["sha256"].as_str().unwrap().len(), 64);
}

#[test]
fn vendor_gpu_and_asic_profiles_preserve_exact_nvlink_counts_without_invented_pinouts() {
    let registry = catalog();
    for product in ["gb200", "gb300"] {
        for (component, kind, width) in [
            ("gpu", ComponentKind::GpuPackage, 18),
            ("nvswitch", ComponentKind::NetworkAsic, 72),
        ] {
            let id = format!("nvidia.{product}.{component}.v1");
            let bound = registry.bind(&id, &ports(width), &BTreeMap::new()).unwrap();
            assert_eq!(bound.specification.kind, kind);
            assert_eq!(bound.specification.terminals.len(), width);
            assert!(!bound.specification.inventory_complete);
            assert!(bound.specification.cable.is_none());
            assert!(bound
                .facts
                .get("capacity")
                .is_none_or(|q| q.value.is_none()));
            let mode = &bound.modes["nvlink5"];
            assert_eq!(mode.protocol, Protocol::Nvlink);
            assert_eq!(mode.generation, Some(5));
            assert_eq!(
                mode.rate_bps, None,
                "aggregate bidirectional rates are not per-link operating rates"
            );
            assert_eq!(mode.lanes, None);
            for (i, terminal) in bound.specification.terminals.iter().enumerate() {
                assert_eq!(terminal.id, format!("nvlink{i}"));
                assert!(
                    terminal.connector.is_none(),
                    "logical link ports are not connector pinouts"
                );
            }
            assert!(registry
                .bind(&id, &ports(width - 1), &BTreeMap::new())
                .is_err());
        }
    }
}

#[test]
fn vendor_trays_keep_physical_envelope_separate_from_chip_population() {
    let registry = catalog();
    for product in ["gb200", "gb300"] {
        for (component, kind, width, count) in [
            ("compute_tray", ComponentKind::Computer, 72, Some(4)),
            ("switch_tray", ComponentKind::Switch, 144, None),
        ] {
            let id = format!("nvidia.{product}.{component}.v1");
            let bound = registry.bind(&id, &ports(width), &BTreeMap::new()).unwrap();
            assert_eq!(bound.specification.kind, kind);
            assert_eq!(bound.facts["rack_units"].value, Some(1));
            assert_eq!(bound.facts.get("gpu_count").and_then(|q| q.value), count);
            assert!(bound.facts.get("length").is_none_or(|q| q.value.is_none()));
            assert!(bound.facts.get("power").is_none_or(|q| q.value.is_none()));
            let children = if component == "compute_tray" { 4 } else { 2 };
            let child_width = width / children;
            for (i, terminal) in bound.specification.terminals.iter().enumerate() {
                let export = terminal
                    .export
                    .as_ref()
                    .expect("wrapper must preserve chip owner");
                let group = if component == "compute_tray" {
                    "gpus"
                } else {
                    "asics"
                };
                assert_eq!(
                    export.instance,
                    [format!("{group}[{}]", i / child_width), "chip".into()]
                );
                assert_eq!(export.interface, "nvlink");
                assert_eq!(export.bit, i % child_width);
            }
        }
    }
}

#[test]
fn every_vendor_specification_has_product_scoped_primary_evidence() {
    let registry = catalog();
    assert!(registry.components.contains_key("nvidia.gb200.gpu.v1"));
    let evidence: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(root().join("specifications/nvidia/nvl72.sources.json")).unwrap(),
    )
    .unwrap();
    for (id, specification) in &registry.components {
        if !id.starts_with("nvidia.") {
            continue;
        }
        let record = &evidence["components"][id];
        assert_eq!(
            record["product"],
            if id.contains("gb200") {
                "DGX GB200 NVL72"
            } else {
                "DGX GB300 NVL72"
            }
        );
        assert_eq!(record["retrieved"], "2026-10-16");
        assert_eq!(record["hardware_revision"], serde_json::Value::Null);
        assert_eq!(record["source_url"], specification.source.reference);
        assert_eq!(record["document_revision"], specification.source.revision);
        assert!(
            specification
                .source
                .reference
                .starts_with("https://docs.nvidia.com/")
                || specification
                    .source
                    .reference
                    .starts_with("https://developer.nvidia.com/")
        );
        assert!(!record["sections"].as_array().unwrap().is_empty());
        assert!(!record["unknowns"].as_array().unwrap().is_empty());
    }
}

/// RT-ARCH-150: every fact of the GB300 NVSwitch, compute-tray and switch-tray
/// entries must name a source whose recorded product scope covers GB300, with
/// an exact section and statement. A GB200-only source can never back a GB300
/// fact, and model conventions must say they are conventions.
#[test]
fn gb300_tray_and_switch_facts_cite_gb300_scoped_sources() {
    let catalog_json: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(root().join("specifications/nvidia/nvl72.json")).unwrap(),
    )
    .unwrap();
    let evidence: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(root().join("specifications/nvidia/nvl72.sources.json")).unwrap(),
    )
    .unwrap();
    let sources = evidence["sources"].as_object().unwrap();
    let covers_gb300 = |key: &str| -> bool {
        let source = &sources[key];
        let scoped = source["product_scope"].as_array().is_some_and(|scope| {
            scope
                .iter()
                .any(|p| p.as_str().is_some_and(|p| p.contains("GB300")))
        });
        scoped
            && source["retrieved"].as_str().is_some_and(|d| d.len() == 10)
            && source["sha256"].as_str().is_some_and(|h| h.len() == 64)
    };
    // A joint-scope document needs retained evidence that its scope includes GB300.
    for (key, source) in sources {
        if let Some(scope) = source["product_scope"].as_array() {
            if scope.len() > 1 {
                let scope_evidence = &source["scope_evidence"];
                let by = scope_evidence["source"].as_str().unwrap_or_else(|| {
                    panic!("joint-scope source {key} lacks scope_evidence.source")
                });
                assert!(
                    sources.contains_key(by),
                    "{key} scope evidence {by} missing"
                );
                assert!(scope_evidence["statement"]
                    .as_str()
                    .is_some_and(|s| s.contains("GB300")));
            }
        }
    }
    let component = |id: &str| -> &serde_json::Value {
        catalog_json["components"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap()
    };
    let distinct_children = |id: &str| -> usize {
        component(id)["terminals"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["export"]["instance"][0].as_str().unwrap().to_string())
            .collect::<std::collections::BTreeSet<_>>()
            .len()
    };
    let terminals = |id: &str| component(id)["terminals"].as_array().unwrap().len() as i64;
    let literal = |id: &str, fact: &str| component(id)["facts"][fact]["value"]["literal"].as_i64();
    let nvswitch = "nvidia.gb300.nvswitch.v1";
    let compute = "nvidia.gb300.compute_tray.v1";
    let switch = "nvidia.gb300.switch_tray.v1";
    let expected: [(&str, Vec<(&str, Option<i64>)>); 3] = [
        (
            nvswitch,
            vec![
                ("nvlink_terminal_count", Some(terminals(nvswitch))),
                ("nvlink_generation", Some(5)),
                ("forwarding", None),
            ],
        ),
        (
            compute,
            vec![
                ("gpu_count", literal(compute, "gpu_count")),
                ("rack_units", literal(compute, "rack_units")),
                (
                    "gpu_package_population",
                    Some(distinct_children(compute) as i64),
                ),
                ("grace_cpu_package_count", Some(2)),
                ("nvlink_terminal_count", Some(terminals(compute))),
                ("nvlink_generation", Some(5)),
            ],
        ),
        (
            switch,
            vec![
                ("rack_units", literal(switch, "rack_units")),
                (
                    "nvswitch_asic_count",
                    Some(distinct_children(switch) as i64),
                ),
                ("nvlink_terminal_count", Some(terminals(switch))),
                ("nvlink_generation", Some(5)),
                ("switch_tier", None),
            ],
        ),
    ];
    assert_eq!(literal(compute, "gpu_count"), Some(4));
    assert_eq!(distinct_children(compute), 4);
    assert_eq!(distinct_children(switch), 2);
    for (id, facts) in expected {
        let record = &evidence["components"][id];
        let fact_sources = record["fact_sources"]
            .as_object()
            .unwrap_or_else(|| panic!("{id} has no fact_sources"));
        for authored in component(id)["facts"].as_object().unwrap().keys() {
            assert!(
                fact_sources.contains_key(authored),
                "{id} authored fact {authored} has no fact source"
            );
        }
        assert!(
            covers_gb300(record["primary_source"].as_str().unwrap_or("")),
            "{id} primary source must cover GB300"
        );
        for (key, value) in facts {
            let fact = &fact_sources
                .get(key)
                .unwrap_or_else(|| panic!("{id} fact {key} has no fact source"));
            match fact["classification"].as_str() {
                Some("vendor_fact") => {
                    let source = fact["source"].as_str().unwrap();
                    assert!(
                        covers_gb300(source),
                        "{id}.{key} cites {source}, which does not cover GB300"
                    );
                    assert!(fact["section"].as_str().is_some_and(|s| !s.is_empty()));
                    assert!(fact["statement"].as_str().is_some_and(|s| !s.is_empty()));
                    assert_eq!(fact["value"].as_i64(), value, "{id}.{key} value");
                    assert!(value.is_some(), "{id}.{key} vendor fact needs a value");
                    for corroboration in fact["corroboration"].as_array().into_iter().flatten() {
                        let by = corroboration["source"].as_str().unwrap();
                        assert!(
                            covers_gb300(by),
                            "{id}.{key} corroboration {by} does not cover GB300"
                        );
                        assert!(corroboration["statement"]
                            .as_str()
                            .is_some_and(|s| !s.is_empty()));
                    }
                }
                Some("model_convention") => {
                    assert!(
                        value.is_none(),
                        "{id}.{key} convention must not carry a hardware value"
                    );
                    assert!(fact["basis"].as_str().is_some_and(|s| !s.is_empty()));
                }
                other => panic!("{id}.{key} has unsupported classification {other:?}"),
            }
        }
    }
}

#[test]
fn real_verilog_generate_preserves_each_tray_chip_and_exported_link() {
    use fabric_verilog::{elaborate::Elaborator, project::Project};
    let temp = tempfile::tempdir().unwrap();
    fs::copy(
        root().join("libraries/devices/nvidia_nvl72.v"),
        temp.path().join("devices.v"),
    )
    .unwrap();
    fs::copy(
        root().join("specifications/nvidia/nvl72.json"),
        temp.path().join("specifications.json"),
    )
    .unwrap();
    fs::write(
        temp.path().join("design.json"),
        r#"{
        "format":"computwin.design.v1", "top":"design",
        "sources":["design.v","devices.v"], "specifications":["specifications.json"]
    }"#,
    )
    .unwrap();
    fs::write(
        temp.path().join("design.v"),
        r#"
        module design;
            wire [71:0] a,b;
            wire [143:0] c,d;
            rt_gb200_compute_tray compute200(.nvlink(a));
            rt_gb300_compute_tray compute300(.nvlink(b));
            rt_gb200_switch_tray switch200(.nvlink(c));
            rt_gb300_switch_tray switch300(.nvlink(d));
        endmodule
    "#,
    )
    .unwrap();
    let project = Project::load(temp.path().join("design.json")).unwrap();
    let design = Elaborator::default()
        .elaborate(&project, &BTreeMap::new())
        .unwrap();
    let registry = catalog();
    let mut counts = BTreeMap::new();
    for instance in &design.instances {
        let Some(id) = &instance.specification else {
            continue;
        };
        let module = &design.modules[&instance.module_type];
        let interfaces = module
            .ports
            .iter()
            .map(|(name, p)| {
                (
                    name.clone(),
                    HdlPort {
                        direction: PortDirection::Inout,
                        width: p.bits.len(),
                    },
                )
            })
            .collect();
        let bound = registry
            .bind(id, &interfaces, &module.typed_parameters)
            .unwrap();
        *counts.entry(bound.specification.kind).or_insert(0) += 1;
        for terminal in &bound.specification.terminals {
            let Some(export) = &terminal.export else {
                continue;
            };
            let child = export.instance.join(".");
            let child_bits = &module.cells[&child].connections[&export.interface];
            let outer_bit = terminal.logical_index.unwrap() as usize;
            assert_eq!(
                child_bits.get(export.bit),
                module.ports["nvlink"].bits.get(outer_bit),
                "export must agree with HDL wiring at {} terminal {}",
                instance.path.canonical(),
                terminal.id
            );
        }
    }
    assert_eq!(counts[&ComponentKind::Computer], 2);
    assert_eq!(counts[&ComponentKind::Switch], 2);
    assert_eq!(counts[&ComponentKind::GpuPackage], 8);
    assert_eq!(counts[&ComponentKind::NetworkAsic], 4);
    assert_eq!(counts[&ComponentKind::CpuPackage], 4);
}
