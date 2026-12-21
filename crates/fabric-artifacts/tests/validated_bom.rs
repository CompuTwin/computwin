use fabric_artifacts::{
    generate_artifacts, generate_validated_bom, generate_validated_cable_schedule,
    generate_validated_costed_bom, generate_validated_materialized_bom,
    generate_validated_panel_face_sheets, validated_materialized_bom_receipt_path, ArtifactOptions,
    BomLine, Money, ResolvedCost,
};
use fabric_engine::materialization::materialize;
use fabric_model::connector_id;
use fabric_model::schema::NodeKind;
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, ConnectorDef, FabricDef, GraphHierarchyNodeDef,
    MaterializeDefaults, PartSpec, PatchPanelDef, PortDef, PortDirection, Provenance, RackDef,
    SwitchDef, Unverified,
};
use fabric_trust::{validate_fabricdef_root, validate_materialized_view, Validated};
use sha2::{Digest, Sha256};

fn part(part_number: &str, qty: u32) -> PartSpec {
    PartSpec {
        manufacturer: "RackTwin".to_string(),
        part_number: part_number.to_string(),
        sku: None,
        vendor: None,
        model: None,
        description: None,
        uom: "ea".to_string(),
        qty,
        tags: Vec::new(),
        unit_price: None,
        currency: None,
    }
}

fn compute_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("validated-bom-fixture");
    for idx in 0..2 {
        fabric.add_compute(ComputeDef {
            name: format!("compute-{idx}"),
            path: format!("compute-{idx}"),
            num_nics: 1,
            ports: vec![PortDef {
                index: 0,
                path: format!("compute-{idx}.nic0"),
                direction: PortDirection::Up,
            }],
            num_nvlink_ports: 0,
            nvlink_ports: Vec::new(),
            location: None,
            position_3d: None,
            part: Some(part("GPU-NODE", 1)),
            height_u: Some(1),
        });
    }
    add_explicit_device_hierarchy(&mut fabric);
    fabric
}

fn connected_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("validated-artifacts-fixture");
    fabric.add_switch(SwitchDef {
        name: "leaf0".into(),
        path: "dc.leaf0".into(),
        tier: "leaf".into(),
        num_ports: 1,
        populated_ports: None,
        ports: vec![PortDef {
            index: 0,
            path: "dc.leaf0.p0".into(),
            direction: PortDirection::Down,
        }],
        location: None,
        position_3d: None,
        part: Some(part("LEAF-SWITCH", 1)),
        height_u: Some(1),
    });
    fabric.add_compute(ComputeDef {
        name: "node0".into(),
        path: "dc.node0".into(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: "dc.node0.nic0".into(),
            direction: PortDirection::Up,
        }],
        num_nvlink_ports: 0,
        nvlink_ports: Vec::new(),
        location: None,
        position_3d: None,
        part: Some(part("GPU-NODE", 1)),
        height_u: Some(1),
    });
    fabric.add_connection(ConnectionDef {
        src_path: "dc.node0.nic0".into(),
        dst_path: "dc.leaf0.p0".into(),
        positions: 2,
        length_nm: Some(fabric_model::Length::from_cm(350).unwrap()),
        length_unknown: None,
        cable_name: Some("CAB-TEST-1".into()),
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    });
    fabric.add_connector(ConnectorDef {
        authored_cable_id: None,
        id: connector_id::direct("dc.node0.nic0", "dc.leaf0.p0"),
        connector_type: "LcDuplex".into(),
        bind_port: Some("dc.node0.nic0".into()),
        parent: None,
        parent_index: None,
        position: None,
        mate_key: Some("CAB-TEST-1".into()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: Some(3.5),
        part: None,
        medium: Some(CableMedium::Fiber),
    });
    fabric.add_connector(ConnectorDef {
        authored_cable_id: None,
        id: connector_id::direct("dc.leaf0.p0", "dc.node0.nic0"),
        connector_type: "LcDuplex".into(),
        bind_port: Some("dc.leaf0.p0".into()),
        parent: None,
        parent_index: None,
        position: None,
        mate_key: Some("CAB-TEST-1".into()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: Some(3.5),
        part: None,
        medium: Some(CableMedium::Fiber),
    });
    add_explicit_device_hierarchy(&mut fabric);
    fabric
}

fn opaque_port_identity_fabric() -> FabricDef {
    let compute_port = "opaque/compute.port/beta";
    let switch_port = "opaque/switch.port/alpha";
    let mut fabric = FabricDef::new("opaque-port-identity-fixture");
    fabric.add_switch(SwitchDef {
        name: "leaf0".into(),
        path: "switch-owner".into(),
        tier: "leaf".into(),
        num_ports: 1,
        populated_ports: None,
        ports: vec![PortDef {
            index: 0,
            path: switch_port.into(),
            direction: PortDirection::Down,
        }],
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
    });
    fabric.add_compute(ComputeDef {
        name: "node0".into(),
        path: "compute-owner".into(),
        num_nics: 1,
        ports: vec![PortDef {
            index: 0,
            path: compute_port.into(),
            direction: PortDirection::Up,
        }],
        num_nvlink_ports: 0,
        nvlink_ports: Vec::new(),
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
    });
    fabric.add_connection(ConnectionDef {
        src_path: compute_port.into(),
        dst_path: switch_port.into(),
        positions: 2,
        length_nm: Some(fabric_model::Length::from_cm(350).unwrap()),
        length_unknown: None,
        cable_name: Some("CAB-OPAQUE-1".into()),
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    });
    fabric.add_connector(ConnectorDef {
        authored_cable_id: None,
        id: connector_id::direct(compute_port, switch_port),
        connector_type: "LcDuplex".into(),
        bind_port: Some(compute_port.into()),
        parent: Some("compute-owner".into()),
        parent_index: Some(0),
        position: None,
        mate_key: Some("CAB-OPAQUE-1".into()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: Some(3.5),
        part: None,
        medium: Some(CableMedium::Fiber),
    });
    fabric.add_connector(ConnectorDef {
        authored_cable_id: None,
        id: connector_id::direct(switch_port, compute_port),
        connector_type: "LcDuplex".into(),
        bind_port: Some(switch_port.into()),
        parent: Some("switch-owner".into()),
        parent_index: Some(0),
        position: None,
        mate_key: Some("CAB-OPAQUE-1".into()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: Some(3.5),
        part: None,
        medium: Some(CableMedium::Fiber),
    });
    add_explicit_device_hierarchy(&mut fabric);
    fabric
}

fn nvlink_opaque_connector_fabric() -> FabricDef {
    let left_port = "opaque/nvlink.left";
    let right_port = "opaque/nvlink.right";
    let mut fabric = FabricDef::new("nvlink-opaque-connector-fixture");
    for (name, port) in [("compute-left", left_port), ("compute-right", right_port)] {
        fabric.add_compute(ComputeDef {
            name: name.into(),
            path: name.into(),
            num_nics: 1,
            ports: vec![PortDef {
                index: 0,
                path: format!("{name}.nic0"),
                direction: PortDirection::Up,
            }],
            num_nvlink_ports: 1,
            nvlink_ports: vec![PortDef {
                index: 0,
                path: port.into(),
                direction: PortDirection::Fabric,
            }],
            location: None,
            position_3d: None,
            part: None,
            height_u: Some(1),
        });
    }
    fabric.add_connection(ConnectionDef {
        src_path: left_port.into(),
        dst_path: right_port.into(),
        positions: 8,
        length_nm: Some(fabric_model::Length::from_cm(75).unwrap()),
        length_unknown: None,
        cable_name: Some("NVL-OPAQUE-1".into()),
        segment_cable_ids: Vec::new(),
        bundle_name: None,
        medium: CableMedium::Copper,
        mate_key: None,
        polarity: None,
    });
    fabric.add_connector(ConnectorDef {
        authored_cable_id: None,
        id: fabric_model::connector_id::ConnectorId::Opaque("opaque-connector-left".into()),
        connector_type: "Mpo8".into(),
        bind_port: Some(left_port.into()),
        parent: Some("compute-left".into()),
        parent_index: Some(0),
        position: None,
        mate_key: Some("NVL-OPAQUE-1".into()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: Some(0.75),
        part: None,
        medium: Some(CableMedium::Copper),
    });
    fabric.add_connector(ConnectorDef {
        authored_cable_id: None,
        id: fabric_model::connector_id::ConnectorId::Opaque("opaque-connector-right".into()),
        connector_type: "Mpo8".into(),
        bind_port: Some(right_port.into()),
        parent: Some("compute-right".into()),
        parent_index: Some(0),
        position: None,
        mate_key: Some("NVL-OPAQUE-1".into()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: Some(0.75),
        part: None,
        medium: Some(CableMedium::Copper),
    });
    add_explicit_device_hierarchy(&mut fabric);
    fabric
}

fn add_explicit_device_hierarchy(fabric: &mut FabricDef) {
    let mut traversal_order = 0u32;
    for switch in &fabric.switches {
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: switch.name.clone(),
            path: switch.path.clone(),
            parent_path: None,
            kind: NodeKind::Switch,
            logical_plane_ordinal: None,
            sibling_order: traversal_order,
            traversal_order,
        });
        traversal_order += 1;
    }
    for compute in &fabric.computes {
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: compute.name.clone(),
            path: compute.path.clone(),
            parent_path: None,
            kind: NodeKind::Compute,
            logical_plane_ordinal: None,
            sibling_order: traversal_order,
            traversal_order,
        });
        traversal_order += 1;
    }
}

fn unverified<T>(value: T, source: &str) -> Unverified<T> {
    Unverified::new(value, Provenance::with_source("validated-bom-test", source))
}

fn trusted_materialized_view(fabric: FabricDef) -> Validated<fabric_model::MaterializedView> {
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize");
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::validated_bom::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    validate_materialized_view(&trusted_fabric, unverified(view, "view"))
        .expect("validated materialized view")
}

#[cfg(unix)]
fn with_trailing_separator(path: &std::path::Path) -> std::path::PathBuf {
    let mut path = path.as_os_str().to_os_string();
    path.push("/");
    path.into()
}

fn panel_fabric(panel_ids: &[&str]) -> FabricDef {
    let mut fabric = FabricDef::new("opaque-panel-identity-fixture");
    for (index, panel_id) in panel_ids.iter().enumerate() {
        let rack_id = format!("opaque-rack-{index}");
        fabric.add_rack(RackDef {
            id: rack_id.clone(),
            row: None,
            position: None,
            position_3d: None,
            rack_type: "standard".into(),
            template: None,
            part: None,
            rotation_udeg: None,
            orientation: None,
            envelope_mm: None,
        });
        fabric.add_panel(PatchPanelDef {
            front_ports: None,
            back_ports: None,
            geometry: None,
            row_layout: None,
            id: (*panel_id).into(),
            rack_id: rack_id.clone(),
            positions: 1,
            connector_type: "LcDuplex".into(),
            panel_type: "patch".into(),
            label: None,
            position_3d: None,
            height_u: Some(1),
            tray: None,
            part: None,
            modules: Vec::new(),
            accessories: Vec::new(),
            template: None,
            wiring: None,
            front_connector: None,
            back_connector: None,
            back_positions: None,
        });
        fabric.record_graph_hierarchy_node(rack_id.clone(), rack_id.clone(), None, NodeKind::Rack);
        fabric.record_graph_hierarchy_node(
            (*panel_id).into(),
            (*panel_id).into(),
            Some(rack_id),
            NodeKind::PatchPanel,
        );
    }
    fabric
        .finalize_graph_hierarchy()
        .expect("finalize panel fixture hierarchy");
    fabric
}

fn usd(text: &str) -> Money {
    Money::parse_with_code(text, "USD").expect("exact USD fixture")
}

fn fixture_cost(item: &BomLine) -> anyhow::Result<ResolvedCost> {
    let part_number = item.part.as_ref().map(|part| part.part_number.as_str());
    let (part_key, part_number, unit_price) = match item.category.as_str() {
        "switch" if part_number == Some("LEAF-SWITCH") => {
            ("leaf-switch", "LEAF-SWITCH", Some(usd("1000")))
        }
        "compute" => ("gpu-node", "GPU-NODE", Some(usd("250"))),
        "cable"
            if item.part.is_none()
                && item.strands == Some(2)
                && item.length_m == Some(3.5)
                && item.connector_a.as_deref() == Some("1xLcDuplex") =>
        {
            ("lc-3.5m", "LC-DUPLEX-3.5M", Some(usd("10")))
        }
        _ => ("", "", None),
    };

    Ok(ResolvedCost {
        part_key: (!part_key.is_empty()).then(|| part_key.to_string()),
        part_number: (!part_number.is_empty()).then(|| part_number.to_string()),
        unit_price,
        currency: "USD".to_string(),
    })
}

fn exact_part_cost(item: &BomLine) -> anyhow::Result<ResolvedCost> {
    let part = item.part.as_ref().expect("fixture exact part");
    let unit_price = match part.manufacturer.as_str() {
        "Vendor-A" => usd("100"),
        "Vendor-B" => usd("200"),
        manufacturer => panic!("unexpected fixture manufacturer {manufacturer}"),
    };
    Ok(ResolvedCost {
        part_key: Some(format!("{}:{}", part.manufacturer, part.part_number)),
        part_number: Some(part.part_number.clone()),
        unit_price: Some(unit_price),
        currency: "USD".into(),
    })
}

fn rejecting_cost(_item: &BomLine) -> anyhow::Result<ResolvedCost> {
    anyhow::bail!("invalid/rejected catalog row")
}

fn conflicting_currency_cost(_item: &BomLine) -> anyhow::Result<ResolvedCost> {
    Ok(ResolvedCost {
        part_key: Some("BAD".into()),
        part_number: Some("BAD".into()),
        unit_price: Some(Money::parse_with_code("1", "EUR").unwrap()),
        currency: "USD".into(),
    })
}

#[test]
fn bom_egress_requires_validated_materialized_view() {
    let fabric = compute_fabric();
    let trusted_view = trusted_materialized_view(fabric);

    let dir = tempfile::tempdir().expect("temp output");
    let path = generate_validated_materialized_bom(&trusted_view, dir.path()).expect("write bom");
    let csv = std::fs::read_to_string(path).expect("read bom");
    let receipt_path = validated_materialized_bom_receipt_path(dir.path());
    let receipt: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(receipt_path).expect("read receipt"))
            .expect("parse receipt");

    assert!(csv.starts_with(
        "category,component,description,specification,part_status,manufacturer,part_number,\
         model,vendor,sku,uom,role,connector_a,connector_b,medium,strands,length_m,form_factor,\
         capacity_gbps,height_u,quantity\n"
    ));
    assert!(
        csv.contains("compute,compute-0,compute node,,bound,RackTwin,GPU-NODE,,,,ea,,,,,,,,,,1")
    );
    assert!(
        csv.contains("compute,compute-1,compute node,,bound,RackTwin,GPU-NODE,,,,ea,,,,,,,,,,1")
    );
    assert_eq!(receipt["artifact"], "validated_materialized_bom.csv");
    assert_eq!(receipt["links"][0]["obligation"], "root.fabricdef");
    assert_eq!(
        receipt["links"][1]["obligation"],
        "materialize.fabricdef_to_materialized_view"
    );
}

