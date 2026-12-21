//! Explicit native relation facts and error types.
//!
//! Facts omit evidence until a query projection supplies actual source mapping.
//! Native records remain authoritative; no forwarding or source spans are inferred.

use crate::generated::{RtCommonCableMedium, RtCommonIdentifier, RtEntityRef};
use fabric_model::internal_topology::TopologyEndpoint;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Failures never publish a clipped index or reinterpret an unresolved endpoint.
#[derive(Debug, thiserror::Error)]
pub enum ConnectionIndexError {
    /// Configuration must contain positive admission bounds.
    #[error("connection index limits must be positive")]
    InvalidLimit,
    /// A declared native identity or endpoint cannot meet the v1 contract.
    #[error("invalid native relation: {0}")]
    InvalidRelation(String),
    /// A port path must identify one exact declared owner and bank.
    #[error("unknown or ambiguous declared fabric port: {0}")]
    UnresolvedPort(String),
    /// A required entity reference is absent from this snapshot.
    #[error("unknown relation entity: {0}")]
    UnknownEntity(String),
    /// Two records claim the same scoped relation identity.
    #[error("duplicate native relation identity: {0}")]
    DuplicateIdentity(String),
    /// No complete index fits the configured bounds.
    #[error("connection index resource limit exceeded")]
    ResourceLimit,
    /// The owning operation has been cancelled.
    #[error("connection indexing cancelled")]
    Cancelled,
}

