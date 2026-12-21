#![cfg(feature = "verilog")]
//! Progression blueprints: independently hand-counted expected inventory with its derivation
//! (RT-ARCH-809: an authored specification of each stage, not a saved expansion).
use fabric_engine::materialization::materialize;
use fabric_model::connector_id::ConnectorId;
use fabric_model::materialized::{MvCable, MvConnector};
use fabric_model::schema::NodeKind;
use fabric_model::{
    CableMedium, FabricDef, GraphHierarchyIndex, MaterializeDefaults, MaterializedView,
};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

const INVENTORY_METRICS: [&str; 15] = [
    "racks",
    "panels",
    "devices",
    "switches",
    "computes",
    "leaf_switches",
    "spine_switches",
    "ports",
    "nvlink_ports",
    "transceivers",
    "connectors",
    "connector_positions",
    "cables",
    "cable_strand_positions",
    "mate_keys",
];
#[derive(Debug, Deserialize)]
struct Blueprint {
    stage: String,
    expected_inventory: BTreeMap<String, ExpectedCount>,
    expected_transceiver_stock: Vec<ExpectedTransceiverStock>,
    expected_connector_types: BTreeMap<String, ExpectedCount>,
    expected_cable_stock: Vec<ExpectedCableStock>,
}
#[derive(Debug, Deserialize)]
struct ExpectedCount {
    value: u64,
    derivation: String,
}

#[derive(Debug, Deserialize)]
struct ExpectedCableStock {
    segment_role: CableSegmentRole,
    connector_types: [String; 2],
    #[serde(deserialize_with = "blueprint_medium")]
    medium: CableMedium,
    length_m: f64,
    count: u64,
    derivation: String,
}

