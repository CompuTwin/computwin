//! Relations and `connections` served from a sealed term model (RT-ARCH-1040).
//!
//! The flat session builds every relation once over the whole design and keeps an adjacency by
//! entity. A term session builds only the relations incident on the entity asked about, each by
//! the flat builder over a local port map, from the rows of the terms on the entity's cell chain
//! (and the cables that end on it). Work is per term, run and context, never per placement.
//!
//! Incidence is decided by the contract predicate the flat index uses
//! ([`crate::contract_semantics::incident`]), so a relation is served for exactly the entities
//! the flat session serves it for. Relations come in natural order
//! ([`crate::identity_order::compare_relations`]).

use crate::{
    connections::touches_fabric_port,
    contract_semantics::{canonical, identity, incident, relation_identity},
    generated::{
        RtConnectionsRequest, RtConnectionsRequestDirection, RtEntityRef, RtEntityRefScope,
    },
    identity_order::compare_relations,
    pagination::{EncodedReply, PageError, PageOperation, PageRequest, WalkRow},
    service::Cancellation,
    term_machine::{EntityKind, Located},
    term_session::{TermSession, TermSessionError},
};
use serde_json::{json, Value};

/// One relation incident on an entity: its facts (no evidence) and the sealed rows it cites.
struct Relation {
    key: String,
    facts: Value,
    refs: Vec<Value>,
}

impl Relation {
    fn new(facts: Value, refs: Vec<Value>) -> Self {
        Self {
            key: canonical(&relation_identity(&facts)),
            facts,
            refs,
        }
    }

    fn write_evidence(&self, item: &mut Value) {
        item["evidence"] = json!({
            "category": "derived",
            "method": "computwin.native-materialization.v1",
            "source_refs": self.refs,
        });
    }
}

/// The kind and machine key an entity reference names, `None` for a kind the term machine does
/// not hold (a reachability domain).
pub(crate) fn machine_key(entity: &RtEntityRef) -> Option<(EntityKind, String)> {
    Some(match entity {
        RtEntityRef::Device { path } => (EntityKind::Device, path.to_string()),
        RtEntityRef::Panel { path } => (EntityKind::Panel, path.to_string()),
        RtEntityRef::Rack { path } => (EntityKind::Rack, path.to_string()),
        RtEntityRef::RackEquipment { path } => (EntityKind::RackEquipment, path.to_string()),
        RtEntityRef::FabricPort { path, .. } => (EntityKind::FabricPort, path.to_string()),
        RtEntityRef::PanelPort { path, .. } => (EntityKind::PanelPort, path.to_string()),
        RtEntityRef::Cable { id } => (EntityKind::Cable, id.to_string()),
        RtEntityRef::InternalComponent {
            owner_path,
            component_id,
        } => (
            EntityKind::InternalComponent,
            fabric_model::internal_graph::component_path(owner_path, component_id),
        ),
        RtEntityRef::InternalPort {
            owner_path,
            component_id,
            port,
        } => (
            EntityKind::InternalPort,
            format!(
                "{}/{}",
                fabric_model::internal_graph::component_path(owner_path, component_id),
                fabric_design::identity::escape(port)
            ),
        ),
        RtEntityRef::ServiceResource { id, scope } => (
            EntityKind::ServiceResource,
            match scope {
                RtEntityRefScope::Internal(owner) => format!(
                    "{}/{}",
                    owner.as_str(),
                    fabric_model::identifier_escape::escape(id.as_str())
                ),
                RtEntityRefScope::Fabric => id.to_string(),
            },
        ),
        RtEntityRef::ReachabilityDomain { .. } => return None,
    })
}

impl TermSession {
    /// Resolve a keyed reference only if its full identity agrees with the stored entity.
    pub(crate) fn locate_entity(
        &self,
        requested: &RtEntityRef,
    ) -> Result<Option<(Located, Value, String)>, TermSessionError> {
        let Some((kind, key)) = machine_key(requested) else {
            return Ok(None);
        };
        let Some(located) = self.machine.locate(kind, &key)? else {
            return Ok(None);
        };
        let (entity, label) = self.identity(&located)?;
        Ok(
            (identity(&entity) == identity(&serde_json::to_value(requested)?))
                .then_some((located, entity, label)),
        )
    }

