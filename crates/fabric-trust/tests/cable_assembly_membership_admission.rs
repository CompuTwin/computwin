//! RT-ARCH-341: materialize and trust admit a cable assembly only through the
//! shared, engine-free `fabric_model::cable_assembly` checker. Each invalid
//! membership form is rejected by both, with the checker's typed reason; the
//! valid fixture is still admitted.
use fabric_engine::materialization::materialize;
use fabric_model::cable_assembly::{
    AssemblyMember, AssemblyTerminalRole, AssemblyTermination, CableAssemblyDef,
    CableAssemblyTerminal, CABLE_ASSEMBLY_SCHEMA_VERSION,
};
use fabric_model::connector_id;
use fabric_model::schema::NodeKind;
use fabric_model::{
    CableMedium, ComputeDef, ConnectionDef, ConnectorDef, FabricDef, GraphHierarchyNodeDef,
    MaterializeDefaults, PortDef, PortDirection, Provenance, SwitchDef, Unverified,
};
use fabric_trust::{validate_fabricdef_root, FabricDefRootSource};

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

fn grouped(id: &str, positions: u16) -> CableAssemblyTerminal {
    CableAssemblyTerminal {
        id: id.into(),
        role: AssemblyTerminalRole::Peer,
        connector_type: None,
        positions,
        termination: AssemblyTermination::Grouped {},
    }
}

fn member(segment: &str) -> AssemblyMember {
    AssemblyMember {
        segment_cable_id: segment.into(),
        a_terminal: "node_side".into(),
        b_terminal: "leaf_side".into(),
    }
}