#[derive(Debug, Deserialize)]
struct ExpectedTransceiverStock {
    owner_role: TransceiverOwnerRole,
    capacity_gbps: u32,
    connector_types: Vec<String>,
    active_pairs_per_face: Vec<u32>,
    endpoint_unit: TransceiverEndpointUnit,
    count: u64,
    derivation: String,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum TransceiverOwnerRole {
    Compute,
    Leaf,
    Spine,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum TransceiverEndpointUnit {
    Connector,
    Lane,
}

#[derive(Debug, Clone, Copy, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
enum CableSegmentRole {
    DirectEndpoint,
    SourcePatch,
    Trunk,
    DestinationDrop,
    Tier,
    Nvlink,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CableEndpointRole {
    Compute,
    Leaf,
    Spine,
    PanelFront,
    PanelBack,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ObservedCounts {
    values: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct CableStockKey {
    segment_role: CableSegmentRole,
    connector_types: [String; 2],
    medium: &'static str,
    length_m_bits: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct UnboundCableStockKey {
    connector_types: [String; 2],
    medium: &'static str,
    length_m_bits: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct TransceiverStockKey {
    owner_role: TransceiverOwnerRole,
    /// Native fabrics carry exact bit/s; blueprints author whole Gbit/s.
    capacity_bps: u64,
    connector_types: Vec<String>,
    active_pairs_per_face: Vec<u32>,
    endpoint_unit: TransceiverEndpointUnit,
}

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates")
        .parent()
        .expect("workspace")
        .to_path_buf()
}

fn read_workspace(path: &str) -> Vec<u8> {
    std::fs::read(workspace_root().join(path))
        .unwrap_or_else(|error| panic!("read {path}: {error}"))
}

fn observe(view: &MaterializedView) -> ObservedCounts {
    let switches = view
        .devices
        .iter()
        .filter(|device| device.device_type == "switch")
        .count() as u64;
    let computes = view
        .devices
        .iter()
        .filter(|device| device.device_type == "compute")
        .count() as u64;
    let leaf_switches = view
        .devices
        .iter()
        .filter(|device| device.device_type == "switch" && device.tier.as_deref() == Some("leaf"))
        .count() as u64;
    let spine_switches = view
        .devices
        .iter()
        .filter(|device| device.device_type == "switch" && device.tier.as_deref() == Some("spine"))
        .count() as u64;

    let mut mate_cardinality = HashMap::<&str, u64>::new();
    let mut connector_ids = HashSet::new();
    let mut connector_by_id = HashMap::new();
    for connector in &view.connectors {
        let id = connector.id.to_string();
        assert!(
            connector_ids.insert(id.clone()),
            "duplicate real connector {}",
            connector.id
        );
        connector_by_id.insert(id, connector);
        if let Some(mate_key) = connector.mate_key.as_deref() {
            *mate_cardinality.entry(mate_key).or_default() += 1;
        }
    }
    assert!(
        mate_cardinality
            .values()
            .all(|cardinality| *cardinality == 2),
        "every physical cable mate key must bind exactly two real connectors: {mate_cardinality:?}"
    );
    assert_eq!(
        mate_cardinality.len(),
        view.cables.len(),
        "one binary mate key must identify each physical cable"
    );
    let mut cable_ids = HashSet::new();
    let mut cable_mate_keys = HashSet::new();
    let mut connector_incidence = HashMap::<String, u64>::new();
    for cable in &view.cables {
        assert!(
            cable_ids.insert(cable.id.as_str()),
            "duplicate cable {}",
            cable.id
        );
        assert!(
            cable_mate_keys.insert(cable.mate_key.as_str()),
            "duplicate cable mate key {}",
            cable.mate_key
        );
        assert_ne!(
            cable.connector_a, cable.connector_b,
            "{} loops to itself",
            cable.id
        );
        assert_eq!(mate_cardinality.get(cable.mate_key.as_str()), Some(&2));
        assert!(connector_ids.contains(&cable.connector_a.to_string()));
        assert!(connector_ids.contains(&cable.connector_b.to_string()));
        for endpoint in [&cable.connector_a, &cable.connector_b] {
            let id = endpoint.to_string();
            *connector_incidence.entry(id.clone()).or_default() += 1;
            let connector = connector_by_id[&id];
            assert_eq!(connector.mate_key.as_deref(), Some(cable.mate_key.as_str()));
            assert_eq!(connector.medium, Some(cable.medium));
            assert_eq!(u16::from(connector.capacity), cable.strand_count);
        }
        let endpoints = view
            .connectors
            .iter()
            .filter(|connector| connector.mate_key.as_deref() == Some(cable.mate_key.as_str()))
            .map(|connector| connector.id.to_string())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            endpoints,
            BTreeSet::from([cable.connector_a.to_string(), cable.connector_b.to_string()])
        );
    }
    assert_eq!(
        cable_mate_keys,
        mate_cardinality.keys().copied().collect::<HashSet<_>>(),
        "cable and connector mate-key sets must be identical"
    );
    for connector in &view.connectors {
        let incidence = connector_incidence
            .get(&connector.id.to_string())
            .copied()
            .unwrap_or_default();
        assert_eq!(
            incidence,
            u64::from(connector.mate_key.is_some()),
            "real connector {} must be incident to exactly its declared cable",
            connector.id
        );
    }

    ObservedCounts {
        values: BTreeMap::from([
            ("racks".into(), view.racks.len() as u64),
            ("panels".into(), view.panels.len() as u64),
            ("devices".into(), view.devices.len() as u64),
            ("switches".into(), switches),
            ("computes".into(), computes),
            ("leaf_switches".into(), leaf_switches),
            ("spine_switches".into(), spine_switches),
            (
                "ports".into(),
                view.devices
                    .iter()
                    .map(|device| device.ports.len() as u64)
                    .sum(),
            ),
            (
                "nvlink_ports".into(),
                view.devices
                    .iter()
                    .map(|device| device.nvlink_ports.len() as u64)
                    .sum(),
            ),
            ("transceivers".into(), view.transceivers.len() as u64),
            ("connectors".into(), view.connectors.len() as u64),
            (
                "connector_positions".into(),
                view.connectors
                    .iter()
                    .map(|connector| u64::from(connector.capacity))
                    .sum(),
            ),
            ("cables".into(), view.cables.len() as u64),
            (
                "cable_strand_positions".into(),
                view.cables
                    .iter()
                    .map(|cable| u64::from(cable.strand_count))
                    .sum(),
            ),
            ("mate_keys".into(), mate_cardinality.len() as u64),
        ]),
    }
}

fn blueprint_values(blueprint: &Blueprint) -> BTreeMap<String, u64> {
    assert_eq!(
        blueprint
            .expected_inventory
            .keys()
            .map(String::as_str)
            .collect::<BTreeSet<_>>(),
        INVENTORY_METRICS.into_iter().collect::<BTreeSet<_>>(),
        "{} must close the complete inventory boundary",
        blueprint.stage
    );
    blueprint
        .expected_inventory
        .iter()
        .map(|(name, count)| {
            assert!(
                !count.derivation.trim().is_empty(),
                "{name} needs a derivation"
            );
            (name.clone(), count.value)
        })
        .collect()
}

fn blueprint_medium<'de, D: serde::Deserializer<'de>>(d: D) -> Result<CableMedium, D::Error> {
    match String::deserialize(d)?.as_str() {
        "fiber" => Ok(CableMedium::Fiber),
        "copper_nvlink" | "copper_dac" => Ok(CableMedium::Copper),
        other => Err(serde::de::Error::custom(format!(
            "unknown blueprint medium {other}"
        ))),
    }
}
fn medium_name(medium: CableMedium) -> &'static str {
    match medium {
        CableMedium::Fiber => "fiber",
        CableMedium::Copper => "copper",
    }
}

fn sorted_connector_types(mut connector_types: [String; 2]) -> [String; 2] {
    connector_types.sort();
    connector_types
}

fn expected_connector_type_values(blueprint: &Blueprint) -> BTreeMap<String, u64> {
    assert!(
        !blueprint.expected_connector_types.is_empty(),
        "{} must author an exact connector-type histogram",
        blueprint.stage
    );
    blueprint
        .expected_connector_types
        .iter()
        .map(|(connector_type, count)| {
            assert!(
                !connector_type.trim().is_empty(),
                "{} has an empty connector type",
                blueprint.stage
            );
            assert!(count.value > 0, "{connector_type} has a zero count");
            assert!(
                !count.derivation.trim().is_empty(),
                "{connector_type} needs a derivation"
            );
            (connector_type.clone(), count.value)
        })
        .collect()
}

fn expected_transceiver_stock_values(blueprint: &Blueprint) -> BTreeMap<TransceiverStockKey, u64> {
    assert!(
        !blueprint.expected_transceiver_stock.is_empty(),
        "{} must author exact installed transceiver stock",
        blueprint.stage
    );
    let catalog = fabric_model::breakout::default_connector_catalog();
    let mut values = BTreeMap::new();
    for stock in &blueprint.expected_transceiver_stock {
        assert!(stock.capacity_gbps > 0);
        assert!(stock.count > 0);
        assert!(!stock.derivation.trim().is_empty());
        assert!(!stock.connector_types.is_empty());
        assert_eq!(
            stock.active_pairs_per_face.len(),
            stock.connector_types.len()
        );
        for (connector_type, expected_pairs) in stock
            .connector_types
            .iter()
            .zip(&stock.active_pairs_per_face)
        {
            let spec = catalog.get(connector_type).unwrap_or_else(|| {
                panic!("unknown expected transceiver face type {connector_type}")
            });
            assert_eq!(
                u32::try_from(spec.active_pairs.len()).unwrap(),
                *expected_pairs,
                "{} transceiver-stock pair width",
                blueprint.stage
            );
        }
        let key = TransceiverStockKey {
            owner_role: stock.owner_role,
            capacity_bps: u64::from(stock.capacity_gbps) * 1_000_000_000,
            connector_types: stock.connector_types.clone(),
            active_pairs_per_face: stock.active_pairs_per_face.clone(),
            endpoint_unit: stock.endpoint_unit,
        };
        assert!(
            values.insert(key.clone(), stock.count).is_none(),
            "{} duplicates transceiver-stock row {key:?}",
            blueprint.stage
        );
    }
    assert_eq!(
        values.values().sum::<u64>(),
        blueprint.expected_inventory["transceivers"].value,
        "{} transceiver stock must close installed cages",
        blueprint.stage
    );
    values
}

fn observed_transceiver_stock_values(
    view: &MaterializedView,
) -> BTreeMap<TransceiverStockKey, u64> {
    let catalog = fabric_model::breakout::default_connector_catalog();
    let devices = view
        .devices
        .iter()
        .map(|device| (device.path.as_str(), device))
        .collect::<HashMap<_, _>>();
    let mut values = BTreeMap::new();
    for transceiver in &view.transceivers {
        assert!(transceiver.capacity_bps > 0);
        assert!(!transceiver.connector_types.is_empty());
        assert_eq!(
            transceiver.connectors.len(),
            transceiver.connector_types.len()
        );
        let owner = devices[transceiver
            .device_path
            .as_deref()
            .expect("installed transceiver has exact device owner")];
        let owner_role = if owner.device_type == "compute" {
            TransceiverOwnerRole::Compute
        } else {
            match owner.tier.as_deref() {
                Some("leaf") => TransceiverOwnerRole::Leaf,
                Some("spine") => TransceiverOwnerRole::Spine,
                tier => panic!(
                    "transceiver {} has unsupported owner tier {tier:?}",
                    transceiver.id
                ),
            }
        };
        let active_pairs_per_face = transceiver
            .connector_types
            .iter()
            .map(|connector_type| {
                let spec = catalog.get(connector_type).unwrap_or_else(|| {
                    panic!(
                        "transceiver {} has unknown face type {connector_type}",
                        transceiver.id
                    )
                });
                u32::try_from(spec.active_pairs.len()).unwrap()
            })
            .collect::<Vec<_>>();
        let endpoint_unit = if transceiver.connector_lane_ports.is_empty() {
            TransceiverEndpointUnit::Connector
        } else {
            assert_eq!(
                transceiver.connector_lane_ports.len(),
                transceiver.connector_types.len()
            );
            for (ports, active_pairs) in transceiver
                .connector_lane_ports
                .iter()
                .zip(&active_pairs_per_face)
            {
                assert_eq!(ports.len(), usize::try_from(*active_pairs).unwrap());
            }
            TransceiverEndpointUnit::Lane
        };
        fabric_model::breakout::lane_rate_for_connector_types(
            transceiver.capacity_bps,
            &transceiver.connector_types,
            &catalog,
        )
        .unwrap_or_else(|error| panic!("invalid transceiver {}: {error}", transceiver.id));
        let key = TransceiverStockKey {
            owner_role,
            capacity_bps: transceiver.capacity_bps,
            connector_types: transceiver.connector_types.clone(),
            active_pairs_per_face,
            endpoint_unit,
        };
        *values.entry(key).or_default() += 1;
    }
    values
}

fn expected_cable_stock_values(blueprint: &Blueprint) -> BTreeMap<CableStockKey, u64> {
    assert!(
        !blueprint.expected_cable_stock.is_empty(),
        "{} must author an exact cable-stock histogram",
        blueprint.stage
    );
    let mut values = BTreeMap::new();
    let mut stock_connector_types = BTreeMap::<String, u64>::new();
    for stock in &blueprint.expected_cable_stock {
        assert!(stock.length_m.is_finite() && stock.length_m > 0.0);
        assert!(stock.count > 0);
        assert!(!stock.derivation.trim().is_empty());
        assert!(stock
            .connector_types
            .iter()
            .all(|connector_type| !connector_type.trim().is_empty()));
        for connector_type in &stock.connector_types {
            *stock_connector_types
                .entry(connector_type.clone())
                .or_default() += stock.count;
        }
        let key = CableStockKey {
            segment_role: stock.segment_role,
            connector_types: sorted_connector_types(stock.connector_types.clone()),
            medium: medium_name(stock.medium),
            length_m_bits: stock.length_m.to_bits(),
        };
        assert!(
            values.insert(key.clone(), stock.count).is_none(),
            "{} duplicates cable-stock row {key:?}",
            blueprint.stage
        );
    }
    assert_eq!(
        stock_connector_types,
        expected_connector_type_values(blueprint),
        "{} cable stock must close back to its connector-type histogram",
        blueprint.stage
    );
    assert_eq!(
        values.values().sum::<u64>(),
        blueprint.expected_inventory["cables"].value,
        "{} cable stock must close the cable inventory",
        blueprint.stage
    );
    values
}

fn observed_connector_type_values(view: &MaterializedView) -> BTreeMap<String, u64> {
    let mut values = BTreeMap::new();
    for connector in &view.connectors {
        *values.entry(connector.connector_type.clone()).or_default() += 1;
    }
    values
}

fn observed_cable_stock_values(view: &MaterializedView) -> BTreeMap<CableStockKey, u64> {
    let connectors = view
        .connectors
        .iter()
        .map(|connector| (&connector.id, connector))
        .collect::<HashMap<_, _>>();
    let mut values = BTreeMap::new();
    for cable in &view.cables {
        let length_m = cable.length_m.unwrap();
        assert!(length_m.is_finite() && length_m > 0.0);
        let connector_types = [
            connectors[&cable.connector_a].connector_type.clone(),
            connectors[&cable.connector_b].connector_type.clone(),
        ];
        let key = CableStockKey {
            segment_role: cable_segment_role(view, cable, &connectors),
            connector_types: sorted_connector_types(connector_types),
            medium: medium_name(cable.medium),
            length_m_bits: length_m.to_bits(),
        };
        *values.entry(key).or_default() += 1;
    }
    values
}

fn observed_unbound_cable_stock_values(
    view: &MaterializedView,
) -> BTreeMap<UnboundCableStockKey, u64> {
    let mut values = BTreeMap::new();
    for (key, count) in observed_cable_stock_values(view) {
        let key = UnboundCableStockKey {
            connector_types: key.connector_types,
            medium: key.medium,
            length_m_bits: key.length_m_bits,
        };
        *values.entry(key).or_default() += count;
    }
    values
}

fn transceiver_face<'a>(
    view: &'a MaterializedView,
    connector: &MvConnector,
) -> Option<(&'a fabric_model::MvTransceiver, usize)> {
    let port = connector.bind_port.as_deref()?;
    let matches = view
        .transceivers
        .iter()
        .flat_map(|t| {
            (0..t.connector_types.len()).filter_map(move |i| {
                let ports = if t.connector_lane_ports.is_empty() {
                    std::slice::from_ref(&t.connectors[i])
                } else {
                    &t.connector_lane_ports[i]
                };
                ports.iter().any(|p| p == port).then_some((t, i))
            })
        })
        .collect::<Vec<_>>();
    assert!(
        matches.len() <= 1,
        "ambiguous transceiver face for {}",
        connector.id
    );
    matches.into_iter().next()
}

fn assert_standard_connector_geometry_and_face_binding(view: &MaterializedView) {
    let catalog = fabric_model::breakout::default_connector_catalog();
    let mut realized = BTreeSet::new();
    for connector in &view.connectors {
        assert_eq!(
            connector.capacity,
            catalog[&connector.connector_type].position_count
        );
        if panel_face(view, &connector.id.to_string()).is_some() {
            continue;
        }
        if connector.medium == Some(CableMedium::Copper) {
            assert_eq!(connector.connector_type, "Simplex");
            assert!(transceiver_face(view, connector).is_none());
            continue;
        }
        let (t, i) = transceiver_face(view, connector)
            .expect("cabled device connector binds exactly one installed optic face");
        assert_eq!(connector.connector_type, t.connector_types[i]);
        assert!(
            realized.insert((t.id.as_str(), i)),
            "optic face realized twice"
        );
    }
    for t in &view.transceivers {
        if view.devices.iter().any(|d| {
            d.device_type == "compute" && t.device_path.as_deref() == Some(d.path.as_str())
        }) {
            for i in 0..t.connector_types.len() {
                assert!(realized.contains(&(t.id.as_str(), i)));
            }
        }
    }
}

fn swap_cable_role_lengths(
    view: &mut MaterializedView,
    left_role: CableSegmentRole,
    right_role: CableSegmentRole,
) {
    let connectors = view
        .connectors
        .iter()
        .map(|connector| (&connector.id, connector))
        .collect::<HashMap<_, _>>();
    let roles = view
        .cables
        .iter()
        .map(|cable| cable_segment_role(view, cable, &connectors))
        .collect::<Vec<_>>();
    let left = roles
        .iter()
        .enumerate()
        .filter_map(|(index, role)| (*role == left_role).then_some(index))
        .collect::<Vec<_>>();
    let right = roles
        .iter()
        .enumerate()
        .filter_map(|(index, role)| (*role == right_role).then_some(index))
        .collect::<Vec<_>>();
    assert!(!left.is_empty());
    assert_eq!(left.len(), right.len());
    let left_length = view.cables[left[0]].length_m.unwrap();
    let right_length = view.cables[right[0]].length_m.unwrap();
    assert_ne!(left_length.to_bits(), right_length.to_bits());
    assert!(view.cables.iter().enumerate().all(|(index, cable)| {
        !left.contains(&index) || cable.length_m.unwrap().to_bits() == left_length.to_bits()
    }));
    assert!(view.cables.iter().enumerate().all(|(index, cable)| {
        !right.contains(&index) || cable.length_m.unwrap().to_bits() == right_length.to_bits()
    }));
    for index in left {
        view.cables[index].length_m = Some(right_length);
    }
    for index in right {
        view.cables[index].length_m = Some(left_length);
    }
}

fn assert_inventory_matches_available_blueprint(view: &MaterializedView, blueprint: &Blueprint) {
    let observed = observe(view).values;
    let expected = blueprint_values(blueprint);
    for (name, value) in expected {
        assert_eq!(observed[&name], value, "{} {name}", blueprint.stage);
    }
}

fn assert_construction_matches_blueprint(view: &MaterializedView, blueprint: &Blueprint) {
    assert_standard_connector_geometry_and_face_binding(view);
    assert_eq!(
        observed_transceiver_stock_values(view),
        expected_transceiver_stock_values(blueprint),
        "{} exact installed transceiver stock",
        blueprint.stage
    );
    let expected_connectors = expected_connector_type_values(blueprint);
    let expected_cables = expected_cable_stock_values(blueprint);
    assert_eq!(
        observed_connector_type_values(view),
        expected_connectors,
        "{} exact connector-type histogram",
        blueprint.stage
    );
    assert_eq!(
        observed_cable_stock_values(view),
        expected_cables,
        "{} exact representable cable-stock histogram",
        blueprint.stage
    );
}

fn cable_peer(view: &MaterializedView, connector_id: &str) -> String {
    let bound = view
        .connectors
        .iter()
        .filter(|c| c.bind_port.as_deref() == Some(connector_id))
        .collect::<Vec<_>>();
    assert!(
        bound.len() <= 1,
        "one physical connector per panel face {connector_id}"
    );
    let resolved = bound
        .first()
        .map(|c| c.id.to_string())
        .unwrap_or_else(|| connector_id.to_owned());
    let connector_id = resolved.as_str();
    let cable = view
        .cables
        .iter()
        .find(|cable| {
            cable.connector_a.to_string() == connector_id
                || cable.connector_b.to_string() == connector_id
        })
        .unwrap_or_else(|| panic!("connector {connector_id} is not on one cable"));
    if cable.connector_a.to_string() == connector_id {
        cable.connector_b.to_string()
    } else {
        cable.connector_a.to_string()
    }
}

fn connector_bind_port<'a>(view: &'a MaterializedView, connector_id: &str) -> Option<&'a str> {
    view.connectors
        .iter()
        .find(|connector| connector.id.to_string() == connector_id)
        .and_then(|connector| connector.bind_port.as_deref())
}

fn port_tier<'a>(view: &'a MaterializedView, port: &str) -> Option<&'a str> {
    view.devices
        .iter()
        .find(|device| device.all_ports().any(|candidate| candidate.path == port))
        .and_then(|device| device.tier.as_deref())
}