    /// The entity must exist: an unknown one fails in the flat words.
    pub(crate) fn require_entity(&self, entity: &RtEntityRef) -> Result<(), TermSessionError> {
        let exists = match entity {
            RtEntityRef::ReachabilityDomain { name } => {
                let model = self.machine.records().model();
                fabric_engine::build::domains::lookup_domain(model, model, name.as_str())
                    .map_err(|error| TermSessionError::Unsupported(format!("{error:#}")))?
                    .is_some()
            }
            _ => self.locate_entity(entity)?.is_some(),
        };
        if exists {
            return Ok(());
        }
        Err(TermSessionError::Query(
            crate::query_facade::QueryError::Connection(
                crate::connections::ConnectionIndexError::UnknownEntity(
                    crate::entities::entity_key(entity),
                ),
            ),
        ))
    }

    /// The cables (cell paths) that end on `entity`, found from its terminal nets.
    fn cables_ending_on(&self, entity: &RtEntityRef) -> Result<Vec<String>, TermSessionError> {
        let mut cables: Vec<String> = match entity {
            RtEntityRef::Cable { id } => vec![id.to_string()],
            RtEntityRef::FabricPort { path, .. } | RtEntityRef::PanelPort { path, .. } => {
                self.machine.cables_at_port(path)?
            }
            RtEntityRef::InternalPort { .. } => {
                let (_, path) = machine_key(entity).expect("an internal port has a key");
                self.machine.cables_at_port(&path)?
            }
            RtEntityRef::InternalComponent { .. } => {
                let (_, path) = machine_key(entity).expect("an internal component has a key");
                self.machine
                    .cables_at_ports_under(&path)?
                    .into_values()
                    .flatten()
                    .collect()
            }
            RtEntityRef::Panel { path } | RtEntityRef::Device { path } => self
                .machine
                .cables_at_ports_under(path)?
                .into_values()
                .flatten()
                .collect(),
            _ => Vec::new(),
        };
        let mut seen = std::collections::BTreeSet::new();
        cables.retain(|cable| seen.insert(cable.clone()));
        Ok(cables)
    }

    /// Every relation that may be incident on `entity`, each once.
    fn candidates(&self, entity: &RtEntityRef) -> Result<Vec<Relation>, TermSessionError> {
        self.live()?;
        self.require_entity(entity)?;
        let mut found: Vec<Relation> = Vec::new();
        for cable in self.cables_ending_on(entity)? {
            let facts = self.cable_relation_inner(&cable)?;
            let refs = match self.machine.locate(EntityKind::Cable, &cable)? {
                Some(located) => vec![self.source_ref(&located)?],
                None => Vec::new(),
            };
            found.push(Relation::new(facts, refs));
        }
        self.fabric_candidates(entity, &mut found)?;
        self.internal_candidates(entity, &mut found)?;
        Ok(found)
    }

    /// The relations incident on `entity` in either direction, as the flat session serves them
    /// (facts only, no evidence), in natural order.
    pub fn relations_of(&self, entity: &RtEntityRef) -> Result<Vec<Value>, TermSessionError> {
        self.with_freshness(Cancellation::default(), |_| self.relations_of_inner(entity))
    }

    fn relations_of_inner(&self, entity: &RtEntityRef) -> Result<Vec<Value>, TermSessionError> {
        Ok(self
            .incident_relations(entity, RtConnectionsRequestDirection::Both, false)?
            .into_iter()
            .map(|relation| relation.facts)
            .collect())
    }

    /// How many relations are incident on `entity` (inspect's `related_counts.relations`).
    pub fn relation_count(&self, entity: &RtEntityRef) -> Result<usize, TermSessionError> {
        self.with_freshness(Cancellation::default(), |_| {
            self.relation_count_inner(entity)
        })
    }

    pub(crate) fn relation_count_inner(
        &self,
        entity: &RtEntityRef,
    ) -> Result<usize, TermSessionError> {
        if matches!(entity, RtEntityRef::ReachabilityDomain { .. }) {
            return Ok(0);
        }
        Ok(self
            .incident_relations(entity, RtConnectionsRequestDirection::Both, false)?
            .len())
    }

