//! Locate the native record for inspection without expanding the model.
use crate::{
    entities::EntityRecord,
    generated::{
        RtCommonPanelPortBank, RtEntityEntityDetail, RtEntityEntityProperties, RtEntityRef,
        RtEntityRefBank, RtEntityRefScope,
    },
    projection::{inspection_properties, InspectionFacts},
    service::Cancellation,
    term_session::{TermSession, TermSessionError},
};
use fabric_engine::scoped_records::CableRecord;
use fabric_model::{
    connector_id::ConnectorId,
    materialized::MaterializedView,
    normalized::{absolutize_str, RowKey, Table},
    FabricDef,
};
use serde_json::{json, Value};

fn unknown() -> TermSessionError {
    crate::query_facade::QueryError::Projection(crate::projection::ProjectionError::UnknownEntity)
        .into()
}

struct ScopedFacts<'a> {
    session: &'a TermSession,
    view: &'a MaterializedView,
    fabric: &'a FabricDef,
    cable: Option<&'a CableRecord>,
}

impl InspectionFacts for ScopedFacts<'_> {
    fn specification(&self, id: &str) -> Option<&Value> {
        self.session.machine.specifications().get(id)
    }

    fn bound_specification(&self, path: &str) -> Option<&Value> {
        self.session.machine.bound_specification(path)
    }

    fn hierarchy_ancestry(&self, path: &str, evidence: &mut Vec<Value>) -> Option<Value> {
        let mut current = Some(path);
        let mut rows = Vec::new();
        let mut refs = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        while let Some(path) = current {
            if !seen.insert(path) {
                return None;
            }
            let row = self
                .fabric
                .graph_hierarchy
                .iter()
                .find(|row| row.path == path)?;
            rows.push(json!({"path":row.path,"parent_path":row.parent_path,"kind":row.kind}));
            refs.push(self.hierarchy_source(path)?);
            current = row.parent_path.as_deref();
        }
        evidence.push(json!({"category":"modeled","source_refs":refs}));
        Some(json!({"state":"known","value":rows,"evidence_index":evidence.len()-1}))
    }

    fn rack_start_u(&self, path: &str) -> Option<u32> {
        self.view
            .device_rack_placements
            .get(path)
            .map(|placement| placement.start_u)
    }

    fn faceplate_label(&self, path: &str) -> Option<&str> {
        self.view.faceplate_labels.get(path).map(String::as_str)
    }

    fn cable_length_unknown(&self, id: &str) -> Option<&str> {
        self.cable
            .filter(|record| record.cable.mate_key == id)?
            .cable
            .length_unknown
            .as_deref()
    }

    fn connector_type(&self, id: &ConnectorId) -> Option<&str> {
        self.cable?
            .routes
            .connectors
            .iter()
            .find(|connector| &connector.id == id)
            .map(|connector| connector.connector_type.as_str())
    }

    fn stand_ins(&self, path: &str) -> &[fabric_model::StandInFact] {
        self.fabric
            .component_stand_ins
            .get(path)
            .map(Vec::as_slice)
            .unwrap_or_default()
    }
}

impl ScopedFacts<'_> {
    fn hierarchy_source(&self, path: &str) -> Option<Value> {
        let table = Table::GraphHierarchy;
        let model = self.session.machine.records().model();
        let rows = &model.rows;
        for (address, term) in self.session.levels(path) {
            let start = RowKey {
                term,
                table,
                key: String::new(),
            };
            for (key, row) in rows
                .range(start..)
                .take_while(|(key, _)| key.term == term && key.table == table)
            {
                if row["path"]
                    .as_str()
                    .is_some_and(|local| absolutize_str(local, &address) == path)
                {
                    return self.session.row_ref(table.name(), &key.key, &address).ok();
                }
            }
        }
        if fabric_engine::build::rack_hierarchy::RackHierarchy::from_model(model)
            .ok()??
            .node(path)
            .ok()?
            .is_some()
        {
            return self.session.row_ref(Table::Nets.name(), "", path).ok();
        }
        None
    }
}