fn panel_face<'a>(
    view: &'a MaterializedView,
    connector_id: &str,
) -> Option<(&'a fabric_model::MvPatchPanel, bool, u32)> {
    let connector_id = view
        .connectors
        .iter()
        .find(|c| c.id.to_string() == connector_id)
        .and_then(|c| c.bind_port.as_deref())
        .unwrap_or(connector_id);
    for panel in &view.panels {
        if let Some(index) = panel
            .ports_front
            .iter()
            .position(|candidate| candidate == connector_id)
        {
            return Some((panel, true, index as u32));
        }
        if let Some(index) = panel
            .ports_back
            .iter()
            .position(|candidate| candidate == connector_id)
        {
            return Some((panel, false, index as u32));
        }
    }
    None
}

fn trace_face_to_leaf_ports(view: &MaterializedView, source_connector: &str) -> Vec<String> {
    let first_peer = cable_peer(view, source_connector);
    if panel_face(view, &first_peer).is_none() {
        let port = connector_bind_port(view, &first_peer).expect("direct peer has a device port");
        assert_eq!(port_tier(view, port), Some("leaf"));
        return vec![port.to_string()];
    }

    let (source_panel, is_front, front_index) =
        panel_face(view, &first_peer).expect("source patch terminates on a panel face");
    assert!(is_front, "source patch must terminate on panel front");
    let source_wiring = source_panel
        .wiring
        .as_ref()
        .expect("stored source-panel wiring");
    let source_back_positions = source_panel
        .back_positions
        .unwrap_or(source_panel.positions);
    let back_indexes = source_wiring
        .map_front_to_back(front_index, source_panel.positions, source_back_positions)
        .expect("valid source-panel map");

    back_indexes
        .into_iter()
        .map(|back_index| {
            let source_back = &source_panel.ports_back[back_index as usize];
            let destination_back = cable_peer(view, source_back);
            let (destination_panel, is_front, destination_back_index) =
                panel_face(view, &destination_back).expect("trunk terminates on panel back");
            assert!(!is_front, "trunk must terminate on destination panel back");
            let destination_wiring = destination_panel
                .wiring
                .as_ref()
                .expect("stored destination-panel wiring");
            let destination_back_positions = destination_panel
                .back_positions
                .unwrap_or(destination_panel.positions);
            let destination_front_index = destination_wiring
                .map_back_to_front(
                    destination_back_index,
                    destination_panel.positions,
                    destination_back_positions,
                )
                .expect("valid destination-panel map");
            let destination_front =
                &destination_panel.ports_front[destination_front_index as usize];
            let leaf_connector = cable_peer(view, destination_front);
            let leaf_port = connector_bind_port(view, &leaf_connector)
                .expect("destination patch terminates on leaf transceiver");
            assert_eq!(port_tier(view, leaf_port), Some("leaf"));
            leaf_port.to_string()
        })
        .collect()
}

fn compute_to_leaf_projection(view: &MaterializedView) -> Vec<(String, String)> {
    let compute_paths = view
        .devices
        .iter()
        .filter(|device| device.device_type == "compute")
        .map(|device| device.path.as_str())
        .collect::<HashSet<_>>();
    let mut projection = Vec::new();
    for transceiver in &view.transceivers {
        let Some(device_path) = transceiver.device_path.as_deref() else {
            continue;
        };
        if !compute_paths.contains(device_path) {
            continue;
        }
        for face_index in 0..transceiver.connector_types.len() {
            let connector = view
                .connectors
                .iter()
                .find(|connector| {
                    transceiver_face(view, connector)
                        .is_some_and(|(t, i)| t.id == transceiver.id && i == face_index)
                })
                .unwrap_or_else(|| {
                    panic!("missing physical face {face_index} for {}", transceiver.id)
                });
            let lane_ports = if transceiver.connector_lane_ports.is_empty() {
                vec![transceiver.connectors[face_index].clone()]
            } else {
                transceiver.connector_lane_ports[face_index].clone()
            };
            let leaf_ports = trace_face_to_leaf_ports(view, &connector.id.to_string());
            assert_eq!(
                lane_ports.len(),
                leaf_ports.len(),
                "{} face {face_index} must preserve one route per active pair",
                transceiver.id
            );
            projection.extend(lane_ports.into_iter().zip(leaf_ports));
        }
    }
    projection.sort();
    projection
}