    fn incident_relations(
        &self,
        entity: &RtEntityRef,
        direction: RtConnectionsRequestDirection,
        fabric_only: bool,
    ) -> Result<Vec<Relation>, TermSessionError> {
        let subject = serde_json::to_value(entity)?;
        let word = match direction {
            RtConnectionsRequestDirection::Incoming => "incoming",
            RtConnectionsRequestDirection::Outgoing => "outgoing",
            RtConnectionsRequestDirection::Both => "both",
        };
        let device = match entity {
            RtEntityRef::Device { path } if fabric_only => Some(path.to_string()),
            _ => None,
        };
        let mut relations: Vec<Relation> = self
            .candidates(entity)?
            .into_iter()
            .filter(|relation| incident(&relation.facts, &subject, word))
            .filter(|relation| {
                device
                    .as_deref()
                    .map_or(true, |device| touches_fabric_port(&relation.facts, device))
            })
            .collect();
        relations.sort_by(|a, b| compare_relations(&a.key, &b.key));
        relations.dedup_by(|a, b| a.key == b.key);
        Ok(relations)
    }

    /// Page the relations incident on one entity, as the flat session's `connections`.
    pub fn list_connections(
        &self,
        request: &RtConnectionsRequest,
        cancel: Cancellation,
    ) -> Result<EncodedReply, TermSessionError> {
        self.query_in_snapshot(&request.snapshot, cancel, |cancel| {
            self.list_connections_inner(request, cancel)
        })
    }

    pub(crate) fn list_connections_inner(
        &self,
        request: &RtConnectionsRequest,
        cancel: Cancellation,
    ) -> Result<EncodedReply, TermSessionError> {
        crate::contract::validate_contract(
            <RtConnectionsRequest as crate::contract::Contract>::SCHEMA,
            &serde_json::to_value(request)?,
            crate::contract::DecodeOptions::default(),
        )?;
        // A device answers with the relations at its fabric ports unless the request asks for its
        // internal ports too (RT-ARCH-808 finding 30).
        let fabric_only = request.include_internal_ports != Some(true);
        let relations = self.incident_relations(&request.entity, request.direction, fabric_only)?;
        let mut metadata = self.metadata(request.context.as_ref())?;
        metadata["entity"] = serde_json::to_value(&request.entity)?;
        let total = relations.len() as u64;
        Ok(self.pager.page_walk(
            PageOperation::Connections,
            PageRequest::Connections(request),
            metadata,
            self.catalog,
            Some(total),
            cancel,
            |resume, want| {
                let start = match resume {
                    Some(bytes) => {
                        let key =
                            std::str::from_utf8(bytes).map_err(|_| PageError::InvalidCursor)?;
                        relations.partition_point(|relation| {
                            compare_relations(&relation.key, key).is_le()
                        })
                    }
                    None => 0,
                };
                Ok(relations[start..]
                    .iter()
                    .take(want)
                    .map(|relation| {
                        let mut item = relation.facts.clone();
                        relation.write_evidence(&mut item);
                        WalkRow {
                            item,
                            resume: relation.key.as_bytes().to_vec(),
                        }
                    })
                    .collect())
            },
        )?)
    }
}

/// The path whose cell chain holds the rows the relations of `entity` come from.
fn anchor(entity: &RtEntityRef) -> Option<&str> {
    match entity {
        RtEntityRef::Device { path }
        | RtEntityRef::Panel { path }
        | RtEntityRef::FabricPort { path, .. }
        | RtEntityRef::PanelPort { path, .. } => Some(path.as_str()),
        RtEntityRef::InternalComponent { owner_path, .. }
        | RtEntityRef::InternalPort { owner_path, .. } => Some(owner_path.as_str()),
        RtEntityRef::ServiceResource {
            scope: RtEntityRefScope::Internal(owner),
            ..
        } => Some(owner.as_str()),
        _ => None,
    }
}

/// Whether `path` is `under` or lies below it.
fn at_or_below(path: &str, under: &str) -> bool {
    path == under
        || path
            .strip_prefix(under)
            .is_some_and(|rest| rest.starts_with('/'))
}