/// Whether a relation's facts have an endpoint that is a fabric port of the device at `device`.
/// A relation that only reaches the device's internal ports or components does not.
pub(crate) fn touches_fabric_port(facts: &Value, device: &str) -> bool {
    let is_port =
        |endpoint: &Value| endpoint["kind"] == "fabric_port" && endpoint["device_path"] == device;
    let terminals = facts["terminals"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    [
        &facts["from"],
        &facts["to"],
        &facts["internal"],
        &facts["fabric_port"],
        &facts["connector_a"]["port"],
        &facts["connector_b"]["port"],
    ]
    .into_iter()
    .chain(terminals.iter().flat_map(|terminal| {
        std::iter::once(&terminal["bind_port"]).chain(
            terminal["lane_ports"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or(&[])
                .iter(),
        )
    }))
    .any(is_port)
}

/// The contract medium for a native cable medium. Exhaustive on purpose: a new
/// native medium must not compile until a contract version can carry it.
fn contract_medium(medium: fabric_model::types::CableMedium) -> RtCommonCableMedium {
    match medium {
        fabric_model::types::CableMedium::Fiber => RtCommonCableMedium::Fiber,
        fabric_model::types::CableMedium::Copper => RtCommonCableMedium::Copper,
    }
}

fn identifier(text: &str) -> Result<&str, ConnectionIndexError> {
    text.parse::<RtCommonIdentifier>()
        .map_err(|error| ConnectionIndexError::InvalidRelation(error.to_string()))?;
    Ok(text)
}

/// The end of a fabric relation: a port of a device, or a terminal of any other part (a UPS, a
/// PDU, a power inlet, a board, a package, a die), which the contract names as the internal
/// port it is. Never a panel face (RT-ARCH-803).
fn port_reference(
    ports: &BTreeMap<&str, Option<&RtEntityRef>>,
    path: &str,
) -> Result<Value, ConnectionIndexError> {
    let value = physical_port_reference(ports, path)?;
    if value["kind"] != "fabric_port" && value["kind"] != "internal_port" {
        return Err(ConnectionIndexError::UnresolvedPort(path.into()));
    }
    Ok(value)
}

fn physical_port_reference(
    ports: &BTreeMap<&str, Option<&RtEntityRef>>,
    path: &str,
) -> Result<Value, ConnectionIndexError> {
    let reference = ports
        .get(path)
        .and_then(|value| *value)
        .ok_or_else(|| ConnectionIndexError::UnresolvedPort(path.into()))?;
    Ok(serde_json::to_value(reference).expect("typed identity serializes"))
}

/// The `physical_cable` relation facts of one cable. `bind_port_of` names the port path a
/// connector id is bound to, and `ports` holds the port entities those paths may name.
pub(crate) fn physical_cable_facts(
    cable: &fabric_model::materialized::MvCable,
    bind_port_of: &dyn Fn(&str) -> Option<String>,
    ports: &BTreeMap<&str, Option<&RtEntityRef>>,
) -> Result<Value, ConnectionIndexError> {
    let a = cable.connector_a.to_string();
    let b = cable.connector_b.to_string();
    identifier(&a)?;
    identifier(&b)?;
    if a == b {
        return Err(ConnectionIndexError::InvalidRelation(
            "physical cable repeats one connector".into(),
        ));
    }
    let association = |id: &str| -> Result<Value, ConnectionIndexError> {
        match bind_port_of(id) {
            Some(path) => physical_port_reference(ports, &path),
            None => Ok(Value::Null),
        }
    };
    Ok(json!({
        "kind":"physical_cable", "id":identifier(&cable.id)?,
        "connector_a":{"id":a,"port":association(&a)?},
        "connector_b":{"id":b,"port":association(&b)?},
        "direction":"association", "medium":contract_medium(cable.medium), "resources":[],
    }))
}

/// A terminal port, or null when the path is not exactly one port entity (for
/// example a panel face that is not itself a port).
fn optional_port(ports: &BTreeMap<&str, Option<&RtEntityRef>>, path: &str) -> Value {
    ports
        .get(path)
        .and_then(|value| *value)
        .map(|reference| serde_json::to_value(reference).expect("typed identity serializes"))
        .unwrap_or(Value::Null)
}

/// One cable_assembly relation: every terminal's role, termination state,
/// authored port paths and resolved ports, and the member segment cables.
pub(crate) fn assembly_facts(
    assembly: &fabric_model::cable_assembly::CableAssemblyDef,
    ports: &BTreeMap<&str, Option<&RtEntityRef>>,
    legs: &[fabric_model::cable_assembly::AssemblyLeg],
) -> Result<Value, ConnectionIndexError> {
    use fabric_model::cable_assembly::{AssemblyTerminalRole, AssemblyTermination};
    let common_lane = |terminal: &fabric_model::cable_assembly::CableAssemblyTerminal| {
        if !matches!(
            terminal.role,
            AssemblyTerminalRole::Branch | AssemblyTerminalRole::MergeInput
        ) {
            return None;
        }
        let leg = legs.iter().find(|leg| {
            leg.to_terminal == terminal.id
                && assembly
                    .terminals
                    .iter()
                    .any(|t| t.id == leg.from_terminal && t.role == AssemblyTerminalRole::Common)
        })?;
        let mut lane = json!({"index":leg.from_pair});
        let common = assembly
            .terminals
            .iter()
            .find(|t| t.id == leg.from_terminal)?;
        if let AssemblyTermination::Mated { lane_ports, .. } = &common.termination {
            if let Some(path) = lane_ports.get(leg.from_pair) {
                lane["lane_port_path"] = json!(path);
            }
        }
        Some(lane)
    };
    let mut terminals = Vec::with_capacity(assembly.terminals.len());
    for terminal in &assembly.terminals {
        let role = match terminal.role {
            AssemblyTerminalRole::Common => "common",
            AssemblyTerminalRole::Branch => "branch",
            AssemblyTerminalRole::MergeInput => "merge_input",
            AssemblyTerminalRole::Pigtail => "pigtail",
            AssemblyTerminalRole::Splice => "splice",
            AssemblyTerminalRole::Peer => "peer",
        };
        let id = identifier(&terminal.id)?;
        let lane = common_lane(terminal);
        let mut facts = match &terminal.termination {
            AssemblyTermination::Mated {
                bind_port,
                lane_ports,
            } => {
                let mut lane_paths = Vec::with_capacity(lane_ports.len());
                for path in lane_ports {
                    lane_paths.push(identifier(path)?);
                }
                json!({
                    "id":id, "role":role, "state":"mated",
                    "bind_port":optional_port(ports, bind_port),
                    "bind_port_path":identifier(bind_port)?,
                    "lane_ports":lane_ports.iter().map(|path| optional_port(ports, path)).collect::<Vec<_>>(),
                    "lane_port_paths":lane_paths,
                })
            }
            AssemblyTermination::Spliced { segment_cable_id } => json!({
                "id":id, "role":role, "state":"spliced",
                "segment_cable_id":identifier(segment_cable_id)?,
            }),
            AssemblyTermination::Unmated {} => json!({"id":id, "role":role, "state":"unmated"}),
            AssemblyTermination::Unterminated {} => {
                json!({"id":id, "role":role, "state":"unterminated"})
            }
            AssemblyTermination::Grouped {} => json!({"id":id, "role":role, "state":"grouped"}),
        };
        if let Some(lane) = lane {
            facts["common_lane"] = lane;
        }
        terminals.push(facts);
    }
    let mut members = Vec::with_capacity(assembly.members.len());
    for member in &assembly.members {
        members.push(identifier(&member.segment_cable_id)?);
    }
    Ok(json!({
        "kind":"cable_assembly", "id":identifier(&assembly.id)?, "terminals":terminals,
        "member_cable_ids":members, "direction":"association",
        "medium":contract_medium(assembly.medium), "resources":[],
    }))
}

fn internal_reference(owner: &str, endpoint: &TopologyEndpoint) -> Value {
    match &endpoint.port {
        Some(port) => {
            json!({"kind":"internal_port","owner_path":owner,"component_id":endpoint.component,"port":port})
        }
        None => {
            json!({"kind":"internal_component","owner_path":owner,"component_id":endpoint.component})
        }
    }
}

fn resources(ids: &[String], owner: Option<&str>) -> Vec<Value> {
    let scope = match owner {
        Some(owner) => json!({"kind":"internal","owner_path":owner}),
        None => json!({"kind":"fabric"}),
    };
    ids.iter()
        .map(|id| json!({"kind":"service_resource","scope":scope,"id":id}))
        .collect()
}

/// The `internal_link` relation facts of one link of the instance owned by `owner`.
pub(crate) fn internal_link_facts(
    owner: &str,
    link: &fabric_model::internal_topology::TopologyLink,
) -> Result<Value, ConnectionIndexError> {
    Ok(json!({
        "kind":"internal_link", "owner_path":owner,
        "id":identifier(&link.id)?, "from":internal_reference(owner, &link.from),
        "to":internal_reference(owner, &link.to), "direction":direction(link.bidirectional),
        "medium":identifier(&link.medium)?, "resources":resources(&link.resources, Some(owner)),
    }))
}

/// The `fabric_binding` relation facts of one binding of the instance owned by `owner`.
pub(crate) fn fabric_binding_facts(
    owner: &str,
    binding: &fabric_model::internal_topology::FabricBinding,
    ports: &BTreeMap<&str, Option<&RtEntityRef>>,
) -> Result<Value, ConnectionIndexError> {
    if binding.endpoint.port.is_none() {
        return Err(ConnectionIndexError::InvalidRelation(
            "fabric binding requires an explicit internal port".into(),
        ));
    }
    Ok(json!({
        "kind":"fabric_binding", "owner_path":owner,
        "internal":internal_reference(owner, &binding.endpoint),
        "fabric_port":port_reference(ports, &binding.fabric_port_path)?,
        "direction":"association", "resources":[],
    }))
}

/// The `fabric_link` relation facts of one fabric link.
pub(crate) fn fabric_link_facts(
    link: &fabric_model::internal_topology::InternalFabricLink,
    ports: &BTreeMap<&str, Option<&RtEntityRef>>,
) -> Result<Value, ConnectionIndexError> {
    let mut segments = BTreeSet::new();
    for id in &link.segment_cable_ids {
        identifier(id)?;
        if !segments.insert(id) {
            return Err(ConnectionIndexError::InvalidRelation(
                "fabric link repeats a segment cable ID".into(),
            ));
        }
    }
    Ok(json!({
        "kind":"fabric_link", "id":identifier(&link.id)?,
        "from":port_reference(ports, &link.from_port)?, "to":port_reference(ports, &link.to_port)?,
        "direction":"bidirectional", "medium":contract_medium(link.medium), "segment_cable_ids":link.segment_cable_ids,
        "resources":resources(&link.resources, None),
    }))
}

/// The `logical_internal_link` relation facts of one logical link.
pub(crate) fn logical_link_facts(
    link: &fabric_model::internal_topology::LogicalInternalLink,
    ports: &BTreeMap<&str, Option<&RtEntityRef>>,
) -> Result<Value, ConnectionIndexError> {
    Ok(json!({
        "kind":"logical_internal_link", "id":identifier(&link.id)?,
        "owner_path":link.owner_path,
        "from":port_reference(ports, &link.from_port)?, "to":port_reference(ports, &link.to_port)?,
        "direction":"bidirectional", "mode":link.mode,
        "physical_realization":link.physical_realization, "resources":[],
    }))
}

/// The `fabric_transit` relation facts of one switch transit.
pub(crate) fn fabric_transit_facts(
    transit: &fabric_model::internal_topology::FabricTransit,
    ports: &BTreeMap<&str, Option<&RtEntityRef>>,
) -> Result<Value, ConnectionIndexError> {
    Ok(json!({
        "kind":"fabric_transit", "id":identifier(&transit.id)?,
        "from":port_reference(ports, &transit.from_port)?, "to":port_reference(ports, &transit.to_port)?,
        "direction":direction(transit.bidirectional), "resources":resources(&transit.resources, None),
    }))
}

fn direction(bidirectional: bool) -> &'static str {
    if bidirectional {
        "bidirectional"
    } else {
        "directed"
    }
}