fn leaf_to_spine_projection(view: &MaterializedView) -> BTreeSet<(String, String)> {
    let connectors = view
        .connectors
        .iter()
        .map(|connector| (&connector.id, connector))
        .collect::<HashMap<_, _>>();
    view.cables
        .iter()
        .filter_map(|cable| {
            let endpoints = [
                connectors[&cable.connector_a],
                connectors[&cable.connector_b],
            ];
            let roles = endpoints.map(|connector| cable_endpoint_role(view, connector));
            if !(roles.contains(&CableEndpointRole::Leaf)
                && roles.contains(&CableEndpointRole::Spine))
            {
                return None;
            }
            let leaf = endpoints
                .iter()
                .find(|connector| cable_endpoint_role(view, connector) == CableEndpointRole::Leaf)
                .and_then(|connector| connector.bind_port.clone())
                .expect("tier cable has leaf port");
            let spine = endpoints
                .iter()
                .find(|connector| cable_endpoint_role(view, connector) == CableEndpointRole::Spine)
                .and_then(|connector| connector.bind_port.clone())
                .expect("tier cable has spine port");
            Some((leaf, spine))
        })
        .collect()
}

fn leaf_to_spine_projection_signature(
    view: &MaterializedView,
    fabric: &FabricDef,
) -> BTreeSet<(u32, u32, u32, u32)> {
    let hierarchy = GraphHierarchyIndex::build(&fabric.graph_hierarchy)
        .expect("valid exact expanded hierarchy");
    let port_indexes = view
        .devices
        .iter()
        .flat_map(|device| {
            device
                .all_ports()
                .map(|port| (port.path.as_str(), port.index))
        })
        .collect::<HashMap<_, _>>();
    leaf_to_spine_projection(view)
        .into_iter()
        .map(|(leaf, spine)| {
            (
                typed_plane_from_port(fabric, &hierarchy, &leaf),
                port_indexes[leaf.as_str()],
                typed_plane_from_port(fabric, &hierarchy, &spine),
                port_indexes[spine.as_str()],
            )
        })
        .collect()
}

fn typed_plane_from_port(
    fabric: &FabricDef,
    hierarchy: &GraphHierarchyIndex<'_>,
    port: &str,
) -> u32 {
    let owner = fabric
        .port_owner_path(port)
        .unwrap_or_else(|error| panic!("resolve exact owner for port {port}: {error}"))
        .unwrap_or_else(|| panic!("port {port} has no exact device owner"));
    let plane = hierarchy
        .ancestor(owner, NodeKind::Plane)
        .unwrap_or_else(|error| panic!("resolve exact plane ancestor for {owner}: {error}"))
        .unwrap_or_else(|| panic!("device {owner} has no typed plane ancestor"));
    if let Some(ordinal) = plane.logical_plane_ordinal {
        return ordinal;
    }
    let mut typed_siblings = fabric
        .graph_hierarchy
        .iter()
        .filter(|candidate| {
            candidate.kind == NodeKind::Plane && candidate.parent_path == plane.parent_path
        })
        .collect::<Vec<_>>();
    typed_siblings.sort_by_key(|candidate| candidate.sibling_order);
    u32::try_from(
        typed_siblings
            .iter()
            .position(|candidate| candidate.path == plane.path)
            .unwrap_or_else(|| panic!("typed plane {} is absent from its sibling set", plane.path)),
    )
    .expect("typed plane sibling count fits u32")
}

fn plane_projection_signature(
    view: &MaterializedView,
    fabric: &FabricDef,
) -> BTreeSet<(u32, u32, u32)> {
    let hierarchy = GraphHierarchyIndex::build(&fabric.graph_hierarchy)
        .expect("valid exact expanded hierarchy");
    let mut computes = view
        .devices
        .iter()
        .filter(|device| device.device_type == "compute")
        .collect::<Vec<_>>();
    computes.sort_by_key(|device| {
        hierarchy
            .node(&device.path)
            .unwrap_or_else(|error| panic!("typed compute {}: {error}", device.path))
            .traversal_order
    });
    let port_owners = computes
        .iter()
        .enumerate()
        .flat_map(|(ordinal, device)| {
            device
                .ports
                .iter()
                .map(move |port| (port.path.as_str(), (ordinal as u32, port.index)))
        })
        .collect::<HashMap<_, _>>();
    compute_to_leaf_projection(view)
        .into_iter()
        .map(|(compute_port, leaf_port)| {
            let (compute, lane) = port_owners
                .get(compute_port.as_str())
                .unwrap_or_else(|| panic!("no typed owner for {compute_port}"));
            (
                *compute,
                *lane,
                typed_plane_from_port(fabric, &hierarchy, &leaf_port),
            )
        })
        .collect()
}

fn compute_to_leaf_incidence_signature(
    view: &MaterializedView,
    fabric: &FabricDef,
) -> BTreeSet<(u32, u32, u32, u32)> {
    let hierarchy = GraphHierarchyIndex::build(&fabric.graph_hierarchy)
        .expect("valid exact expanded hierarchy");
    let mut computes = view
        .devices
        .iter()
        .filter(|device| device.device_type == "compute")
        .collect::<Vec<_>>();
    computes.sort_by_key(|device| {
        hierarchy
            .node(&device.path)
            .unwrap_or_else(|error| panic!("typed compute {}: {error}", device.path))
            .traversal_order
    });
    let compute_ports = computes
        .iter()
        .enumerate()
        .flat_map(|(ordinal, device)| {
            device
                .ports
                .iter()
                .map(move |port| (port.path.as_str(), (ordinal as u32, port.index)))
        })
        .collect::<HashMap<_, _>>();
    let leaf_ports = view
        .devices
        .iter()
        .filter(|device| device.tier.as_deref() == Some("leaf"))
        .flat_map(|device| {
            device.ports.iter().map(|port| {
                (
                    port.path.as_str(),
                    (
                        typed_plane_from_port(fabric, &hierarchy, &port.path),
                        port.index,
                    ),
                )
            })
        })
        .collect::<HashMap<_, _>>();
    compute_to_leaf_projection(view)
        .into_iter()
        .map(|(compute, leaf)| {
            let (compute_ordinal, compute_port) = compute_ports[compute.as_str()];
            let (leaf_plane, leaf_port) = leaf_ports[leaf.as_str()];
            (compute_ordinal, compute_port, leaf_plane, leaf_port)
        })
        .collect()
}

fn assert_compute_profile(
    view: &MaterializedView,
    expected_faces: usize,
    expected_connector: &str,
    expected_pairs_per_face: usize,
    expected_lane_rate_gbps: u64,
) {
    let compute_paths = view
        .devices
        .iter()
        .filter(|device| device.device_type == "compute")
        .map(|device| device.path.as_str())
        .collect::<HashSet<_>>();
    let compute_transceivers = view
        .transceivers
        .iter()
        .filter(|transceiver| {
            transceiver
                .device_path
                .as_deref()
                .is_some_and(|path| compute_paths.contains(path))
        })
        .collect::<Vec<_>>();
    assert!(!compute_transceivers.is_empty());
    assert_eq!(compute_transceivers.len() % compute_paths.len(), 0);
    let catalog = fabric_model::breakout::default_connector_catalog();
    for transceiver in compute_transceivers {
        assert_eq!(transceiver.connector_types.len(), expected_faces);
        assert!(transceiver
            .connector_types
            .iter()
            .all(|connector| connector == expected_connector));
        let pairs = catalog[expected_connector]
            .active_pair_count()
            .expect("canonical connector profile") as usize;
        assert_eq!(pairs, expected_pairs_per_face);
        let lane_count = transceiver
            .standard_lane_count()
            .expect("exact active-pair count");
        assert_eq!(
            lane_count as usize,
            expected_faces * expected_pairs_per_face
        );
        let lane_rate = fabric_model::breakout::lane_rate_for_connector_types(
            transceiver.capacity_bps,
            &transceiver.connector_types,
            &catalog,
        )
        .expect("exact lane rate");
        assert_eq!(
            lane_rate.numerator_bps(),
            expected_lane_rate_gbps * 1_000_000_000
        );
        assert_eq!(lane_rate.denominator_pairs(), 1);
        if !transceiver.connector_lane_ports.is_empty() {
            assert_eq!(transceiver.connector_lane_ports.len(), expected_faces);
            assert!(transceiver
                .connector_lane_ports
                .iter()
                .all(|ports| ports.len() == expected_pairs_per_face));
        }
    }
}

