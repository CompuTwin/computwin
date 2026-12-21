//! Locale-encoded cable id generation.
//!
//! `MvCable.id` used to equal the connector pair's `mate_key`. That conflated
//! two distinct identities — the mate_key identifies a connector mating pair,
//! the cable_id identifies the cable assembly itself. This module generates
//! cable ids of the form `{kind}.{locale}.{seq}` (e.g.
//! `trunk.RACK_0__RACK_1.0042`, `patch.src.RACK_0.0007`,
//! `direct.RACK_3.0001`) so cables are operator-readable and carry physical
//! placement context.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::materialized::{MaterializedView, MvDevice, MvPatchPanel};
use crate::types::{ConnectorDef, FabricDef, GraphHierarchyIndex};

/// Cable kind, used as the leading prefix of a generated cable id.
///
/// The kind is derived from typed physical facts by [`classify`]. The prefix
/// in a generated id is a display label only; consumers must not parse it
/// back into semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CableKind {
    Trunk,
    PatchSrc,
    PatchDst,
    Direct,
}

impl CableKind {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Trunk => "trunk",
            Self::PatchSrc => "patch.src",
            Self::PatchDst => "patch.dst",
            Self::Direct => "direct",
        }
    }
}

/// One cable's inputs to the naming pass.
///
/// The opaque mate key is deliberately absent: it identifies a connector
/// pairing, not a physical cable kind or a position in a naming sequence.
pub struct CableNameInput<'a> {
    pub connector_a: &'a ConnectorDef,
    pub connector_b: &'a ConnectorDef,
}

/// Typed logical direction of each device port, taken from exact
/// `ConnectionDef` endpoints. A fiber segment with one device-bound end and
/// one panel face is a source patch when that port is a logical source and a
/// destination patch when it is a logical destination.
#[derive(Debug, Default)]
pub struct CableRouteRoles<'a> {
    sources: HashSet<&'a str>,
    destinations: HashSet<&'a str>,
}

impl<'a> CableRouteRoles<'a> {
    pub fn from_connections(connections: &'a [crate::types::ConnectionDef]) -> Self {
        let mut roles = Self::default();
        for connection in connections {
            roles.sources.insert(connection.src_path.as_str());
            roles.destinations.insert(connection.dst_path.as_str());
        }
        roles
    }

    fn patch_kind(&self, port: &str, connector: &ConnectorDef) -> Result<CableKind, String> {
        match (
            self.sources.contains(port),
            self.destinations.contains(port),
        ) {
            (true, false) => Ok(CableKind::PatchSrc),
            (false, true) => Ok(CableKind::PatchDst),
            (true, true) => Err(format!(
                "patch connector '{}' port '{}' is both a logical source and destination; \
                 its route role is ambiguous",
                connector.id, port
            )),
            (false, false) => Err(format!(
                "patch connector '{}' port '{}' is not an endpoint of any exact logical \
                 connection; its route role is unknown",
                connector.id, port
            )),
        }
    }
}

/// Exact typed role of one connector end.
enum CableEnd<'a> {
    Bound(&'a str),
    PanelFace,
}

fn cable_end(connector: &ConnectorDef) -> Result<CableEnd<'_>, String> {
    if let Some(port) = connector.bind_port.as_deref() {
        return Ok(CableEnd::Bound(port));
    }
    if matches!(connector.id, crate::connector_id::ConnectorId::PanelFace(_)) {
        return Ok(CableEnd::PanelFace);
    }
    Err(format!(
        "unbound connector '{}' has no typed PanelFace ownership",
        connector.id
    ))
}

/// One classified cable handed to the shared generated-identity owner.
pub struct ClassifiedCable<'a> {
    pub kind: CableKind,
    pub locale: String,
    pub connector_a: &'a ConnectorDef,
    pub connector_b: &'a ConnectorDef,
}

/// Single owner of generated cable identities for batch materialization,
/// streaming materialization and the independent trust re-derivation.
///
/// Each generated id is `{kind}.{locale}.{seq:04}`. Within one
/// `(kind, locale)` group the sequence follows the exact unordered connector
/// identity pair, never the opaque mate-key spelling or input order. Authored
/// cable ids replace the generated id but still occupy their sequence slot.
pub fn assign_classified_cable_ids(cables: &[ClassifiedCable<'_>]) -> Result<Vec<String>, String> {
    let mut ids = vec![String::new(); cables.len()];
    for (index, id) in assign_classified_cable_ids_in_canonical_order(cables)? {
        ids[index] = id;
    }
    Ok(ids)
}

/// Same identities as [`assign_classified_cable_ids`], returned as
/// `(input_index, id)` in the canonical `(kind, locale, connector pair)` order
/// used by streaming emitters.
pub fn assign_classified_cable_ids_in_canonical_order(
    cables: &[ClassifiedCable<'_>],
) -> Result<Vec<(usize, String)>, String> {
    use rayon::prelude::*;

    let mut keyed = cables
        .par_iter()
        .enumerate()
        .map(|(index, cable)| {
            let left = cable.connector_a.id.to_string();
            let right = cable.connector_b.id.to_string();
            // The pair is ordered, and the pairs of a group are ranked, in natural path order
            // (`path_order::compare_paths`), the one order every listing uses.
            let pair = if crate::path_order::compare_paths(&left, &right).is_le() {
                (left, right)
            } else {
                (right, left)
            };
            (cable.kind, cable.locale.as_str(), pair, index)
        })
        .collect::<Vec<_>>();
    keyed.par_sort_unstable_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(b.1))
            .then_with(|| crate::path_order::compare_paths(&a.2 .0, &b.2 .0))
            .then_with(|| crate::path_order::compare_paths(&a.2 .1, &b.2 .1))
            .then_with(|| a.3.cmp(&b.3))
    });

    let mut assigned = Vec::with_capacity(cables.len());
    let mut group: Option<(CableKind, &str)> = None;
    let mut sequence = 0usize;
    let mut previous_pair: Option<&(String, String)> = None;
    for (kind, locale, pair, index) in &keyed {
        if group != Some((*kind, *locale)) {
            group = Some((*kind, *locale));
            sequence = 0;
            previous_pair = None;
        }
        if previous_pair == Some(pair) {
            return Err(format!(
                "connector pair '{}' / '{}' forms more than one physical cable",
                pair.0, pair.1
            ));
        }
        previous_pair = Some(pair);
        let cable = &cables[*index];
        let id = resolved_cable_id(
            cable.connector_a,
            cable.connector_b,
            format!("{}.{}.{:04}", kind.prefix(), locale, sequence),
        )?;
        assigned.push((*index, id));
        sequence += 1;
    }
    ensure_unique_cable_ids(assigned.iter().map(|(_, id)| id.as_str()))?;
    Ok(assigned)
}