fn part_record<'a>(
    view: &'a MaterializedView,
    entity: &'a RtEntityRef,
) -> Option<EntityRecord<'a>> {
    let topology = || view.internal_topology.as_ref();
    Some(match entity {
        RtEntityRef::Device { path } => {
            EntityRecord::Device(view.devices.iter().find(|r| r.path == path.as_str())?)
        }
        RtEntityRef::FabricPort {
            device_path,
            bank,
            path,
        } => {
            let device = view
                .devices
                .iter()
                .find(|r| r.path == device_path.as_str())?;
            let ports = match bank {
                RtEntityRefBank::Ports => &device.ports,
                RtEntityRefBank::NvlinkPorts => &device.nvlink_ports,
            };
            EntityRecord::FabricPort {
                device,
                bank: *bank,
                port: ports.iter().find(|r| r.path == path.as_str())?,
            }
        }
        RtEntityRef::Panel { path } => {
            EntityRecord::Panel(view.panels.iter().find(|r| r.id == path.as_str())?)
        }
        RtEntityRef::PanelPort {
            panel_path,
            bank,
            path,
        } => {
            let panel = view.panels.iter().find(|r| r.id == panel_path.as_str())?;
            let ports = match bank {
                RtCommonPanelPortBank::Front => &panel.ports_front,
                RtCommonPanelPortBank::Back => &panel.ports_back,
            };
            let path = ports.iter().find(|r| r.as_str() == path.as_str())?;
            EntityRecord::PanelPort {
                panel,
                bank: *bank,
                path,
            }
        }
        RtEntityRef::Rack { path } => {
            EntityRecord::Rack(view.racks.iter().find(|r| r.id == path.as_str())?)
        }
        RtEntityRef::RackEquipment { path } => EntityRecord::RackEquipment(
            view.rack_equipment
                .iter()
                .find(|r| r.path == path.as_str())?,
        ),
        RtEntityRef::InternalPort {
            owner_path,
            component_id,
            ..
        }
        | RtEntityRef::InternalComponent {
            owner_path,
            component_id,
        } => {
            let instance = topology()?
                .instances
                .iter()
                .find(|r| r.owner_path == owner_path.as_str())?;
            let component = instance
                .topology
                .components
                .iter()
                .find(|r| r.id == component_id.as_str())?;
            match entity {
                RtEntityRef::InternalPort { port, .. } => {
                    let port = component
                        .ports
                        .iter()
                        .find(|r| r.as_str() == port.as_str())?;
                    EntityRecord::InternalPort {
                        instance,
                        component,
                        port,
                    }
                }
                _ => EntityRecord::InternalComponent {
                    instance,
                    component,
                },
            }
        }
        RtEntityRef::ServiceResource { id, scope } => {
            let instance = match scope {
                RtEntityRefScope::Fabric => None,
                RtEntityRefScope::Internal(owner) => Some(
                    topology()?
                        .instances
                        .iter()
                        .find(|r| r.owner_path == owner.as_str())?,
                ),
            };
            let resources = match instance {
                Some(instance) => &instance.topology.resources,
                None => &topology()?.fabric.resources,
            };
            EntityRecord::ServiceResource {
                instance,
                resource: resources.iter().find(|r| r.id == id.as_str())?,
            }
        }
        _ => return None,
    })
}

fn producer_origin(
    session: &TermSession,
    entity: &RtEntityRef,
    evidence: &mut Vec<Value>,
) -> Result<Option<Value>, TermSessionError> {
    let path = match entity {
        RtEntityRef::Device { path } => path.as_str().to_owned(),
        RtEntityRef::FabricPort { device_path, .. } => device_path.as_str().to_owned(),
        RtEntityRef::Cable { id } => id.as_str().to_owned(),
        RtEntityRef::InternalComponent {
            owner_path,
            component_id,
        }
        | RtEntityRef::InternalPort {
            owner_path,
            component_id,
            ..
        } => {
            let path = fabric_model::internal_graph::component_path(
                owner_path.as_str(),
                component_id.as_str(),
            );
            if path == owner_path.as_str() {
                return Ok(None);
            }
            path
        }
        _ => return Ok(None),
    };
    let origin = session
        .machine
        .records()
        .origin_at(&path)
        .map_err(|error| TermSessionError::Unsupported(format!("{error:#}")))?;
    let Some(origin) = origin else {
        return Ok(None);
    };
    let document = session.row_ref("source", &origin.document.path, "")?;
    let cell = session.row_ref("cell", &origin.cell.to_string(), &origin.owner)?;
    evidence.push(json!({
        "category":"derived","method":"computwin.native-materialization.v1",
        "source_refs":[document,cell],
    }));
    let mut value = json!({
        "attribution":"producer","document":origin.document,"evidence_index":evidence.len()-1,
    });
    if let Some(span) = origin.span {
        value["span"] = serde_json::to_value(span)?;
    }
    Ok(Some(value))
}

pub(crate) fn detail(
    session: &TermSession,
    requested: &RtEntityRef,
    cancel: &Cancellation,
) -> Result<RtEntityEntityDetail, TermSessionError> {
    Ok(serde_json::from_value(detail_for(
        session, requested, cancel, true,
    )?)?)
}