fn assert_panel_capacity(view: &MaterializedView) {
    let mut panel_faces = HashSet::new();
    for panel in &view.panels {
        assert_eq!(panel.ports_front.len(), panel.positions as usize);
        assert_eq!(
            panel.ports_back.len(),
            panel.back_positions.unwrap_or(panel.positions) as usize
        );
        panel
            .wiring
            .as_ref()
            .expect("authoritative panel wiring")
            .validate(
                panel.positions,
                panel.back_positions.unwrap_or(panel.positions),
            )
            .expect("valid complete panel map");
        for face in panel.ports_front.iter().chain(&panel.ports_back) {
            assert!(
                panel_faces.insert(face.clone()),
                "panel face reused: {face}"
            );
        }
    }
    for connector in &view.connectors {
        if let Some((panel, front, index)) = panel_face(view, &connector.id.to_string()) {
            let positions = if front {
                panel.positions
            } else {
                panel.back_positions.unwrap_or(panel.positions)
            };
            assert!(index < positions);
            let declared = if front {
                &panel.ports_front[index as usize]
            } else {
                &panel.ports_back[index as usize]
            };
            assert_eq!(connector.bind_port.as_deref(), Some(declared.as_str()));
            assert!(panel_faces.contains(declared));
        }
    }
}

fn cable_endpoint_role(view: &MaterializedView, connector: &MvConnector) -> CableEndpointRole {
    if let Some((_, is_front, _)) = panel_face(view, &connector.id.to_string()) {
        return if is_front {
            CableEndpointRole::PanelFront
        } else {
            CableEndpointRole::PanelBack
        };
    }
    let Some(port) = connector.bind_port.as_deref() else {
        return CableEndpointRole::Other;
    };
    let device = view
        .devices
        .iter()
        .find(|device| device.all_ports().any(|candidate| candidate.path == port))
        .unwrap_or_else(|| panic!("connector {} has no typed port owner", connector.id));
    if device.device_type == "compute" {
        CableEndpointRole::Compute
    } else {
        match device.tier.as_deref() {
            Some("leaf") => CableEndpointRole::Leaf,
            Some("spine") => CableEndpointRole::Spine,
            _ => CableEndpointRole::Other,
        }
    }
}

fn cable_segment_role(
    view: &MaterializedView,
    cable: &MvCable,
    connectors: &HashMap<&ConnectorId, &MvConnector>,
) -> CableSegmentRole {
    let roles = [
        cable_endpoint_role(view, connectors[&cable.connector_a]),
        cable_endpoint_role(view, connectors[&cable.connector_b]),
    ];
    if cable.medium == CableMedium::Copper {
        assert!(roles.contains(&CableEndpointRole::Compute));
        return CableSegmentRole::Nvlink;
    }
    if roles.contains(&CableEndpointRole::Compute) && roles.contains(&CableEndpointRole::Leaf) {
        CableSegmentRole::DirectEndpoint
    } else if roles.contains(&CableEndpointRole::Compute)
        && roles.contains(&CableEndpointRole::PanelFront)
    {
        CableSegmentRole::SourcePatch
    } else if roles == [CableEndpointRole::PanelBack, CableEndpointRole::PanelBack] {
        CableSegmentRole::Trunk
    } else if roles.contains(&CableEndpointRole::Leaf)
        && roles.contains(&CableEndpointRole::PanelFront)
    {
        CableSegmentRole::DestinationDrop
    } else if roles.contains(&CableEndpointRole::Leaf) && roles.contains(&CableEndpointRole::Spine)
    {
        CableSegmentRole::Tier
    } else {
        panic!(
            "unrecognized typed physical segment {}: {roles:?}",
            cable.id
        )
    }
}

fn assert_structured_route_counts(
    view: &MaterializedView,
    source_patches: usize,
    trunks: usize,
    destination_drops: usize,
) {
    let connectors = view
        .connectors
        .iter()
        .map(|connector| (&connector.id, connector))
        .collect::<HashMap<_, _>>();
    let mut observed = [0usize; 3];
    for cable in &view.cables {
        if cable.medium != CableMedium::Fiber {
            continue;
        }
        let roles = [
            cable_endpoint_role(view, connectors[&cable.connector_a]),
            cable_endpoint_role(view, connectors[&cable.connector_b]),
        ];
        if roles.contains(&CableEndpointRole::Compute)
            && roles.contains(&CableEndpointRole::PanelFront)
        {
            observed[0] += 1;
        } else if roles == [CableEndpointRole::PanelBack, CableEndpointRole::PanelBack] {
            observed[1] += 1;
        } else if roles.contains(&CableEndpointRole::Leaf)
            && roles.contains(&CableEndpointRole::PanelFront)
        {
            observed[2] += 1;
        } else if roles.contains(&CableEndpointRole::Compute)
            || roles.contains(&CableEndpointRole::PanelFront)
            || roles.contains(&CableEndpointRole::PanelBack)
        {
            panic!("unrecognized typed structured route segment {}", cable.id);
        }
    }
    assert_eq!(observed, [source_patches, trunks, destination_drops]);
    assert_panel_capacity(view);
}

fn assert_nvlink_device_banks(view: &MaterializedView) {
    let computes = view
        .devices
        .iter()
        .filter(|device| device.device_type == "compute")
        .collect::<Vec<_>>();
    assert_eq!(computes.len(), 8);
    assert!(computes.iter().all(|device| device.nvlink_ports.len() == 8));
    let nvswitches = view
        .devices
        .iter()
        .filter(|device| device.tier.as_deref() == Some("nvlink"))
        .collect::<Vec<_>>();
    assert_eq!(nvswitches.len(), 2);
    assert!(nvswitches.iter().all(|device| device.ports.len() == 32));

    let copper = view
        .cables
        .iter()
        .filter(|c| c.medium == CableMedium::Copper)
        .collect::<Vec<_>>();
    assert_eq!(copper.len(), 64);
    let mut incidence = BTreeMap::<String, usize>::new();
    let mut observed_pairs = BTreeSet::new();
    for cable in copper {
        assert_eq!(cable.length_m, Some(0.5));
        assert_eq!(cable.strand_count, 1);
        let mut pair = [&cable.connector_a, &cable.connector_b].map(|endpoint| {
            view.connectors
                .iter()
                .find(|c| &c.id == endpoint)
                .unwrap()
                .bind_port
                .clone()
                .unwrap()
        });
        pair.sort();
        assert!(observed_pairs.insert(pair));
        for endpoint in [&cable.connector_a, &cable.connector_b] {
            let connector = view.connectors.iter().find(|c| &c.id == endpoint).unwrap();
            let port = connector.bind_port.as_ref().unwrap();
            *incidence.entry(port.clone()).or_default() += 1;
        }
    }
    let mut expected_pairs = BTreeSet::new();
    for switch in &nvswitches {
        let rack_computes = computes
            .iter()
            .filter(|c| c.rack_id == switch.rack_id)
            .collect::<Vec<_>>();
        assert_eq!(rack_computes.len(), 4);
        for (node, compute) in rack_computes.into_iter().enumerate() {
            for (gpu, port) in compute.nvlink_ports.iter().enumerate() {
                let mut pair = [port.path.clone(), switch.ports[node * 8 + gpu].path.clone()];
                pair.sort();
                expected_pairs.insert(pair);
            }
        }
    }
    assert_eq!(
        observed_pairs, expected_pairs,
        "exact rack-local GPU-to-switch NVLink incidence"
    );
    assert_eq!(incidence.len(), 128);
    assert!(incidence.values().all(|n| *n == 1));
    for compute in &computes {
        for port in &compute.nvlink_ports {
            assert_eq!(incidence.get(&port.path), Some(&1));
        }
    }
    for switch in &nvswitches {
        for port in &switch.ports {
            assert_eq!(incidence.get(&port.path), Some(&1));
        }
    }

    for rack in view.racks.iter().filter(|rack| {
        view.devices
            .iter()
            .any(|d| d.device_type == "compute" && d.rack_id.as_deref() == Some(rack.id.as_str()))
    }) {
        assert_eq!(
            computes
                .iter()
                .filter(|device| device.rack_id.as_deref() == Some(rack.id.as_str()))
                .count(),
            4
        );
        assert_eq!(
            nvswitches
                .iter()
                .filter(|device| device.rack_id.as_deref() == Some(rack.id.as_str()))
                .count(),
            1
        );
    }
}