/// Validate authored identities even when a caller omits connector materialization.
/// Validate explicit cable identity agreement, uniqueness and complete mate pairs.
pub fn validate_authored_cable_ids(connectors: &[ConnectorDef]) -> Result<(), String> {
    if connectors
        .iter()
        .all(|connector| connector.authored_cable_id.is_none())
    {
        return Ok(());
    }
    let mut pairs: HashMap<&str, (&ConnectorDef, usize)> = HashMap::new();
    let mut owners = HashMap::new();
    for connector in connectors {
        if let Some(id) = connector.authored_cable_id.as_deref() {
            if id.trim().is_empty() {
                return Err(format!(
                    "connector '{}' has an empty authored cable ID",
                    connector.id
                ));
            }
            let key = connector
                .mate_key
                .as_deref()
                .filter(|key| !key.is_empty())
                .ok_or_else(|| {
                    format!(
                        "connector '{}' has an authored cable ID without a mate key",
                        connector.id
                    )
                })?;
            if let Some(previous) = owners.insert(id, key) {
                if previous != key {
                    return Err(format!(
                        "authored cable ID '{id}' is reused by mate pairs '{previous}' and '{key}'"
                    ));
                }
            }
        }
        if let Some(key) = connector.mate_key.as_deref() {
            match pairs.get_mut(key) {
                Some((first, count)) => {
                    resolved_cable_id(first, connector, String::new())?;
                    *count += 1;
                }
                None => {
                    pairs.insert(key, (connector, 1));
                }
            }
        }
    }
    for (key, (first, count)) in pairs {
        if first.authored_cable_id.is_some() && count != 2 {
            return Err(format!(
                "authored cable mate pair '{key}' has {count} connectors (expected 2)"
            ));
        }
    }
    Ok(())
}

pub(crate) fn resolved_cable_id(
    a: &ConnectorDef,
    b: &ConnectorDef,
    generated: String,
) -> Result<String, String> {
    match (&a.authored_cable_id, &b.authored_cable_id) {
        (None, None) => Ok(generated),
        (Some(a), Some(b)) if a == b && !a.trim().is_empty() => Ok(a.clone()),
        _ => Err(format!(
            "connectors '{}' and '{}' have conflicting or empty authored cable IDs",
            a.id, b.id
        )),
    }
}

pub(crate) fn ensure_unique_cable_ids<'a>(
    ids: impl IntoIterator<Item = &'a str>,
) -> Result<(), String> {
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(format!("duplicate physical cable ID '{id}'"));
        }
    }
    Ok(())
}

/// The rack that carries the part at `owner_path`: the part itself when it is a rack, else the
/// nearest rack above it, else none. A part that is no hierarchy node (the top of a board or a
/// package that no container carries) has no rack above it.
pub fn owner_rack<'a>(
    hierarchy: &GraphHierarchyIndex<'a>,
    owner_path: &'a str,
) -> Result<Option<&'a str>, String> {
    let Ok(owner) = hierarchy.node(owner_path) else {
        return Ok(None);
    };
    if owner.kind == crate::schema::NodeKind::Rack {
        return Ok(Some(owner.path.as_str()));
    }
    Ok(hierarchy
        .ancestor(owner_path, crate::schema::NodeKind::Rack)?
        .map(|rack| rack.path.as_str()))
}

/// The locale of the part at `owner_path`: its rack ([`owner_rack`]), else the part itself.
///
/// This is the one rule for where a cable end is. The materializer and the independent trust
/// re-derivation both ask it for the owner of a device port and for the owner of a fabric
/// terminal (a UPS, a PDU, a power inlet, a board, a package, a die); neither has a rule of its
/// own (RT-ARCH-803). A model with no hierarchy projection carries no ownership, so the owner
/// is its own locale, never reconstructed from its name.
pub fn owner_locale<'a>(
    hierarchy: &GraphHierarchyIndex<'a>,
    owner_path: &'a str,
) -> Result<&'a str, String> {
    Ok(owner_rack(hierarchy, owner_path)?.unwrap_or(owner_path))
}

/// Resolves a connector to its physical locale (the rack id of its endpoint).
#[derive(Debug)]
pub struct LocaleResolver<'a> {
    port_locale_by_path: HashMap<Cow<'a, str>, &'a str>,
    panels_by_id: HashMap<&'a str, &'a MvPatchPanel>,
}

impl<'a> LocaleResolver<'a> {
    pub fn new(devices: &'a [MvDevice], panels: &'a [MvPatchPanel]) -> Result<Self, String> {
        let mut port_locale_by_path = HashMap::new();
        for device in devices {
            let locale = device.rack_id.as_deref().unwrap_or(device.path.as_str());
            for port in device.all_ports() {
                if let Some(previous) =
                    port_locale_by_path.insert(Cow::Borrowed(port.path.as_str()), locale)
                {
                    return Err(format!(
                        "exact port identity '{}' has contradictory locales '{}' and '{}'",
                        port.path, previous, locale
                    ));
                }
            }
        }
        Self::from_port_locales(port_locale_by_path, panels)
    }