pub(crate) fn summary_with_properties(
    session: &TermSession,
    mut summary: Value,
    names: Option<&[&str]>,
    cancel: &Cancellation,
) -> Result<Value, TermSessionError> {
    let entity = serde_json::from_value(summary["entity"].clone())?;
    let mut detail = if matches!(entity, RtEntityRef::ReachabilityDomain { .. }) {
        json!({
            "properties":{"member_count":{
                "state":"known","value":summary["member_count"],"evidence_index":0,
            }},
            "evidence":[{"category":"modeled","source_refs":summary["source_refs"]}],
        })
    } else {
        detail_for(session, &entity, cancel, false)?
    };
    let properties: RtEntityEntityProperties = serde_json::from_value(detail["properties"].take())?;
    detail["properties"] = serde_json::to_value(properties)?;
    crate::projection::retain_summary_properties(&mut summary, &detail, names);
    Ok(summary)
}

fn detail_for(
    session: &TermSession,
    requested: &RtEntityRef,
    cancel: &Cancellation,
    include_incidence: bool,
) -> Result<Value, TermSessionError> {
    if let RtEntityRef::ReachabilityDomain { name } = requested {
        let model = session.machine.records().model();
        let options = session.reply_options();
        let max_members = options
            .resource_policy
            .allowance(options.max_bytes / 3)
            .unwrap_or(usize::MAX);
        let (domain, members) =
            fabric_engine::build::domains::inspect_domain(model, model, name.as_str(), max_members)
                .map_err(|error| TermSessionError::Unsupported(format!("{error:#}")))?
                .ok_or_else(|| unknown())?;
        let source = session.row_ref("domain_decls", &domain.row_key, &domain.address)?;
        return Ok(json!({
            "entity":requested,"label":domain.name,
            "properties":{"member_count":{"state":"known","value":members.len(),"evidence_index":0}},
            "evidence":[{"category":"modeled","source_refs":[source]}],
            "related_counts":{"relations":0},"members":members,
        }));
    }
    let (located, entity, label) = session.locate_entity(requested)?.ok_or_else(unknown)?;
    let view = session.machine.view_at(&located.owner)?;
    // The entity's rows can belong to a parent term, even when its path is
    // itself a child placement address (for example, a root-owned switch).
    let fabric = session.machine.fabric_at(&located.owner)?;
    let (assembly, cable) = match requested {
        RtEntityRef::Cable { id } => {
            let records = session.machine.records();
            let native = |error| TermSessionError::Unsupported(format!("cable {id:?}: {error:#}"));
            let assembly = records.cable_assembly(id).map_err(native)?;
            let cable = if assembly.is_none() {
                Some(
                    records
                        .cable_record(id, crate::resolve::MATERIALIZATION)
                        .map_err(native)?,
                )
            } else {
                None
            };
            (assembly, cable)
        }
        _ => (None, None),
    };
    let record = match (&assembly, &cable) {
        (Some(assembly), _) => EntityRecord::CableAssembly(&assembly.assembly),
        (_, Some(cable)) => EntityRecord::Cable(&cable.cable),
        _ => part_record(&view, requested).ok_or_else(|| unknown())?,
    };
    let facts = ScopedFacts {
        session,
        view: &view,
        fabric: &fabric,
        cable: cable.as_ref(),
    };
    let stand_ins = match &record {
        EntityRecord::FabricPort { device, .. } => facts.stand_ins(&device.path),
        EntityRecord::InternalPort { .. }
        | EntityRecord::PanelPort { .. }
        | EntityRecord::ServiceResource { .. } => &[],
        _ => facts.stand_ins(&located.key),
    };
    let mut evidence = vec![json!({
        "category":"derived","method":"computwin.native-materialization.v1",
        "source_refs":[session.source_ref(&located)?],
    })];
    let properties = inspection_properties(record, &facts, stand_ins, &mut evidence, cancel)
        .map_err(crate::query_facade::QueryError::Projection)?;
    let mut detail = json!({
        "entity":entity,"label":label,"properties":properties,"evidence":evidence,
    });
    if include_incidence {
        crate::projection::add_component_disclosures(&fabric, requested, &mut detail);
        let origin = producer_origin(session, requested, &mut evidence)?;
        detail["related_counts"] = json!({"relations":session.relation_count_inner(requested)?});
        if let Some(origin) = origin {
            detail["producer_origin"] = origin;
            detail["evidence"] = json!(evidence);
        }
    }
    Ok(detail)
}