fn assert_gpu_elevation(fabric: &FabricDef, view: &MaterializedView, panel_height_u: u32) {
    let racks = view
        .racks
        .iter()
        .filter(|r| {
            view.devices
                .iter()
                .any(|d| d.device_type == "compute" && d.rack_id.as_deref() == Some(r.id.as_str()))
        })
        .collect::<Vec<_>>();
    assert_eq!(racks.len(), 2);
    for rack in racks {
        let computes = view
            .devices
            .iter()
            .filter(|d| {
                d.device_type == "compute" && d.rack_id.as_deref() == Some(rack.id.as_str())
            })
            .collect::<Vec<_>>();
        let mut intervals = Vec::new();
        for device in computes {
            let placement = &fabric.device_rack_placements[&device.path];
            assert_eq!(placement.rack_path, rack.id);
            assert_eq!(placement.height_u, 1);
            assert_eq!(device.height_u, Some(1));
            intervals.push(placement.start_u);
        }
        intervals.sort();
        // Source U1-U4 top-down in a 42U rack, converted exactly to bottom-up.
        assert_eq!(intervals, [39, 40, 41, 42]);
        let switches = view
            .devices
            .iter()
            .filter(|d| {
                d.tier.as_deref() == Some("nvlink")
                    && d.rack_id.as_deref() == Some(rack.id.as_str())
            })
            .collect::<Vec<_>>();
        assert_eq!(switches.len(), 1);
        let placement = &fabric.device_rack_placements[&switches[0].path];
        assert_eq!((placement.start_u, placement.height_u), (38, 1));
        let panels = view
            .panels
            .iter()
            .filter(|p| p.rack_id == rack.id)
            .collect::<Vec<_>>();
        assert_eq!(panels.len(), 1);
        let placement = &fabric.device_rack_placements[&panels[0].id];
        assert_eq!(panels[0].height_u, Some(panel_height_u));
        assert_eq!(
            (placement.start_u, placement.height_u),
            (38 - panel_height_u, panel_height_u)
        );
    }
}

fn assert_plane_rack_separation(view: &MaterializedView, fabric: &FabricDef, plane_count: u32) {
    let hierarchy = GraphHierarchyIndex::build(&fabric.graph_hierarchy)
        .expect("valid exact expanded hierarchy");
    for tier in ["leaf", "spine"] {
        let rack_by_plane = view
            .devices
            .iter()
            .filter(|device| device.tier.as_deref() == Some(tier))
            .map(|device| {
                let port = device.ports.first().expect("switch exposes typed ports");
                (
                    typed_plane_from_port(fabric, &hierarchy, &port.path),
                    device
                        .rack_id
                        .as_deref()
                        .expect("switch has typed rack owner"),
                )
            })
            .collect::<BTreeMap<_, _>>();
        assert_eq!(rack_by_plane.len(), plane_count as usize);
        assert_eq!(
            rack_by_plane.keys().copied().collect::<BTreeSet<_>>(),
            (0..plane_count).collect()
        );
        assert_eq!(
            rack_by_plane
                .values()
                .copied()
                .collect::<BTreeSet<_>>()
                .len(),
            plane_count as usize,
            "each {tier} plane must occupy a distinct rack"
        );
    }
}

fn assert_c07_leaf_row_partition(fabric: &FabricDef, view: &MaterializedView) {
    let hierarchy = GraphHierarchyIndex::build(&fabric.graph_hierarchy)
        .expect("valid exact expanded hierarchy");
    let racks = view
        .racks
        .iter()
        .map(|rack| (rack.id.as_str(), rack))
        .collect::<HashMap<_, _>>();
    let mut rack_rows = BTreeMap::<String, BTreeMap<String, BTreeSet<u32>>>::new();
    for leaf in view
        .devices
        .iter()
        .filter(|device| device.tier.as_deref() == Some("leaf"))
    {
        let rack_id = leaf
            .rack_id
            .as_deref()
            .expect("leaf switch has typed rack owner");
        let row = racks[rack_id]
            .row
            .clone()
            .expect("leaf rack has typed row owner");
        let port = leaf.ports.first().expect("leaf switch exposes typed ports");
        let plane = typed_plane_from_port(fabric, &hierarchy, &port.path);
        rack_rows
            .entry(row)
            .or_default()
            .entry(rack_id.to_string())
            .or_default()
            .insert(plane);
    }
    assert_eq!(rack_rows.len(), 2);
    assert_eq!(
        rack_rows.values().map(BTreeMap::len).collect::<Vec<_>>(),
        vec![4, 4]
    );
    assert_eq!(
        rack_rows
            .values()
            .map(|racks| {
                racks
                    .values()
                    .flat_map(|planes| planes.iter().copied())
                    .collect::<BTreeSet<_>>()
            })
            .collect::<Vec<_>>(),
        vec![(0..4).collect(), (4..8).collect()]
    );
}

fn assert_stage_semantics(
    id: &str,
    fabric: &FabricDef,
    view: &MaterializedView,
    prior_fabrics: &[FabricDef],
    prior_views: &[MaterializedView],
) {
    match id {
        "C00" => {
            assert!(view.panels.is_empty());
            assert_compute_profile(view, 1, "LcDuplex", 1, 100);
            assert_eq!(compute_to_leaf_projection(view).len(), 4);
        }
        "C01" => {
            assert!(view.panels.is_empty());
            assert_compute_profile(view, 1, "LcDuplex", 1, 100);
            assert_eq!(compute_to_leaf_projection(view).len(), 8);
        }
        "C02" => {
            assert!(view.panels.is_empty());
            assert_compute_profile(view, 1, "LcDuplex", 1, 100);
            assert_plane_rack_separation(view, fabric, 4);
            let signature = plane_projection_signature(view, fabric);
            assert_eq!(signature.len(), 32);
            assert!(signature.iter().all(|(_, lane, plane)| lane == plane));
            assert_eq!(
                signature
                    .iter()
                    .map(|(_, _, plane)| *plane)
                    .collect::<BTreeSet<_>>(),
                (0..4).collect()
            );
        }
        "C03" => {
            assert!(view.panels.iter().all(|panel| panel.height_u == Some(1)));
            assert_structured_route_counts(view, 32, 32, 32);
            assert_eq!(
                compute_to_leaf_projection(view),
                compute_to_leaf_projection(&prior_views[2]),
                "panel refinement must preserve exact compute/leaf port pairs"
            );
            assert_eq!(
                plane_projection_signature(view, fabric),
                plane_projection_signature(&prior_views[2], &prior_fabrics[2]),
                "panels must refine, not change, C02 logical endpoints"
            );
            assert_eq!(
                leaf_to_spine_projection_signature(view, fabric),
                leaf_to_spine_projection_signature(&prior_views[2], &prior_fabrics[2]),
                "panel refinement must preserve every C02 leaf-to-spine relation"
            );
        }
        "C04" => {
            assert_gpu_elevation(fabric, view, 1);
            assert_structured_route_counts(view, 32, 32, 32);
            assert_nvlink_device_banks(view);
            assert_eq!(
                compute_to_leaf_incidence_signature(view, fabric),
                compute_to_leaf_incidence_signature(&prior_views[3], &prior_fabrics[3]),
                "elevation refinement must preserve exact normalized compute/leaf incidence"
            );
            assert_eq!(
                plane_projection_signature(view, fabric),
                plane_projection_signature(&prior_views[3], &prior_fabrics[3]),
                "authored elevation and NVLink must preserve C03 network"
            );
            assert_eq!(
                leaf_to_spine_projection_signature(view, fabric),
                leaf_to_spine_projection_signature(&prior_views[3], &prior_fabrics[3]),
                "authored elevation must preserve every C03 leaf-to-spine relation"
            );
        }
        "C05" => {
            assert_gpu_elevation(fabric, view, 2);
            assert_plane_rack_separation(view, fabric, 8);
            assert_compute_profile(view, 1, "Mpo16", 8, 100);
            assert_structured_route_counts(view, 8, 64, 64);
            assert_nvlink_device_banks(view);
            let signature = plane_projection_signature(view, fabric);
            assert_eq!(signature.len(), 64);
            assert!(signature.iter().all(|(_, lane, plane)| lane == plane));
        }
        "C06" => {
            assert_gpu_elevation(fabric, view, 2);
            assert_plane_rack_separation(view, fabric, 8);
            assert_compute_profile(view, 2, "Mpo8", 4, 100);
            assert_structured_route_counts(view, 16, 64, 64);
            assert_nvlink_device_banks(view);
            assert_eq!(
                compute_to_leaf_incidence_signature(view, fabric),
                compute_to_leaf_incidence_signature(&prior_views[5], &prior_fabrics[5]),
                "connector regrouping must preserve exact compute/leaf incidence"
            );
            assert_eq!(
                plane_projection_signature(view, fabric),
                plane_projection_signature(&prior_views[5], &prior_fabrics[5]),
                "connector-face regrouping must preserve all eight lane routes"
            );
            assert_eq!(
                leaf_to_spine_projection_signature(view, fabric),
                leaf_to_spine_projection_signature(&prior_views[5], &prior_fabrics[5]),
                "connector regrouping must preserve every C05 tier relation"
            );
        }
        "C07" => {
            assert_gpu_elevation(fabric, view, 2);
            assert_plane_rack_separation(view, fabric, 8);
            assert_compute_profile(view, 2, "Mpo8", 4, 100);
            assert_structured_route_counts(view, 16, 64, 64);
            assert_nvlink_device_banks(view);
            assert_eq!(
                compute_to_leaf_incidence_signature(view, fabric),
                compute_to_leaf_incidence_signature(&prior_views[6], &prior_fabrics[6]),
                "leaf-row placement must preserve exact compute/leaf incidence"
            );
            assert_eq!(
                plane_projection_signature(view, fabric),
                plane_projection_signature(&prior_views[6], &prior_fabrics[6]),
                "leaf-row placement must preserve the C06 lane graph"
            );
            assert_c07_leaf_row_partition(fabric, view);
        }
        _ => panic!("unknown capability stage {id}"),
    }
}