impl TermSession {
    /// The placements on the cell chain to `path`, root first: (address, term).
    pub(crate) fn levels(&self, path: &str) -> Vec<(String, fabric_model::normalized::TermKey)> {
        let records = self.machine.records();
        let (chain, _) = records.chain_of(path);
        let mut levels = vec![(String::new(), records.model().root)];
        let mut address = String::new();
        for link in &chain {
            if !address.is_empty() {
                address.push('/');
            }
            address.push_str(&link.local);
            levels.push((address.clone(), link.term));
        }
        levels
    }

    /// A reference to a sealed row: its table, its key in the owning term and the placement.
    pub(crate) fn row_ref(
        &self,
        table: &str,
        key: &str,
        address: &str,
    ) -> Result<Value, TermSessionError> {
        let source = serde_json::to_value(self.snapshot.source())?;
        Ok(json!({
            "uri": source["uri"],
            "sha256": source["sha256"],
            "selector": {"collection": format!("term.{table}"), "index": key, "path": address},
        }))
    }

    /// The fabric port entity at `path`, or `None` when no device holds it.
    fn fabric_port_entity(&self, path: &str) -> Result<Option<RtEntityRef>, TermSessionError> {
        match self.machine.locate(EntityKind::FabricPort, path)? {
            Some(located) => {
                let (entity, _) = self.identity(&located)?;
                Ok(Some(serde_json::from_value(entity)?))
            }
            None => Ok(None),
        }
    }

    /// Resolve a fabric link endpoint to a device port or to the internal port at
    /// its fabric terminal vertex.
    fn fabric_endpoint(&self, path: &str) -> Result<Option<RtEntityRef>, TermSessionError> {
        for kind in [EntityKind::FabricPort, EntityKind::InternalPort] {
            if let Some(located) = self.machine.locate(kind, path)? {
                let (entity, _) = self.identity(&located)?;
                return Ok(Some(serde_json::from_value(entity)?));
            }
        }
        Ok(None)
    }

    fn fabric_link_relation(
        &self,
        link: &fabric_model::internal_topology::InternalFabricLink,
    ) -> Result<Relation, TermSessionError> {
        let from = self.fabric_endpoint(&link.from_port)?;
        let to = self.fabric_endpoint(&link.to_port)?;
        let ports = std::collections::BTreeMap::from([
            (link.from_port.as_str(), from.as_ref()),
            (link.to_port.as_str(), to.as_ref()),
        ]);
        let facts = crate::connections::fabric_link_facts(link, &ports)
            .map_err(|error| TermSessionError::Unsupported(error.to_string()))?;
        let mut refs = Vec::new();
        for id in &link.segment_cable_ids {
            if let Some(located) = self.machine.locate(EntityKind::Cable, id)? {
                refs.push(self.source_ref(&located)?);
            }
        }
        Ok(Relation::new(facts, refs))
    }

    fn fabric_transit_relation(
        &self,
        transit: &fabric_model::internal_topology::FabricTransit,
        reference: Value,
    ) -> Result<Relation, TermSessionError> {
        let from = self.fabric_endpoint(&transit.from_port)?;
        let to = self.fabric_endpoint(&transit.to_port)?;
        let ports = std::collections::BTreeMap::from([
            (transit.from_port.as_str(), from.as_ref()),
            (transit.to_port.as_str(), to.as_ref()),
        ]);
        let facts = crate::connections::fabric_transit_facts(transit, &ports)
            .map_err(|error| TermSessionError::Unsupported(error.to_string()))?;
        Ok(Relation::new(facts, vec![reference]))
    }

    fn binding_relation(
        &self,
        owner: &str,
        binding: &fabric_model::internal_topology::FabricBinding,
        reference: Value,
    ) -> Result<Relation, TermSessionError> {
        let port = self.fabric_endpoint(&binding.fabric_port_path)?;
        let ports =
            std::collections::BTreeMap::from([(binding.fabric_port_path.as_str(), port.as_ref())]);
        let facts = crate::connections::fabric_binding_facts(owner, binding, &ports)
            .map_err(|error| TermSessionError::Unsupported(error.to_string()))?;
        Ok(Relation::new(facts, vec![reference]))
    }

