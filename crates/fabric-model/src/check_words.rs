//! The checks of the trust root and of the model invariants that both the flat build and the
//! composed build run, with their words (RT-ARCH-814 step 7h).
//!
//! A check that reads a `FabricDef` is the same function on both tracks: the flat build calls it on
//! the whole model, the composed build on a unit of the model (the chain of placements down to one
//! block type). A message that a composed check words from plain values (no `FabricDef` at hand)
//! is built here, so `fabric-trust`, `fabric-verify` and `fabric-engine` cannot word it
//! differently. The engine cannot depend on the first two crates; this crate is below all three.
use crate::{FabricDef, PortDef};
use std::collections::{HashMap, HashSet};

/// Map every declared port path to its owning device path (obligation `explicit-port-banks`).
pub fn explicit_port_banks(fabric: &FabricDef) -> Result<HashMap<&str, &str>, String> {
    let switches = fabric
        .groups
        .iter()
        .flat_map(|group| &group.switches)
        .chain(&fabric.switches);
    let computes = fabric
        .groups
        .iter()
        .flat_map(|group| &group.computes)
        .chain(&fabric.computes);
    match explicit_port_owners(switches.clone(), computes.clone()) {
        Ok(owners) => Ok(owners),
        Err(_) => {
            // A flat projection may list generated paths by spelling. Order only a failing
            // model so the first diagnostic names the same placement as the term checker.
            let mut switches: Vec<_> = switches.collect();
            let mut computes: Vec<_> = computes.collect();
            switches.sort_by(|a, b| crate::path_order::compare_paths(&a.path, &b.path));
            computes.sort_by(|a, b| crate::path_order::compare_paths(&a.path, &b.path));
            explicit_port_owners(switches.into_iter(), computes.into_iter())
        }
    }
}

/// Validate complete banks on a stream of devices and return each port's physical owner.
pub fn explicit_port_owners<'a>(
    switches: impl Iterator<Item = &'a crate::SwitchDef>,
    computes: impl Iterator<Item = &'a crate::ComputeDef>,
) -> Result<HashMap<&'a str, &'a str>, String> {
    fn bank<'a>(
        owner: &'a str,
        bank: &str,
        declared: u32,
        ports: &'a [PortDef],
        owners: &mut HashMap<&'a str, &'a str>,
    ) -> Result<(), String> {
        if ports.len() != declared as usize {
            return Err(format!(
                "{bank} bank of '{owner}' declares {declared} ports but carries {} explicit PortDef records",
                ports.len()
            ));
        }
        let mut indices = HashSet::with_capacity(ports.len());
        for port in ports {
            if port.path.is_empty() {
                return Err(format!(
                    "{bank} bank of '{owner}' has an empty port path at index {}",
                    port.index
                ));
            }
            if port.index >= declared || !indices.insert(port.index) {
                return Err(format!(
                    "{bank} port '{}' of '{owner}' has duplicate or out-of-range index {}",
                    port.path, port.index
                ));
            }
            if let Some(previous) = owners.insert(port.path.as_str(), owner) {
                return Err(format!(
                    "port '{}' is owned by both '{previous}' and '{owner}'",
                    port.path
                ));
            }
        }
        Ok(())
    }

    let mut owners = HashMap::new();
    for switch in switches {
        bank(
            &switch.path,
            "switch",
            switch.num_ports,
            &switch.ports,
            &mut owners,
        )?;
    }
    for compute in computes {
        bank(
            &compute.path,
            "compute NIC",
            compute.num_nics,
            &compute.ports,
            &mut owners,
        )?;
        bank(
            &compute.path,
            "compute NVLink",
            compute.num_nvlink_ports,
            &compute.nvlink_ports,
            &mut owners,
        )?;
    }
    Ok(owners)
}