fn load_blueprint(stage: usize) -> Blueprint {
    serde_json::from_slice(&read_workspace(&format!(
        "tests/fixtures/verilog/progression/oracles/C{stage:02}.blueprint.json"
    )))
    .unwrap()
}
fn native_stage(stage: usize) -> (FabricDef, MaterializedView) {
    let model = crate::phys::build(&workspace_root().join(format!(
        "tests/fixtures/verilog/progression/C{stage:02}/design.v"
    )))
    .unwrap();
    let view = materialize(
        &model.fabric,
        MaterializeDefaults {
            skip_strands: true,
            skip_bom: true,
            ..Default::default()
        },
    )
    .unwrap();
    (model.fabric, view)
}
#[test]
fn c00_through_c07_match_representable_blueprints_and_parent_contracts() {
    let mut fabrics = Vec::new();
    let mut views = Vec::new();
    for stage in 0..8 {
        let blueprint = load_blueprint(stage);
        let (fabric, view) = native_stage(stage);
        assert_inventory_matches_available_blueprint(&view, &blueprint);
        assert_construction_matches_blueprint(&view, &blueprint);
        assert_stage_semantics(&format!("C{stage:02}"), &fabric, &view, &fabrics, &views);
        fabrics.push(fabric);
        views.push(view);
    }
}

#[test]
fn construction_oracle_rejects_same_count_same_medium_stock_drift() {
    let blueprint = load_blueprint(0);
    let (_, baseline) = native_stage(0);
    let mut connector_drift = baseline.clone();
    let endpoints = [
        connector_drift.cables[0].connector_a.clone(),
        connector_drift.cables[0].connector_b.clone(),
    ];
    for connector in &mut connector_drift.connectors {
        if endpoints.contains(&connector.id) {
            connector.connector_type = "Cs".into();
        }
    }
    assert_eq!(observe(&connector_drift), observe(&baseline));
    assert!(
        std::panic::catch_unwind(|| {
            assert_construction_matches_blueprint(&connector_drift, &blueprint)
        })
        .is_err(),
        "the independent oracle must reject same-count/same-medium connector-type drift"
    );

    let mut length_drift = baseline.clone();
    length_drift.cables[0].length_m = length_drift.cables[0].length_m.map(|length| length + 1.0);
    assert_eq!(observe(&length_drift), observe(&baseline));
    assert!(
        std::panic::catch_unwind(|| {
            assert_construction_matches_blueprint(&length_drift, &blueprint)
        })
        .is_err(),
        "the independent oracle must reject same-count/same-medium cable-length drift"
    );
}

#[test]
fn construction_oracle_rejects_same_total_connector_capacity_corruption() {
    let blueprint = load_blueprint(0);
    let (_, baseline) = native_stage(0);
    let mut capacity_drift = baseline.clone();
    let cable_ids = [
        capacity_drift.cables[0].id.clone(),
        capacity_drift.cables[1].id.clone(),
    ];
    let endpoint_ids = [
        [
            capacity_drift.cables[0].connector_a.clone(),
            capacity_drift.cables[0].connector_b.clone(),
        ],
        [
            capacity_drift.cables[1].connector_a.clone(),
            capacity_drift.cables[1].connector_b.clone(),
        ],
    ];
    capacity_drift.cables[0].strand_count = 1;
    capacity_drift.cables[1].strand_count = 3;
    for connector in &mut capacity_drift.connectors {
        if endpoint_ids[0].contains(&connector.id) {
            connector.capacity = 1;
        } else if endpoint_ids[1].contains(&connector.id) {
            connector.capacity = 3;
        }
    }

    assert_eq!(observe(&capacity_drift), observe(&baseline));
    assert_eq!(
        observed_connector_type_values(&capacity_drift),
        observed_connector_type_values(&baseline)
    );
    assert_eq!(
        observed_unbound_cable_stock_values(&capacity_drift),
        observed_unbound_cable_stock_values(&baseline)
    );
    assert!(
        std::panic::catch_unwind(|| {
            assert_construction_matches_blueprint(&capacity_drift, &blueprint)
        })
        .is_err(),
        "same-total capacity corruption on {cable_ids:?} must violate standard geometry"
    );
}

#[test]
fn construction_oracle_rejects_uncabled_provisioned_transceiver_drift() {
    let blueprint = load_blueprint(0);
    let (_, baseline) = native_stage(0);
    let mut spare_drift = baseline.clone();
    let realized_parents = spare_drift
        .connectors
        .iter()
        .filter_map(|connector| {
            transceiver_face(&spare_drift, connector).map(|(t, _)| t.id.as_str())
        })
        .collect::<HashSet<_>>();
    let leaf_paths = spare_drift
        .devices
        .iter()
        .filter(|device| device.tier.as_deref() == Some("leaf"))
        .map(|device| device.path.as_str())
        .collect::<HashSet<_>>();
    let spare_index = spare_drift
        .transceivers
        .iter()
        .position(|transceiver| {
            transceiver
                .device_path
                .as_deref()
                .is_some_and(|path| leaf_paths.contains(path))
                && !realized_parents.contains(transceiver.id.as_str())
        })
        .expect("provisioned uncabled leaf cage");
    spare_drift.transceivers[spare_index].capacity_bps = 200_000_000_000;

    assert_eq!(observe(&spare_drift), observe(&baseline));
    assert_eq!(
        observed_connector_type_values(&spare_drift),
        observed_connector_type_values(&baseline)
    );
    assert_eq!(
        observed_cable_stock_values(&spare_drift),
        observed_cable_stock_values(&baseline)
    );
    assert!(
        std::panic::catch_unwind(|| {
            assert_construction_matches_blueprint(&spare_drift, &blueprint)
        })
        .is_err(),
        "an uncabled provisioned cage must remain part of exact construction stock"
    );
}

#[test]
fn construction_oracle_rejects_role_swaps_that_preserve_global_stock() {
    for (stage, left, right) in [
        (0, CableSegmentRole::DirectEndpoint, CableSegmentRole::Tier),
        (5, CableSegmentRole::Trunk, CableSegmentRole::Tier),
    ] {
        let blueprint = load_blueprint(stage);
        let (_, baseline) = native_stage(stage);
        let mut changed = baseline.clone();
        swap_cable_role_lengths(&mut changed, left, right);
        assert_eq!(observe(&changed), observe(&baseline));
        assert_eq!(
            observed_unbound_cable_stock_values(&changed),
            observed_unbound_cable_stock_values(&baseline)
        );
        assert!(
            std::panic::catch_unwind(|| assert_construction_matches_blueprint(
                &changed, &blueprint
            ))
            .is_err()
        );
    }
}
#[test]
fn repeated_native_compilation_is_byte_deterministic() {
    let (_, first) = native_stage(7);
    let (_, second) = native_stage(7);
    assert_eq!(
        serde_json::to_vec(&first).unwrap(),
        serde_json::to_vec(&second).unwrap()
    );
}

macro_rules! blueprint_case {
    ($name:ident, $stage:expr) => {
        #[test]
        fn $name() {
            let blueprint = load_blueprint($stage);
            let (_, view) = native_stage($stage);
            assert_inventory_matches_available_blueprint(&view, &blueprint);
            assert_construction_matches_blueprint(&view, &blueprint);
        }
    };
}
blueprint_case!(blueprint_c00, 0);
blueprint_case!(blueprint_c01, 1);
blueprint_case!(blueprint_c02, 2);
blueprint_case!(blueprint_c03, 3);
blueprint_case!(blueprint_c04, 4);
blueprint_case!(blueprint_c05, 5);
blueprint_case!(blueprint_c06, 6);
blueprint_case!(blueprint_c07, 7);

/// Native placement changes must not perturb any physical inventory or incidence.
#[test]
fn c07_changes_only_leaf_row_placement() {
    let (_, parent) = native_stage(6);
    let (_, child) = native_stage(7);
    let normalize = |view: &MaterializedView| {
        let mut value = serde_json::to_value(view).unwrap();
        value.as_object_mut().unwrap().remove("source_origins");
        // The new physical row introduces one typed scope. Retain every other
        // hierarchy node and ownership edge; traversal ranks necessarily shift.
        if let Some(nodes) = value["internal_topology"]["hierarchy"].as_array_mut() {
            nodes.retain(|n| n["local_id"] != "LEAF_ROW1");
            for node in nodes {
                let leaf_plane =
                    node["kind"] == "plane" && node["path"].as_str().unwrap().contains("LEAF_ROW");
                let row_scope = node["kind"] == "row";
                let object = node.as_object_mut().unwrap();
                object.remove("traversal_order");
                if leaf_plane || row_scope {
                    object.remove("sibling_order");
                }
            }
        }
        for device in value["devices"].as_array_mut().unwrap() {
            if let Some(facts) = device
                .get_mut("hardware_facts")
                .and_then(serde_json::Value::as_object_mut)
            {
                facts.remove("source");
            }
        }
        // Only leaf racks, their contained devices/panels and their connectors
        // move. All other coordinates and all non-placement properties remain.
        for key in ["racks", "devices", "panels", "connectors"] {
            for row in value[key].as_array_mut().unwrap() {
                let leaf = ["id", "path", "rack_id", "bind_port", "parent"]
                    .iter()
                    .any(|field| {
                        row[*field]
                            .as_str()
                            .is_some_and(|s| s.contains("/LEAF_RACK"))
                    });
                if leaf {
                    let object = row.as_object_mut().unwrap();
                    object.remove("position_3d");
                    object.remove("position");
                    if key == "racks" {
                        object.remove("row");
                    }
                }
            }
        }
        // Native row ownership is structural, so the moved racks acquire
        // LEAF_ROW1 in their paths. Normalize exactly that row component.
        serde_json::from_str::<serde_json::Value>(
            &serde_json::to_string(&value)
                .unwrap()
                .replace("LEAF_ROW1", "LEAF_ROW0"),
        )
        .unwrap()
    };
    assert_ne!(
        serde_json::to_value(&parent.racks).unwrap(),
        serde_json::to_value(&child.racks).unwrap()
    );
    assert_json_eq(&normalize(&parent), &normalize(&child), "C06 -> C07");
}