    fn logical_relation(
        &self,
        link: &fabric_model::internal_topology::LogicalInternalLink,
        reference: Value,
    ) -> Result<Relation, TermSessionError> {
        let from = self.fabric_port_entity(&link.from_port)?;
        let to = self.fabric_port_entity(&link.to_port)?;
        let ports = std::collections::BTreeMap::from([
            (link.from_port.as_str(), from.as_ref()),
            (link.to_port.as_str(), to.as_ref()),
        ]);
        let facts = crate::connections::logical_link_facts(link, &ports)
            .map_err(|error| TermSessionError::Unsupported(error.to_string()))?;
        Ok(Relation::new(facts, vec![reference]))
    }

    /// The completed routes and transits incident on the entity.
    fn fabric_candidates(
        &self,
        entity: &RtEntityRef,
        found: &mut Vec<Relation>,
    ) -> Result<(), TermSessionError> {
        let records = self.machine.records();
        let links = match entity {
            RtEntityRef::Cable { id } => records.cable_fabric_links(id),
            RtEntityRef::Device { path } | RtEntityRef::FabricPort { path, .. } => {
                records.terminal_fabric_links(path)
            }
            RtEntityRef::InternalPort { .. } | RtEntityRef::InternalComponent { .. } => {
                let (_, path) = machine_key(entity).expect("an internal entity key");
                records.terminal_fabric_links(&path)
            }
            RtEntityRef::ServiceResource {
                id,
                scope: RtEntityRefScope::Fabric,
            } => return self.fabric_resource_candidates(id, found),
            _ => return Ok(()),
        }
        .map_err(|error| TermSessionError::Unsupported(format!("{error:#}")))?;
        for link in links {
            found.push(self.fabric_link_relation(&link)?);
        }
        self.fabric_transits_at(entity, found)
    }

    /// Transit rows are held above both endpoints, so only the entity's chain can hold one.
    fn fabric_transits_at(
        &self,
        entity: &RtEntityRef,
        found: &mut Vec<Relation>,
    ) -> Result<(), TermSessionError> {
        use fabric_model::normalized::{absolutize, RowKey, Table};

        let (path, children) = match entity {
            RtEntityRef::Device { path } => (path.to_string(), true),
            RtEntityRef::FabricPort { path, .. } => (path.to_string(), false),
            RtEntityRef::InternalPort { .. } | RtEntityRef::InternalComponent { .. } => {
                let (_, path) = machine_key(entity).expect("an internal entity key");
                (
                    path,
                    matches!(entity, RtEntityRef::InternalComponent { .. }),
                )
            }
            _ => return Ok(()),
        };
        let matches =
            |endpoint: &str| endpoint == path || (children && at_or_below(endpoint, &path));
        let rows = &self.machine.records().model().rows;
        for (address, term) in self.levels(&path) {
            let table = Table::TopoFabricServiceTransits;
            let start = RowKey {
                term,
                table,
                key: String::new(),
            };
            for (key, value) in rows
                .range(start..)
                .take_while(|(key, _)| key.term == term && key.table == table)
            {
                let transit: fabric_model::internal_topology::FabricTransit =
                    serde_json::from_value(absolutize(value.clone(), &address))?;
                if matches(&transit.from_port) || matches(&transit.to_port) {
                    let reference = self.row_ref(table.name(), &key.key, &address)?;
                    found.push(self.fabric_transit_relation(&transit, reference)?);
                }
            }
        }
        Ok(())
    }