    /// Build from the source FabricDef while materialization is in progress.
    ///
    /// A device port and a fabric terminal (the end of a cord on a UPS, a PDU, a power inlet, a
    /// board, a package or a die) are located by the same [`owner_locale`] of their owner.
    pub fn from_fabric(
        fabric: &'a FabricDef,
        hierarchy: &GraphHierarchyIndex<'a>,
        devices: &'a [MvDevice],
        panels: &'a [MvPatchPanel],
    ) -> Result<Self, String> {
        let mut locale_by_device = HashMap::new();
        for device in devices {
            let locale = owner_locale(hierarchy, device.path.as_str())?;
            if let Some(previous) = locale_by_device.insert(device.path.as_str(), locale) {
                return Err(format!(
                    "duplicate exact device identity '{}' has locales '{}' and '{}'",
                    device.path, previous, locale
                ));
            }
        }
        let mut port_locale_by_path = HashMap::new();
        let mut add = |owner_path: &'a str, ports: &'a [crate::types::PortDef]| {
            let locale = locale_by_device.get(owner_path).copied().ok_or_else(|| {
                format!(
                    "exact port owner '{}' is absent from the materialized device table",
                    owner_path
                )
            })?;
            for port in ports {
                if let Some(previous) =
                    port_locale_by_path.insert(Cow::Borrowed(port.path.as_str()), locale)
                {
                    return Err(format!(
                        "exact port identity '{}' has contradictory locales '{}' and '{}'",
                        port.path, previous, locale
                    ));
                }
            }
            Ok::<(), String>(())
        };
        for switch in &fabric.switches {
            add(&switch.path, &switch.ports)?;
        }
        for compute in &fabric.computes {
            add(&compute.path, &compute.ports)?;
            add(&compute.path, &compute.nvlink_ports)?;
        }
        for group in &fabric.groups {
            for switch in &group.switches {
                add(&switch.path, &switch.ports)?;
            }
            for compute in &group.computes {
                add(&compute.path, &compute.ports)?;
                add(&compute.path, &compute.nvlink_ports)?;
            }
        }
        if let Some(topology) = &fabric.internal_topology {
            for (path, owner) in topology.fabric_terminal_owners(hierarchy)? {
                let locale = owner_locale(hierarchy, owner)?;
                if let Some(previous) = port_locale_by_path.insert(Cow::Owned(path), locale) {
                    return Err(format!(
                        "exact terminal identity has contradictory locales '{previous}' and '{locale}'"
                    ));
                }
            }
        }
        Self::from_port_locales(port_locale_by_path, panels)
    }

    fn from_port_locales(
        mut port_locale_by_path: HashMap<Cow<'a, str>, &'a str>,
        panels: &'a [MvPatchPanel],
    ) -> Result<Self, String> {
        let mut panels_by_id = HashMap::new();
        for panel in panels {
            for port in panel.ports_front.iter().chain(&panel.ports_back) {
                if port_locale_by_path
                    .insert(Cow::Borrowed(port.as_str()), &panel.rack_id)
                    .is_some()
                {
                    return Err(format!(
                        "duplicate exact panel/device port identity '{port}'"
                    ));
                }
            }
            if let Some(previous) = panels_by_id.insert(panel.id.as_str(), panel) {
                return Err(format!(
                    "duplicate exact panel identity '{}' has rack owners '{}' and '{}'",
                    panel.id, previous.rack_id, panel.rack_id
                ));
            }
        }
        Ok(Self {
            port_locale_by_path,
            panels_by_id,
        })
    }

    /// Return the exact rack/device locale for a connector endpoint.
    pub fn locale_for_connector(&self, conn: &ConnectorDef) -> Result<String, String> {
        if let Some(bind_port) = &conn.bind_port {
            if let Some(locale) = self.port_locale_by_path.get(bind_port.as_str()) {
                return Ok((*locale).to_string());
            }
            return Err(format!(
                "connector '{}' bind_port '{}' has no exact PortDef ownership",
                conn.id, bind_port
            ));
        }
        if let crate::connector_id::ConnectorId::PanelFace(face) = &conn.id {
            if let Some(panel) = self.panels_by_id.get(face.panel_path.as_str()) {
                return Ok(panel.rack_id.clone());
            }
            return Err(format!(
                "connector '{}' references unknown exact panel '{}'",
                conn.id, face.panel_path
            ));
        }
        Err(format!(
            "unbound connector '{}' has no typed PanelFace ownership",
            conn.id
        ))
    }
}

/// Classify a cable from typed physical facts only: each end's typed
/// device-port or panel-face ownership, and the logical direction of a
/// patch segment's device port. Mate-key spelling never participates.
pub fn classify(input: &CableNameInput, roles: &CableRouteRoles) -> Result<CableKind, String> {
    match (cable_end(input.connector_a)?, cable_end(input.connector_b)?) {
        (CableEnd::Bound(_), CableEnd::Bound(_)) => Ok(CableKind::Direct),
        (CableEnd::PanelFace, CableEnd::PanelFace) => Ok(CableKind::Trunk),
        (CableEnd::Bound(port), CableEnd::PanelFace) => roles.patch_kind(port, input.connector_a),
        (CableEnd::PanelFace, CableEnd::Bound(port)) => roles.patch_kind(port, input.connector_b),
    }
}

pub fn extract_locale(input: &CableNameInput, resolver: &LocaleResolver) -> Result<String, String> {
    let a = resolver.locale_for_connector(input.connector_a)?;
    let b = resolver.locale_for_connector(input.connector_b)?;
    if a == b {
        return Ok(a);
    }
    if crate::path_order::compare_paths(&a, &b).is_le() {
        Ok(format!("{}__{}", a, b))
    } else {
        Ok(format!("{}__{}", b, a))
    }
}