fn copied_stage(stage: usize) -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    let source = workspace_root().join(format!("tests/fixtures/verilog/progression/C{stage:02}"));
    for name in ["design.v", "specifications.json", "constraints.tcl"] {
        std::fs::copy(source.join(name), directory.path().join(name)).unwrap();
    }
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(source.join("design.json")).unwrap()).unwrap();
    for (index, entry) in manifest["sources"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .enumerate()
    {
        if entry.as_str().unwrap() != "design.v" {
            let name = format!("library_{index}.v");
            std::fs::copy(
                source.join(entry.as_str().unwrap()),
                directory.path().join(&name),
            )
            .unwrap();
            *entry = name.into();
        }
    }
    std::fs::write(
        directory.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    directory
}

fn view_at(path: &Path) -> MaterializedView {
    let model = crate::phys::build(&path.join("design.v")).unwrap();
    materialize(
        &model.fabric,
        MaterializeDefaults {
            skip_strands: true,
            skip_bom: true,
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn native_specification_key_order_and_symbol_names_preserve_physical_graph() {
    fn reversed_json(value: &serde_json::Value) -> String {
        match value {
            serde_json::Value::Object(map) => format!(
                "{{{}}}",
                map.iter()
                    .rev()
                    .map(|(k, v)| format!(
                        "{}:{}",
                        serde_json::to_string(k).unwrap(),
                        reversed_json(v)
                    ))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            serde_json::Value::Array(list) => format!(
                "[{}]",
                list.iter().map(reversed_json).collect::<Vec<_>>().join(",")
            ),
            _ => value.to_string(),
        }
    }
    let (_, baseline) = native_stage(7);
    let directory = copied_stage(7);
    let path = directory.path().join("specifications.json");
    let original = std::fs::read_to_string(&path).unwrap();
    let specs: serde_json::Value = serde_json::from_str(&original).unwrap();
    let reordered = reversed_json(&specs);
    assert_ne!(original, reordered);
    std::fs::write(&path, reordered).unwrap();
    assert_eq!(
        serde_json::to_value(view_at(directory.path())).unwrap(),
        serde_json::to_value(&baseline).unwrap()
    );
    for seed in [17, 101] {
        let renamed = original.replace("progression.", &format!("renamed_{seed}."));
        let design = std::fs::read_to_string(
            workspace_root().join("tests/fixtures/verilog/progression/C07/design.v"),
        )
        .unwrap()
        .replace("progression.", &format!("renamed_{seed}."));
        std::fs::write(&path, renamed).unwrap();
        std::fs::write(directory.path().join("design.v"), design).unwrap();
        let mut normalized: serde_json::Value = serde_json::from_str(
            &serde_json::to_string(&view_at(directory.path()))
                .unwrap()
                .replace(&format!("renamed_{seed}."), "progression."),
        )
        .unwrap();
        let mut expected = serde_json::to_value(&baseline).unwrap();
        // Source document hashes must change when its specification symbols do.
        normalized.as_object_mut().unwrap().remove("source_origins");
        expected.as_object_mut().unwrap().remove("source_origins");
        assert_json_eq(&normalized, &expected, "renamed specifications");
    }
}

#[test]
fn duplicate_plane_and_insufficient_connector_pairs_are_rejected() {
    let (fabric, view) = native_stage(7);
    let mut duplicate = fabric.clone();
    let plane = duplicate
        .graph_hierarchy
        .iter_mut()
        .find(|n| n.logical_plane_ordinal == Some(4))
        .unwrap();
    plane.logical_plane_ordinal = Some(3);
    assert!(std::panic::catch_unwind(|| assert_c07_leaf_row_partition(&duplicate, &view)).is_err());
    let mut reduced = view.clone();
    let endpoint = reduced
        .transceivers
        .iter_mut()
        .find(|t| t.connector_types == ["Mpo8", "Mpo8"])
        .unwrap();
    endpoint.connector_types[0] = "LcDuplex".into();
    assert!(
        std::panic::catch_unwind(|| assert_compute_profile(&reduced, 2, "Mpo8", 4, 100)).is_err()
    );
}

fn assert_json_eq(a: &serde_json::Value, b: &serde_json::Value, path: &str) {
    use serde_json::Value;
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            assert_eq!(
                a.keys().collect::<Vec<_>>(),
                b.keys().collect::<Vec<_>>(),
                "{path} keys"
            );
            for (k, v) in a {
                assert_json_eq(v, &b[k], &format!("{path}/{k}"));
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{path} count");
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                assert_json_eq(x, y, &format!("{path}/{i}"));
            }
        }
        _ => assert_eq!(a, b, "{path}"),
    }
}

#[test]
fn authored_extra_compute_is_rejected_by_independent_inventory() {
    let directory = copied_stage(0);
    let path = directory.path().join("design.v");
    let source = std::fs::read_to_string(&path).unwrap();
    assert_eq!(source.matches("computer node0(.p(n0));").count(), 1);
    std::fs::write(
        &path,
        source.replace(
            "computer node0(.p(n0));",
            "computer node0(.p(n0)); computer extra();",
        ),
    )
    .unwrap();
    let unconnected_err = fabric_engine::model_store::physical::build_archive(
        &path,
        tempfile::tempdir().unwrap().path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )
    .err()
    .unwrap();
    assert!(
        format!("{unconnected_err:#}").contains("E2:NicCoverage"),
        "{unconnected_err:#}"
    );

    let connected = source
        .replace(
            "module compute_rack(inout wire [3:0] p);",
            "module compute_rack(inout wire [4:0] p);\n wire [0:0] n4;\n computer extra(.p(n4));\n assign p[4 +: 1] = n4;",
        )
        .replace(
            "module compute_row(inout wire [3:0] p);\n compute_rack COMPUTE_RACK0(.p(p[0 +: 4]));",
            "module compute_row(inout wire [4:0] p);\n compute_rack COMPUTE_RACK0(.p(p[0 +: 5]));",
        )
        .replace(
            "module leaf_rack(inout wire [7:0] p);",
            "module leaf_rack(inout wire [8:0] p);\n assign p[8] = s[8];",
        )
        .replace(
            "module leaf_plane0(inout wire [7:0] p);",
            "module leaf_plane0(inout wire [8:0] p);",
        )
        .replace(
            "module leaf_row0(inout wire [7:0] p);\n leaf_plane0 PLANE0(.p(p[0 +: 8]));",
            "module leaf_row0(inout wire [8:0] p);\n leaf_plane0 PLANE0(.p(p[0 +: 9]));",
        )
        .replace("wire [3:0] c, s, plane_order;", "wire [4:0] c;\n wire [3:0] s, plane_order;")
        .replace("wire [7:0] l;", "wire [8:0] l;")
        .replace("endpoint_mapping(.left(c),", "endpoint_mapping(.left(c[3:0]),")
        .replace("LEAF_ROW0(.p(l[0 +: 8]));", "LEAF_ROW0(.p(l[0 +: 9]));\n source_patch endpoint_4_0(.a(c[4]), .b(l[8]));");
    std::fs::write(&path, connected).unwrap();
    let view = view_at(directory.path());
    assert!(
        std::panic::catch_unwind(|| assert_inventory_matches_available_blueprint(
            &view,
            &load_blueprint(0)
        ))
        .is_err()
    );
}

#[test]
fn nvlink_oracle_rejects_cross_rack_rebinding_with_identical_stock() {
    let (_, baseline) = native_stage(4);
    let mut changed = baseline.clone();
    let copper = changed
        .cables
        .iter()
        .enumerate()
        .filter(|(_, c)| c.medium == CableMedium::Copper)
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    let a = copper[0];
    let b = copper[32];
    let a_end = changed.cables[a].connector_b.clone();
    let b_end = changed.cables[b].connector_b.clone();
    changed.cables[a].connector_b = b_end.clone();
    changed.cables[b].connector_b = a_end.clone();
    for connector in &mut changed.connectors {
        if connector.id == b_end {
            connector.mate_key = Some(changed.cables[a].mate_key.clone());
        }
        if connector.id == a_end {
            connector.mate_key = Some(changed.cables[b].mate_key.clone());
        }
    }
    assert_eq!(observe(&changed), observe(&baseline));
    assert!(std::panic::catch_unwind(|| assert_nvlink_device_banks(&changed)).is_err());
}