/// Obligation `connection-endpoints`: every connection names two distinct declared ports, or
/// terminals the model lists as fabric terminals.
pub fn connection_endpoints(fabric: &FabricDef) -> Result<(), String> {
    if fabric.connections.is_empty() {
        return Ok(());
    }
    let owners = explicit_port_banks(fabric)?;
    // A connection may also end on a terminal that is no device port (RT-ARCH-799): the model
    // lists each such end in the internal topology of the owner that carries it.
    let terminals: HashSet<String> = fabric
        .internal_topology
        .iter()
        .flat_map(|view| &view.instances)
        .flat_map(|instance| {
            instance
                .fabric_terminals
                .iter()
                .filter_map(|endpoint| instance.fabric_terminal_path(endpoint))
        })
        .collect();
    for (index, connection) in fabric.connections.iter().enumerate() {
        for endpoint in [&connection.src_path, &connection.dst_path] {
            if !owners.contains_key(endpoint.as_str()) && !terminals.contains(endpoint) {
                return Err(format!(
                    "connection {index} references undeclared port '{endpoint}'"
                ));
            }
        }
        if connection.src_path == connection.dst_path {
            return Err(format!(
                "connection {index} joins port '{}' to itself",
                connection.src_path
            ));
        }
    }
    Ok(())
}

/// Obligation `mated-connector-pairs`: mate keys pair exactly two connectors with one exact
/// shared medium.
pub fn mated_connector_pairs(fabric: &FabricDef) -> Result<(), String> {
    let mut groups: HashMap<&str, Vec<&crate::ConnectorDef>> = HashMap::new();
    for connector in &fabric.connectors {
        if let Some(key) = connector.mate_key.as_deref() {
            groups.entry(key).or_default().push(connector);
        }
    }
    let mut keys: Vec<_> = groups.keys().copied().collect();
    keys.sort_unstable();
    for key in keys {
        let group = &groups[key];
        if group.len() != 2 {
            return Err(mate_key_count(key, group.len()));
        }
        let (a, b) = (group[0], group[1]);
        match (a.medium, b.medium) {
            (Some(left), Some(right)) if left == right => {}
            (None, _) | (_, None) => return Err(mate_key_without_medium(key)),
            _ => return Err(mate_key_media_differ(key)),
        }
    }
    Ok(())
}

/// A mate key that pairs `count` connectors.
pub fn mate_key_count(key: &str, count: usize) -> String {
    format!("mate_key '{key}' pairs {count} connectors (expected exactly 2)")
}

/// A mate key whose connector has no exact cable medium.
pub fn mate_key_without_medium(key: &str) -> String {
    format!("mate_key '{key}' mates a connector without an exact cable medium")
}

/// A mate key whose two connectors differ in medium.
pub fn mate_key_media_differ(key: &str) -> String {
    format!("mate_key '{key}' mates connectors of differing media")
}

/// Obligation `device-geometry`: authored device geometry is internally valid.
pub fn device_geometry(fabric: &FabricDef) -> Result<(), String> {
    for (device, geometry) in &fabric.device_geometry {
        geometry
            .validate()
            .map_err(|error| device_geometry_invalid(device, &error.to_string()))?;
    }
    Ok(())
}

/// The words of a device geometry that does not validate.
pub fn device_geometry_invalid(device: &str, error: &str) -> String {
    format!("device geometry for '{device}' is invalid: {error}")
}

/// RT-ARCH-099, obligation `physical-row-topology-scope`: check both placement axes independently
/// of their producer.
///
/// A fabric without a typed hierarchy carries no typed evidence, so it may
/// declare no scope relation and its authored rack rows stay unchecked. With
/// a typed hierarchy, every scope role must name a `TopologyScope` node and
/// every such node must carry a role; every rack inside the hierarchy must
/// report exactly its unique typed physical Row ancestor (or none); and a
/// rack outside it may not name a typed non-Row node as its row.
pub fn physical_row_topology_scope(fabric: &FabricDef) -> Result<(), String> {
    PhysicalRowTopology::build(fabric)?.check_racks(&fabric.racks)
}

/// Checked typed hierarchy and scope relations shared by rack lists on the same hierarchy.
pub struct PhysicalRowTopology<'a> {
    hierarchy: Option<crate::GraphHierarchyIndex<'a>>,
    scopes: &'a std::collections::BTreeMap<String, crate::topology_scope::TopologyScopeRole>,
}

