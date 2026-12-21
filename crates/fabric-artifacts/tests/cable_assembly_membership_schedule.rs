//! RT-ARCH-105 schema 2 membership export: a membership assembly groups binary
//! member segments under one assembly identity. Its grouped terminals own no
//! connector, so the assembly schedule names no device or port for them, and
//! each member keeps its own binary row in `cable_schedule.csv` with its own
//! connectors and mate key.
use fabric_artifacts::{
    generate_validated_cable_assembly_schedule, generate_validated_cable_labels,
    generate_validated_cable_schedule,
};
use fabric_engine::materialization::materialize;
use fabric_model::cable_assembly::{
    AssemblyMember, AssemblyTerminalRole, AssemblyTermination, CableAssemblyDef,
    CableAssemblyTerminal, CABLE_ASSEMBLY_SCHEMA_VERSION,
};
use fabric_model::connector_id;
use fabric_model::schema::NodeKind;
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, ConnectorDef, FabricDef, GraphHierarchyNodeDef,
    MaterializeDefaults, PartSpec, PortDef, PortDirection, Provenance, SwitchDef, Unverified,
};
use fabric_trust::{validate_fabricdef_root, validate_materialized_view, Validated};

const ROW: &str = "CAB-ROW-1";
const CARTRIDGE: &str = "cartridge0";

fn port(path: &str, direction: PortDirection) -> PortDef {
    PortDef {
        index: 0,
        path: path.into(),
        direction,
    }
}

fn end(own: &str, peer: &str) -> ConnectorDef {
    ConnectorDef {
        authored_cable_id: Some(ROW.into()),
        id: connector_id::direct(own, peer),
        connector_type: "LcDuplex".into(),
        bind_port: Some(own.into()),
        parent: None,
        parent_index: None,
        position: None,
        mate_key: Some(ROW.into()),
        bundle_name: None,
        label: None,
        label_positions: None,
        length_m: Some(1.0),
        part: None,
        medium: Some(CableMedium::Fiber),
    }
}

fn grouped(id: &str) -> CableAssemblyTerminal {
    CableAssemblyTerminal {
        id: id.into(),
        role: AssemblyTerminalRole::Peer,
        connector_type: None,
        positions: 1,
        termination: AssemblyTermination::Grouped {},
    }
}

fn membership_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("membership-schedule-fixture");
    fabric.add_switch(SwitchDef {
        name: "leaf0".into(),
        path: "dc.leaf0".into(),
        tier: "leaf".into(),
        num_ports: 1,
        populated_ports: None,
        ports: vec![port("dc.leaf0.p0", PortDirection::Down)],
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
    });
    fabric.add_compute(ComputeDef {
        name: "node0".into(),
        path: "dc.node0".into(),
        num_nics: 1,
        ports: vec![port("dc.node0.nic0", PortDirection::Up)],
        num_nvlink_ports: 0,
        nvlink_ports: Vec::new(),
        location: None,
        position_3d: None,
        part: None,
        height_u: Some(1),
    });
    fabric.add_connection(ConnectionDef {
        src_path: "dc.node0.nic0".into(),
        dst_path: "dc.leaf0.p0".into(),
        positions: 2,
        length_nm: Some(fabric_model::Length::from_cm(100).unwrap()),
        length_unknown: None,
        cable_name: Some(ROW.into()),
        segment_cable_ids: vec![ROW.into(), CARTRIDGE.into()],
        bundle_name: None,
        medium: CableMedium::Fiber,
        mate_key: None,
        polarity: None,
    });
    fabric.add_connector(end("dc.node0.nic0", "dc.leaf0.p0"));
    fabric.add_connector(end("dc.leaf0.p0", "dc.node0.nic0"));
    fabric.cable_assemblies = vec![CableAssemblyDef {
        schema_version: CABLE_ASSEMBLY_SCHEMA_VERSION,
        id: CARTRIDGE.into(),
        part: None,
        medium: CableMedium::Fiber,
        length_nm: None,
        terminals: vec![grouped("node_side"), grouped("leaf_side")],
        strands: Vec::new(),
        members: vec![AssemblyMember {
            segment_cable_id: ROW.into(),
            a_terminal: "node_side".into(),
            b_terminal: "leaf_side".into(),
        }],
    }];
    for (order, (name, path, kind)) in [
        ("leaf0", "dc.leaf0", NodeKind::Switch),
        ("node0", "dc.node0", NodeKind::Compute),
    ]
    .into_iter()
    .enumerate()
    {
        fabric.graph_hierarchy.push(GraphHierarchyNodeDef {
            local_id: name.into(),
            path: path.into(),
            parent_path: None,
            kind,
            logical_plane_ordinal: None,
            sibling_order: order as u32,
            traversal_order: order as u32,
        });
    }
    fabric
}