/// One binary row `ROW` between node0 and leaf0, grouped by membership
/// assembly `CARTRIDGE`; the logical leg lists both segments.
fn membership_fabric() -> FabricDef {
    let mut fabric = FabricDef::new("membership-admission-fixture");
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
        terminals: vec![grouped("node_side", 1), grouped("leaf_side", 1)],
        strands: Vec::new(),
        members: vec![member(ROW)],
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

fn materialize_error(fabric: FabricDef) -> Result<(), String> {
    materialize(&fabric, MaterializeDefaults::default())
        .map(|_| ())
        .map_err(|error| error.to_string())
}

fn trust_error(fabric: FabricDef) -> Result<(), String> {
    validate_fabricdef_root(
        FabricDefRootSource::Generated,
        &crate::cable_assembly_membership_admission::checked_connector_catalog(),
        Unverified::new(
            fabric,
            Provenance::with_source("membership-admission-test", "fabric"),
        ),
    )
    .map(|_| ())
    .map_err(|error| error.to_string())
}

type Edit = fn(&mut FabricDef);

/// Each invalid membership form with the shared checker's typed reason.
fn invalid_forms() -> Vec<(&'static str, Edit, &'static str)> {
    vec![
        (
            "nonexistent member",
            |fabric| fabric.cable_assemblies[0].members = vec![member("CAB-GHOST")],
            "cable assembly cartridge0 member CAB-GHOST is not one binary cable with exactly two connector ends",
        ),
        (
            "duplicate member",
            |fabric| {
                let assembly = &mut fabric.cable_assemblies[0];
                assembly.members = vec![member(ROW), member(ROW)];
                assembly.terminals = vec![grouped("node_side", 2), grouped("leaf_side", 2)];
            },
            "cable assembly cartridge0 members are not distinct and ascending by segment id",
        ),
        (
            "self member",
            |fabric| fabric.cable_assemblies[0].members = vec![member(CARTRIDGE)],
            "cable assembly cartridge0 lists itself as a member",
        ),
        (
            "member of the wrong medium",
            |fabric| {
                for connector in &mut fabric.connectors {
                    connector.medium = Some(CableMedium::Copper);
                }
            },
            "cable assembly cartridge0 member CAB-ROW-1 has medium Copper, not the assembly medium Fiber",
        ),
        (
            "leg of the wrong medium",
            |fabric| fabric.connections[0].medium = CableMedium::Copper,
            "leg dc.node0.nic0 -> dc.leaf0.p0 contradicts cable assembly cartridge0 medium",
        ),
        (
            "leg without its member",
            |fabric| fabric.connections[0].segment_cable_ids = vec![CARTRIDGE.into()],
            "connection dc.node0.nic0 -> dc.leaf0.p0 lists cable assembly cartridge0 but 0 of its member segments; exactly one is required",
        ),
        (
            "member leg without its assembly",
            |fabric| fabric.connections[0].segment_cable_ids = vec![ROW.into()],
            "connection dc.node0.nic0 -> dc.leaf0.p0 over member CAB-ROW-1 of cable assembly cartridge0 does not list the assembly",
        ),
    ]
}

/// Every invalid form is rejected by `admit` with exactly its typed reason;
/// failures are collected so each surviving form is named.
fn assert_rejects_each(surface: &str, admit: fn(FabricDef) -> Result<(), String>) {
    let mut admitted = Vec::new();
    for (name, edit, expected) in invalid_forms() {
        let mut fabric = membership_fabric();
        edit(&mut fabric);
        match admit(fabric) {
            Ok(()) => admitted.push(format!("{name}: admitted")),
            Err(error) if !error.contains(expected) => {
                admitted.push(format!("{name}: expected {expected:?}, got {error}"))
            }
            Err(_) => {}
        }
    }
    assert!(admitted.is_empty(), "{surface}:\n{}", admitted.join("\n"));
}

#[test]
fn valid_membership_is_admitted_by_materialize_and_trust() {
    materialize_error(membership_fabric()).expect("materialize admits the valid membership");
    trust_error(membership_fabric()).expect("trust admits the valid membership");
}

#[test]
fn trust_rejects_each_invalid_membership_form() {
    assert_rejects_each("trust", trust_error);
}

#[test]
fn materialize_rejects_each_invalid_membership_form() {
    assert_rejects_each("materialize", materialize_error);
}

#[test]
fn base_materialize_rejects_each_invalid_membership_form() {
    assert_rejects_each("base materialize", |fabric| {
        fabric_engine::materialization::materialize_base_only(&fabric)
            .map(|_| ())
            .map_err(|error| error.to_string())
    });
}

#[test]
fn materialized_trust_checks_invalid_assembly_semantics_even_when_records_match() {
    use fabric_trust::validate_materialized;
    let valid = membership_fabric();
    let original = materialize(&valid, MaterializeDefaults::default()).unwrap();
    assert!(validate_materialized(&valid, &original).is_empty());
    for (name, edit, expected) in invalid_forms() {
        let mut fabric = membership_fabric();
        edit(&mut fabric);
        // A stored record can be edited coherently with its claimed source.
        // Comparing the copied assembly table alone must not grant admission.
        let mut view = original.clone();
        view.cable_assemblies = fabric.cable_assemblies.clone();
        let unmet = validate_materialized(&fabric, &view);
        assert!(
            format!("{unmet:?}").contains(expected),
            "{name}: missing assembly semantic rejection {expected:?}: {unmet:?}"
        );
    }
}

/// The membership fixture plus a strand-map assembly: an MPO8 pigtail whose
/// mated common face sits on a spare leaf port. Its admission depends on the
/// connector catalog (positions and active pairs come only from it).
fn with_mpo8_pigtail(mut fabric: FabricDef) -> FabricDef {
    let leaf = fabric
        .switches
        .iter_mut()
        .find(|switch| switch.name == "leaf0")
        .unwrap();
    leaf.num_ports = 2;
    leaf.ports.push(PortDef {
        index: 1,
        path: "dc.leaf0.p1".into(),
        direction: PortDirection::Down,
    });
    let lanes: Vec<String> = (0..4)
        .map(|lane| match lane {
            0 => "dc.leaf0.p1".to_owned(),
            lane => format!("dc.leaf0.p1#{lane}"),
        })
        .collect();
    fabric.cable_assemblies.push(CableAssemblyDef {
        schema_version: CABLE_ASSEMBLY_SCHEMA_VERSION,
        id: "pigtail0".into(),
        part: None,
        medium: CableMedium::Fiber,
        length_nm: None,
        terminals: vec![
            CableAssemblyTerminal {
                id: "common".into(),
                role: AssemblyTerminalRole::Common,
                connector_type: Some("Mpo8".into()),
                positions: 8,
                termination: AssemblyTermination::Mated {
                    bind_port: "dc.leaf0.p1".into(),
                    lane_ports: lanes,
                },
            },
            CableAssemblyTerminal {
                id: "bare".into(),
                role: AssemblyTerminalRole::Pigtail,
                connector_type: None,
                positions: 8,
                termination: AssemblyTermination::Unterminated {},
            },
        ],
        strands: (0..8)
            .map(|position| fabric_model::cable_assembly::AssemblyStrand {
                a: fabric_model::cable_assembly::AssemblyPosition {
                    terminal: "common".into(),
                    position,
                },
                b: fabric_model::cable_assembly::AssemblyPosition {
                    terminal: "bare".into(),
                    position,
                },
            })
            .collect(),
        members: Vec::new(),
    });
    fabric
}

/// RT-ARCH-361: the trust root re-proves catalog-dependent assembly facts
/// against exactly the checked catalog its caller passes, binds it, and
/// materialized-view admission reuses that binding.
#[test]
fn trust_root_proves_assemblies_against_only_its_bound_catalog() {
    let fabric = with_mpo8_pigtail(membership_fabric());
    let unverified = |fabric: &FabricDef| {
        Unverified::new(
            fabric.clone(),
            Provenance::with_source("membership-admission-test", "fabric"),
        )
    };
    let builtin = crate::cable_assembly_membership_admission::checked_connector_catalog();
    let root = validate_fabricdef_root(
        FabricDefRootSource::Generated,
        &builtin,
        unverified(&fabric),
    )
    .expect("the built-in catalog proves the pigtail");
    assert_eq!(root.connector_catalog(), Some(&builtin));

    let mut profiles = builtin.profiles().clone();
    profiles.remove("Mpo8").unwrap();
    let without_mpo8 =
        fabric_model::connector_geometry::CheckedConnectorCatalog::select_explicit(profiles)
            .unwrap();
    let error = validate_fabricdef_root(
        FabricDefRootSource::Generated,
        &without_mpo8,
        unverified(&fabric),
    )
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("cable assembly pigtail0 terminal common uses uncatalogued connector Mpo8"),
        "{error}"
    );

    let view = materialize(&fabric, MaterializeDefaults::default()).unwrap();
    fabric_trust::validate_materialized_view(
        &root,
        Unverified::new(
            view,
            Provenance::with_source("membership-admission-test", "view"),
        ),
    )
    .expect("view admission reuses the root's bound catalog");
}