impl<'a> PhysicalRowTopology<'a> {
    /// Validate the exact hierarchy, role and ordinal relations once.
    pub fn build(fabric: &'a FabricDef) -> Result<Self, String> {
        Self::from_rows(
            &fabric.graph_hierarchy,
            &fabric.topology_scopes,
            &fabric.dedicated_leaf_row_ordinals,
        )
    }

    /// Validate the same relations from normalized hierarchy and scope tables.
    pub fn from_rows(
        nodes: &'a [crate::GraphHierarchyNodeDef],
        scopes: &'a std::collections::BTreeMap<String, crate::topology_scope::TopologyScopeRole>,
        ordinals: &std::collections::BTreeMap<String, u32>,
    ) -> Result<Self, String> {
        use crate::topology_scope::{
            validate_dedicated_leaf_row_ordinals, validate_topology_scopes,
        };
        let hierarchy = if nodes.is_empty() {
            if !scopes.is_empty() || !ordinals.is_empty() {
                return Err(
                    "topology scopes or dedicated leaf-row ordinals are declared without a typed hierarchy"
                        .into(),
                );
            }
            None
        } else {
            let hierarchy = crate::GraphHierarchyIndex::build(nodes)?;
            validate_topology_scopes(&hierarchy, scopes)?;
            validate_dedicated_leaf_row_ordinals(&hierarchy, scopes, ordinals)?;
            Some(hierarchy)
        };
        Ok(Self { hierarchy, scopes })
    }

    /// Hold each rack to its authored row using the already checked hierarchy.
    pub fn check_racks(&self, racks: &[crate::RackDef]) -> Result<(), String> {
        use crate::schema::NodeKind;
        use crate::topology_scope::physical_row_owner;

        let Some(hierarchy) = &self.hierarchy else {
            return Ok(());
        };
        for rack in racks {
            if hierarchy.node(&rack.id).is_err() {
                if let Some(row) = rack.row.as_deref() {
                    if let Ok(node) = hierarchy.node(row) {
                        if node.kind != NodeKind::Row {
                            return Err(format!(
                                "rack '{}' names typed {:?} node '{row}' as its physical row",
                                rack.id, node.kind
                            ));
                        }
                    }
                }
                continue;
            }
            let expected =
                physical_row_owner(hierarchy, self.scopes, &rack.id)?.map(|row| row.path.as_str());
            if rack.row.as_deref() != expected {
                return Err(format!(
                    "rack '{}' declares physical row {:?}, but its exact typed physical Row is {:?}",
                    rack.id, rack.row, expected
                ));
            }
        }
        return Ok(());
    }
}

/// Obligation `connector-catalog`: the catalog the fabric's own authored connectors extend the
/// built-in one with is the one the root is admitted against.
pub const CONNECTOR_CATALOG_DIFFERS: &str =
    "the connector catalog differs from the connectors the fabric authored";

/// Invariant MK0 (`NoSentinelCables`): a keyed connector whose mate key is a no-match sentinel.
pub fn is_no_match_mate_key(key: &str) -> bool {
    matches!(
        key.split_once('-').map_or(key, |(prefix, _)| prefix),
        "NMS" | "NMD" | "NME"
    )
}

/// The words of MK0.
pub fn no_match_sentinel(connector: &str, key: &str) -> String {
    format!("connector '{connector}' has no-match sentinel mate_key '{key}'")
}

/// How many names the words of E2 list: the first of the NICs in no connection, in the order the
/// flat model records them, and the count of all of them. Both tracks word the row with this.
pub const NIC_NAMES_LISTED: usize = 5;

/// The words of E2 (`NicCoverage`): `count` NICs in no connection, and the first of them.
pub fn nics_not_connected(count: usize, sample: &[&str]) -> String {
    format!(
        "{count} compute NICs not in any connection: {:?}",
        &sample[..sample.len().min(NIC_NAMES_LISTED)]
    )
}

/// The words of E7 (`NonEmptyOutput`).
pub const NO_CONNECTIONS: &str = "expansion produced zero connections";