fn unverified<T>(value: T, source: &str) -> Unverified<T> {
    Unverified::new(
        value,
        Provenance::with_source("membership-schedule-test", source),
    )
}

fn trusted_view(fabric: FabricDef) -> Validated<fabric_model::MaterializedView> {
    let view = materialize(&fabric, MaterializeDefaults::default()).expect("materialize");
    let trusted = validate_fabricdef_root(
        fabric_trust::FabricDefRootSource::Generated,
        &crate::cable_assembly_membership_schedule::checked_connector_catalog(),
        unverified(fabric, "fabric"),
    )
    .expect("valid FabricDef root");
    validate_materialized_view(&trusted, unverified(view, "view")).expect("validated view")
}

fn rows(path: &std::path::Path) -> Vec<Vec<String>> {
    csv::Reader::from_path(path)
        .unwrap()
        .records()
        .map(|r| r.unwrap().iter().map(str::to_owned).collect())
        .collect()
}

#[test]
fn grouped_terminals_export_without_a_device_or_port_and_members_stay_binary_rows() {
    let view = trusted_view(membership_fabric());
    let out = tempfile::tempdir().unwrap();
    let schedule = generate_validated_cable_assembly_schedule(&view, out.path()).unwrap();
    let assembly_rows = rows(&schedule);
    // assembly_id, part_number, length_m, terminal, role, connector_type,
    // positions, termination, device, port, strands_to_common
    let expected: Vec<Vec<String>> = ["node_side", "leaf_side"]
        .iter()
        .map(|terminal| {
            [
                CARTRIDGE, "", "", terminal, "peer", "", "1", "grouped", "", "", "0",
            ]
            .iter()
            .map(|s| (*s).to_owned())
            .collect()
        })
        .collect();
    assert_eq!(assembly_rows, expected);

    // The member keeps exactly one binary schedule row of its own.
    let cables = generate_validated_cable_schedule(&view, out.path()).unwrap();
    let cable_rows = rows(&cables);
    assert_eq!(cable_rows.len(), 1, "{cable_rows:?}");
    // cable_id, a_device, a_port, b_device, b_port, connector_a, connector_b, strands,
    // length_m, medium, a_label, b_label, a_rack, a_u, b_rack, b_u, a_faceplate,
    // b_faceplate: the
    // member's own two connector ends, never the assembly id. The labels are
    // the stable code of (cable, CAB-ROW-1); the fixture has no racks.
    assert_eq!(
        cable_rows[0],
        [
            ROW,
            "dc.node0",
            "dc.node0.nic0",
            "dc.leaf0",
            "dc.leaf0.p0",
            "LcDuplex",
            "LcDuplex",
            "2",
            "1",
            "fiber",
            "X07A9H8CYF-A",
            "X07A9H8CYF-B",
            "",
            "",
            "",
            "",
            "",
            "",
        ]
    );
}

fn part(number: &str) -> PartSpec {
    PartSpec {
        manufacturer: "RackTwin".into(),
        part_number: number.into(),
        sku: None,
        vendor: None,
        model: None,
        description: None,
        uom: "ea".into(),
        qty: 1,
        tags: Vec::new(),
        unit_price: None,
        currency: None,
    }
}

fn bom_rows(fabric: FabricDef) -> Vec<(String, String)> {
    trusted_view(fabric)
        .get()
        .bom
        .iter()
        .filter(|item| item.category == "cable" || item.category == "cable_assembly")
        .map(|item| (item.id.clone(), item.part.part_number.clone()))
        .collect()
}