/// RT-ARCH-766 (766-6 review fix): materialized-view admission resolves
/// connector positions through the predecessor's bound checked catalog, not
/// the built-in one. A root bound to a catalog without the fabric's LcDuplex
/// profile admits the fabric (no assembly needs it), but its view is refused:
/// the bound catalog cannot size those connectors.
#[test]
fn view_admission_sizes_connectors_with_the_bound_catalog() {
    let fabric = membership_fabric();
    assert!(fabric
        .connectors
        .iter()
        .any(|connector| connector.connector_type == "LcDuplex"));
    let mut profiles = checked_connector_catalog().profiles().clone();
    profiles.remove("LcDuplex").unwrap();
    let without_lc =
        fabric_model::connector_geometry::CheckedConnectorCatalog::select_explicit(profiles)
            .unwrap();
    let root = validate_fabricdef_root(
        FabricDefRootSource::Generated,
        &without_lc,
        Unverified::new(
            fabric.clone(),
            Provenance::with_source("membership-admission-test", "fabric"),
        ),
    )
    .expect("no assembly in this fabric needs LcDuplex");
    let view = materialize(&fabric, MaterializeDefaults::default()).unwrap();
    let error = fabric_trust::validate_materialized_view(
        &root,
        Unverified::new(
            view,
            Provenance::with_source("membership-admission-test", "view"),
        ),
    )
    .expect_err("the bound catalog has no LcDuplex profile")
    .to_string();
    assert!(error.contains("ConnectorProjectionInvalid"), "{error}");
    assert!(error.contains("LcDuplex"), "{error}");
}

/// RT-ARCH-361: the explicitly constructed and checked built-in connector
/// catalog this test binds at every FabricDef trust root.
fn checked_connector_catalog() -> fabric_model::connector_geometry::CheckedConnectorCatalog {
    fabric_model::connector_geometry::CheckedConnectorCatalog::select_builtin()
        .expect("built-in connector catalog is checked")
}