    /// A fabric resource has one global ID. Select the stored annotations that name it by term
    /// first, then visit only placements of those terms and the chains that reach them.
    fn fabric_resource_candidates(
        &self,
        id: &str,
        found: &mut Vec<Relation>,
    ) -> Result<(), TermSessionError> {
        use fabric_engine::scoped_records::{Placement, ScopedRecords};
        use fabric_model::normalized::{absolutize, RowKey, Table, TermKey, REL};
        use std::collections::BTreeMap;

        type ServiceRows<'a> = BTreeMap<TermKey, Vec<(&'a RowKey<TermKey>, &'a Value)>>;
        type Reachable = BTreeMap<(TermKey, u32), bool>;
        fn reaches(
            records: &ScopedRecords,
            rows: &ServiceRows<'_>,
            memo: &mut Reachable,
            base: TermKey,
            context: u32,
        ) -> bool {
            let state = (base, context);
            if let Some(&result) = memo.get(&state) {
                return result;
            }
            let result = rows.contains_key(&records.term_of_public(base, context))
                || records
                    .child_contexts(base, context)
                    .into_iter()
                    .any(|(child, context)| reaches(records, rows, memo, child, context));
            memo.insert(state, result);
            result
        }
        fn walk(
            records: &ScopedRecords,
            rows: &ServiceRows<'_>,
            memo: &mut Reachable,
            at: &Placement,
            consume: &mut impl FnMut(&RowKey<TermKey>, Value, &str) -> Result<(), TermSessionError>,
        ) -> Result<(), TermSessionError> {
            for &(key, value) in rows.get(&at.term).into_iter().flatten() {
                consume(key, absolutize(value.clone(), &at.address), &at.address)?;
            }
            for child in records.children(at) {
                if !reaches(
                    records,
                    rows,
                    memo,
                    records.base_of(child.term),
                    child.context,
                ) {
                    continue;
                }
                let path = if at.address.is_empty() {
                    child.name
                } else {
                    format!("{}/{}", at.address, child.name)
                };
                let child = records
                    .placement(&path)
                    .map_err(|error| TermSessionError::Unsupported(format!("{error:#}")))?;
                walk(records, rows, memo, &child, consume)?;
            }
            Ok(())
        }

        let records = self.machine.records();
        let tables = [
            Table::TopoFabricServiceLinks,
            Table::TopoFabricServiceTransits,
        ];
        let mut rows = ServiceRows::new();
        for &term in records.model().terms.keys() {
            for table in tables {
                let start = RowKey {
                    term,
                    table,
                    key: String::new(),
                };
                for (key, row) in records
                    .model()
                    .rows
                    .range(start..)
                    .take_while(|(key, _)| key.term == term && key.table == table)
                {
                    if row["resources"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .any(|resource| {
                            resource == id
                                || resource
                                    .strip_prefix(REL)
                                    .is_some_and(|suffix| id.ends_with(suffix))
                        })
                    {
                        rows.entry(term).or_default().push((key, row));
                    }
                }
            }
        }
        if rows.is_empty() {
            return Ok(());
        }
        let at = records
            .placement("")
            .map_err(|error| TermSessionError::Unsupported(format!("{error:#}")))?;
        walk(
            records,
            &rows,
            &mut Reachable::new(),
            &at,
            &mut |key, row, address| {
                if key.table == Table::TopoFabricServiceTransits {
                    let transit: fabric_model::internal_topology::FabricTransit =
                        serde_json::from_value(row)?;
                    if transit.resources.iter().any(|resource| resource == id) {
                        let reference = self.row_ref(key.table.name(), &key.key, address)?;
                        found.push(self.fabric_transit_relation(&transit, reference)?);
                    }
                } else {
                    let annotated: fabric_model::internal_topology::FabricLinkServices =
                        serde_json::from_value(row)?;
                    if annotated.resources.iter().any(|resource| resource == id) {
                        for link in records
                            .terminal_fabric_links(&annotated.from_port)
                            .map_err(|error| TermSessionError::Unsupported(format!("{error:#}")))?
                        {
                            if (link.from_port == annotated.from_port
                                && link.to_port == annotated.to_port)
                                || (link.to_port == annotated.from_port
                                    && link.from_port == annotated.to_port)
                            {
                                found.push(self.fabric_link_relation(&link)?);
                            }
                        }
                    }
                }
                Ok(())
            },
        )
    }

    /// The relations of the rows of the instances and logical links on the cell chain of the
    /// entity: internal links, fabric bindings and logical internal links. Rows are matched on
    /// their own strings first, and only a matching row is built.
    fn internal_candidates(
        &self,
        entity: &RtEntityRef,
        found: &mut Vec<Relation>,
    ) -> Result<(), TermSessionError> {
        let Some(anchor) = anchor(entity) else {
            return Ok(());
        };
        // The instance owner whose links and bindings the entity belongs to.
        let owner = match entity {
            RtEntityRef::Device { path } => Some(path.as_str()),
            RtEntityRef::InternalComponent { owner_path, .. }
            | RtEntityRef::InternalPort { owner_path, .. } => Some(owner_path.as_str()),
            RtEntityRef::ServiceResource {
                scope: RtEntityRefScope::Internal(owner),
                ..
            } => Some(owner.as_str()),
            _ => None,
        };
        // The fabric ports (a device's, or the one port) a binding or logical link may name.
        let port_under = match entity {
            RtEntityRef::Device { path } => Some((path.as_str(), true)),
            RtEntityRef::FabricPort { path, .. } => Some((path.as_str(), false)),
            _ => None,
        };
        let names_port = |path: &str| {
            port_under.is_some_and(|(under, below)| {
                if below {
                    at_or_below(path, under)
                } else {
                    path == under
                }
            })
        };
        for (address, term) in self.levels(anchor) {
            let view = self.machine.view_at(&address)?;
            if let Some(topology) = &view.internal_topology {
                for (i, instance) in topology.instances.iter().enumerate() {
                    let row =
                        self.row_ref("internal_topology.instances", &format!("{i:010}"), &address)?;
                    if owner == Some(instance.owner_path.as_str()) {
                        for link in &instance.topology.links {
                            let facts =
                                crate::connections::internal_link_facts(&instance.owner_path, link)
                                    .map_err(|error| {
                                        TermSessionError::Unsupported(error.to_string())
                                    })?;
                            found.push(Relation::new(facts, vec![row.clone()]));
                        }
                    }
                    for binding in &instance.bindings {
                        if owner != Some(instance.owner_path.as_str())
                            && !names_port(&binding.fabric_port_path)
                        {
                            continue;
                        }
                        found.push(self.binding_relation(
                            &instance.owner_path,
                            binding,
                            row.clone(),
                        )?);
                    }
                }
            }
            if port_under.is_none() {
                continue;
            }
            use fabric_model::normalized::{RowKey, Table};
            let start = RowKey {
                term,
                table: Table::TopoLogicalLinks,
                key: String::new(),
            };
            for (key, value) in self
                .machine
                .records()
                .model()
                .rows
                .range(start..)
                .take_while(|(k, _)| k.term == term && k.table == Table::TopoLogicalLinks)
            {
                let value = fabric_model::normalized::absolutize(value.clone(), &address);
                let link: fabric_model::internal_topology::LogicalInternalLink =
                    serde_json::from_value(value)?;
                if !names_port(&link.from_port) && !names_port(&link.to_port) {
                    continue;
                }
                let reference = self.row_ref(Table::TopoLogicalLinks.name(), &key.key, &address)?;
                found.push(self.logical_relation(&link, reference)?);
            }
        }
        Ok(())
    }
}

impl TermSession {
    /// Visit every selected relation once at its stored row or at the first cable of its route.
    /// Only term contexts that hold relation rows are traversed during the direct row walk.
    pub(crate) fn visit_export_relations(
        &self,
        cancel: &Cancellation,
        mut consume: impl FnMut(String, Value) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        use fabric_engine::scoped_records::{Placement, ScopedRecords};
        use fabric_model::{
            internal_topology::{FabricTransit, InternalTopologyInstance, LogicalInternalLink},
            normalized::{absolutize, Model, RowKey, Table, TermKey},
        };
        use std::collections::{BTreeMap, BTreeSet};

        fn checkpoint(cancel: &Cancellation) -> anyhow::Result<()> {
            anyhow::ensure!(!cancel.is_cancelled(), TermSessionError::Cancelled);
            Ok(())
        }

        const TABLES: [Table; 3] = [
            Table::TopoInstances,
            Table::TopoLogicalLinks,
            Table::TopoFabricServiceTransits,
        ];

        fn rows(
            model: &Model,
            term: TermKey,
            table: Table,
        ) -> impl Iterator<Item = (&RowKey<TermKey>, &Value)> {
            let start = RowKey {
                term,
                table,
                key: String::new(),
            };
            model
                .rows
                .range(start..)
                .take_while(move |(key, _)| key.term == term && key.table == table)
                .filter(move |(_, row)| {
                    table != Table::TopoInstances
                        || !row["topology"].is_object()
                        || [row["topology"].get("links"), row.get("bindings")]
                            .into_iter()
                            .flatten()
                            .any(|values| values.as_array().is_none_or(|items| !items.is_empty()))
                })
        }

        type Reachable = BTreeMap<(TermKey, u32), bool>;

        fn reaches(
            records: &ScopedRecords,
            owners: &BTreeSet<TermKey>,
            memo: &mut Reachable,
            base: TermKey,
            context: u32,
        ) -> bool {
            if let Some(&result) = memo.get(&(base, context)) {
                return result;
            }
            let result = owners.contains(&records.term_of_public(base, context))
                || records
                    .child_contexts(base, context)
                    .into_iter()
                    .any(|(child, context)| reaches(records, owners, memo, child, context));
            memo.insert((base, context), result);
            result
        }

        fn walk(
            records: &ScopedRecords,
            owners: &BTreeSet<TermKey>,
            memo: &mut Reachable,
            at: &Placement,
            consume: &mut impl FnMut(&Placement) -> anyhow::Result<()>,
        ) -> anyhow::Result<()> {
            consume(at)?;
            for child in records.children(at) {
                if reaches(
                    records,
                    owners,
                    memo,
                    records.base_of(child.term),
                    child.context,
                ) {
                    let mut address = at.address.clone();
                    if !address.is_empty() {
                        address.push('/');
                    }
                    address.push_str(&child.name);
                    walk(
                        records,
                        owners,
                        memo,
                        &records.placement(&address)?,
                        consume,
                    )?;
                }
            }
            Ok(())
        }

        self.live()?;
        let records = self.machine.records();
        let mut emit = |relation: Relation| -> anyhow::Result<()> {
            checkpoint(cancel)?;
            let mut item = relation.facts.clone();
            relation.write_evidence(&mut item);
            let typed: crate::generated::RtRelation = serde_json::from_value(item)?;
            consume(relation.key, serde_json::to_value(typed)?)
        };

        let mut after = None;
        loop {
            checkpoint(cancel)?;
            let page = self
                .machine
                .page(&[EntityKind::Cable], after.as_ref(), 128)?;
            for cable in page.items {
                checkpoint(cancel)?;
                emit(Relation::new(
                    self.cable_relation_inner(&cable.key)?,
                    vec![self.source_ref(&cable)?],
                ))?;
                for link in records.cable_fabric_links(&cable.key)? {
                    if link.segment_cable_ids.first() == Some(&cable.key) {
                        emit(self.fabric_link_relation(&link)?)?;
                    }
                }
            }
            after = page.next;
            if after.is_none() {
                break;
            }
        }

        let model = records.model();
        let owners: BTreeSet<_> = model
            .terms
            .keys()
            .copied()
            .filter(|&term| {
                TABLES
                    .iter()
                    .any(|&table| rows(model, term, table).next().is_some())
            })
            .collect();
        if owners.is_empty() {
            return Ok(());
        }
        let mut memo = Reachable::new();
        let root = records.placement("")?;
        if !reaches(
            records,
            &owners,
            &mut memo,
            records.base_of(root.term),
            root.context,
        ) {
            return Ok(());
        }
        walk(records, &owners, &mut memo, &root, &mut |at| {
            checkpoint(cancel)?;
            if !owners.contains(&at.term) {
                return Ok(());
            }
            for table in TABLES {
                for (key, row) in rows(model, at.term, table) {
                    checkpoint(cancel)?;
                    let value = absolutize(row.clone(), &at.address);
                    let source = self.row_ref(table.name(), &key.key, &at.address)?;
                    match table {
                        Table::TopoInstances => {
                            let instance: InternalTopologyInstance = serde_json::from_value(value)?;
                            for link in &instance.topology.links {
                                let facts = crate::connections::internal_link_facts(
                                    &instance.owner_path,
                                    link,
                                )?;
                                emit(Relation::new(facts, vec![source.clone()]))?;
                            }
                            for binding in &instance.bindings {
                                emit(self.binding_relation(
                                    &instance.owner_path,
                                    binding,
                                    source.clone(),
                                )?)?;
                            }
                        }
                        Table::TopoLogicalLinks => {
                            let link: LogicalInternalLink = serde_json::from_value(value)?;
                            emit(self.logical_relation(&link, source)?)?;
                        }
                        Table::TopoFabricServiceTransits => {
                            let transit: FabricTransit = serde_json::from_value(value)?;
                            emit(self.fabric_transit_relation(&transit, source)?)?;
                        }
                        _ => unreachable!("only relation tables are walked"),
                    }
                }
            }
            Ok(())
        })
    }
}