/// Assign cable ids in parallel-indexed order with `inputs`.
///
/// Classification and locale come from typed facts; sequencing is owned by
/// [`assign_classified_cable_ids`].
pub fn assign_cable_ids(
    inputs: &[CableNameInput<'_>],
    resolver: &LocaleResolver,
    roles: &CableRouteRoles,
) -> Result<Vec<String>, String> {
    let classified = inputs
        .iter()
        .map(|input| {
            Ok(ClassifiedCable {
                kind: classify(input, roles)?,
                locale: extract_locale(input, resolver)?,
                connector_a: input.connector_a,
                connector_b: input.connector_b,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    assign_classified_cable_ids(&classified)
}

/// Populate exact direct-cable membership from `MvCable.id` values.
///
/// Walks every `MvCable` whose two connectors both have `bind_port` set
/// (the direct device-to-device case) and stamps the matching
/// `ConnectionDef` (matched by `(src_path, dst_path)` ↔ `(bind_port_a,
/// bind_port_b)` in either direction).
///
/// Routed connections are intentionally left untouched: exact route traversal
/// must supply every segment, and this layer has no authority to infer a route
/// from generated ID prefixes or iteration order.
pub fn stamp_cable_names(fabric: &mut FabricDef, mv: &MaterializedView) -> Result<(), String> {
    if mv.cables.is_empty() {
        return Ok(());
    }
    let connectors_by_id: HashMap<
        &crate::connector_id::ConnectorId,
        &crate::materialized::MvConnector,
    > = mv.connectors.iter().map(|c| (&c.id, c)).collect();

    let mut port_pair_to_cables: HashMap<(&str, &str), Vec<&str>> = HashMap::new();
    for cable in &mv.cables {
        let Some(a) = connectors_by_id.get(&cable.connector_a) else {
            continue;
        };
        let Some(b) = connectors_by_id.get(&cable.connector_b) else {
            continue;
        };
        match (a.bind_port.as_deref(), b.bind_port.as_deref()) {
            (Some(pa), Some(pb)) => {
                port_pair_to_cables
                    .entry((pa, pb))
                    .or_default()
                    .push(cable.id.as_str());
                port_pair_to_cables
                    .entry((pb, pa))
                    .or_default()
                    .push(cable.id.as_str());
            }
            (Some(_), None) | (None, Some(_)) => {}
            (None, None) => {}
        }
    }
    for ids in port_pair_to_cables.values_mut() {
        ids.sort_unstable();
        ids.dedup();
    }

    for conn in &mut fabric.connections {
        if let Some(ids) =
            port_pair_to_cables.get(&(conn.src_path.as_str(), conn.dst_path.as_str()))
        {
            if ids.len() != 1 {
                return Err(format!(
                    "connection '{}' ↔ '{}' matches {} exact direct cable IDs",
                    conn.src_path,
                    conn.dst_path,
                    ids.len()
                ));
            }
            conn.segment_cable_ids = vec![ids[0].to_string()];
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::materialized::{MvDevice, MvPatchPanel};
    use crate::types::{CableMedium, PositionDef};

    pub(super) fn conn(id: &str, bind_port: Option<&str>, mate_key: Option<&str>) -> ConnectorDef {
        ConnectorDef {
            authored_cable_id: None,
            id: id.into(),
            connector_type: "Mpo12".into(),
            bind_port: bind_port.map(str::to_string),
            parent: None,
            parent_index: None,
            position: None,
            mate_key: mate_key.map(str::to_string),
            bundle_name: None,
            label: None,
            label_positions: None,
            length_m: mate_key.map(|_| 1.0),
            part: None,
            medium: mate_key.map(|_| CableMedium::Fiber),
        }
    }

    fn dev(path: &str, rack_id: Option<&str>) -> MvDevice {
        MvDevice {
            hardware_facts: None,
            path: path.into(),
            name: path.split('.').last().unwrap_or(path).into(),
            device_type: "switch".into(),
            node_kind: crate::schema::NodeKind::Switch,
            tier: None,
            rack_id: rack_id.map(str::to_string),
            num_ports: 0,
            ports: Vec::new(),
            nvlink_ports: Vec::new(),
            position: Some(PositionDef::default()),
            height_u: Some(1),
            part: None,
        }
    }

    pub(super) fn dev_with_ports(path: &str, rack_id: Option<&str>, ports: &[&str]) -> MvDevice {
        let mut device = dev(path, rack_id);
        device.num_ports = ports.len() as u32;
        device.ports = ports
            .iter()
            .enumerate()
            .map(|(index, path)| crate::types::PortDef {
                index: index as u32,
                path: (*path).to_string(),
                direction: crate::types::PortDirection::Up,
            })
            .collect();
        device
    }

    fn panel(id: &str, rack_id: &str) -> MvPatchPanel {
        MvPatchPanel {
            port_indexing: Default::default(),
            geometry: None,
            row_layout: None,
            id: id.into(),
            rack_id: rack_id.into(),
            positions: 0,
            connector_type: "Mpo12".into(),
            front_connector: None,
            back_connector: None,
            panel_type: "patch".into(),
            label: None,
            back_positions: None,
            wiring: None,
            position_3d: None,
            height_u: Some(1),
            tray: None,
            ports_front: Vec::new(),
            ports_back: Vec::new(),
        }
    }

    fn no_roles() -> CableRouteRoles<'static> {
        CableRouteRoles::default()
    }

    fn connection(src: &str, dst: &str) -> crate::types::ConnectionDef {
        crate::types::ConnectionDef {
            src_path: src.into(),
            dst_path: dst.into(),
            positions: 12,
            length_nm: Some(crate::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: None,
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
            segment_cable_ids: Vec::new(),
        }
    }

    #[test]
    fn classify_two_bound_ends_is_direct() {
        let a = conn("a", Some("dev/p0"), None);
        let b = conn("b", Some("dev/p0"), None);
        let inp = CableNameInput {
            connector_a: &a,
            connector_b: &b,
        };
        assert_eq!(classify(&inp, &no_roles()).unwrap(), CableKind::Direct);
    }

    #[test]
    fn classify_derives_patch_and_trunk_roles_from_typed_facts() {
        let connections = vec![connection("dev/p0", "dev/p1")];
        let roles = CableRouteRoles::from_connections(&connections);
        let source_port = conn("src", Some("dev/p0"), None);
        let target_port = conn("dst", Some("dev/p1"), None);
        let source_face = conn("panel-a.p0.front", None, None);
        let source_back = conn("panel-a.p0.back", None, None);
        let target_back = conn("panel-b.p0.back", None, None);
        let target_face = conn("panel-b.p0.front", None, None);
        let kind = |a: &ConnectorDef, b: &ConnectorDef| {
            classify(
                &CableNameInput {
                    connector_a: a,
                    connector_b: b,
                },
                &roles,
            )
            .unwrap()
        };
        assert_eq!(kind(&source_port, &source_face), CableKind::PatchSrc);
        assert_eq!(kind(&source_face, &source_port), CableKind::PatchSrc);
        assert_eq!(kind(&source_back, &target_back), CableKind::Trunk);
        assert_eq!(kind(&target_face, &target_port), CableKind::PatchDst);
        assert_eq!(kind(&target_port, &target_face), CableKind::PatchDst);
        assert_eq!(kind(&source_port, &target_port), CableKind::Direct);
    }

    #[test]
    fn classify_rejects_patch_without_exact_route_role() {
        let device = conn("src", Some("dev/p0"), None);
        let face = conn("panel-a.p0.front", None, None);
        let input = CableNameInput {
            connector_a: &device,
            connector_b: &face,
        };
        let error = classify(&input, &no_roles()).unwrap_err();
        assert!(error.contains("route role is unknown"), "{error}");

        let connections = vec![connection("dev/p0", "x/p0"), connection("y/p0", "dev/p0")];
        let roles = CableRouteRoles::from_connections(&connections);
        let error = classify(&input, &roles).unwrap_err();
        assert!(error.contains("ambiguous"), "{error}");
    }

    #[test]
    fn classify_rejects_untyped_unbound_connector() {
        let opaque = conn("opaque-unbound", None, None);
        let face = conn("panel-a.p0.front", None, None);
        let input = CableNameInput {
            connector_a: &opaque,
            connector_b: &face,
        };
        let error = classify(&input, &no_roles()).unwrap_err();
        assert!(error.contains("PanelFace"), "{error}");
    }

    #[test]
    fn locale_resolves_rack_via_bind_port() {
        let devices = vec![dev_with_ports(
            "DC.HALL.ROW_0.RACK_3.leaf0",
            Some("DC.HALL.ROW_0.RACK_3"),
            &["DC.HALL.ROW_0.RACK_3.leaf0/p0"],
        )];
        let panels: Vec<MvPatchPanel> = vec![];
        let resolver = LocaleResolver::new(&devices, &panels).unwrap();

        let c = conn("x", Some("DC.HALL.ROW_0.RACK_3.leaf0/p0"), None);
        assert_eq!(
            resolver.locale_for_connector(&c).unwrap(),
            "DC.HALL.ROW_0.RACK_3"
        );
    }

    #[test]
    fn locale_resolves_exact_port_despite_misleading_device_prefixes() {
        let devices = vec![
            dev("rack0", Some("rack-root")),
            dev("rack0.tray0", Some("rack-tray")),
            dev_with_ports(
                "opaque-owner-with-no-path-relation",
                Some("rack-leaf"),
                &["rack0.tray0.leaf0.p7"],
            ),
        ];
        let panels: Vec<MvPatchPanel> = vec![];
        let resolver = LocaleResolver::new(&devices, &panels).unwrap();

        let c = conn("x", Some("rack0.tray0.leaf0.p7"), None);
        assert_eq!(resolver.locale_for_connector(&c).unwrap(), "rack-leaf");
    }

    #[test]
    fn locale_rejects_duplicate_exact_port_ownership() {
        let devices = vec![
            dev_with_ports("owner-a", Some("rack-a"), &["shared-port"]),
            dev_with_ports("owner-b", Some("rack-b"), &["shared-port"]),
        ];
        let error = LocaleResolver::new(&devices, &[]).unwrap_err();
        assert!(error.contains("shared-port") && error.contains("contradictory locales"));
    }

    #[test]
    fn locale_rejects_unknown_bound_port() {
        let resolver = LocaleResolver::new(&[], &[]).unwrap();
        let connector = conn("unknown-bound", Some("unknown-port"), None);
        let error = resolver.locale_for_connector(&connector).unwrap_err();
        assert!(error.contains("unknown-port") && error.contains("exact PortDef"));
    }

    #[test]
    fn locale_rejects_untyped_unbound_connector() {
        let resolver = LocaleResolver::new(&[], &[]).unwrap();
        let connector = conn("opaque-unbound", None, None);
        let error = resolver.locale_for_connector(&connector).unwrap_err();
        assert!(error.contains("unbound connector") && error.contains("PanelFace"));
    }

    #[test]
    fn locale_resolves_panel_rack_via_connector_id() {
        let devices: Vec<MvDevice> = vec![];
        let panels = vec![panel(
            "DC.HALL.ROW_0.RACK_3.PANEL_0",
            "DC.HALL.ROW_0.RACK_3",
        )];
        let resolver = LocaleResolver::new(&devices, &panels).unwrap();

        let c = conn("DC.HALL.ROW_0.RACK_3.PANEL_0.p4.front", None, None);
        assert_eq!(
            resolver.locale_for_connector(&c).unwrap(),
            "DC.HALL.ROW_0.RACK_3"
        );
    }

    #[test]
    fn locale_combines_two_racks_for_inter_rack_cables() {
        let devices = vec![
            dev_with_ports("rack0.dev", Some("rack0"), &["rack0.dev/p0"]),
            dev_with_ports("rack1.dev", Some("rack1"), &["rack1.dev/p0"]),
        ];
        let panels: Vec<MvPatchPanel> = vec![];
        let resolver = LocaleResolver::new(&devices, &panels).unwrap();

        let a = conn("a", Some("rack0.dev/p0"), None);
        let b = conn("b", Some("rack1.dev/p0"), None);
        let inp = CableNameInput {
            connector_a: &a,
            connector_b: &b,
        };
        let loc = extract_locale(&inp, &resolver).unwrap();
        assert_eq!(loc, "rack0__rack1");

        // Same answer if inputs swapped (deterministic ordering).
        let inp_swap = CableNameInput {
            connector_a: &b,
            connector_b: &a,
        };
        assert_eq!(
            extract_locale(&inp_swap, &resolver).unwrap(),
            "rack0__rack1"
        );
    }

    #[test]
    fn assign_cable_ids_produces_locale_encoded_kind_seq() {
        let devices = vec![
            dev_with_ports(
                "rack0.leaf0",
                Some("rack0"),
                &["rack0.leaf0/p0", "rack0.leaf0/p1"],
            ),
            dev_with_ports(
                "rack1.spine0",
                Some("rack1"),
                &["rack1.spine0/p0", "rack1.spine0/p1"],
            ),
            dev_with_ports(
                "rack0.compute0",
                Some("rack0"),
                &["rack0.compute0/g0", "rack0.compute0/g1"],
            ),
        ];
        let panels: Vec<MvPatchPanel> = vec![];
        let resolver = LocaleResolver::new(&devices, &panels).unwrap();

        let a0 = conn("a0", Some("rack0.leaf0/p0"), None);
        let b0 = conn("b0", Some("rack1.spine0/p0"), None);
        let a1 = conn("a1", Some("rack0.leaf0/p1"), None);
        let b1 = conn("b1", Some("rack1.spine0/p1"), None);
        let nvl_a = conn("nv_a", Some("rack0.compute0/g0"), None);
        let nvl_b = conn("nv_b", Some("rack0.compute0/g1"), None);

        let inputs = vec![
            CableNameInput {
                connector_a: &a0,
                connector_b: &b0,
            },
            CableNameInput {
                connector_a: &a1,
                connector_b: &b1,
            },
            CableNameInput {
                connector_a: &nvl_a,
                connector_b: &nvl_b,
            },
        ];
        let ids = assign_cable_ids(&inputs, &resolver, &no_roles()).unwrap();
        assert_eq!(ids.len(), 3);
        assert_eq!(ids[0], "direct.rack0__rack1.0000");
        assert_eq!(ids[1], "direct.rack0__rack1.0001");
        assert_eq!(ids[2], "direct.rack0.0000");
    }

    #[test]
    fn assign_cable_ids_is_deterministic_under_input_reordering() {
        let devices = vec![
            dev_with_ports(
                "rack0.leaf0",
                Some("rack0"),
                &["rack0.leaf0/p0", "rack0.leaf0/p1"],
            ),
            dev_with_ports(
                "rack1.spine0",
                Some("rack1"),
                &["rack1.spine0/p0", "rack1.spine0/p1"],
            ),
        ];
        let panels: Vec<MvPatchPanel> = vec![];
        let resolver = LocaleResolver::new(&devices, &panels).unwrap();

        let a0 = conn("a0", Some("rack0.leaf0/p0"), None);
        let b0 = conn("b0", Some("rack1.spine0/p0"), None);
        let a1 = conn("a1", Some("rack0.leaf0/p1"), None);
        let b1 = conn("b1", Some("rack1.spine0/p1"), None);

        let order1 = vec![
            CableNameInput {
                connector_a: &a1,
                connector_b: &b1,
            },
            CableNameInput {
                connector_a: &a0,
                connector_b: &b0,
            },
        ];
        let ids1 = assign_cable_ids(&order1, &resolver, &no_roles()).unwrap();
        // The exact a0/b0 pair sorts first and gets seq 0000; restored to input order:
        assert_eq!(ids1[0], "direct.rack0__rack1.0001");
        assert_eq!(ids1[1], "direct.rack0__rack1.0000");
    }

    #[test]
    fn stamp_cable_names_preserves_existing_names() {
        use crate::types::{ConnectionDef, FabricDef};
        let mut fabric = FabricDef::default();
        fabric.connections = vec![ConnectionDef {
            src_path: "a/p0".into(),
            dst_path: "b/p0".into(),
            positions: 1,
            length_nm: Some(crate::Length::from_cm(100).unwrap()),
            length_unknown: None,
            cable_name: Some("CAB-EXTERNAL-LABEL".into()),
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
            segment_cable_ids: Vec::new(),
        }];
        let mv = MaterializedView {
            source_origins: None,
            internal_topology: None,
            device_geometry: Default::default(),
            device_rack_placements: Default::default(),
            faceplate_labels: Default::default(),
            rack_elevation_absences: Default::default(),
            rack_equipment: Vec::new(),
            units: "m".into(),
            racks: vec![],
            panels: vec![],
            devices: vec![],
            connectors: vec![],
            cables: vec![],
            strands: vec![],
            bundles: vec![],
            cable_classes: Default::default(),
            cable_overrides: vec![],
            trunk_overrides: vec![],
            trunk_groups: vec![],
            bom: vec![],
            transceivers: vec![],
            facility: None,
            pathways: vec![],
            cable_routes: vec![],
            power_domains: vec![],
            route_policies: vec![],
            constraint_results: vec![],
            cable_assemblies: Vec::new(),
            binary_cable_position_maps: Default::default(),
        };
        stamp_cable_names(&mut fabric, &mv).unwrap();
        assert_eq!(
            fabric.connections[0].cable_name.as_deref(),
            Some("CAB-EXTERNAL-LABEL")
        );
    }

    #[test]
    fn stamp_cable_names_does_not_guess_panel_routed_membership() {
        use crate::materialized::{MvCable, MvConnector};
        use crate::types::{ConnectionDef, FabricDef};

        fn mv_conn(id: &str, bind_port: Option<&str>) -> MvConnector {
            MvConnector {
                id: id.into(),
                connector_type: "Mpo12".into(),
                capacity: 12,
                bind_port: bind_port.map(str::to_string),
                parent: None,
                parent_index: None,
                position: None,
                mate_key: None,
                bundle: None,
                label: None,
                position_labels: None,
                part: None,
                medium: Some(CableMedium::Fiber),
            }
        }

        fn mv_cable(id: &str, mate_key: &str, a: &str, b: &str) -> MvCable {
            MvCable {
                id: id.into(),
                connector_a: a.into(),
                connector_b: b.into(),
                strand_count: 12,
                length_m: Some(1.0),
                length_unknown: None,
                bundle: None,
                mate_key: mate_key.into(),
                part: None,
                medium: CableMedium::Fiber,
                cable_class: None,
                weight_kg_per_m: None,
                total_weight_kg: None,
                weight_source: None,
                polarity: None,
            }
        }

        let mut fabric = FabricDef::default();
        fabric.connections = vec![ConnectionDef {
            src_path: "rack0.leaf0/p0".into(),
            dst_path: "rack1.compute0/nic0".into(),
            positions: 12,
            length_nm: Some(crate::Length::from_cm(600).unwrap()),
            length_unknown: None,
            cable_name: None,
            bundle_name: None,
            medium: CableMedium::Fiber,
            mate_key: None,
            polarity: None,
            segment_cable_ids: Vec::new(),
        }];

        let mv = MaterializedView {
            source_origins: None,
            internal_topology: None,
            device_geometry: Default::default(),
            device_rack_placements: Default::default(),
            faceplate_labels: Default::default(),
            rack_elevation_absences: Default::default(),
            rack_equipment: Vec::new(),
            units: "m".into(),
            racks: vec![],
            panels: vec![],
            devices: vec![],
            connectors: vec![
                mv_conn("src-port", Some("rack0.leaf0/p0")),
                mv_conn("src-panel", None),
                mv_conn("trunk-a", None),
                mv_conn("trunk-b", None),
                mv_conn("dst-panel", None),
                mv_conn("dst-port", Some("rack1.compute0/nic0")),
            ],
            cables: vec![
                mv_cable(
                    "patch.src.rack0.0000",
                    "patch.src.legacy",
                    "src-port",
                    "src-panel",
                ),
                mv_cable(
                    "trunk.rack0__rack1.0000",
                    "trunk.legacy",
                    "trunk-a",
                    "trunk-b",
                ),
                mv_cable(
                    "patch.dst.rack1.0000",
                    "patch.dst.legacy",
                    "dst-panel",
                    "dst-port",
                ),
            ],
            strands: vec![],
            bundles: vec![],
            cable_classes: Default::default(),
            cable_overrides: vec![],
            trunk_overrides: vec![],
            trunk_groups: vec![],
            bom: vec![],
            transceivers: vec![],
            facility: None,
            pathways: vec![],
            cable_routes: vec![],
            power_domains: vec![],
            route_policies: vec![],
            constraint_results: vec![],
            cable_assemblies: Vec::new(),
            binary_cable_position_maps: Default::default(),
        };

        stamp_cable_names(&mut fabric, &mv).unwrap();
        assert_eq!(fabric.connections[0].cable_name, None);
        assert!(fabric.connections[0].segment_cable_ids.is_empty());
    }

    // ── RT-ARCH-050: typed physical facts own cable kind and identity ──

    fn rt050_devices() -> Vec<MvDevice> {
        vec![
            dev_with_ports(
                "rack0.leaf0",
                Some("rack0"),
                &["rack0.leaf0/p0", "rack0.leaf0/p1", "rack0.leaf0/p2"],
            ),
            dev_with_ports(
                "rack1.spine0",
                Some("rack1"),
                &["rack1.spine0/p0", "rack1.spine0/p1", "rack1.spine0/p2"],
            ),
        ]
    }

    /// Bind one pair of exact connectors to an opaque mate key, then name it
    /// through the full classify/locale/sequence path.
    fn rt050_input<'a>(
        mate_key: &str,
        a: &'a ConnectorDef,
        b: &'a ConnectorDef,
    ) -> CableNameInput<'a> {
        // The key is accepted only to show that it cannot reach naming.
        let _ = mate_key;
        CableNameInput {
            connector_a: a,
            connector_b: b,
        }
    }

    #[test]
    fn rt_arch_050_custom_source_patch_key_uses_typed_route_role() {
        let devices = rt050_devices();
        let panels = vec![panel("rack0.PANEL_0", "rack0")];
        let resolver = LocaleResolver::new(&devices, &panels).unwrap();
        // A user mate-key hook may spell a source patch key arbitrarily. The
        // device end is the logical source of its connection, so the segment
        // is a source patch regardless of the key text.
        let device = conn("src-port", Some("rack0.leaf0/p0"), None);
        let face = conn("rack0.PANEL_0.p0.front", None, None);
        let connections = vec![connection("rack0.leaf0/p0", "rack1.spine0/p0")];
        let roles = CableRouteRoles::from_connections(&connections);
        let ids = assign_cable_ids(
            &[rt050_input("hook.custom.0", &device, &face)],
            &resolver,
            &roles,
        )
        .unwrap();
        assert_eq!(ids, vec!["patch.src.rack0.0000".to_string()]);
    }
}

/// RT-ARCH-803: a cable end that is a terminal of a part (a UPS output, a computer's power
/// inlet) is named, classified and located by the same functions as a cable between two device
/// ports, not by a rule of its own.
#[cfg(test)]
mod terminal_ends {
    use super::tests::{conn, dev_with_ports};
    use super::*;
    use crate::internal_topology::{
        ComponentKind, InternalTopologyInstance, InternalTopologyView, TopologyComponent,
        TopologyEndpoint, TopologyTemplate,
    };
    use crate::schema::NodeKind;
    use crate::types::{ComputeDef, GraphHierarchyNodeDef, PortDef, PortDirection, SwitchDef};
    use std::collections::BTreeMap;

    fn node(path: &str, parent: Option<&str>, kind: NodeKind, order: u32) -> GraphHierarchyNodeDef {
        GraphHierarchyNodeDef {
            local_id: path.rsplit('/').next().unwrap().into(),
            path: path.into(),
            parent_path: parent.map(str::to_string),
            kind,
            logical_plane_ordinal: None,
            sibling_order: order,
            traversal_order: order,
        }
    }

    fn component(id: &str, port: &str) -> TopologyComponent {
        TopologyComponent {
            forwarding: None,
            id: id.into(),
            kind: ComponentKind::Component,
            ports: vec![port.into()],
            pcie: None,
            parent_component: None,
            capacity_bytes: None,
            core_count: None,
            configured_cuda_ordinal: None,
            placement: None,
            no_connect: Vec::new(),
            length_nm: None,
            length_unknown: None,
            specification_id: None,
            port_modes: BTreeMap::new(),
        }
    }

    fn instance(owner: &str, component: TopologyComponent) -> InternalTopologyInstance {
        let end = TopologyEndpoint {
            component: component.id.clone(),
            port: Some(component.ports[0].clone()),
        };
        InternalTopologyInstance {
            owner_path: owner.into(),
            template: "t".into(),
            topology: TopologyTemplate {
                components: vec![component],
                resources: Vec::new(),
                links: Vec::new(),
                configured_numa: None,
            }
            .into(),
            bindings: Vec::new(),
            fabric_terminals: vec![end],
        }
    }

    fn port(path: &str) -> PortDef {
        PortDef {
            index: 0,
            path: path.into(),
            direction: PortDirection::Up,
        }
    }

    /// A site with a UPS (no rack), a rack with a switch and a computer, and a management
    /// switch beside the rack.
    ///
    /// ```text
    /// site  (datacenter)           site/ups: a component of the site's topology, terminal out
    /// |- rack (Rack)
    /// |  |- sw   (Switch)          sw/p0
    /// |  `- node (Compute)         node/nic0 and the power inlet terminal node/ac
    /// `- mgmt  (Switch, no rack)   mgmt/p0
    /// ```
    fn design() -> FabricDef {
        let mut fabric = FabricDef::new("t");
        fabric.graph_hierarchy = vec![
            node("site", None, NodeKind::Datacenter, 0),
            node("site/rack", Some("site"), NodeKind::Rack, 1),
            node("site/rack/sw", Some("site/rack"), NodeKind::Switch, 2),
            node("site/rack/node", Some("site/rack"), NodeKind::Compute, 3),
            node("site/mgmt", Some("site"), NodeKind::Switch, 4),
        ];
        let switch = |path: &str, p: &str| SwitchDef {
            name: path.into(),
            path: path.into(),
            tier: "leaf".into(),
            num_ports: 1,
            populated_ports: None,
            ports: vec![port(p)],
            location: None,
            position_3d: None,
            part: None,
            height_u: Some(1),
        };
        fabric.switches = vec![
            switch("site/rack/sw", "sw/p0"),
            switch("site/mgmt", "mgmt/p0"),
        ];
        fabric.computes = vec![ComputeDef {
            name: "node".into(),
            path: "site/rack/node".into(),
            num_nics: 1,
            ports: vec![port("node/nic0")],
            num_nvlink_ports: 0,
            nvlink_ports: Vec::new(),
            location: None,
            position_3d: None,
            part: None,
            height_u: Some(1),
        }];
        fabric.internal_topology = Some(InternalTopologyView {
            instances: vec![
                instance("site", component("ups", "out")),
                instance("site/rack", component("node", "ac")),
            ],
            hierarchy: fabric.graph_hierarchy.clone(),
            ..Default::default()
        });
        fabric
    }

    /// The oracle: where the owner is, by walking the explicit parent rows of the design.
    fn expected_locale(fabric: &FabricDef, owner: &str) -> String {
        let row = |path: &str| fabric.graph_hierarchy.iter().find(|row| row.path == path);
        let mut at = row(owner).and_then(|row| row.parent_path.as_deref());
        if row(owner).is_some_and(|row| row.kind == NodeKind::Rack) {
            return owner.to_string();
        }
        while let Some(path) = at {
            let parent = row(path).expect("a parent row");
            if parent.kind == NodeKind::Rack {
                return path.to_string();
            }
            at = parent.parent_path.as_deref();
        }
        owner.to_string()
    }

    fn devices(fabric: &FabricDef) -> Vec<MvDevice> {
        let device = |path: &str, port: &str, kind: NodeKind| {
            let mut device = dev_with_ports(path, None, &[port]);
            device.node_kind = kind;
            device
        };
        vec![
            device("site/rack/sw", "sw/p0", NodeKind::Switch),
            device("site/mgmt", "mgmt/p0", NodeKind::Switch),
            device("site/rack/node", "node/nic0", NodeKind::Compute),
        ]
        .into_iter()
        .map(|mut device| {
            device.rack_id =
                Some(expected_locale(fabric, &device.path)).filter(|l| *l != device.path);
            device
        })
        .collect()
    }

    #[test]
    fn a_terminal_end_is_classified_located_and_named_as_a_device_port_end_is() {
        let fabric = design();
        let devices = devices(&fabric);
        let hierarchy = GraphHierarchyIndex::build(&fabric.graph_hierarchy).unwrap();
        let resolver = LocaleResolver::from_fabric(&fabric, &hierarchy, &devices, &[]).unwrap();

        // (a) switch port to computer port, (b) UPS output to the computer's power inlet,
        // (c) the same inlet to a management switch port: three cables, no authored identity.
        let pairs = [
            (
                conn("a0", Some("sw/p0"), Some("a")),
                conn("a1", Some("node/nic0"), Some("a")),
            ),
            (
                conn("b0", Some("site/ups/out"), Some("b")),
                conn("b1", Some("site/rack/node/ac"), Some("b")),
            ),
            (
                conn("c0", Some("site/rack/node/ac"), Some("c")),
                conn("c1", Some("mgmt/p0"), Some("c")),
            ),
        ];
        let inputs: Vec<_> = pairs
            .iter()
            .map(|(a, b)| CableNameInput {
                connector_a: a,
                connector_b: b,
            })
            .collect();
        let roles = CableRouteRoles::default();

        // One classification: every end is bound, so every one is a direct cable.
        for input in &inputs {
            assert_eq!(classify(input, &roles).unwrap(), CableKind::Direct);
        }

        // One locale rule: the nearest rack above the owner of each end, else the owner. The
        // expected locales are walked from the design's own parent rows.
        let end = |connector: &ConnectorDef| resolver.locale_for_connector(connector).unwrap();
        assert_eq!(end(&pairs[0].0), expected_locale(&fabric, "site/rack/sw"));
        assert_eq!(end(&pairs[0].1), expected_locale(&fabric, "site/rack/node"));
        assert_eq!(
            end(&pairs[1].0),
            expected_locale(&fabric, "site"),
            "the UPS has no rack"
        );
        assert_eq!(end(&pairs[1].1), expected_locale(&fabric, "site/rack/node"));
        assert_eq!(
            end(&pairs[2].1),
            expected_locale(&fabric, "site/mgmt"),
            "no rack: the owner"
        );
        // The inlet and the port of one computer are in one place.
        assert_eq!(end(&pairs[1].1), end(&pairs[0].1));
        assert_eq!(end(&pairs[2].0), end(&pairs[0].1));

        // One naming: `{kind}.{locale}.{seq}`, the locale joining the two ends in order.
        let ids = assign_cable_ids(&inputs, &resolver, &roles).unwrap();
        assert_eq!(
            ids,
            [
                "direct.site/rack.0000",
                "direct.site__site/rack.0000",
                "direct.site/mgmt__site/rack.0000",
            ]
        );
    }

    #[test]
    fn the_locale_of_a_part_that_is_no_hierarchy_node_is_the_part_and_a_rack_is_its_own() {
        let fabric = design();
        let hierarchy = GraphHierarchyIndex::build(&fabric.graph_hierarchy).unwrap();
        assert_eq!(owner_locale(&hierarchy, "site/rack").unwrap(), "site/rack");
        assert_eq!(
            owner_locale(&hierarchy, "site/rack/sw").unwrap(),
            "site/rack"
        );
        assert_eq!(owner_locale(&hierarchy, "site").unwrap(), "site");
        assert_eq!(
            owner_locale(&hierarchy, "elsewhere/ups").unwrap(),
            "elsewhere/ups"
        );
        let empty = GraphHierarchyIndex::build(&[]).unwrap();
        assert_eq!(
            owner_locale(&empty, "site/rack/sw").unwrap(),
            "site/rack/sw"
        );
    }

    #[test]
    fn a_terminal_that_is_also_a_device_port_has_contradictory_ownership() {
        let mut fabric = design();
        fabric.switches[0].ports[0].path = "site/ups/out".into();
        let devices = devices(&fabric);
        let hierarchy = GraphHierarchyIndex::build(&fabric.graph_hierarchy).unwrap();
        let error = LocaleResolver::from_fabric(&fabric, &hierarchy, &devices, &[]).unwrap_err();
        assert!(error.contains("contradictory locales"), "{error}");
    }
}