#[test]
fn rt_arch_038_materialized_bom_receipt_binds_exact_csv_bytes() {
    let trusted_view = trusted_materialized_view(compute_fabric());
    let dir = tempfile::tempdir().expect("temp output");
    let artifact =
        generate_validated_materialized_bom(&trusted_view, dir.path()).expect("write BOM");
    let artifact_bytes = std::fs::read(&artifact).expect("read exact emitted BOM bytes");
    let expected_digest = format!("sha256:{:x}", Sha256::digest(&artifact_bytes));
    let receipt: serde_json::Value = serde_json::from_slice(
        &std::fs::read(validated_materialized_bom_receipt_path(dir.path()))
            .expect("read artifact receipt"),
    )
    .expect("parse artifact receipt");

    assert_eq!(receipt["receipt_format"], "computwin.artifact-receipt.v1");
    assert_eq!(
        receipt["artifact_digest"], expected_digest,
        "RT-ARCH-038 requires the artifact receipt to commit to the exact final CSV bytes"
    );
    assert_eq!(receipt["artifact_size_bytes"], artifact_bytes.len());
    assert_eq!(receipt["links"][0]["obligation"], "root.fabricdef");
    assert_eq!(
        receipt["links"][1]["obligation"],
        "materialize.fabricdef_to_materialized_view"
    );
}

#[test]
fn materialized_bom_regeneration_rebinds_receipt_to_new_exact_bytes() {
    let first_view = trusted_materialized_view(compute_fabric());
    let dir = tempfile::tempdir().expect("temp output");
    let artifact = generate_validated_materialized_bom(&first_view, dir.path())
        .expect("write first BOM generation");
    let first_bytes = std::fs::read(&artifact).expect("read first BOM bytes");
    let first_digest = format!("sha256:{:x}", Sha256::digest(&first_bytes));

    let mut changed_fabric = compute_fabric();
    changed_fabric.computes[0].part = Some(part("GPU-NODE-V2", 1));
    let changed_view = trusted_materialized_view(changed_fabric);
    generate_validated_materialized_bom(&changed_view, dir.path()).expect("replace BOM generation");

    let changed_bytes = std::fs::read(&artifact).expect("read changed BOM bytes");
    let changed_digest = format!("sha256:{:x}", Sha256::digest(&changed_bytes));
    let receipt: serde_json::Value = serde_json::from_slice(
        &std::fs::read(validated_materialized_bom_receipt_path(dir.path()))
            .expect("read changed receipt"),
    )
    .expect("parse changed receipt");
    assert_ne!(changed_bytes, first_bytes);
    assert_ne!(changed_digest, first_digest);
    assert_eq!(receipt["artifact_digest"], changed_digest);
    assert_eq!(receipt["artifact_size_bytes"], changed_bytes.len());
}

#[test]
fn a_materialized_bom_receipt_in_another_format_is_rejected_and_preserved() {
    let view = trusted_materialized_view(compute_fabric());
    let dir = tempfile::tempdir().unwrap();
    let artifact = generate_validated_materialized_bom(&view, dir.path()).unwrap();
    let receipt = validated_materialized_bom_receipt_path(dir.path());
    let old_artifact = std::fs::read(&artifact).unwrap();
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
    value["receipt_format"] = "racktwin.artifact-receipt.v1".into();
    let old_receipt = serde_json::to_vec(&value).unwrap();
    std::fs::write(&receipt, &old_receipt).unwrap();
    let error = generate_validated_materialized_bom(&view, dir.path()).unwrap_err();
    assert!(
        format!("{error:#}").contains(
            "unsupported validated BOM receipt format: found racktwin.artifact-receipt.v1, \
             accepted computwin.artifact-receipt.v1"
        ),
        "{error:#}"
    );
    assert_eq!(std::fs::read(artifact).unwrap(), old_artifact);
    assert_eq!(std::fs::read(receipt).unwrap(), old_receipt);
}