/// E4 (`PanelPortConservation`), the part that reads the panels and the connector catalog: each
/// catalog profile is valid, no panel identity is declared twice and each panel conserves exact
/// active Tx/Rx-pair capacity across its faces (`panel-balance/v1`, declared capacity only).
///
/// The face connectors a native model carries are opaque (`ConnectorId::Opaque`), so the loop of
/// E4 over panel-face connectors has nothing to read there; the flat function runs it between the
/// duplicate check and the capacity check.
pub fn panel_port_conservation_of_panels(
    panels: &[crate::PatchPanelDef],
    catalog: &std::collections::BTreeMap<String, crate::breakout::ConnectorSpec>,
) -> Result<(), String> {
    catalog_profiles_valid(catalog)?;
    let mut seen = HashSet::new();
    for panel in panels {
        if !seen.insert(panel.id.as_str()) {
            return Err(format!("duplicate panel identity '{}'", panel.id));
        }
    }
    panel_capacities(panels, catalog)
}

/// E4: every profile of the catalog validates.
pub fn catalog_profiles_valid(
    catalog: &std::collections::BTreeMap<String, crate::breakout::ConnectorSpec>,
) -> Result<(), String> {
    for (connector_type, profile) in catalog {
        profile.validate().map_err(|error| {
            format!("connector catalog profile '{connector_type}' is invalid: {error}")
        })?;
    }
    Ok(())
}

/// E4: each panel's front and back active-pair capacities are equal.
pub fn panel_capacities(
    panels: &[crate::PatchPanelDef],
    catalog: &std::collections::BTreeMap<String, crate::breakout::ConnectorSpec>,
) -> Result<(), String> {
    for panel in panels {
        let (front, back) = panel_catalog_pair_capacity(panel, catalog)?;
        if front != back && (front > 0 || back > 0) {
            return Err(format!(
                "panel '{}': front_active_pairs={} != back_active_pairs={}",
                panel.id, front, back,
            ));
        }
    }
    Ok(())
}

/// The declared front and back active-pair capacity of a panel against the catalog.
pub fn panel_catalog_pair_capacity(
    panel: &crate::PatchPanelDef,
    connector_catalog: &std::collections::BTreeMap<String, crate::breakout::ConnectorSpec>,
) -> Result<(u64, u64), String> {
    // Ordered schedules (RT-ARCH-107) declare a profile per position.
    if let Some(segments) = panel.wiring.as_ref().and_then(|w| w.schedule()) {
        crate::schema::validate_panel_schedule_profiles(segments, connector_catalog)
            .map_err(|error| format!("panel '{}': {error}", panel.id))?;
        return panel
            .catalog_side_active_pairs(connector_catalog)
            .map_err(|detail| {
                format!(
                    "panel '{}' scheduled catalog-relative active-pair capacity is unavailable: {detail}",
                    panel.id
                )
            });
    }
    let side_capacity =
        |side: &'static str, connector_type: &str, positions: u32| -> Result<u64, String> {
            let profile = connector_catalog.get(connector_type).ok_or_else(|| {
                format!(
                    "panel '{}' declares unknown effective {} connector_type '{}'; \
                         catalog-relative active-pair capacity is unavailable",
                    panel.id, side, connector_type
                )
            })?;
            let pairs_per_position = u64::try_from(profile.active_pairs.len()).map_err(|_| {
                format!(
                    "panel '{}' effective {} connector_type '{}' active-pair capacity exceeds u64",
                    panel.id, side, connector_type
                )
            })?;
            u64::from(positions)
                .checked_mul(pairs_per_position)
                .ok_or_else(|| {
                    format!(
                        "panel '{}' declared {} catalog-relative active-pair capacity exceeds u64",
                        panel.id, side
                    )
                })
        };
    Ok((
        side_capacity(
            "front",
            panel.effective_front_connector_type(),
            panel.positions,
        )?,
        side_capacity(
            "back",
            panel.effective_back_connector_type(),
            panel.effective_back_positions(),
        )?,
    ))
}