/// A purchased membership assembly is one BOM unit: its member segment is not
/// purchased again. An unpurchased grouping leaves the member's own row.
#[test]
fn purchased_membership_assembly_replaces_its_member_bom_rows() {
    let mut fabric = membership_fabric();
    for connector in &mut fabric.connectors {
        connector.part = Some(part("ROW-CABLE"));
    }
    let member_row = bom_rows(fabric.clone());
    assert_eq!(member_row.len(), 1, "{member_row:?}");
    assert_eq!(member_row[0].1, "ROW-CABLE");
    assert!(member_row[0].0.starts_with("cable:"), "{member_row:?}");

    fabric.cable_assemblies[0].part = Some(part("CARTRIDGE"));
    // The trust layer's independent source BOM contract agrees with the view
    // (strand bases are retained only by the source contract, by design).
    let view = trusted_view(fabric.clone());
    let source = fabric_trust::fabric_materialized_contract(&fabric);
    let observed = fabric_trust::materialized_view_contract(view.get());
    assert_eq!(source.bom_contracts(), observed.bom_contracts());
    assert_eq!(
        source.bom_contracts().keys().collect::<Vec<_>>(),
        [&format!("cable_assembly:{CARTRIDGE}")]
    );
    assert_eq!(
        bom_rows(fabric),
        [(
            format!("cable_assembly:{CARTRIDGE}"),
            "CARTRIDGE".to_owned()
        )]
    );
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}

#[test]
fn cable_assembly_schedule_v1_is_verified_and_any_other_schema_kind_is_rejected() {
    use fabric_artifacts::{
        generate_artifacts, verify_artifact_set, ArtifactOptions, ArtifactSetExpectations,
        ARTIFACT_SET_MANIFEST_NAME, CABLE_ASSEMBLY_SCHEDULE_SCHEMA_KIND,
    };
    assert_eq!(
        CABLE_ASSEMBLY_SCHEDULE_SCHEMA_KIND,
        "computwin.cable-assembly-schedule.v1"
    );
    let view = trusted_view(membership_fabric());
    let dir = tempfile::tempdir().unwrap();
    generate_artifacts(
        &view,
        None,
        dir.path(),
        &ArtifactOptions {
            cable_schedule: true,
            bom: false,
            labels: false,
            face_sheets: false,
            work_orders: false,
        },
    )
    .expect("assembly schedule set");
    verify_artifact_set(dir.path(), &ArtifactSetExpectations::default())
        .expect("a v1 assembly schedule verifies");
    let manifest_path = dir.path().join(ARTIFACT_SET_MANIFEST_NAME);
    let pristine = std::fs::read(&manifest_path).unwrap();
    for other in [
        "computwin.cable-assembly-schedule.v2",
        "racktwin.cable-assembly-schedule.v1",
        "",
    ] {
        let mut value: serde_json::Value = serde_json::from_slice(&pristine).unwrap();
        let entry = value["entries"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|entry| entry["relative_path"] == "cable_assembly_schedule.csv")
            .expect("assembly schedule entry");
        assert_eq!(entry["schema_kind"], CABLE_ASSEMBLY_SCHEDULE_SCHEMA_KIND);
        entry["schema_kind"] = other.into();
        std::fs::write(&manifest_path, serde_json::to_vec_pretty(&value).unwrap()).unwrap();
        let error = verify_artifact_set(dir.path(), &ArtifactSetExpectations::default())
            .expect_err("another schema kind must be rejected");
        let expected = format!(
            "unsupported artifact cable_assembly_schedule.csv format: found {other}, accepted \
             {CABLE_ASSEMBLY_SCHEDULE_SCHEMA_KIND}"
        );
        assert!(
            format!("{error:#}").contains(&expected),
            "{other:?}: {error:#}"
        );
    }
}

/// RT-ARCH-757: `bom.csv` bills a purchased membership assembly once and never
/// bills its member segment again, while the schedule keeps the member row.
#[test]
fn purchased_membership_assembly_is_billed_once_in_bom_csv() {
    let mut fabric = membership_fabric();
    fabric.cable_assemblies[0].part = Some(part("CARTRIDGE-PART"));
    let view = trusted_view(fabric);
    let out = tempfile::tempdir().unwrap();
    let bom = fabric_artifacts::generate_validated_bom(&view, out.path()).unwrap();
    let bom_rows = crate::support::csv_maps(&bom);
    let assemblies = bom_rows
        .iter()
        .filter(|row| row["category"] == "cable_assembly")
        .collect::<Vec<_>>();
    assert_eq!(assemblies.len(), 1, "{bom_rows:?}");
    assert_eq!(assemblies[0]["part_number"], "CARTRIDGE-PART");
    assert_eq!(assemblies[0]["quantity"], "1");
    assert!(
        bom_rows.iter().all(|row| row["category"] != "cable"),
        "a purchased member is not billed again: {bom_rows:?}"
    );
    let schedule = generate_validated_cable_schedule(&view, out.path()).unwrap();
    let schedule_rows = rows(&schedule);
    assert_eq!(schedule_rows.len(), 1, "{schedule_rows:?}");
    assert_eq!(schedule_rows[0][0], ROW);
}