#[test]
fn failed_materialized_bom_regeneration_preserves_previous_bound_pair() {
    let first_view = trusted_materialized_view(compute_fabric());
    let dir = tempfile::tempdir().expect("temp output");
    let artifact = generate_validated_materialized_bom(&first_view, dir.path())
        .expect("write first BOM generation");
    let receipt_path = validated_materialized_bom_receipt_path(dir.path());
    let first_bytes = std::fs::read(&artifact).expect("read first BOM bytes");
    let first_receipt = std::fs::read(&receipt_path).expect("read first receipt bytes");

    let stale_stage = dir
        .path()
        .join(".validated_materialized_bom.receipt.computwin-v1.tmp");
    std::fs::write(&stale_stage, b"occupied").expect("install staging failure");
    let mut changed_fabric = compute_fabric();
    changed_fabric.computes[0].part = Some(part("GPU-NODE-V2", 1));
    let changed_view = trusted_materialized_view(changed_fabric);

    let error = generate_validated_materialized_bom(&changed_view, dir.path())
        .expect_err("stale staging evidence must fail before publication");

    assert!(
        error.to_string().contains("stale staging file"),
        "{error:#}"
    );
    assert_eq!(
        std::fs::read(&artifact).expect("read retained BOM"),
        first_bytes
    );
    assert_eq!(
        std::fs::read(&receipt_path).expect("read retained receipt"),
        first_receipt
    );
}

#[cfg(unix)]
#[test]
fn materialized_bom_rejects_symlinked_output_root_with_trailing_separator() {
    use std::os::unix::fs::symlink;

    let trusted_view = trusted_materialized_view(compute_fabric());
    let root = tempfile::tempdir().expect("temporary containment root");
    let outside = root.path().join("outside");
    let output_link = root.path().join("authorized-output");
    std::fs::create_dir_all(&outside).expect("create outside target");
    symlink(&outside, &output_link).expect("install hostile output symlink");
    let ambiguous_output = with_trailing_separator(&output_link);

    let error = generate_validated_materialized_bom(&trusted_view, &ambiguous_output)
        .expect_err("a trailing separator must not bypass the output-root symlink check");

    assert!(
        error.to_string().contains("may not be a symlink"),
        "{error:#}"
    );
    assert_eq!(
        std::fs::read_dir(&outside)
            .expect("read outside target")
            .count(),
        0,
        "no BOM or receipt bytes may be written through the symlink"
    );
}

