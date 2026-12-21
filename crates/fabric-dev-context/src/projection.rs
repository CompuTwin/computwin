//! Typed native query record projection helpers and error types.

use crate::{
    connections::ConnectionIndexError,
    contract::ContractError,
    entities::EntityRecord,
    generated::{RtCommonSourceReference, RtEntityRef},
    input::InputError,
    service::Cancellation,
};
use serde_json::{json, Value};
use std::io;

impl crate::generated::RtCommonEvidence {
    /// The source references of either evidence form.
    pub fn source_refs(&self) -> &[RtCommonSourceReference] {
        match self {
            Self::Variant0 { source_refs, .. } | Self::Variant1 { source_refs, .. } => source_refs,
        }
    }

    /// Mutable source references, for rewriting their locations.
    pub fn source_refs_mut(&mut self) -> &mut Vec<RtCommonSourceReference> {
        match self {
            Self::Variant0 { source_refs, .. } | Self::Variant1 { source_refs, .. } => source_refs,
        }
    }
}

/// A failed projection cannot be substituted with invented facts or evidence.
#[derive(Debug, thiserror::Error)]
pub enum ProjectionError {
    /// Projection limits must be positive.
    #[error("projection limits must be positive")]
    InvalidLimit,
    /// The requested entity is absent from this exact snapshot.
    #[error("unknown projection entity")]
    UnknownEntity,
    /// An exact captured facility/rack scope is absent or has an unsupported kind.
    #[error("unknown captured facility or rack hierarchy scope: {0}")]
    UnknownHierarchyScope(String),
    /// Captured hierarchy and physical rack membership cannot establish a complete selection.
    #[error("captured device hierarchy or rack membership is inconsistent")]
    InvalidHierarchy,
    /// Per-instance stand-in or omission copies disagree within one
    /// specification, or omission totals overflow (RT-ARCH-764).
    #[error("component disclosures are inconsistent: {0}")]
    Disclosure(String),
    /// The relation key does not belong to this snapshot.
    #[error("unknown projection relation")]
    UnknownRelation,
    /// Generated evidence requires an absolute existing scratch directory.
    #[error("invalid projection scratch directory")]
    InvalidScratch,
    /// A generated artifact cannot fit its configured byte ceiling.
    #[error("materialized source artifact exceeds byte limit")]
    ArtifactLimit,
    /// A single complete record cannot fit its configured output ceiling.
    #[error("projected record exceeds byte limit")]
    RecordLimit,
    /// Private generated evidence was replaced, modified or removed.
    #[error("materialized source artifact changed")]
    ArtifactChanged,
    /// Source-artifact filesystem operation failed.
    #[error(transparent)]
    Io(#[from] io::Error),
    /// Captured input freshness failed; the service preserves its typed cause.
    #[error(transparent)]
    Input(#[from] InputError),
    /// Incident membership failed.
    #[error(transparent)]
    Connection(#[from] ConnectionIndexError),
    /// Constructed native values cannot satisfy the wire contract: a CompuTwin
    /// defect, reported as INTERNAL rather than as an input failure.
    #[error("native projection violates the query contract: {0}")]
    Contract(#[from] ContractError),
    /// Serialization failed before a valid record was produced.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    /// The operation was cancelled.
    #[error("query projection cancelled")]
    Cancelled,
}

fn checkpoint(cancel: &Cancellation) -> Result<(), ProjectionError> {
    if cancel.is_cancelled() {
        Err(ProjectionError::Cancelled)
    } else {
        Ok(())
    }
}

/// True when a stand-in's expanded fact pointer and a property's source
/// pointer overlap: either is a segment prefix of the other, and the
/// whole-component pointer "" covers every fact.
pub(crate) fn covers(stand_in: &str, source: &str) -> bool {
    fn prefix(short: &str, long: &str) -> bool {
        long.strip_prefix(short)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    }
    stand_in.is_empty() || prefix(stand_in, source) || prefix(source, stand_in)
}

/// True when a stand-in's fact pointer is `source` itself or encloses it; a
/// stand-in on part of `source` does not count. For facts such as a count of
/// list items, which a substitute inside one item does not change.
pub(crate) fn encloses(stand_in: &str, source: &str) -> bool {
    stand_in.is_empty()
        || source
            .strip_prefix(stand_in)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The most specific stand-in covering any of `sources`, if one does.
fn covering<'a>(
    stand_ins: &'a [fabric_model::StandInFact],
    sources: &[&str],
) -> Option<&'a fabric_model::StandInFact> {
    stand_ins
        .iter()
        .filter(|fact| sources.iter().any(|source| covers(&fact.fact, source)))
        .max_by_key(|fact| fact.fact.len())
}

pub(crate) fn retain_summary_properties(
    summary: &mut Value,
    detail: &Value,
    names: Option<&[&str]>,
) {
    let mut properties = match detail["properties"].clone() {
        Value::Object(properties) => properties,
        _ => serde_json::Map::new(),
    };
    match names {
        Some(names) => properties.retain(|name, _| names.contains(&name.as_str())),
        None => {
            properties.remove("specification");
        }
    }
    // Keep only the evidence entries the returned properties name, in the order
    // they first appear in inspect's array, and renumber each property's
    // `evidence_index` to its place among the kept entries. A property's own
    // `evidence_index` is the only reference a list item carries
    // (`producer_origin` is detail-only).
    let evidence = detail["evidence"].as_array().cloned().unwrap_or_default();
    let mut referenced: Vec<usize> = properties
        .values()
        .filter_map(|property| property["evidence_index"].as_u64())
        .map(|index| index as usize)
        .collect();
    referenced.sort_unstable();
    referenced.dedup();
    for property in properties.values_mut() {
        if let Some(index) = property["evidence_index"].as_u64() {
            let kept = referenced
                .binary_search(&(index as usize))
                .expect("collected above");
            property["evidence_index"] = json!(kept);
        }
    }
    summary["properties"] = Value::Object(properties);
    // No referenced entry (every property unknown, or none returned): leave
    // `evidence` out, since the schema requires at least one item.
    if !referenced.is_empty() {
        summary["evidence"] = Value::Array(
            referenced
                .iter()
                .map(|&index| evidence[index].clone())
                .collect(),
        );
    }
}

/// Attach the authored substitutions and omitted parts for the inspected component.
pub(crate) fn add_component_disclosures(
    model: &fabric_model::FabricDef,
    entity: &RtEntityRef,
    detail: &mut Value,
) {
    use std::borrow::Cow;
    let path = match entity {
        RtEntityRef::Device { path }
        | RtEntityRef::Rack { path }
        | RtEntityRef::Panel { path }
        | RtEntityRef::RackEquipment { path } => Cow::Borrowed(path.as_str()),
        RtEntityRef::Cable { id } => Cow::Borrowed(id.as_str()),
        RtEntityRef::InternalComponent {
            owner_path,
            component_id,
        } => Cow::Owned(fabric_model::internal_graph::component_path(
            owner_path,
            component_id,
        )),
        _ => return,
    };
    if let Some(facts) = model.component_stand_ins.get(path.as_ref()) {
        let mut entries: Vec<Value> = Vec::new();
        for fact in facts {
            let detail = json!({"fact":fact.fact,"display":fact.display,"authored":fact.authored});
            match entries
                .iter_mut()
                .find(|entry| entry["selector"] == fact.selector)
            {
                Some(entry) => entry["facts"]
                    .as_array_mut()
                    .expect("stand-in facts")
                    .push(detail),
                None => entries.push(json!({"selector":fact.selector,
                        "specification_id":fact.specification_id,"facts":[detail],
                        "actual":fact.actual,"reason":fact.reason})),
            }
        }
        detail["stand_ins"] = Value::Array(entries);
    }
    if let Some(parts) = model.component_omissions.get(path.as_ref()) {
        detail["omissions"] = json!(parts);
    }
}

pub(crate) trait InspectionFacts {
    fn specification(&self, id: &str) -> Option<&Value>;
    fn bound_specification(&self, path: &str) -> Option<&Value>;
    fn hierarchy_ancestry(&self, path: &str, evidence: &mut Vec<Value>) -> Option<Value>;
    fn rack_start_u(&self, path: &str) -> Option<u32>;
    fn faceplate_label(&self, path: &str) -> Option<&str>;
    fn cable_length_unknown(&self, id: &str) -> Option<&str>;
    fn connector_type(&self, id: &fabric_model::connector_id::ConnectorId) -> Option<&str>;
    fn stand_ins(&self, path: &str) -> &[fabric_model::StandInFact];
}

/// `id` is the authored specification id; `specification` is the definition the entity was
/// bound to (looked up by its binding's persisted key), `None` when it has none.
fn specification_properties(
    id: Option<&str>,
    specification: Option<&Value>,
) -> serde_json::Map<String, Value> {
    let known = |value: Value| json!({"state":"known", "value":value, "evidence_index":0});
    let unknown = || json!({"state":"unknown", "reason":"not_modeled"});
    let mut properties = serde_json::Map::new();
    properties.insert(
        "specification_id".into(),
        id.map(|id| known(json!(id))).unwrap_or_else(unknown),
    );
    // Generic contract properties are scalar. Return the exact admitted
    // record as canonical JSON text, with its content digest alongside.
    // Entity evidence (entry 0 of the detail) identifies its specification
    // reference and the materialized artifact binds the captured input
    // model digest.
    properties.insert(
        "specification".into(),
        specification
            .map(|spec| {
                let mut canonical = spec.clone();
                canonical.sort_all_objects();
                known(json!(
                    serde_json::to_string(&canonical).expect("JSON value serializes")
                ))
            })
            .unwrap_or_else(unknown),
    );
    properties.insert(
        "specification_sha256".into(),
        specification
            .map(|spec| known(json!(crate::resolve::json_digest(spec))))
            .unwrap_or_else(unknown),
    );
    properties
}

/// v1 extension properties are scalar. Number only the caches naming this component,
/// in declaration order. The owner's cache ID, not the local slot, identifies sharing.
fn cache_properties(
    properties: &mut serde_json::Map<String, Value>,
    caches: &[fabric_model::internal_topology::ConfiguredCpuCache],
    component: &str,
    owner_stand_ins: &[fabric_model::StandInFact],
    cancel: &Cancellation,
) -> Result<(), ProjectionError> {
    let mut count = 0usize;
    let mut membership_source = None;
    for (index, cache) in caches.iter().enumerate() {
        checkpoint(cancel)?;
        let mut member = false;
        for cpu in &cache.cpu_components {
            checkpoint(cancel)?;
            if cpu == component {
                member = true;
                break;
            }
        }
        if !member && owner_stand_ins.is_empty() {
            continue;
        }
        let source = format!("/numa/caches/{index}");
        let members = format!("{source}/cpu");
        let membership = covering(owner_stand_ins, &[&members]);
        membership_source = membership_source.or(membership);
        if !member {
            continue;
        }
        let mut insert = |key: &str, field: &str, value: Value, unit: Option<&str>| {
            let fact = covering(owner_stand_ins, &[&members, &format!("{source}/{field}")]);
            let property = if value.is_null() {
                json!({"state":"unknown","reason":"not_modeled"})
            } else {
                let mut p = sourced_property(value, fact);
                if let Some(unit) = unit {
                    p["unit"] = json!(unit);
                }
                p
            };
            properties.insert(format!("configured_cache_{count}_{key}"), property);
        };
        insert("id", "id", json!(cache.id), None);
        insert("kind", "kind", json!(cache.kind), None);
        insert("level", "level", json!(cache.level), None);
        insert(
            "cpu_count",
            "cpu",
            json!(cache.cpu_components.len()),
            Some("count"),
        );
        for (key, value, unit) in [
            ("capacity_bytes", cache.capacity_bytes, "bytes"),
            ("line_bytes", cache.line_bytes, "bytes"),
            ("sets", cache.sets, "count"),
            ("ways", cache.ways, "count"),
        ] {
            insert(key, key, json!(value.map(|v| v.to_string())), Some(unit));
        }
        count += 1;
    }
    if count > 0 {
        properties.insert(
            "configured_cache_count".into(),
            sourced_property(json!(count), membership_source),
        );
    }
    Ok(())
}

fn sourced_property(value: Value, fact: Option<&fabric_model::StandInFact>) -> Value {
    match fact {
        Some(fact) => json!({"state":"stand_in","value":value,"evidence_index":0,
                "stand_in":{"selector":fact.selector,"fact":fact.fact,
                    "actual":fact.actual,"reason":fact.reason}}),
        None => json!({"state":"known","value":value,"evidence_index":0}),
    }
}

/// Build all properties from a located record without choosing its storage representation.
pub(crate) fn inspection_properties(
    record: EntityRecord<'_>,
    facts: &impl InspectionFacts,
    stand_ins: &[fabric_model::StandInFact],
    evidence: &mut Vec<Value>,
    cancel: &Cancellation,
) -> Result<serde_json::Map<String, Value>, ProjectionError> {
    let known = |value: Value| json!({"state":"known","value":value,"evidence_index":0});
    let unknown = || json!({"state":"unknown","reason":"not_modeled"});
    // A value supplied by an authored stand-in is reported as stand_in,
    // never known. `sources` are the specification JSON pointers the
    // property is lowered from; record identity stays known.
    let sourced =
        |value: Value, sources: &[&str]| sourced_property(value, covering(stand_ins, sources));
    let mut properties = serde_json::Map::new();
    match record {
        EntityRecord::Device(device) => {
            properties.insert(
                "node_kind".into(),
                sourced(json!(device.node_kind), &["/kind", "/switch_tier"]),
            );
            properties.insert(
                "hierarchy_ancestry".into(),
                facts
                    .hierarchy_ancestry(&device.path, evidence)
                    .unwrap_or_else(unknown),
            );
            properties.insert(
                "rack_id".into(),
                device
                    .rack_id
                    .as_ref()
                    .map(|rack| known(json!(rack)))
                    .unwrap_or_else(unknown),
            );
            properties.insert(
                "height_u".into(),
                device
                    .height_u
                    .map(|height| sourced(json!(height), &["/facts/rack_units"]))
                    .unwrap_or_else(unknown),
            );
            let hardware = device.hardware_facts.as_ref();
            properties.extend(specification_properties(
                hardware.map(|facts| facts.specification_id.as_str()),
                hardware.and_then(|_| facts.bound_specification(&device.path)),
            ));
            properties.insert(
                "configured_gpu_count".into(),
                hardware
                    .and_then(|facts| facts.configured_gpu_count)
                    .map(|count| sourced(json!(count), &["/facts/gpu_count"]))
                    .unwrap_or_else(unknown),
            );
            properties.insert(
                "capacity_bytes".into(),
                hardware
                    .and_then(|facts| facts.capacity_bytes)
                    .map(|bytes| {
                        let mut property = sourced(json!(bytes.to_string()), &["/facts/capacity"]);
                        property["unit"] = json!("bytes");
                        property
                    })
                    .unwrap_or_else(unknown),
            );
        }
        EntityRecord::Panel(panel) => {
            properties.insert("rack_id".into(), known(json!(panel.rack_id)));
            // A module of a tray has no height of its own: it states its tray and position
            // instead, and the tray carries the rack units.
            if let Some(height) = panel.height_u {
                properties.insert(
                    "height_u".into(),
                    sourced(json!(height), &["/facts/rack_units"]),
                );
            }
            if let Some(at) = &panel.tray {
                properties.insert("tray_id".into(), known(json!(at.tray_id)));
                properties.insert("tray_position".into(), known(json!(at.position)));
            }
        }
        EntityRecord::RackEquipment(equipment) => {
            // A module tray is a tray with a height and a module count; the passive roles
            // (cooling, power) describe only rack equipment proper.
            let tray = equipment.role == fabric_model::RackEquipmentRole::ModuleTray;
            properties.insert(
                "node_kind".into(),
                sourced(
                    json!(if tray { "tray" } else { "rack_equipment" }),
                    &["/kind"],
                ),
            );
            if let Some(positions) = equipment.module_positions {
                properties.insert(
                    "module_positions".into(),
                    sourced(json!(positions), &["/facts/module_positions"]),
                );
            } else {
                properties.insert(
                    "equipment_role".into(),
                    sourced(json!(equipment.role), &["/rack_equipment/role"]),
                );
            }
            properties.insert("rack_id".into(), known(json!(equipment.rack_path)));
            properties.insert(
                "height_u".into(),
                sourced(json!(equipment.height_u), &["/facts/rack_units"]),
            );
            properties.insert(
                "hierarchy_ancestry".into(),
                facts
                    .hierarchy_ancestry(&equipment.path, evidence)
                    .unwrap_or_else(unknown),
            );
            properties.insert(
                "start_u".into(),
                facts
                    .rack_start_u(&equipment.path)
                    .map(|start| known(json!(start)))
                    .unwrap_or_else(unknown),
            );
            properties.insert(
                "part".into(),
                equipment
                    .part
                    .as_ref()
                    .map(|p| sourced(json!(p), &["/part_number", "/part_model", "/part"]))
                    .unwrap_or_else(unknown),
            );
        }
        EntityRecord::Rack(rack) => {
            properties.insert("node_kind".into(), sourced(json!("rack"), &["/kind"]));
            properties.insert(
                "hierarchy_ancestry".into(),
                facts
                    .hierarchy_ancestry(&rack.id, evidence)
                    .unwrap_or_else(unknown),
            );
            properties.insert(
                "row".into(),
                rack.row
                    .as_ref()
                    .map(|row| known(json!(row)))
                    .unwrap_or_else(unknown),
            );
            properties.insert(
                "position".into(),
                rack.position
                    .map(|position| known(json!(position)))
                    .unwrap_or_else(unknown),
            );
            // A rack_type names a specification only when one exists; a
            // template label is never presented as a specification fact.
            let specification = facts.specification(&rack.rack_type);
            let id = specification.map(|_| rack.rack_type.as_str());
            properties.extend(specification_properties(id, specification));
        }
        EntityRecord::PanelPort { .. } => {
            properties.insert("capacity_bytes_per_second".into(), unknown());
        }
        EntityRecord::FabricPort { device, port, .. } => {
            // The port's terminal in the owner's specification; without an
            // exact terminal, any terminal stand-in covers the port.
            let port_spec = device
                .hardware_facts
                .as_ref()
                .and_then(|_| facts.bound_specification(&device.path));
            let terminal = port_spec
                .and_then(|spec| spec["terminals"].as_array())
                .and_then(|terminals| {
                    let local = port
                        .path
                        .strip_prefix(device.path.as_str())
                        .and_then(|rest| rest.strip_prefix('/'))?;
                    terminals.iter().position(|terminal| {
                        terminal["id"]
                            .as_str()
                            .is_some_and(|id| fabric_design::identity::escape(id) == local)
                    })
                });
            let pointer = |field: &str| match terminal {
                Some(i) => format!("/terminals/{i}/{field}"),
                None => "/terminals".to_owned(),
            };
            let (index, direction) = (pointer("logical_index"), pointer("topology_direction"));
            properties.insert("port_index".into(), sourced(json!(port.index), &[&index]));
            properties.insert(
                "direction_hint".into(),
                sourced(json!(port.direction), &[&direction]),
            );
            properties.insert("capacity_bytes_per_second".into(), unknown());
            // The terminal's connector and modes, as its specification states them
            // (RT-ARCH-740, RT-ARCH-744): open identifiers, never an enum of the contract.
            let (connector, modes) = terminal_connector_and_modes(port_spec, terminal);
            properties.insert(
                "connector".into(),
                connector
                    .map(|c| sourced(json!(c), &[&pointer("connector")]))
                    .unwrap_or_else(unknown),
            );
            properties.insert(
                "modes".into(),
                modes
                    .map(|m| sourced(json!(m), &[&pointer("modes"), "/modes"]))
                    .unwrap_or_else(unknown),
            );
            // The vendor's faceplate label, only where the specification numbers the
            // port (RT-ARCH-813); never inferred from the port name.
            properties.insert(
                "faceplate_label".into(),
                facts
                    .faceplate_label(&port.path)
                    .map(|label| sourced(json!(label), &["/faceplate_numbering"]))
                    .unwrap_or_else(unknown),
            );
        }
        EntityRecord::InternalComponent {
            instance,
            component,
        } => {
            // Spec-derived facts follow the component's stand-ins; an
            // inferred PCIe link comes from the terminal modes.
            let specification = component.specification_id.as_ref().and_then(|_| {
                facts.bound_specification(&fabric_model::internal_graph::component_path(
                    &instance.owner_path,
                    &component.id,
                ))
            });
            let pcie_source = |field: &'static str| -> &'static str {
                match specification.and_then(|spec| spec.get("pcie")) {
                    Some(_) if field == "generation" => "/pcie/generation",
                    Some(_) => "/pcie/lanes",
                    None => "/terminals",
                }
            };
            properties.insert(
                "component_kind".into(),
                sourced(json!(component.kind), &["/kind", "/internal_link"]),
            );
            properties.insert(
                "parent_component".into(),
                component
                    .parent_component
                    .as_ref()
                    .map(|parent| known(json!(parent)))
                    .unwrap_or_else(unknown),
            );
            properties.extend(specification_properties(
                component.specification_id.as_deref(),
                specification,
            ));
            // Board facts (RT-ARCH-812) appear only where authored, so a part without
            // them answers exactly as before.
            if let Some(footprint) = specification
                .and_then(|spec| spec.pointer("/package/footprint"))
                .and_then(Value::as_str)
            {
                properties.insert(
                    "footprint".into(),
                    sourced(json!(footprint), &["/package/footprint"]),
                );
            }
            if let Some(placement) = &component.placement {
                let mm = |nm: i64| {
                    let mut property = known(json!(fabric_model::length::format_signed(
                        nm,
                        fabric_model::LengthUnit::Millimeters
                    )));
                    property["unit"] = json!("mm");
                    property
                };
                properties.insert("placement_x_mm".into(), mm(placement.x_nm));
                properties.insert("placement_y_mm".into(), mm(placement.y_nm));
                let mut rotation = known(json!(
                    fabric_model::internal_topology::format_micro_degrees(placement.rotation_udeg)
                ));
                rotation["unit"] = json!("deg");
                properties.insert("placement_rotation_deg".into(), rotation);
                properties.insert(
                    "placement_side".into(),
                    known(json!(placement.side.as_str())),
                );
            }
            // Configured execution identity exists only for exact GPU
            // components; it is unknown unless explicitly authored.
            if matches!(
                component.kind,
                fabric_model::internal_topology::ComponentKind::Gpu
                    | fabric_model::internal_topology::ComponentKind::GpuPackage
            ) {
                properties.insert(
                    "configured_cuda_ordinal".into(),
                    component
                        .configured_cuda_ordinal
                        .map(|ordinal| sourced(json!(ordinal), &["/facts/cuda_ordinal"]))
                        .unwrap_or_else(unknown),
                );
            }
            properties.insert(
                "core_count".into(),
                component
                    .core_count
                    .map(|count| {
                        let mut property = sourced(json!(count), &["/facts/core_count"]);
                        property["unit"] = json!("count");
                        property
                    })
                    .unwrap_or_else(unknown),
            );
            properties.insert(
                "logical_forwarding".into(),
                component
                    .forwarding
                    .map(|forwarding| sourced(json!(forwarding), &["/forwarding"]))
                    .unwrap_or_else(unknown),
            );
            properties.insert(
                "capacity_bytes".into(),
                component
                    .capacity_bytes
                    .map(|bytes| {
                        let mut property = sourced(json!(bytes.to_string()), &["/facts/capacity"]);
                        property["unit"] = json!("bytes");
                        property
                    })
                    .unwrap_or_else(unknown),
            );
            properties.insert("capacity_bytes_per_second".into(), unknown());
            properties.insert(
                "pcie_generation".into(),
                component
                    .pcie
                    .as_ref()
                    .and_then(|p| p.generation)
                    .map(|v| sourced(json!(v), &[pcie_source("generation")]))
                    .unwrap_or_else(unknown),
            );
            properties.insert(
                "pcie_lanes".into(),
                component
                    .pcie
                    .as_ref()
                    .and_then(|p| p.lanes)
                    .map(|v| sourced(json!(v), &[pcie_source("lanes")]))
                    .unwrap_or_else(unknown),
            );
            let mut membership = None;
            if let Some(numa) = &instance.topology.configured_numa {
                if !numa.caches.is_empty() {
                    cache_properties(
                        &mut properties,
                        &numa.caches,
                        &component.id,
                        facts.stand_ins(&instance.owner_path),
                        cancel,
                    )?;
                }
                for domain in &numa.domains {
                    checkpoint(cancel)?;
                    for member in domain
                        .cpu_components
                        .iter()
                        .chain(&domain.memory_components)
                        .chain(&domain.device_components)
                    {
                        checkpoint(cancel)?;
                        if member == &component.id {
                            membership = Some(domain);
                            break;
                        }
                    }
                    if membership.is_some() {
                        break;
                    }
                }
            }
            // The instance source selector includes the configured grouping.
            // Open v1 properties preserve the frozen entity/relation variants.
            properties.insert(
                "configured_numa_domain_id".into(),
                membership
                    .map(|d| known(json!(d.id)))
                    .unwrap_or_else(unknown),
            );
            properties.insert(
                "configured_numa_socket_id".into(),
                membership
                    .map(|d| known(json!(d.socket_id)))
                    .unwrap_or_else(unknown),
            );
        }
        EntityRecord::InternalPort {
            instance,
            component,
            port,
        } => {
            properties.insert("capacity_bytes_per_second".into(), unknown());
            let port_spec = component.specification_id.as_ref().and_then(|_| {
                facts.bound_specification(&fabric_model::internal_graph::component_path(
                    &instance.owner_path,
                    &component.id,
                ))
            });
            let terminal = port_spec
                .and_then(|spec| spec["terminals"].as_array())
                .and_then(|terminals| {
                    terminals.iter().position(|terminal| {
                        terminal["id"].as_str().is_some_and(|id| {
                            id == port || fabric_design::identity::escape(id) == port
                        })
                    })
                });
            let pointer = |field: &str| match terminal {
                Some(i) => format!("/terminals/{i}/{field}"),
                None => "/terminals".to_owned(),
            };
            let (connector, modes) = terminal_connector_and_modes(port_spec, terminal);
            properties.insert(
                "connector".into(),
                connector
                    .map(|c| sourced(json!(c), &[&pointer("connector")]))
                    .unwrap_or_else(unknown),
            );
            properties.insert(
                "modes".into(),
                modes
                    .map(|m| sourced(json!(m), &[&pointer("modes"), "/modes"]))
                    .unwrap_or_else(unknown),
            );
            if component.no_connect.iter().any(|declared| declared == port) {
                properties.insert("no_connect".into(), known(json!(true)));
            }
        }
        EntityRecord::Cable(cable) => {
            // RT-ARCH-794: an authored unknown length is reported unknown
            // with the authored reason, never as a value.
            let length = match cable.length_m {
                Some(length_m) => {
                    let mut length = sourced(json!(length_m), &["/facts/length"]);
                    length["unit"] = json!("m");
                    length
                }
                None => {
                    let detail = facts.cable_length_unknown(&cable.mate_key);
                    let mut length = unknown();
                    if let Some(detail) = detail {
                        length["detail"] = json!(detail);
                    }
                    length
                }
            };
            properties.insert("length_m".into(), length);
            properties.insert(
                "medium".into(),
                sourced(json!(cable.medium), &["/cable/medium"]),
            );
            // The connector of each end, by the cable's own end (RT-ARCH-974).
            for (name, end) in [
                ("connector_a", &cable.connector_a),
                ("connector_b", &cable.connector_b),
            ] {
                properties.insert(
                    name.into(),
                    facts
                        .connector_type(end)
                        .map(|connector_type| {
                            sourced(json!(connector_type), &["/terminals/*/connector"])
                        })
                        .unwrap_or_else(unknown),
                );
            }
            properties.insert(
                "strand_count".into(),
                sourced(
                    json!(cable.strand_count),
                    &[
                        "/terminals/*/connector",
                        "/cable/positions",
                        "/cable/fiber_strands",
                    ],
                ),
            );
        }
        EntityRecord::CableAssembly(assembly) => {
            // Absent stock length is unknown, never derived from geometry.
            let length = match assembly.length_nm {
                Some(stock) => {
                    let mut length = sourced(json!(stock.meters()), &["/facts/length"]);
                    length["unit"] = json!("m");
                    length
                }
                None => unknown(),
            };
            properties.insert("length_m".into(), length);
            properties.insert(
                "medium".into(),
                sourced(json!(assembly.medium), &["/cable/medium"]),
            );
            properties.insert(
                "assembly_terminals".into(),
                // The terminal count: only a stand-in for the whole
                // terminal list (or component) covers it, not one on a
                // terminal's connector.
                sourced_property(
                    json!(assembly.terminals.len()),
                    stand_ins
                        .iter()
                        .filter(|fact| encloses(&fact.fact, "/terminals"))
                        .max_by_key(|fact| fact.fact.len()),
                ),
            );
        }
        EntityRecord::ReachabilityDomain { members, .. } => {
            properties.insert("member_count".into(), known(json!(members.len())));
        }
        EntityRecord::ServiceResource { instance, resource } => {
            // An internal resource's capacity is authored at
            // /service_resources/{i}/capacity of its owner's specification,
            // in the order the owner's resources are lowered; its owner's
            // stand-ins decide whether that value is known. A fabric
            // resource's owner (a datacenter component) is not recorded
            // in the model, so it is reported as modeled (RT-ARCH-784).
            let fact = instance.and_then(|instance| {
                let index = instance
                    .topology
                    .resources
                    .iter()
                    .position(|item| std::ptr::eq(item, resource))?;
                let stand_ins = facts.stand_ins(&instance.owner_path);
                covering(
                    stand_ins,
                    &[format!("/service_resources/{index}/capacity").as_str()],
                )
            });
            let capacity = match resource.capacity_bytes_per_second {
                Some(value) => {
                    let mut p = sourced_property(json!(value.to_string()), fact);
                    p["unit"] = json!("bytes_per_second");
                    p
                }
                None => unknown(),
            };
            properties.insert("capacity_bytes_per_second".into(), capacity);
        }
    }
    Ok(properties)
}

fn terminal_connector_and_modes(
    specification: Option<&Value>,
    terminal: Option<usize>,
) -> (Option<String>, Option<Vec<Value>>) {
    let Some((spec, terminal)) = specification.zip(terminal) else {
        return (None, None);
    };
    let terminal = &spec["terminals"][terminal];
    let connector = terminal["connector"].as_str().map(str::to_owned);
    let modes: Vec<Value> = terminal["modes"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|name| {
            let protocol = spec["modes"]
                .as_array()?
                .iter()
                .find(|mode| mode["id"] == name)?["protocol"]
                .as_str()?;
            Some(json!({"name": name, "protocol": protocol}))
        })
        .collect();
    (connector, (!modes.is_empty()).then_some(modes))
}

#[cfg(test)]
mod stand_in_tests {
    use super::covers;

    #[test]
    fn stand_in_pointer_coverage() {
        assert!(covers("", "/kind"));
        assert!(covers("", "/terminals/3/logical_index"));
        assert!(covers("/facts", "/facts/rack_units"));
        assert!(covers("/facts/rack_units/value", "/facts/rack_units"));
        assert!(covers("/facts/rack_units", "/facts/rack_units"));
        assert!(!covers("/facts/rack", "/facts/rack_units"));
        assert!(!covers(
            "/terminals/0/connector",
            "/terminals/0/topology_direction"
        ));
        assert!(!covers("/terminals/1", "/terminals/10/logical_index"));
        assert!(super::encloses("", "/terminals"));
        assert!(super::encloses("/terminals", "/terminals"));
        assert!(!super::encloses("/terminals/0/connector", "/terminals"));
    }
}