/// RT-ARCH-757 review: an unpurchased membership assembly is a grouping, not
/// a purchasable unit. Its members are bought as cables (the engine BOM keeps
/// their rows), so `bom.csv` bills the members once and never also bills the
/// grouping as an unbound assembly. Both the bound and the unbound member
/// cases count each physical item once.
#[test]
fn unpurchased_membership_assembly_bills_only_its_members() {
    for member_part in [None, Some(part("ROW-CABLE"))] {
        let mut fabric = membership_fabric();
        for connector in &mut fabric.connectors {
            connector.part = member_part.clone();
        }
        let view = trusted_view(fabric);
        let out = tempfile::tempdir().unwrap();
        let bom = fabric_artifacts::generate_validated_bom(&view, out.path()).unwrap();
        let bom_rows = crate::support::csv_maps(&bom);
        let billed = bom_rows
            .iter()
            .filter(|row| matches!(row["category"].as_str(), "cable" | "cable_assembly"))
            .map(|row| (row["category"].clone(), row["quantity"].clone()))
            .collect::<Vec<_>>();
        assert_eq!(
            billed,
            [("cable".to_owned(), "1".to_owned())],
            "member part {member_part:?}: {bom_rows:?}"
        );
    }
}

#[test]
fn cable_labels_are_short_unique_and_cover_both_cable_ends_and_every_assembly_terminal() {
    let view = trusted_view(membership_fabric());
    let out = tempfile::tempdir().unwrap();
    let path = generate_validated_cable_labels(&view, out.path()).unwrap();
    assert_eq!(
        crate::support::csv_header(&path),
        ["label", "kind", "id", "end", "device", "port", "rack", "u"]
    );
    let rows = rows(&path);
    // label, kind, id, end, device, port, rack, u. The fixture has no racks,
    // so rack and U stay empty rather than guessed.
    let cells: Vec<Vec<&str>> = rows
        .iter()
        .map(|row| row[1..].iter().map(String::as_str).collect())
        .collect();
    assert_eq!(
        cells,
        [
            vec!["cable", ROW, "a", "dc.node0", "dc.node0.nic0", "", ""],
            vec!["cable", ROW, "b", "dc.leaf0", "dc.leaf0.p0", "", ""],
            vec!["cable_assembly", CARTRIDGE, "node_side", "", "", "", ""],
            vec!["cable_assembly", CARTRIDGE, "leaf_side", "", "", "", ""],
        ]
    );
    let labels: Vec<&str> = rows.iter().map(|row| row[0].as_str()).collect();
    let unique: std::collections::BTreeSet<&str> = labels.iter().copied().collect();
    assert_eq!(unique.len(), labels.len(), "{labels:?}");
    assert!(labels.iter().all(|label| label.len() <= 16), "{labels:?}");
    let code = |label: &str| label.rsplit_once('-').unwrap().0.to_owned();
    let suffix = |label: &str| label.rsplit_once('-').unwrap().1.to_owned();
    assert_eq!(code(labels[0]), code(labels[1]), "one code per cable");
    assert_eq!(code(labels[2]), code(labels[3]), "one code per assembly");
    assert_ne!(code(labels[0]), code(labels[2]));
    assert!(code(labels[0]).len() >= 10);
    assert_eq!(
        labels.iter().map(|label| suffix(label)).collect::<Vec<_>>(),
        ["A", "B", "1", "2"]
    );
}

/// RT-ARCH-767: the set outcome names the families it wrote, including the
/// assembly schedule the CLI audit used to leave out.
#[test]
fn set_outcome_formats_name_the_assembly_schedule() {
    let view = trusted_view(membership_fabric());
    let dir = tempfile::tempdir().unwrap();
    let outcome = fabric_artifacts::generate_artifact_set(
        fabric_artifacts::ArtifactSetRequest {
            view: &view,
            plan: None,
            classification: None,
            options: &fabric_artifacts::ArtifactOptions {
                cable_schedule: true,
                bom: false,
                labels: false,
                face_sheets: false,
                work_orders: false,
            },
            pricing: None,
            caller_files: Vec::new(),
        },
        dir.path(),
    )
    .unwrap();
    assert_eq!(
        outcome.formats,
        ["cable_schedule", "cable_assembly_schedule"]
    );
    assert_eq!(outcome.work_orders_not_written, None);
}