#[test]
fn validated_costed_bom_uses_materialized_view_rows() {
    let trusted_view = trusted_materialized_view(connected_fabric());
    let dir = tempfile::tempdir().expect("temp output");

    let summary = generate_validated_costed_bom(&trusted_view, fixture_cost, dir.path())
        .expect("write costed BOM");
    let rows = crate::support::csv_maps(&summary.path);
    let priced = |category: &str| {
        rows.iter()
            .filter(|row| row["category"] == category)
            .map(|row| {
                (
                    row["price_status"].as_str(),
                    row["price_key"].as_str(),
                    row["price_part_number"].as_str(),
                    row["unit_price"].as_str(),
                    row["quantity"].as_str(),
                    row["line_total"].as_str(),
                    row["currency"].as_str(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        priced("switch"),
        [(
            "priced",
            "leaf-switch",
            "LEAF-SWITCH",
            "1000.00",
            "1",
            "1000.00",
            "USD"
        )]
    );
    assert_eq!(
        priced("compute"),
        [("priced", "gpu-node", "GPU-NODE", "250.00", "1", "250.00", "USD")]
    );
    assert_eq!(
        priced("cable"),
        [(
            "priced",
            "lc-3.5m",
            "LC-DUPLEX-3.5M",
            "10.00",
            "1",
            "10.00",
            "USD"
        )]
    );
    let totals = rows
        .iter()
        .filter(|row| !row["price_status"].starts_with("priced") || row["category"].is_empty())
        .map(|row| {
            (
                row["price_status"].as_str(),
                row["line_total"].as_str(),
                row["currency"].as_str(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(totals, [("grand_total", "1260.00", "USD")], "{rows:?}");
    assert_eq!(summary.totals.get("USD"), Some(&usd("1260")));
    assert_eq!(summary.unpriced_count, 0);
}

#[test]
fn rejected_cost_never_creates_partial_purchasing_output() {
    let trusted_view = trusted_materialized_view(connected_fabric());
    let resolvers: [fn(&BomLine) -> anyhow::Result<ResolvedCost>; 2] =
        [rejecting_cost, conflicting_currency_cost];
    for resolver in resolvers {
        let dir = tempfile::tempdir().expect("temp output");
        let output = dir.path().join("not-created");
        let error = generate_validated_costed_bom(&trusted_view, resolver, &output)
            .expect_err("invalid or rejected cost must fail closed");
        assert!(format!("{error:#}").contains("pricing rejected"));
        assert!(!output.join("costed_bom.csv").exists());
    }
}

#[test]
fn costed_bom_does_not_merge_contradictory_exact_parts_by_part_number() {
    let mut fabric = FabricDef::new("exact-part-grouping");
    for (index, manufacturer) in ["Vendor-A", "Vendor-B"].into_iter().enumerate() {
        fabric.add_compute(ComputeDef {
            name: format!("node-{index}"),
            path: format!("node-{index}"),
            num_nics: 1,
            ports: vec![PortDef {
                index: 0,
                path: format!("node-{index}.nic0"),
                direction: PortDirection::Up,
            }],
            num_nvlink_ports: 0,
            nvlink_ports: Vec::new(),
            location: None,
            position_3d: None,
            part: Some(PartSpec {
                manufacturer: manufacturer.into(),
                part_number: "SHARED-PART-NUMBER".into(),
                sku: None,
                vendor: None,
                model: Some(format!("model-{index}")),
                description: None,
                uom: "ea".into(),
                qty: 1,
                tags: Vec::new(),
                unit_price: None,
                currency: None,
            }),
            height_u: Some(1),
        });
    }
    add_explicit_device_hierarchy(&mut fabric);
    let trusted_view = trusted_materialized_view(fabric);
    let dir = tempfile::tempdir().expect("temp output");

    let summary = generate_validated_costed_bom(&trusted_view, exact_part_cost, dir.path())
        .expect("write exact-part costed BOM");
    let rows = crate::support::csv_maps(&summary.path);
    let compute_keys = rows
        .iter()
        .filter(|row| row["category"] == "compute")
        .map(|row| row["price_key"].as_str())
        .collect::<Vec<_>>();

    assert_eq!(
        compute_keys,
        ["Vendor-A:SHARED-PART-NUMBER", "Vendor-B:SHARED-PART-NUMBER"],
        "{rows:?}"
    );
    assert_eq!(summary.totals.get("USD"), Some(&usd("300")));
}

#[test]
fn validated_artifacts_emit_materialized_outputs_and_receipt() {
    let trusted_view = trusted_materialized_view(connected_fabric());
    assert!(
        !trusted_view.get().cables.is_empty(),
        "fixture should materialize at least one cable"
    );
    let materialized_cable = &trusted_view.get().cables[0];
    assert_ne!(
        materialized_cable.id, materialized_cable.mate_key,
        "fixture must distinguish public cable identity from internal mate key"
    );
    let cable_id = materialized_cable.id.clone();

    let dir = tempfile::tempdir().expect("temp output");
    let paths = generate_artifacts(
        &trusted_view,
        None,
        dir.path(),
        &ArtifactOptions {
            cable_schedule: true,
            bom: true,
            labels: true,
            face_sheets: true,
            work_orders: false,
        },
    )
    .expect("write validated artifacts");

    let path_names = paths
        .iter()
        .map(|path| {
            path.file_name()
                .expect("file name")
                .to_string_lossy()
                .to_string()
        })
        .collect::<Vec<_>>();
    assert!(path_names.contains(&"cable_schedule.csv".to_string()));
    assert!(path_names.contains(&"bom.csv".to_string()));
    assert!(path_names.contains(&"validated_materialized_bom.csv".to_string()));
    assert!(path_names.contains(&"validated_materialized_bom.receipt.json".to_string()));
    assert!(path_names.contains(&"cable_labels.csv".to_string()));

    let schedule =
        std::fs::read_to_string(dir.path().join("cable_schedule.csv")).expect("read schedule");
    assert!(schedule.starts_with(
        "cable_id,a_device,a_port,b_device,b_port,connector_a,connector_b,strands,length_m,\
         medium,a_label,b_label,a_rack,a_u,b_rack,b_u,a_faceplate,b_faceplate\n"
    ));
    assert!(
        schedule.contains(&format!(
            "{cable_id},dc.node0,dc.node0.nic0,dc.leaf0,dc.leaf0.p0,LcDuplex,LcDuplex,2,3.5"
        )),
        "{schedule}"
    );

    // RT-ARCH-757 labels v3: one short labeled row per cable end.
    let labels_path = dir.path().join("cable_labels.csv");
    assert_eq!(
        crate::support::csv_header(&labels_path),
        ["label", "kind", "id", "end", "device", "port", "rack", "u"]
    );
    let labels = crate::support::csv_maps(&labels_path);
    assert_eq!(
        labels.len(),
        2 * trusted_view.get().cables.len(),
        "{labels:?}"
    );
    let end_of = |end: &str| {
        labels
            .iter()
            .find(|row| row["id"] == cable_id && row["end"] == end)
            .unwrap_or_else(|| panic!("{end} end of {cable_id}: {labels:?}"))
    };
    assert_eq!(end_of("a")["device"], "dc.node0");
    assert_eq!(end_of("b")["port"], "dc.leaf0.p0");
    assert!(labels.iter().all(|row| row["label"].len() <= 16));

    let bom_path = dir.path().join("bom.csv");
    assert_eq!(
        crate::support::csv_header(&bom_path),
        crate::support::BOM_V3_COLUMNS
    );
    let bom = crate::support::csv_maps(&bom_path);
    let quantity_of = |category: &str, part_number: &str| {
        bom.iter()
            .filter(|row| row["category"] == category && row["part_number"] == part_number)
            .map(|row| row["quantity"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(quantity_of("compute", "GPU-NODE"), ["1"], "{bom:?}");
    assert_eq!(quantity_of("switch", "LEAF-SWITCH"), ["1"], "{bom:?}");

    let receipt: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(validated_materialized_bom_receipt_path(dir.path()))
            .expect("read receipt"),
    )
    .expect("parse receipt");
    assert_eq!(
        receipt["links"][1]["obligation"],
        "materialize.fabricdef_to_materialized_view"
    );
}

#[test]
fn cable_schedule_uses_typed_owner_and_preserves_opaque_port_identity() {
    let trusted_view = trusted_materialized_view(opaque_port_identity_fabric());
    let cable = &trusted_view.get().cables[0];
    assert_ne!(cable.id, cable.mate_key);
    let public_id = cable.id.clone();
    let dir = tempfile::tempdir().expect("temp output");

    let path = generate_validated_cable_schedule(&trusted_view, dir.path())
        .expect("write exact cable schedule");
    let schedule = std::fs::read_to_string(path).expect("read cable schedule");

    assert!(
        schedule.contains(&format!(
            "{public_id},compute-owner,opaque/compute.port/beta,switch-owner,opaque/switch.port/alpha,LcDuplex,LcDuplex,2,3.5"
        )),
        "endpoint ownership and PortDef identities must not be recovered by splitting display paths:\n{schedule}"
    );
}

#[test]
fn cable_schedule_preserves_authoritative_custom_connector_geometry() {
    let mut fabric = opaque_port_identity_fabric();
    fabric.connections[0].positions = 6;
    fabric.connections[0].length_nm = Some(fabric_model::Length::from_nm(3740000000));
    for connector in &mut fabric.connectors {
        connector.connector_type = "Strands6".into();
        connector.length_m = Some(3.74);
    }
    let trusted_view = trusted_materialized_view(fabric);
    let dir = tempfile::tempdir().expect("temp output");

    let path = generate_validated_cable_schedule(&trusted_view, dir.path())
        .expect("write custom-geometry cable schedule");
    let schedule = std::fs::read_to_string(path).expect("read cable schedule");

    assert!(
        schedule.contains(",Strands6,Strands6,6,3.74"),
        "custom connector geometry and length must be emitted exactly, never mapped or rounded by heuristics:\n{schedule}"
    );
    assert!(!schedule.contains("LcDuplex"), "{schedule}");
}

#[test]
fn cable_schedule_uses_typed_nvlink_port_ownership_for_bound_opaque_connectors() {
    let trusted_view = trusted_materialized_view(nvlink_opaque_connector_fabric());
    let cable = &trusted_view.get().cables[0];
    assert_ne!(cable.id, cable.mate_key);
    let public_id = cable.id.clone();
    let dir = tempfile::tempdir().expect("temp output");

    let path = generate_validated_cable_schedule(&trusted_view, dir.path())
        .expect("write exact NVLink cable schedule");
    let schedule = std::fs::read_to_string(path).expect("read cable schedule");

    assert!(
        schedule.contains(&format!(
            "{public_id},compute-left,opaque/nvlink.left,compute-right,opaque/nvlink.right,Mpo8,Mpo8,8,0.75"
        )),
        "NVLink PortDefs and bound opaque connector identities must remain exact:\n{schedule}"
    );
}

#[test]
fn unbound_opaque_connector_is_rejected_before_artifact_writing() {
    let fabric = nvlink_opaque_connector_fabric();
    let mut view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize");
    view.connectors[0].bind_port = None;
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::validated_bom::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    let root = tempfile::tempdir().expect("temp root");
    let output = root.path().join("artifacts");
    let trusted_view = match validate_materialized_view(
        &trusted_fabric,
        unverified(view, "view with unbound opaque connector"),
    ) {
        Ok(view) => view,
        Err(error) => {
            assert!(error.to_string().contains("connector"), "{error:#}");
            assert!(
                !output.exists(),
                "trust rejection must precede artifact output"
            );
            return;
        }
    };

    let error = generate_validated_cable_schedule(&trusted_view, &output)
        .expect_err("unbound opaque connector must fail closed");

    assert!(
        error.to_string().contains("no exact PortDef binding"),
        "{error:#}"
    );
    assert!(
        !output.exists(),
        "artifact preflight must fail before creating the output directory"
    );
}

#[test]
fn rt_arch_040_panel_identity_cannot_escape_the_authorized_output_root() {
    // This identity is source-authorized and preserved by materialization, so
    // trust-level panel bijection cannot make the egress regression vacuous.
    let trusted_view = trusted_materialized_view(panel_fabric(&["../../escaped-panel"]));

    let root = tempfile::tempdir().expect("temporary containment root");
    let output = root.path().join("authorized-output");
    let escaped = root.path().join("escaped-panel.csv");

    let paths =
        generate_validated_panel_face_sheets(&trusted_view, &output).expect("write face sheet");

    assert!(
        !escaped.exists(),
        "an opaque topology identity must never select a path outside the authorized output root"
    );
    assert_eq!(paths.len(), 2, "one CSV plus its identity manifest");
    let artifact = paths
        .iter()
        .find(|path| path.extension().and_then(|extension| extension.to_str()) == Some("csv"))
        .expect("encoded panel CSV path");
    assert_eq!(artifact.parent(), Some(output.join("panels").as_path()));
    assert!(
        artifact
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("panel-id-v1-sha256-") && name.ends_with(".csv")),
        "{artifact:?}"
    );
    assert_eq!(
        artifact.file_name().and_then(|name| name.to_str()),
        Some(
            "panel-id-v1-sha256-98f7290b0dbb81d5d009d17a64cff553e1582997663d8848ccea6a990321bce6.csv"
        ),
        "the versioned filename contract must remain deterministic"
    );
    let manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(output.join("panels/manifest.v1.json")).expect("read identity manifest"),
    )
    .expect("parse identity manifest");
    assert_eq!(
        manifest["manifest_format"],
        "computwin.panel-face-sheet-manifest.v1"
    );
    assert_eq!(
        manifest["filename_encoding"],
        "computwin.panel-face-sheet-filename.v1"
    );
    assert_eq!(manifest["entries"][0]["panel_id"], "../../escaped-panel");
    assert_eq!(
        manifest["entries"][0]["relative_path"],
        format!(
            "panels/{}",
            artifact
                .file_name()
                .expect("encoded artifact filename")
                .to_string_lossy()
        )
    );
}

#[test]
fn panel_face_sheet_rows_name_panel_location_and_zero_based_position() {
    let trusted_view = trusted_materialized_view(panel_fabric(&["dc.panelA"]));
    let output = tempfile::tempdir().expect("output");
    generate_validated_panel_face_sheets(&trusted_view, output.path()).expect("face sheets");
    let manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(output.path().join("panels/manifest.v1.json")).expect("manifest"),
    )
    .expect("parse manifest");
    let entry = manifest["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .find(|entry| entry["panel_id"] == "dc.panelA")
        .expect("dc.panelA entry");
    let sheet = output
        .path()
        .join(entry["relative_path"].as_str().expect("relative path"));
    assert_eq!(
        crate::support::csv_header(&sheet),
        [
            "panel",
            "rack",
            "u",
            "zero_based_position",
            "front_terminal",
            "front_faceplate",
            "front_device",
            "front_port",
            "back_terminal",
            "back_faceplate",
            "back_device",
            "back_port",
        ]
    );
    let text = std::fs::read_to_string(&sheet).expect("read sheet");
    let rows: Vec<&str> = text.lines().skip(1).collect();
    assert_eq!(rows.len(), 1, "{text}");
    // The fixture panel has a rack but no rack-U placement: the U is empty.
    assert!(rows[0].starts_with("dc.panelA,opaque-rack-0,,0,"), "{text}");
}

#[test]
fn panel_face_sheet_encoding_is_portable_and_collision_free_for_hostile_identities() {
    let panel_ids = [
        "a/b",
        "a\\b",
        "/absolute",
        "CON",
        "case",
        "CASE",
        "caf\u{e9}",
        "cafe\u{301}",
        "percent%2f..",
    ];
    let trusted_view = trusted_materialized_view(panel_fabric(&panel_ids));
    let root = tempfile::tempdir().expect("temporary containment root");
    let output = root.path().join("authorized-output");

    let paths =
        generate_validated_panel_face_sheets(&trusted_view, &output).expect("write face sheets");

    assert_eq!(paths.len(), panel_ids.len() + 1);
    let panels_dir = output.join("panels");
    let mut case_folded_names = std::collections::BTreeSet::new();
    for path in paths
        .iter()
        .filter(|path| path.extension().and_then(|extension| extension.to_str()) == Some("csv"))
    {
        assert_eq!(path.parent(), Some(panels_dir.as_path()), "{path:?}");
        assert!(path.is_file(), "{path:?}");
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .expect("portable UTF-8 filename");
        assert!(name.starts_with("panel-id-v1-sha256-"), "{name}");
        assert!(name.ends_with(".csv"), "{name}");
        assert!(name.is_ascii(), "{name}");
        assert!(
            case_folded_names.insert(name.to_ascii_lowercase()),
            "encoded filenames must remain distinct on a case-insensitive filesystem: {name}"
        );
    }
    assert_eq!(case_folded_names.len(), panel_ids.len());

    let manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(panels_dir.join("manifest.v1.json")).expect("read identity manifest"),
    )
    .expect("parse identity manifest");
    let entries = manifest["entries"].as_array().expect("manifest entries");
    assert_eq!(entries.len(), panel_ids.len());
    for panel_id in panel_ids {
        let entry = entries
            .iter()
            .find(|entry| entry["panel_id"] == panel_id)
            .unwrap_or_else(|| panic!("manifest must preserve exact panel ID {panel_id:?}"));
        let relative_path = entry["relative_path"]
            .as_str()
            .expect("manifest relative path");
        let bytes = std::fs::read(output.join(relative_path)).expect("read manifested face sheet");
        assert_eq!(
            entry["artifact_digest"],
            format!("sha256:{:x}", Sha256::digest(&bytes))
        );
        assert_eq!(entry["artifact_size_bytes"], bytes.len());
    }
}

#[test]
fn long_panel_identity_uses_bounded_filename_and_exact_manifest_mapping() {
    let long_id = "x".repeat(256);
    let trusted_view = trusted_materialized_view(panel_fabric(&[&long_id]));
    let root = tempfile::tempdir().expect("temporary containment root");
    let output = root.path().join("authorized-output");

    let paths = generate_validated_panel_face_sheets(&trusted_view, &output)
        .expect("long opaque identity must use a bounded safe filename");

    let artifact = paths
        .iter()
        .find(|path| path.extension().and_then(|extension| extension.to_str()) == Some("csv"))
        .expect("encoded panel CSV");
    assert!(
        artifact.file_name().expect("filename").len() < 100,
        "{artifact:?}"
    );
    let manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(output.join("panels/manifest.v1.json")).expect("read manifest"),
    )
    .expect("parse manifest");
    assert_eq!(manifest["entries"][0]["panel_id"], long_id);
}

#[test]
fn panel_face_sheet_regeneration_removes_artifacts_for_deleted_panels() {
    let root = tempfile::tempdir().expect("temporary artifact root");
    let output = root.path().join("authorized-output");
    let initial_view = trusted_materialized_view(panel_fabric(&["panel-a", "panel-b"]));

    generate_validated_panel_face_sheets(&initial_view, &output)
        .expect("write initial two-panel artifact set");
    let initial_manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(output.join("panels/manifest.v1.json")).expect("read initial manifest"),
    )
    .expect("parse initial manifest");
    let removed_relative_path = initial_manifest["entries"]
        .as_array()
        .expect("initial manifest entries")
        .iter()
        .find(|entry| entry["panel_id"] == "panel-b")
        .and_then(|entry| entry["relative_path"].as_str())
        .expect("panel-b manifest path")
        .to_string();
    assert!(output.join(&removed_relative_path).is_file());

    let replacement_view = trusted_materialized_view(panel_fabric(&["panel-a"]));
    generate_validated_panel_face_sheets(&replacement_view, &output)
        .expect("replace with one-panel artifact set");

    assert!(
        !output.join(&removed_relative_path).exists(),
        "a removed panel's prior CSV must not survive a successful set replacement"
    );
    let replacement_manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(output.join("panels/manifest.v1.json")).expect("read replacement manifest"),
    )
    .expect("parse replacement manifest");
    let entries = replacement_manifest["entries"]
        .as_array()
        .expect("replacement manifest entries");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0]["panel_id"], "panel-a");
    assert_eq!(
        std::fs::read_dir(output.join("panels"))
            .expect("read replacement panel set")
            .filter_map(Result::ok)
            .filter(|entry| entry.path().extension().and_then(|ext| ext.to_str()) == Some("csv"))
            .count(),
        1,
        "the on-disk CSV set must agree with the complete replacement manifest"
    );
}

#[test]
fn panel_set_replacement_rejects_regular_csv_not_named_by_prior_manifest() {
    let root = tempfile::tempdir().expect("temporary artifact root");
    let output = root.path().join("authorized-output");
    let trusted_view = trusted_materialized_view(panel_fabric(&["panel-a"]));

    generate_validated_panel_face_sheets(&trusted_view, &output)
        .expect("write initial panel artifact set");
    let manifest_path = output.join("panels/manifest.v1.json");
    let initial_manifest = std::fs::read(&manifest_path).expect("read initial manifest");
    let manifest: serde_json::Value =
        serde_json::from_slice(&initial_manifest).expect("parse initial manifest");
    let face_sheet_path = output.join(
        manifest["entries"][0]["relative_path"]
            .as_str()
            .expect("manifested face-sheet path"),
    );
    let initial_face_sheet = std::fs::read(&face_sheet_path).expect("read initial face sheet");
    let unrelated_path = output.join("panels/operator-notes.csv");
    let unrelated_bytes = b"operator-owned,do-not-delete\n";
    std::fs::write(&unrelated_path, unrelated_bytes).expect("write unrelated regular CSV");

    let error = generate_validated_panel_face_sheets(&trusted_view, &output)
        .expect_err("replacement must reject a regular CSV absent from the prior manifest");

    assert!(
        error
            .to_string()
            .contains("not named by its prior manifest"),
        "{error:#}"
    );
    assert_eq!(
        std::fs::read(&unrelated_path).expect("read retained unrelated CSV"),
        unrelated_bytes,
        "rejection must preserve the caller-owned CSV"
    );
    assert_eq!(
        std::fs::read(&manifest_path).expect("read retained manifest"),
        initial_manifest,
        "rejection must preserve the prior manifest"
    );
    assert_eq!(
        std::fs::read(&face_sheet_path).expect("read retained face sheet"),
        initial_face_sheet,
        "rejection must preserve the prior manifested face sheet"
    );
    for reserved in [".computwin-panels-v1.staged", ".computwin-panels-v1.backup"] {
        assert!(
            !output.join(reserved).exists(),
            "preflight rejection must not leave {reserved}"
        );
    }
}

#[test]
fn panel_set_replacement_rejects_manifested_csv_with_changed_bytes() {
    let root = tempfile::tempdir().expect("temporary artifact root");
    let output = root.path().join("authorized-output");
    let trusted_view = trusted_materialized_view(panel_fabric(&["panel-a"]));
    generate_validated_panel_face_sheets(&trusted_view, &output)
        .expect("write initial panel artifact set");
    let manifest_path = output.join("panels/manifest.v1.json");
    let initial_manifest = std::fs::read(&manifest_path).expect("read initial manifest");
    let manifest: serde_json::Value =
        serde_json::from_slice(&initial_manifest).expect("parse initial manifest");
    let face_sheet_path = output.join(
        manifest["entries"][0]["relative_path"]
            .as_str()
            .expect("manifested face-sheet path"),
    );
    let mut changed_face_sheet = std::fs::read(&face_sheet_path).expect("read initial face sheet");
    changed_face_sheet.extend_from_slice(b"operator,changed,bytes\n");
    std::fs::write(&face_sheet_path, &changed_face_sheet).expect("mutate manifested face sheet");

    let error = generate_validated_panel_face_sheets(&trusted_view, &output)
        .expect_err("replacement must reject changed bytes in a prior manifested artifact");

    assert!(
        error.to_string().contains("artifact_size_bytes")
            || error.to_string().contains("artifact_digest"),
        "{error:#}"
    );
    assert_eq!(
        std::fs::read(&face_sheet_path).expect("read retained changed face sheet"),
        changed_face_sheet,
        "rejection must preserve the changed prior artifact for review"
    );
    assert_eq!(
        std::fs::read(&manifest_path).expect("read retained prior manifest"),
        initial_manifest,
        "rejection must preserve the prior manifest"
    );
}

#[test]
fn panel_set_replacement_rejects_manifest_with_false_artifact_metadata() {
    let root = tempfile::tempdir().expect("temporary artifact root");
    let output = root.path().join("authorized-output");
    let trusted_view = trusted_materialized_view(panel_fabric(&["panel-a"]));
    generate_validated_panel_face_sheets(&trusted_view, &output)
        .expect("write initial panel artifact set");
    let manifest_path = output.join("panels/manifest.v1.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).expect("read initial manifest"))
            .expect("parse initial manifest");
    let face_sheet_path = output.join(
        manifest["entries"][0]["relative_path"]
            .as_str()
            .expect("manifested face-sheet path"),
    );
    let face_sheet_bytes = std::fs::read(&face_sheet_path).expect("read initial face sheet");
    let false_size = manifest["entries"][0]["artifact_size_bytes"]
        .as_u64()
        .expect("manifested artifact size")
        + 1;
    manifest["entries"][0]["artifact_size_bytes"] = serde_json::json!(false_size);
    let false_manifest = serde_json::to_vec_pretty(&manifest).expect("serialize false manifest");
    std::fs::write(&manifest_path, &false_manifest).expect("write false manifest metadata");

    let error = generate_validated_panel_face_sheets(&trusted_view, &output)
        .expect_err("replacement must reject false prior manifest metadata");

    assert!(
        error.to_string().contains("artifact_size_bytes"),
        "{error:#}"
    );
    assert_eq!(
        std::fs::read(&manifest_path).expect("read retained false manifest"),
        false_manifest,
        "rejection must preserve the false manifest for review"
    );
    assert_eq!(
        std::fs::read(&face_sheet_path).expect("read retained face sheet"),
        face_sheet_bytes,
        "rejection must preserve the prior artifact"
    );
}

#[test]
fn portable_panel_fallback_explicitly_rejects_existing_set_replacement() {
    let source = include_str!("../src/lib.rs");
    let start = source
        .find("#[cfg(not(unix))]\nfn write_prepared_panel_face_sheets")
        .expect("portable panel fallback source");
    let end = source[start..]
        .find("\nfn public_cable_id")
        .map(|offset| start + offset)
        .expect("portable panel fallback boundary");
    let fallback = &source[start..end];

    assert!(
        fallback.contains("existing panel artifact set replacement requires Unix anchored"),
        "the portable fallback must document and enforce its fail-closed replacement policy"
    );
    assert!(
        !fallback.contains("remove_dir_all(&backup_path)"),
        "the portable fallback must never recursively delete a path-only audited backup"
    );
}

#[test]
fn unix_fresh_panel_publication_uses_atomic_no_replace() {
    let source = include_str!("../src/lib.rs");
    let start = source
        .find("#[cfg(unix)]\nfn write_prepared_panel_face_sheets")
        .expect("Unix panel publisher");
    let end = source[start..]
        .find("#[cfg(not(unix))]\nfn write_prepared_panel_face_sheets")
        .map(|offset| start + offset)
        .expect("Unix panel publisher boundary");
    let publisher = &source[start..end];

    assert!(
        publisher.contains("RenameFlags::NOREPLACE"),
        "fresh panel publication must atomically refuse a concurrent destination"
    );
    assert!(
        !publisher.contains("renameat("),
        "unsupported Unix panel publication must fail closed instead of using path-racy renames"
    );
    assert!(
        publisher.contains(
            "existing panel artifact set replacement requires an atomic exchange filesystem primitive"
        ),
        "unsupported Unix replacement must fail before moving the prior artifact set"
    );
}

#[cfg(unix)]
#[test]
fn panel_set_replacement_rejects_non_owned_symlink_without_following_it() {
    use std::os::unix::fs::symlink;

    let trusted_view = trusted_materialized_view(panel_fabric(&["panel-a"]));
    let root = tempfile::tempdir().expect("temporary artifact root");
    let output = root.path().join("authorized-output");
    generate_validated_panel_face_sheets(&trusted_view, &output)
        .expect("write initial panel artifact set");
    let initial_manifest =
        std::fs::read(output.join("panels/manifest.v1.json")).expect("read initial manifest");
    let outside = root.path().join("outside");
    let outside_sentinel = outside.join("keep");
    std::fs::create_dir_all(&outside_sentinel).expect("create outside sentinel");
    symlink(&outside, output.join("panels/not-owned"))
        .expect("install hostile entry in prior panel set");

    let error = generate_validated_panel_face_sheets(&trusted_view, &output)
        .expect_err("replacement must reject a non-owned symlink before swapping directories");

    assert!(error.to_string().contains("non-owned"), "{error:#}");
    assert!(outside_sentinel.is_dir(), "outside sentinel was traversed");
    assert_eq!(
        std::fs::read(output.join("panels/manifest.v1.json")).expect("read retained manifest"),
        initial_manifest,
        "a rejected replacement must preserve the prior complete panel set"
    );
    assert!(
        !output.join(".computwin-panels-v1.staged").exists(),
        "preflight rejection must not leave a staged directory"
    );
}

#[cfg(unix)]
#[test]
fn panel_face_sheets_reject_symlinked_output_subdirectory() {
    use std::os::unix::fs::symlink;

    let trusted_view = trusted_materialized_view(panel_fabric(&["safe-panel"]));
    let root = tempfile::tempdir().expect("temporary containment root");
    let output = root.path().join("authorized-output");
    let outside = root.path().join("outside");
    std::fs::create_dir_all(&output).expect("create output");
    std::fs::create_dir_all(&outside).expect("create outside target");
    symlink(&outside, output.join("panels")).expect("install hostile panels symlink");

    let error = generate_validated_panel_face_sheets(&trusted_view, &output)
        .expect_err("symlinked panel directory must fail closed");

    assert!(
        error.to_string().contains("without following a symlink"),
        "{error:#}"
    );
    assert_eq!(
        std::fs::read_dir(&outside)
            .expect("read outside target")
            .count(),
        0,
        "no panel artifact may be written through the symlink"
    );
}

#[cfg(unix)]
#[test]
fn panel_face_sheets_reject_symlinked_output_root_with_trailing_separator() {
    use std::os::unix::fs::symlink;

    let trusted_view = trusted_materialized_view(panel_fabric(&["safe-panel"]));
    let root = tempfile::tempdir().expect("temporary containment root");
    let outside = root.path().join("outside");
    let output_link = root.path().join("authorized-output");
    std::fs::create_dir_all(&outside).expect("create outside target");
    symlink(&outside, &output_link).expect("install hostile output symlink");
    let ambiguous_output = with_trailing_separator(&output_link);

    let error = generate_validated_panel_face_sheets(&trusted_view, &ambiguous_output)
        .expect_err("a trailing separator must not bypass the output-root symlink check");

    assert!(
        error.to_string().contains("without following a symlink"),
        "{error:#}"
    );
    assert_eq!(
        std::fs::read_dir(&outside)
            .expect("read outside target")
            .count(),
        0,
        "no panel artifact may be written through the symlink"
    );
}

fn unit_cost(item: &BomLine) -> anyhow::Result<ResolvedCost> {
    Ok(ResolvedCost {
        part_key: Some(item.category.clone()),
        part_number: item.part.as_ref().map(|p| p.part_number.clone()),
        unit_price: Some(usd("100")),
        currency: "USD".into(),
    })
}

#[test]
fn authored_parts_quantities_are_costed() {
    let mut fabric = compute_fabric();
    fabric.computes[0].part.as_mut().unwrap().qty = 4;
    fabric.computes[1].part.as_mut().unwrap().qty = 4;
    let view = trusted_materialized_view(fabric);
    let dir = tempfile::tempdir().unwrap();
    let plain = crate::support::csv_maps(&generate_validated_bom(&view, dir.path()).unwrap());
    let computes = plain
        .iter()
        .filter(|row| row["category"] == "compute")
        .map(|row| (row["part_number"].as_str(), row["quantity"].as_str()))
        .collect::<Vec<_>>();
    assert_eq!(computes, [("GPU-NODE", "8")], "{plain:?}");
    let summary = generate_validated_costed_bom(&view, unit_cost, dir.path()).unwrap();
    assert_eq!(
        summary.totals["USD"],
        usd("800"),
        "costed BOM must match 8 authored part units"
    );
}

#[test]
fn panel_modules_and_accessories_are_costed() {
    let mut fabric = panel_fabric(&["panel0", "panel1"]);
    for panel in &mut fabric.panels {
        panel.part = Some(part("CHASSIS", 3));
        panel.modules = vec![part("CASSETTE", 4)];
        panel.accessories = vec![part("ACCESSORY", 2)];
    }
    for rack in &mut fabric.racks {
        rack.part = Some(part("RACK", 2));
    }
    let view = trusted_materialized_view(fabric);
    let dir = tempfile::tempdir().unwrap();
    let summary = generate_validated_costed_bom(&view, unit_cost, dir.path()).unwrap();
    let rows = crate::support::csv_maps(&summary.path);
    let line = |part_number: &str| {
        rows.iter()
            .filter(|row| row["part_number"] == part_number)
            .map(|row| {
                (
                    row["unit_price"].as_str(),
                    row["quantity"].as_str(),
                    row["line_total"].as_str(),
                    row["currency"].as_str(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        line("CASSETTE"),
        [("100.00", "8", "800.00", "USD")],
        "{rows:?}"
    );
    assert_eq!(
        line("ACCESSORY"),
        [("100.00", "4", "400.00", "USD")],
        "{rows:?}"
    );
    assert_eq!(summary.totals["USD"], usd("2200"));
    assert_eq!(summary.unpriced_count, 0);
    let plain = crate::support::csv_maps(&generate_validated_bom(&view, dir.path()).unwrap());
    let components = plain
        .iter()
        .filter(|row| row["category"].starts_with("patch_panel_"))
        .map(|row| {
            (
                row["category"].as_str(),
                row["part_number"].as_str(),
                row["quantity"].as_str(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        components,
        [
            ("patch_panel_accessory", "ACCESSORY", "4"),
            ("patch_panel_chassis", "CHASSIS", "6"),
            ("patch_panel_module", "CASSETTE", "8"),
        ],
        "{plain:?}"
    );

    let unpriced = generate_validated_costed_bom(
        &view,
        |item| {
            let mut cost = unit_cost(item)?;
            if matches!(
                item.category.as_str(),
                "patch_panel_module" | "patch_panel_accessory"
            ) {
                cost.unit_price = None;
            }
            Ok(cost)
        },
        dir.path(),
    )
    .unwrap();
    assert_eq!(unpriced.unpriced_count, 2);
    assert_eq!(unpriced.totals["USD"], usd("1000"));
}

/// RT-ARCH-034: every artifact generator takes a `Validated<MaterializedView>`
/// witness, and a forged BOM, catalog or inventory row prevents minting that
/// witness, so no artifact can be generated from the forged view. A faithful
/// witness emits exactly the BOM rows the trust contract derived.
#[test]
fn rt_arch_034_forged_materialized_rows_never_reach_artifact_generation() {
    type Forgery = fn(&mut fabric_model::MaterializedView);
    let forgeries: [(&str, Forgery); 6] = [
        ("bom row deleted", |view| {
            view.bom.pop();
        }),
        ("bom part mutated", |view| {
            view.bom[0].part.part_number = "FORGED".into()
        }),
        ("phantom bom row", |view| {
            let mut extra = view.bom[0].clone();
            extra.id = "compute:ghost".into();
            extra.component = "ghost".into();
            view.bom.push(extra);
        }),
        ("bom quantity inflated", |view| view.bom[1].part.qty = 3),
        ("phantom cable class", |view| {
            view.cable_classes.insert(
                "forged".into(),
                fabric_model::CableClassSpec {
                    strands: Some(2),
                    connector_type: None,
                    media: Some("om4".into()),
                    weight_kg_per_m: Some(1.0),
                    diameter_mm: None,
                    bend_radius_m: None,
                    source: None,
                },
            );
        }),
        ("phantom bundle", |view| {
            view.bundles.push(fabric_model::materialized::MvBundle {
                id: "forged-bundle".into(),
                bundle_type: fabric_model::BundleTypeDef::Logical,
                description: None,
                location: None,
                cables: Vec::new(),
                weight_kg_per_m: None,
                total_weight_kg: None,
                weight_source: None,
            })
        }),
    ];
    let fabric = compute_fabric();
    let faithful = materialize(&fabric, MaterializeDefaults::default()).expect("materialize");
    let trusted_fabric = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::validated_bom::checked_connector_catalog(),
        unverified(fabric.clone(), "fabric"),
    )
    .expect("valid FabricDef root");
    for (label, forge) in forgeries {
        let mut forged = faithful.clone();
        forge(&mut forged);
        let error = validate_materialized_view(&trusted_fabric, unverified(forged, label))
            .expect_err("a forged view must not mint the artifact-generation witness");
        assert!(
            matches!(error, fabric_trust::MaterializedValidationError::Unmet(_)),
            "{label}: {error:?}"
        );
    }

    let trusted_view = trusted_materialized_view(fabric.clone());
    let dir = tempfile::tempdir().expect("temp output");
    let path = generate_validated_materialized_bom(&trusted_view, dir.path()).expect("write bom");
    let rows = crate::support::csv_maps(&path);
    // RT-ARCH-757: bound rows are exactly the contract rows (compute_fabric has
    // only computes, whose node-kind category equals the contract category).
    let mut bound = rows
        .iter()
        .filter(|row| row["part_status"] == "bound")
        .map(|row| {
            format!(
                "{},{},{},{},{},{}",
                row["category"],
                row["component"],
                row["part_number"],
                row["manufacturer"],
                row["quantity"],
                row["uom"]
            )
        })
        .collect::<Vec<_>>();
    bound.sort();
    let mut expected_rows = fabric_trust::fabric_materialized_contract(&fabric)
        .bom_contracts()
        .values()
        .map(|row| {
            format!(
                "{},{},{},{},{},{}",
                row.category,
                row.component,
                row.part.part_number,
                row.part.manufacturer,
                row.part.qty,
                row.part.uom
            )
        })
        .collect::<Vec<_>>();
    expected_rows.sort();
    assert_eq!(expected_rows.len(), 2);
    assert_eq!(bound, expected_rows, "{rows:?}");
    // Unbound rows are exactly the part-less purchasable components.
    let mut unbound = rows
        .iter()
        .filter(|row| row["part_status"] == "unbound")
        .map(|row| row["component"].clone())
        .collect::<Vec<_>>();
    unbound.sort();
    let view = trusted_view.get();
    let mut part_less = view
        .devices
        .iter()
        .filter(|device| device.part.is_none())
        .map(|device| device.path.clone())
        .chain(view.racks.iter().map(|rack| rack.id.clone()))
        .chain(
            view.cables
                .iter()
                .filter(|cable| cable.part.is_none())
                .map(|cable| cable.id.clone()),
        )
        .chain(
            view.transceivers
                .iter()
                .filter(|transceiver| transceiver.part.is_none())
                .map(|transceiver| transceiver.id.clone()),
        )
        .collect::<Vec<_>>();
    part_less.sort();
    assert_eq!(unbound, part_less, "{rows:?}");
    assert_eq!(rows.len(), bound.len() + unbound.len());
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}

/// RT-ARCH-757: the `bom.csv` rows of one trusted view, keyed by header.
fn bom_rows(
    view: &Validated<fabric_model::MaterializedView>,
) -> Vec<std::collections::BTreeMap<String, String>> {
    let dir = tempfile::tempdir().expect("temp output");
    let path = generate_validated_bom(view, dir.path()).expect("write bom");
    assert_eq!(
        crate::support::csv_header(&path),
        crate::support::BOM_V3_COLUMNS
    );
    crate::support::csv_maps(&path)
}

fn rows_in<'a>(
    rows: &'a [std::collections::BTreeMap<String, String>],
    category: &str,
) -> Vec<&'a std::collections::BTreeMap<String, String>> {
    rows.iter()
        .filter(|row| row["category"] == category)
        .collect()
}

#[test]
fn bom_splits_copper_and_fiber_cables_and_prints_connectors_and_medium() {
    let rows = bom_rows(&crate::support::trusted(
        crate::support::mixed_media_fabric(),
    ));
    let cables = rows_in(&rows, "cable");
    assert_eq!(cables.len(), 2, "{rows:?}");
    let media = cables
        .iter()
        .map(|row| row["medium"].as_str())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(media, ["copper", "fiber"].into_iter().collect());
    for cable in cables {
        assert_eq!(cable["connector_a"], "1xLcDuplex", "{cable:?}");
        assert_eq!(cable["connector_b"], "1xLcDuplex", "{cable:?}");
        assert_eq!(cable["strands"], "2", "{cable:?}");
        assert_eq!(cable["length_m"], "3.5", "{cable:?}");
        assert_eq!(cable["part_status"], "unbound", "{cable:?}");
        assert_eq!(cable["quantity"], "1", "{cable:?}");
    }
    let switches = rows_in(&rows, "switch");
    assert_eq!(switches.len(), 1, "{rows:?}");
    assert_eq!(switches[0]["part_number"], "LEAF-SWITCH");
    assert_eq!(switches[0]["part_status"], "bound");
    assert_eq!(switches[0]["role"], "leaf");
    assert_eq!(switches[0]["quantity"], "1");
    let computes = rows_in(&rows, "compute");
    assert_eq!(computes.len(), 1, "{rows:?}");
    assert_eq!(computes[0]["part_number"], "GPU-NODE");
    assert_eq!(computes[0]["quantity"], "2");
}

#[test]
fn bom_lists_rack_equipment_by_role_height_and_part() {
    let rows = bom_rows(&crate::support::trusted(
        crate::support::rack_equipment_fabric(),
    ));
    let equipment = rows_in(&rows, "rack_equipment");
    assert_eq!(equipment.len(), 2, "{rows:?}");
    let power = equipment
        .iter()
        .find(|row| row["role"] == "power")
        .expect("power row");
    assert_eq!(power["height_u"], "1");
    assert_eq!(power["part_status"], "unbound");
    assert_eq!(power["part_number"], "");
    assert_eq!(power["quantity"], "2");
    let cooling = equipment
        .iter()
        .find(|row| row["role"] == "cooling")
        .expect("cooling row");
    assert_eq!(cooling["height_u"], "2");
    assert_eq!(cooling["part_status"], "bound");
    assert_eq!(cooling["part_number"], "CDU-1");
    assert_eq!(cooling["quantity"], "1");
    let racks = rows_in(&rows, "rack");
    assert_eq!(racks.len(), 1, "{rows:?}");
    assert_eq!(racks[0]["specification"], "standard");
    assert_eq!(racks[0]["quantity"], "1");
}

#[test]
fn bom_categorizes_gpu_and_nvswitch_devices_by_node_kind() {
    let rows = bom_rows(&crate::support::trusted(
        crate::support::device_kind_fabric(),
    ));
    for (category, role) in [("switch", "leaf"), ("gpu", "gpu"), ("nvswitch", "nvlink")] {
        let matching = rows_in(&rows, category);
        assert_eq!(matching.len(), 1, "{category}: {rows:?}");
        assert_eq!(matching[0]["role"], role, "{category}");
        assert_eq!(matching[0]["quantity"], "1", "{category}");
    }
    assert_eq!(rows.len(), 3, "{rows:?}");
}

#[test]
fn bom_groups_unbound_devices_and_racks_by_specification() {
    let mut fabric = compute_fabric();
    for (compute, specification) in fabric.computes.iter_mut().zip(["spec-a", "spec-b"]) {
        compute.part = None;
        let facts = fabric_model::DeviceHardwareFacts {
            port_capacity_partitions: Vec::new(),
            specification_id: specification.into(),
            configured_gpu_count: None,
            capacity_bytes: None,
            inventory_complete: false,
            source: None,
        };
        fabric
            .device_hardware_facts
            .insert(compute.path.clone(), facts);
    }
    let rows = bom_rows(&trusted_materialized_view(fabric));
    let computes = rows_in(&rows, "compute");
    assert_eq!(computes.len(), 2, "{rows:?}");
    let specifications = computes
        .iter()
        .map(|row| (row["specification"].as_str(), row["quantity"].as_str()))
        .collect::<Vec<_>>();
    assert_eq!(specifications, [("spec-a", "1"), ("spec-b", "1")]);

    let mut fabric = panel_fabric(&["p0", "p1"]);
    fabric.racks[0].rack_type = "leaf-rack".into();
    fabric.racks[1].rack_type = "spine-rack".into();
    let rows = bom_rows(&trusted_materialized_view(fabric));
    let racks = rows_in(&rows, "rack");
    assert_eq!(racks.len(), 2, "{rows:?}");
    let specifications = racks
        .iter()
        .map(|row| (row["specification"].as_str(), row["quantity"].as_str()))
        .collect::<Vec<_>>();
    assert_eq!(specifications, [("leaf-rack", "1"), ("spine-rack", "1")]);
}

#[test]
fn panel_module_rows_aggregate_across_panels_with_different_part_quantities() {
    let mut fabric = panel_fabric(&["p0", "p1"]);
    fabric.panels[0].modules = vec![part("CASSETTE", 4)];
    fabric.panels[1].modules = vec![part("CASSETTE", 6)];
    let rows = bom_rows(&trusted_materialized_view(fabric));
    let modules = rows_in(&rows, "patch_panel_module");
    assert_eq!(modules.len(), 1, "{rows:?}");
    assert_eq!(modules[0]["part_number"], "CASSETTE");
    assert_eq!(modules[0]["quantity"], "10");
}

/// RT-ARCH-757: costed item rows start with exactly the `bom.csv` rows, in
/// the same order and number.
#[test]
fn costed_bom_item_rows_are_exactly_the_bom_csv_rows() {
    for fabric in [
        crate::support::rack_equipment_fabric(),
        crate::support::mixed_media_fabric(),
    ] {
        let view = crate::support::trusted(fabric);
        let dir = tempfile::tempdir().expect("temp output");
        let bom = generate_validated_bom(&view, dir.path()).expect("bom");
        let unpriced = |_: &_| {
            Ok(ResolvedCost {
                part_key: None,
                part_number: None,
                unit_price: None,
                currency: String::new(),
            })
        };
        let costed = generate_validated_costed_bom(&view, unpriced, dir.path()).expect("costed");
        let read = |path: &std::path::Path| -> Vec<Vec<String>> {
            csv::Reader::from_path(path)
                .unwrap()
                .records()
                .map(|record| record.unwrap().iter().map(str::to_owned).collect())
                .collect()
        };
        let bom_rows = read(&bom);
        let item_rows = read(&costed.path)
            .into_iter()
            .take(bom_rows.len())
            .map(|row| row.into_iter().take(20).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        assert_eq!(item_rows, bom_rows);
        assert_eq!(
            crate::support::csv_header(&costed.path)[..20],
            crate::support::BOM_V3_COLUMNS
        );
    }
}

/// RT-ARCH-757: the receipt-bound validated BOM lists every purchasable
/// component with its part status, not only the part-bearing rows.
#[test]
fn validated_bom_lists_every_purchasable_component_with_part_status() {
    let view = crate::support::trusted(crate::support::mixed_media_fabric());
    let dir = tempfile::tempdir().expect("temp output");
    let path = generate_validated_materialized_bom(&view, dir.path()).expect("validated BOM");
    let mut header = crate::support::BOM_V3_COLUMNS.to_vec();
    header.insert(1, "component");
    assert_eq!(crate::support::csv_header(&path), header);

    let rows = crate::support::csv_maps(&path);
    let mut observed = rows
        .iter()
        .map(|row| {
            (
                row["category"].clone(),
                row["component"].clone(),
                row["part_status"].clone(),
                row["part_number"].clone(),
                row["medium"].clone(),
                row["quantity"].clone(),
            )
        })
        .collect::<Vec<_>>();
    observed.sort();
    let row = |category: &str, component: &str, status: &str, part: &str, medium: &str| {
        (
            category.to_owned(),
            component.to_owned(),
            status.to_owned(),
            part.to_owned(),
            medium.to_owned(),
            "1".to_owned(),
        )
    };
    let mut expected = vec![
        row("switch", "dc.leaf0", "bound", "LEAF-SWITCH", ""),
        row("compute", "dc.node0", "bound", "GPU-NODE", ""),
        row("compute", "dc.node1", "bound", "GPU-NODE", ""),
    ];
    for cable in &view.get().cables {
        expected.push(row(
            "cable",
            &cable.id,
            "unbound",
            "",
            &cable.medium.to_string(),
        ));
    }
    expected.sort();
    assert_eq!(observed, expected);
    assert_eq!(view.get().cables.len(), 2);

    let bytes = std::fs::read(&path).expect("read validated BOM bytes");
    let receipt: serde_json::Value = serde_json::from_slice(
        &std::fs::read(validated_materialized_bom_receipt_path(dir.path())).expect("receipt"),
    )
    .expect("parse receipt");
    assert_eq!(
        receipt["artifact_digest"],
        format!("sha256:{:x}", Sha256::digest(&bytes))
    );
}

/// RT-ARCH-771 (XIAO retest of RT-ARCH-757): every BOM row keeps a plain
/// human description next to its category, from the part description when
/// one is authored and otherwise from the printed identity.
#[test]
fn bom_rows_carry_a_plain_description() {
    let view = trusted_materialized_view(connected_fabric());
    let dir = tempfile::tempdir().unwrap();
    let path = generate_validated_bom(&view, dir.path()).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.starts_with("category,description,specification,"),
        "{text}"
    );
    let rows = crate::support::csv_maps(&path);
    let described = |category: &str| {
        rows.iter()
            .filter(|row| row["category"] == category)
            .map(|row| row["description"].as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(described("switch"), ["leaf switch"], "{rows:?}");
    assert_eq!(described("compute"), ["compute node"], "{rows:?}");
    assert_eq!(
        described("cable"),
        ["2-strand fiber cable 3.5 m"],
        "{rows:?}"
    );

    let mut fabric = connected_fabric();
    fabric.computes[0].part.as_mut().unwrap().description = Some("XIAO ESP32S3 board".into());
    let view = trusted_materialized_view(fabric);
    let dir = tempfile::tempdir().unwrap();
    let rows = crate::support::csv_maps(&generate_validated_bom(&view, dir.path()).unwrap());
    assert!(
        rows.iter()
            .any(|row| row["category"] == "compute" && row["description"] == "XIAO ESP32S3 board"),
        "{rows:?}"
    );
}

/// XIAO w2 (RT-ARCH-771): two kinds of compute node (a host and a XIAO
/// board) get different descriptions from their specification's source title,
/// and a compute node without one falls back to its kind.
#[test]
fn bom_descriptions_come_from_the_specification_title() {
    let mut fabric = compute_fabric();
    let titles = [
        "Management host: Raspberry Pi 5",
        "Compute tray: XIAO ESP32S3, 8 MB PSRAM",
    ];
    for ((compute, specification), title) in fabric
        .computes
        .iter_mut()
        .zip(["spec-host", "spec-xiao"])
        .zip(titles)
    {
        compute.part = None;
        let facts = fabric_model::DeviceHardwareFacts {
            port_capacity_partitions: Vec::new(),
            specification_id: specification.into(),
            configured_gpu_count: None,
            capacity_bytes: None,
            inventory_complete: false,
            source: Some(fabric_model::HardwareFactSource {
                title: title.into(),
                reference: "https://example.invalid/datasheet".into(),
                revision: "1".into(),
            }),
        };
        fabric
            .device_hardware_facts
            .insert(compute.path.clone(), facts);
    }
    let rows = bom_rows(&trusted_materialized_view(fabric));
    let described = rows_in(&rows, "compute")
        .iter()
        .map(|row| (row["specification"].as_str(), row["description"].as_str()))
        .collect::<Vec<_>>();
    assert_eq!(
        described,
        [("spec-host", titles[0]), ("spec-xiao", titles[1])],
        "{rows:?}"
    );

    let mut fabric = compute_fabric();
    for compute in &mut fabric.computes {
        compute.part = None;
    }
    let rows = bom_rows(&trusted_materialized_view(fabric));
    assert!(
        rows_in(&rows, "compute")
            .iter()
            .all(|row| row["description"] == "compute node"),
        "{rows:?}"
    );
}

/// RT-ARCH-764 (766 review): an installed 2.5 Gb/s module prints its exact
/// decimal Gbit/s capacity in the validated BOM, not a rounded whole number.
/// tests/fixtures/verilog/direct with a 2.5 Gb/s cage, mode and module on each
/// server; the rate is a test input, not a sourced hardware fact.
#[test]
fn validated_bom_prints_fractional_gigabit_transceiver_capacity_exactly() {
    const RATE: u64 = 2_500_000_000;
    let dir = tempfile::tempdir().unwrap();
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/direct");
    for file in ["design.json", "design.v"] {
        std::fs::copy(source.join(file), dir.path().join(file)).unwrap();
    }
    let mut specs: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("devices.json")).unwrap()).unwrap();
    for spec in specs["components"].as_array_mut().unwrap() {
        spec["modes"][0]["rate_bps"] = serde_json::json!({ "literal": RATE });
    }
    let server = &mut specs["components"][0];
    server["port_capacity_partitions"] = serde_json::json!([{
        "id":"sfp0","form_factor":"SFP","capacity_bps":RATE,
        "slices":[{"terminal":"nic0","capacity_bps":RATE}],
        "lane_mapping_unknown":"No conductor map"
    }]);
    server["transceivers"] = serde_json::json!([{"id":"xcvr0","partition":"sfp0","port_index":0}]);
    std::fs::write(dir.path().join("devices.json"), specs.to_string()).unwrap();

    let archive = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &dir.path().join("design.v"),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .expect("2.5G fixture compiles");
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
    let fabric = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    let rows = bom_rows(&trusted_materialized_view(fabric));
    let transceivers: Vec<_> = rows
        .iter()
        .filter(|row| row["category"] == "transceiver")
        .collect();
    // Both installed modules group into one line.
    assert_eq!(transceivers.len(), 1, "{rows:?}");
    assert_eq!(transceivers[0]["capacity_gbps"], "2.5", "{rows:?}");
    assert_eq!(transceivers[0]["form_factor"], "SFP", "{rows:?}");
    assert_eq!(transceivers[0]["quantity"], "2", "{rows:?}");
}
