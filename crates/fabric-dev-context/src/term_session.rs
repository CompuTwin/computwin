//! The target session of a sealed term model (RT-ARCH-1040): the query facade served by the
//! [`TermMachine`], with no flat `FabricDef`, no `MaterializedView` of the design, no
//! per-instance index and no `query-index/`.
//!
//! * `list` pages by address: the cursor is a sealed address, so resuming costs the depth
//!   (`Pager::page_walk`), and kinds come in kind order, each in natural path order.
//! * Replies cite the sealed model itself: a source reference names the model file and its
//!   digest, with the selector `{collection: "term.<table>", index: <row key>, path: <address>}`.
//! * Every operation a term machine cannot answer yet fails with a typed error naming
//!   RT-ARCH-1040, never with an empty answer.

use crate::{
    generated::{RtCommonSnapshotRefOutput, RtListComponentsRequest, RtListDependenciesRequest},
    identity_order::compare_identities,
    pagination::{
        EncodedReply, PageError, PageKey, PageLimits, PageOperation, PageRequest, Pager, WalkRow,
    },
    resolve::{capture_machine, MachineCapture, ResolveError, ResolveOptions},
    resource_policy::ResourcePolicy,
    service::Cancellation,
    snapshot::MachineSnapshot,
    term_machine::{AddressCursor, EntityKind, Located, TermError, TermMachine},
};
use fabric_engine::build::domains::DomainListing;
use serde_json::{json, Value};
use std::{path::Path, sync::Arc};

/// Why a term session could not answer.
#[derive(Debug, thiserror::Error)]
pub enum TermSessionError {
    /// The operation or filter needs data the term machine does not serve yet.
    #[error("not served for a term model yet (RT-ARCH-1040): {0}")]
    Unsupported(String),
    /// The request names another snapshot.
    #[error("query snapshot does not match the authorized handle")]
    SnapshotMismatch,
    /// The term machine failed.
    #[error(transparent)]
    Term(#[from] TermError),
    /// Paging failed.
    #[error(transparent)]
    Page(#[from] PageError),
    /// Request shape or semantics are invalid.
    #[error(transparent)]
    Contract(#[from] crate::contract::ContractError),
    /// A request the shared facade refuses in the same words.
    #[error(transparent)]
    Query(#[from] crate::query_facade::QueryError),
    /// A captured input changed, or the session is stale after one did.
    #[error("{0}")]
    Changed(String),
    /// Cancelled.
    #[error("native query cancelled")]
    Cancelled,
    /// JSON encoding failed.
    #[error(transparent)]
    Json(#[from] serde_json::Error),
}

/// The entity kinds a term machine serves today, by wire name.
pub(crate) const SERVED: [(&str, EntityKind); 10] = [
    ("device", EntityKind::Device),
    ("panel", EntityKind::Panel),
    ("rack", EntityKind::Rack),
    ("rack_equipment", EntityKind::RackEquipment),
    ("internal_component", EntityKind::InternalComponent),
    ("internal_port", EntityKind::InternalPort),
    ("fabric_port", EntityKind::FabricPort),
    ("service_resource", EntityKind::ServiceResource),
    ("cable", EntityKind::Cable),
    ("panel_port", EntityKind::PanelPort),
];

/// The wire name of the kind served from the stored domain rows rather than by the term machine.
pub(crate) const DOMAIN: &str = "reachability_domain";
/// First byte of a resume payload that names a domain (a machine kind's is its rank).
const DOMAIN_RESUME: u8 = 255;
const FABRIC_RESOURCE_RESUME: u8 = 254;

/// What a requested kind is read from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Which {
    FabricResource,
    Machine(EntityKind),
    Domain,
}

/// A sealed term model opened for a target session.
pub struct TermSession {
    /// The captured inputs and provenance. Its model is never decoded: it is deferred and the
    /// flat readers (`native`, `materialized`) are never called.
    pub(crate) snapshot: Arc<MachineSnapshot>,
    pub(crate) machine: TermMachine,
    pub(crate) handle: RtCommonSnapshotRefOutput,
    pub(crate) pager: Pager,
    pub(crate) catalog: [u8; 32],
    internal_topology: std::sync::OnceLock<bool>,
    domain_catalog: std::sync::OnceLock<Result<DomainListing, String>>,
    checked_report: bool,
    /// A frozen session answers from its captured snapshot and checks the model and its seal
    /// by file identity at `verify_current`.
    frozen: Option<Vec<crate::target_session::FrozenFileIdentity>>,
    stale: std::sync::atomic::AtomicBool,
}

fn unsupported(what: impl Into<String>) -> TermSessionError {
    TermSessionError::Unsupported(what.into())
}

impl TermSession {
    /// Capture and verify a sealed term model and read its terms. Nothing is flattened.
    pub fn open(source: &Path, options: &ResolveOptions, frozen: bool) -> anyhow::Result<Self> {
        #[cfg(not(unix))]
        anyhow::ensure!(!frozen, "frozen sessions require native file identity");
        #[cfg(test)]
        listing_catalog_tests::run_before_capture_hook(source);
        let snapshot = capture_machine(
            source,
            None,
            options,
            ResourcePolicy::ReportOnly,
            Cancellation::default(),
        )?;
        #[cfg(unix)]
        let frozen_files = if frozen {
            let seal = crate::native::ModelKind::seal_of(source)?;
            let files = vec![
                crate::target_session::FrozenFileIdentity::capture(source.to_owned())?,
                crate::target_session::FrozenFileIdentity::capture(seal)?,
            ];
            snapshot.0.verify_unchanged(Cancellation::default())?;
            for file in &files {
                file.verify()?;
            }
            Some(files)
        } else {
            None
        };
        #[cfg(not(unix))]
        let frozen_files: Option<Vec<crate::target_session::FrozenFileIdentity>> = None;
        let mut session = Self::from_snapshot(source, snapshot)?;
        session.frozen = frozen_files;
        Ok(session)
    }

    pub(crate) fn from_snapshot(source: &Path, snapshot: MachineCapture) -> anyhow::Result<Self> {
        let nonce: u128 = rand::random();
        let handle = serde_json::from_value(json!({
            "session_id": format!("target-{nonce:032x}"),
            "snapshot_id": format!("snapshot-{nonce:032x}"),
            "fingerprint": snapshot.fingerprint(),
        }))?;
        let pager =
            Pager::new_with_resource_policy(PageLimits::default(), ResourcePolicy::ReportOnly)?;
        Ok(Self::from_captured(source, snapshot, handle, pager)?)
    }

    /// Retain the sealed term model behind a caller-supplied snapshot handle and pager.
    pub fn from_captured(
        source: &Path,
        snapshot: MachineCapture,
        handle: RtCommonSnapshotRefOutput,
        pager: Pager,
    ) -> Result<Self, ResolveError> {
        let snapshot = snapshot.0;
        if handle.fingerprint.to_string() != snapshot.fingerprint() {
            return Err(ResolveError::InvalidArgument(
                "term snapshot fingerprint mismatch".into(),
            ));
        }
        let (entry, seal) = snapshot.captured_model().ok_or_else(|| {
            ResolveError::InvalidArgument("a term model must be captured deferred".into())
        })?;
        let machine = crate::native::decode_native(source, entry, seal)?;
        let checked_report = if let Some(certificate) = snapshot.captured_term_authority() {
            let model_id = fabric_engine::model_store::Seal::from_json(seal)
                .expect("captured seal already verified")
                .model_id;
            crate::term_certificate::verify_captured_authority(
                machine.records().stored(),
                &model_id,
                certificate,
            )
            .map_err(|error| {
                ResolveError::Native(crate::native::NativeLoadError::InvalidSource {
                    path: source.to_owned(),
                    message: format!("{error:#}"),
                })
            })?
        } else {
            false
        };
        let catalog = {
            use sha2::{Digest, Sha256};
            Sha256::digest(snapshot.fingerprint().as_bytes()).into()
        };
        Ok(Self {
            snapshot: Arc::new(snapshot),
            machine,
            handle,
            pager,
            catalog,
            internal_topology: Default::default(),
            domain_catalog: Default::default(),
            checked_report,
            frozen: None,
            stale: Default::default(),
        })
    }

    /// Transfer the captured entry and its dependencies to the worker supervisor.
    #[cfg(unix)]
    pub fn encode_input_transfer(
        &self,
        limits: crate::input::TransferLimits,
    ) -> Result<Vec<u8>, crate::input::InputError> {
        self.snapshot.encode_input_transfer(limits)
    }

    /// The session's snapshot handle.
    pub fn snapshot_handle(&self) -> RtCommonSnapshotRefOutput {
        self.handle.clone()
    }

    /// Recheck the captured inputs.
    pub fn verify_current(&self, cancel: Cancellation) -> Result<(), TermSessionError> {
        self.live()?;
        let result = (|| -> anyhow::Result<()> {
            for file in self.frozen.iter().flatten() {
                file.verify()?;
            }
            self.snapshot.verify_unchanged(cancel.clone())?;
            for file in self.frozen.iter().flatten() {
                file.verify()?;
            }
            Ok(())
        })();
        result.map_err(|error| {
            if cancel.is_cancelled() {
                return TermSessionError::Cancelled;
            }
            self.stale.store(true, std::sync::atomic::Ordering::Release);
            TermSessionError::Changed(format!("{error:#}"))
        })
    }

    pub(crate) fn with_freshness<T>(
        &self,
        cancel: Cancellation,
        read: impl FnOnce(Cancellation) -> Result<T, TermSessionError>,
    ) -> Result<T, TermSessionError> {
        self.with_freshness_result(cancel, read)
    }

    pub(crate) fn with_freshness_result<T, E>(
        &self,
        cancel: Cancellation,
        read: impl FnOnce(Cancellation) -> Result<T, E>,
    ) -> Result<T, E>
    where
        E: From<TermSessionError>,
    {
        self.live()?;
        if cancel.is_cancelled() {
            return Err(TermSessionError::Cancelled.into());
        }
        if self.frozen.is_some() {
            return read(cancel);
        }
        self.snapshot
            .verify_structure(cancel.clone())
            .map_err(|error| {
                if cancel.is_cancelled() {
                    return TermSessionError::Cancelled;
                }
                self.stale.store(true, std::sync::atomic::Ordering::Release);
                TermSessionError::Changed(format!("{error:#}"))
            })?;
        let result = read(cancel.clone());
        self.verify_current(cancel)?;
        result
    }

    /// Run strict queries under the same before/after policy as the historical
    /// projection. Frozen queries continue to use the captured snapshot.
    pub(crate) fn query_in_snapshot<T>(
        &self,
        handle: &crate::generated::RtCommonSnapshotRef,
        cancel: Cancellation,
        read: impl FnOnce(Cancellation) -> Result<T, TermSessionError>,
    ) -> Result<T, TermSessionError> {
        self.check_handle(handle)?;
        self.with_freshness(cancel, read)
    }

    /// An integrity failure invalidated the session for good.
    pub(crate) fn live(&self) -> Result<(), TermSessionError> {
        if self.stale.load(std::sync::atomic::Ordering::Acquire) {
            return Err(TermSessionError::Changed("target session is stale".into()));
        }
        Ok(())
    }

    /// The term machine under this session.
    pub fn machine(&self) -> &TermMachine {
        &self.machine
    }

    pub(crate) fn check_handle(
        &self,
        request: &crate::generated::RtCommonSnapshotRef,
    ) -> Result<(), TermSessionError> {
        if request.fingerprint != self.handle.fingerprint
            || request.session_id != self.handle.session_id
            || request.snapshot_id != self.handle.snapshot_id
        {
            return Err(TermSessionError::SnapshotMismatch);
        }
        Ok(())
    }

    /// Whether any placement's records carry an internal topology (the flat machine's
    /// `materialized().internal_topology.is_some()`), read once per (term, context).
    fn has_internal_topology(&self) -> Result<bool, TermSessionError> {
        if let Some(known) = self.internal_topology.get() {
            return Ok(*known);
        }
        let mut found = self.machine.view_at("")?.internal_topology.is_some();
        for group in self.machine.term_groups() {
            if found {
                break;
            }
            found = self
                .machine
                .view_at(&group.example)?
                .internal_topology
                .is_some();
        }
        Ok(*self.internal_topology.get_or_init(|| found))
    }

    pub(crate) fn metadata(
        &self,
        context: Option<&crate::generated::RtCommonCallerContext>,
    ) -> Result<Value, TermSessionError> {
        let source = self.snapshot.source();
        let mut value = json!({
            "snapshot": self.handle,
            "source": source,
            "authority": {"policy": "diagnostic_review", "evidence_level": "diagnostic_only", "policy_satisfied": true},
            "coverage": {"internal_topology": if self.has_internal_topology()? {"modeled"} else {"not_modeled"}, "runtime": "not_observed"},
        });
        if let Some(context) = context {
            value["caller_context"] = crate::caller_context::report(context, &[])?;
        }
        Ok(value)
    }

    /// One reference naming the sealed model, the row and the address that owns it.
    pub(crate) fn source_ref(&self, located: &Located) -> Result<Value, TermSessionError> {
        let source = serde_json::to_value(self.snapshot.source())?;
        Ok(json!({
            "uri": source["uri"],
            "sha256": source["sha256"],
            "selector": {
                "collection": format!("term.{}", located.table),
                "index": located.row_key,
                "path": located.owner,
            },
        }))
    }

    /// The identity and label of a located entity. An internal entity is named by its owner
    /// instance and component, found in the records of the placement that owns its row.
    pub(crate) fn identity(&self, located: &Located) -> Result<(Value, String), TermSessionError> {
        let name = SERVED
            .iter()
            .find(|(_, k)| *k == located.kind)
            .map(|(name, _)| *name)
            .expect("a served kind");
        match located.kind {
            EntityKind::InternalComponent | EntityKind::InternalPort => {
                let group = self.machine.listing_group(located)?.ok_or_else(|| {
                    unsupported(format!(
                        "{} {} is not in the topology of {}",
                        name, located.key, located.owner
                    ))
                })?;
                if let Some(port) = group.port {
                    Ok((
                        json!({"kind":name,"owner_path":group.owner,
                            "component_id":group.member,"port":port}),
                        port,
                    ))
                } else {
                    Ok((
                        json!({"kind":name,"owner_path":group.owner,"component_id":group.member}),
                        format!("{}/{}", group.owner, group.member),
                    ))
                }
            }
            EntityKind::FabricPort | EntityKind::PanelPort => {
                let (port, owner, field) = if located.kind == EntityKind::FabricPort {
                    ("fabric", "device", "device_path")
                } else {
                    ("panel", "panel", "panel_path")
                };
                let group = self.machine.listing_group(located)?.ok_or_else(|| {
                    unsupported(format!(
                        "{port} port {} is not on a {owner} of {}",
                        located.key, located.owner
                    ))
                })?;
                Ok((
                    json!({"kind":name,(field):group.owner,"bank":group.member,"path":located.key}),
                    located.key.clone(),
                ))
            }
            EntityKind::ServiceResource => {
                if let Some(group) = self.machine.listing_group(located)? {
                    return Ok((
                        json!({"kind":name,"id":group.member,
                            "scope":{"kind":"internal","owner_path":group.owner}}),
                        group.member,
                    ));
                }
                let view = self.machine.view_at(&located.owner)?;
                if let Some(topology) = &view.internal_topology {
                    for instance in &topology.instances {
                        for resource in &instance.topology.resources {
                            if format!(
                                "{}/{}",
                                instance.owner_path,
                                fabric_model::identifier_escape::escape(&resource.id)
                            ) == located.key
                            {
                                return Ok((
                                    json!({"kind":name,"id":resource.id,
                                        "scope":{"kind":"internal","owner_path":instance.owner_path}}),
                                    resource.id.clone(),
                                ));
                            }
                        }
                    }
                    for resource in &topology.fabric.resources {
                        if resource.id == located.key {
                            return Ok((
                                json!({"kind":name,"id":resource.id,"scope":{"kind":"fabric"}}),
                                resource.id.clone(),
                            ));
                        }
                    }
                }
                Err(unsupported(format!(
                    "service resource {} is not in the topology of {}",
                    located.key, located.owner
                )))
            }
            EntityKind::Cable => Ok((
                json!({"kind": name, "id": located.key}),
                located.key.clone(),
            )),
            _ => Ok((
                json!({"kind": name, "path": located.key}),
                located.key.clone(),
            )),
        }
    }

    /// The sealed domain classes, shared by counts and pages.
    fn domain_catalog(&self) -> Result<&DomainListing, TermSessionError> {
        self.domain_catalog
            .get_or_init(|| crate::domains_reader::catalog(self.machine.records().model()))
            .as_ref()
            .map_err(|message| unsupported(message.clone()))
    }

    /// Up to `limit` declared-domain entities in canonical identity order.
    pub(crate) fn domain_entities(
        &self,
        after: Option<(usize, u128)>,
        limit: usize,
    ) -> Result<Vec<((usize, u128), Value)>, TermSessionError> {
        let model = self.machine.records().model();
        let source = serde_json::to_value(self.snapshot.source())?;
        self.domain_catalog()?
            .page(model, after, limit)
            .map_err(|error| unsupported(format!("{error:#}")))?
            .into_iter()
            .map(|entry| {
                let domain = entry.reference;
                let name = domain.name;
                Ok((
                    entry.position,
                    json!({
                        "entity": {"kind": DOMAIN, "name": name},
                        "label": name,
                        "member_count": u64::try_from(entry.members)
                            .map_err(|_| unsupported("a domain of more than 2^64 members"))?,
                        "source_refs": [{
                            "uri": source["uri"],
                            "sha256": source["sha256"],
                            "selector": {
                                "collection": "term.domain_decls",
                                "index": domain.row_key,
                                "path": domain.address,
                            },
                        }],
                    }),
                ))
            })
            .collect()
    }

    /// Whether the internal port `entity` is declared intentionally unconnected (RT_NO_CONNECT)
    /// on its owning component (RT-ARCH-812), read from the records of the owner's placement.
    fn declares_no_connect(&self, entity: &Value) -> Result<bool, TermSessionError> {
        let (Some(owner), Some(id), Some(port)) = (
            entity["owner_path"].as_str(),
            entity["component_id"].as_str(),
            entity["port"].as_str(),
        ) else {
            return Ok(false);
        };
        let key = format!(
            "{}/{}",
            fabric_model::internal_graph::component_path(owner, id),
            fabric_design::identity::escape(port)
        );
        let Some(located) = self.machine.locate(EntityKind::InternalPort, &key)? else {
            return Ok(false);
        };
        let view = self.machine.view_at(&located.owner)?;
        Ok(view
            .internal_topology
            .iter()
            .flat_map(|topology| &topology.instances)
            .filter(|instance| instance.owner_path == owner)
            .flat_map(|instance| &instance.topology.components)
            .filter(|component| component.id == id)
            .any(|component| component.no_connect.iter().any(|declared| declared == port)))
    }

    /// A hierarchy scope must be a captured facility or rack node: found down the cell chain of
    /// its path (a few cells, no listing), in the scope rows of the deepest cell that holds it.
    /// Anything else fails in the flat arm's words.
    fn check_hierarchy_scope(&self, scope: &str) -> Result<(), TermSessionError> {
        use fabric_model::schema::NodeKind;
        let unknown = || {
            TermSessionError::Query(crate::query_facade::QueryError::Projection(
                crate::projection::ProjectionError::UnknownHierarchyScope(scope.to_owned()),
            ))
        };
        let (chain, _) = self.machine.records().chain_of(scope);
        let mut addresses = vec![String::new()];
        let mut address = String::new();
        for link in &chain {
            if !address.is_empty() {
                address.push('/');
            }
            address.push_str(&link.local);
            addresses.push(address.clone());
        }
        for address in addresses.iter().rev() {
            let fabric = self.machine.fabric_at(address)?;
            if let Some(node) = fabric
                .graph_hierarchy
                .iter()
                .find(|node| node.path == scope)
            {
                return if matches!(
                    node.kind,
                    NodeKind::Region
                        | NodeKind::Campus
                        | NodeKind::Datacenter
                        | NodeKind::Floor
                        | NodeKind::Hall
                        | NodeKind::Plane
                        | NodeKind::Row
                        | NodeKind::TopologyScope
                        | NodeKind::Rack
                        | NodeKind::Tray
                ) {
                    Ok(())
                } else {
                    Err(unknown())
                };
            }
        }
        Err(unknown())
    }

    /// The cable relation and its locally resolved terminals.
    pub fn cable_relation(&self, path: &str) -> Result<Value, TermSessionError> {
        self.with_freshness(Cancellation::default(), |_| self.cable_relation_inner(path))
    }

    pub(crate) fn cable_relation_inner(&self, path: &str) -> Result<Value, TermSessionError> {
        use fabric_model::cable_assembly::AssemblyTermination;

        self.live()?;
        if let Some(record) = self
            .machine
            .records()
            .cable_assembly(path)
            .map_err(|error| unsupported(format!("cable {path}: {error:#}")))?
        {
            let mut ends = std::collections::BTreeMap::new();
            for terminal in &record.assembly.terminals {
                if let AssemblyTermination::Mated {
                    bind_port,
                    lane_ports,
                } = &terminal.termination
                {
                    for port in std::iter::once(bind_port).chain(lane_ports) {
                        if !ends.contains_key(port.as_str()) {
                            ends.insert(port.as_str(), self.cable_port(port)?);
                        }
                    }
                }
            }
            let ports = ends
                .iter()
                .map(|(&path, port)| (path, port.as_ref()))
                .collect();
            return crate::connections::assembly_facts(&record.assembly, &ports, &record.legs)
                .map_err(|error| unsupported(error.to_string()));
        }
        let record = self
            .machine
            .records()
            .cable_record(path, crate::resolve::MATERIALIZATION)
            .map_err(|error| unsupported(format!("cable {path}: {error:#}")))?;
        let bind_port_of = |id: &str| -> Option<String> {
            record
                .routes
                .connectors
                .iter()
                .find(|connector| connector.id.to_string() == id)
                .and_then(|connector| connector.bind_port.clone())
        };
        let ends = [&record.cable.connector_a, &record.cable.connector_b]
            .map(|id| bind_port_of(&id.to_string()));
        let mut ends_by_path = std::collections::BTreeMap::new();
        for port in ends.iter().flatten() {
            ends_by_path.insert(port.as_str(), self.cable_port(port)?);
        }
        let ports = ends_by_path
            .iter()
            .map(|(&path, port)| (path, port.as_ref()))
            .collect();
        crate::connections::physical_cable_facts(&record.cable, &bind_port_of, &ports)
            .map_err(|error| unsupported(error.to_string()))
    }

    /// A uniquely named port that can terminate a cable or one leg of an assembly.
    fn cable_port(
        &self,
        path: &str,
    ) -> Result<Option<crate::generated::RtEntityRef>, TermSessionError> {
        let mut found = None;
        for kind in [
            EntityKind::FabricPort,
            EntityKind::PanelPort,
            EntityKind::InternalPort,
        ] {
            if let Some(located) = self.machine.locate(kind, path)? {
                if kind == EntityKind::InternalPort {
                    // The topology also describes fabric-device ports internally. A port only
                    // competes for this physical termination when the owner declared it as a
                    // fabric terminal, the same rule used by the flat connection index.
                    let view = self.machine.view_at(&located.owner)?;
                    let declared = view
                        .internal_topology
                        .iter()
                        .flat_map(|topology| &topology.instances)
                        .any(|instance| {
                            instance.fabric_terminals.iter().any(|terminal| {
                                instance.fabric_terminal_path(terminal).as_deref() == Some(path)
                            })
                        });
                    if !declared {
                        continue;
                    }
                }
                if found.is_some() {
                    return Ok(None);
                }
                let (entity, _) = self.identity(&located)?;
                found = Some(serde_json::from_value(entity)?);
            }
        }
        Ok(found)
    }

    pub(crate) fn summary(&self, located: &Located) -> Result<Value, TermSessionError> {
        let (entity, label) = self.identity(located)?;
        self.summary_from_identity(located, entity, label)
    }

    fn summary_from_identity(
        &self,
        located: &Located,
        entity: Value,
        label: String,
    ) -> Result<Value, TermSessionError> {
        Ok(json!({
            "entity": entity,
            "label": label,
            "source_refs": [self.source_ref(located)?],
        }))
    }

    /// Inspect the entity's scoped records and count its exact incident relations.
    pub fn inspect(
        &self,
        request: &crate::generated::RtInspectRequest,
        cancel: Cancellation,
    ) -> Result<EncodedReply, TermSessionError> {
        self.query_in_snapshot(&request.snapshot, cancel, |cancel| {
            self.inspect_inner(request, cancel)
        })
    }

    pub(crate) fn inspect_inner(
        &self,
        request: &crate::generated::RtInspectRequest,
        cancel: Cancellation,
    ) -> Result<EncodedReply, TermSessionError> {
        use crate::{contract::Contract, generated::RtInspectResponse};

        let mut value = self.metadata(request.context.as_ref())?;
        value["contract_version"] = json!(crate::contract::CONTRACT_VERSION);
        value["status"] = json!("ok");
        value["detail"] =
            serde_json::to_value(crate::term_inspect::detail(self, &request.entity, &cancel)?)?;
        let request = serde_json::to_value(request)?;
        Ok(EncodedReply::encode(
            value,
            RtInspectResponse::SCHEMA,
            crate::contract::DecodeOptions {
                request: Some(&request),
                ..self.reply_options()
            },
            &cancel,
        )?)
    }

    /// Page the design checks sealed into the term model by the producer.
    pub fn validate(
        &self,
        request: &crate::generated::RtValidateRequest,
        cancel: Cancellation,
    ) -> Result<EncodedReply, TermSessionError> {
        self.query_in_snapshot(&request.snapshot, cancel, |cancel| {
            self.validate_inner(request, cancel)
        })
    }

    pub(crate) fn validate_inner(
        &self,
        request: &crate::generated::RtValidateRequest,
        cancel: Cancellation,
    ) -> Result<EncodedReply, TermSessionError> {
        use crate::generated::RtValidateRequestPolicy;

        let checks = &self.machine.records().stored().checks;
        let mut counts = [0usize; 4];
        for check in checks {
            if cancel.is_cancelled() {
                return Err(TermSessionError::Cancelled);
            }
            let index = match (check["passed"].as_bool(), check["severity"].as_str()) {
                (Some(true), _) => 0,
                (Some(false), Some("error")) => 1,
                (Some(false), Some("warning")) => 2,
                (Some(false), Some("info")) => 3,
                _ => return Err(unsupported("invalid saved design check")),
            };
            counts[index] += 1;
        }
        let strict = request.policy == RtValidateRequestPolicy::RequireChecked;
        let mut metadata = self.metadata(None)?;
        metadata["authority"]["policy"] = json!(request.policy);
        let satisfied = !strict || self.checked_report;
        metadata["authority"]["policy_satisfied"] = json!(satisfied);
        if self.checked_report {
            metadata["authority"]["evidence_level"] = json!("checked");
        }
        metadata["verdict"] = json!(if !satisfied {
            "unsupported"
        } else if counts[1] != 0 {
            "invalid"
        } else {
            "valid"
        });
        if !self.checked_report {
            metadata["reason"] = json!(
                "the complete design report could not be independently rederived from this seal"
            );
        }
        metadata["totals"] = json!({
            "total":checks.len(),"passed":counts[0],"failed_errors":counts[1],
            "failed_warnings":counts[2],"failed_informational":counts[3],
            "grouped_findings":0,"owned_findings":0,
        });
        metadata["report_sha256"] = json!(crate::resolve::json_digest(&json!(checks)));
        metadata["source_reference_scope"] =
            json!("Exact saved design check rows in the sealed term model");
        let source = serde_json::to_value(self.snapshot.source())?;
        Ok(self.pager.page_walk(
            PageOperation::Validation,
            PageRequest::Validation(request),
            metadata,
            self.catalog,
            Some(checks.len() as u64),
            cancel,
            |resume, want| {
                let offset = resume
                    .map(|bytes| {
                        let offset = u64::from_be_bytes(
                            bytes.try_into().map_err(|_| PageError::InvalidCursor)?,
                        );
                        usize::try_from(offset).map_err(|_| PageError::InvalidCursor)
                    })
                    .transpose()?
                    .unwrap_or(0);
                Ok(checks
                    .iter()
                    .enumerate()
                    .skip(offset)
                    .take(want)
                    .map(|(sequence, check)| {
                        let mut item = check.clone();
                        item["sequence"] = json!(sequence);
                        item["occurrences"] = json!(1);
                        item["source_refs"] = json!([{
                            "uri":source["uri"],"sha256":source["sha256"],
                            "selector":{"collection":"term.checks","index":sequence,"path":""},
                        }]);
                        WalkRow {
                            item,
                            resume: ((sequence + 1) as u64).to_be_bytes().to_vec(),
                        }
                    })
                    .collect())
            },
        )?)
    }

    /// Page the entities of the requested kinds by address, kind first.
    pub fn list_entities(
        &self,
        request: &RtListComponentsRequest,
        cancel: Cancellation,
    ) -> Result<EncodedReply, TermSessionError> {
        self.query_in_snapshot(&request.snapshot, cancel, |cancel| {
            self.list_entities_inner(request, cancel)
        })
    }

    pub(crate) fn list_entities_inner(
        &self,
        request: &RtListComponentsRequest,
        cancel: Cancellation,
    ) -> Result<EncodedReply, TermSessionError> {
        crate::contract::validate_contract(
            <RtListComponentsRequest as crate::contract::Contract>::SCHEMA,
            &serde_json::to_value(request)?,
            crate::contract::DecodeOptions::default(),
        )?;
        let _ = compare_identities;
        let include = request.include_properties == Some(true);
        if request.properties.is_some() && !include {
            return Err(crate::query_facade::QueryError::PropertiesWithoutInclude.into());
        }
        let no_connect = request.no_connect == Some(true);
        if no_connect
            && request.kinds.as_ref().is_some_and(|kinds| {
                kinds
                    .iter()
                    .any(|kind| *kind != crate::generated::RtCommonEntityKind::InternalPort)
            })
        {
            return Err(crate::query_facade::QueryError::InvalidNoConnectKinds.into());
        }
        let names: Option<Vec<&str>> = request
            .properties
            .as_ref()
            .map(|names| names.iter().map(|name| name.as_str()).collect());
        // The scope the walk is restricted to: a hierarchy scope selects the subtree, an owner
        // path selects exact owners inside the subtree of that path (a device, or a node an
        // internal component belongs to).
        let scope: Option<String> = request
            .hierarchy_scope
            .as_ref()
            .map(|scope| scope.to_string())
            .or_else(|| request.owner_path.as_ref().map(|owner| owner.to_string()));
        let exact_owner: Option<String> =
            request.owner_path.as_ref().map(|owner| owner.to_string());
        // The kinds, by wire name in kind order (the listing's order puts the kind first).
        let mut wanted: Vec<(&str, Which)> = Vec::new();
        match &request.kinds {
            None if no_connect => {
                wanted.push(("internal_port", Which::Machine(EntityKind::InternalPort)))
            }
            None => wanted.push((SERVED[0].0, Which::Machine(SERVED[0].1))),
            Some(kinds) => {
                for kind in kinds {
                    let name = serde_json::to_value(kind)?;
                    let name = name.as_str().unwrap_or_default();
                    if name == "reachability_domain" {
                        wanted.push((DOMAIN, Which::Domain));
                        continue;
                    }
                    let served = SERVED
                        .iter()
                        .find(|(served, _)| *served == name)
                        .ok_or_else(|| unsupported(format!("entity kind {name}")))?;
                    if served.1 == EntityKind::ServiceResource {
                        wanted.push((served.0, Which::FabricResource));
                    }
                    wanted.push((served.0, Which::Machine(served.1)));
                }
                wanted.sort_by_key(|(name, which)| {
                    (name.as_bytes(), *which != Which::FabricResource)
                });
                wanted.dedup();
            }
        }
        if request.hierarchy_scope.is_some()
            && wanted.iter().any(|(_, which)| match which {
                Which::Domain | Which::FabricResource => true,
                Which::Machine(kind) => !matches!(
                    kind,
                    EntityKind::Device
                        | EntityKind::Panel
                        | EntityKind::RackEquipment
                        | EntityKind::Rack
                ),
            })
        {
            return Err(crate::query_facade::QueryError::InvalidHierarchyKinds.into());
        }
        if let Some(scope) = &request.hierarchy_scope {
            self.check_hierarchy_scope(&scope.to_string())?;
        }
        let metadata = self.metadata(request.context.as_ref())?;
        let cancelled = || cancel.is_cancelled();
        let machine = &self.machine;
        let annotate = |summary| {
            if include {
                crate::term_inspect::summary_with_properties(
                    self,
                    summary,
                    names.as_deref(),
                    &cancel,
                )
                .map_err(term_session_to_page_error)
            } else {
                Ok(summary)
            }
        };

        let owner_member_kinds: Option<Vec<_>> = wanted
            .iter()
            .filter_map(|&(_, which)| match which {
                Which::Machine(
                    kind @ (EntityKind::FabricPort
                    | EntityKind::InternalComponent
                    | EntityKind::InternalPort
                    | EntityKind::ServiceResource),
                ) => Some(Some(kind)),
                Which::FabricResource | Which::Domain => None,
                _ => Some(None),
            })
            .collect();
        let total = if no_connect && !wanted.is_empty() {
            Some(machine.no_connect_total(exact_owner.as_deref())?)
        } else if scope.is_none() || no_connect {
            let mut total = 0u128;
            for (_, which) in &wanted {
                let count = match which {
                    Which::Machine(kind) => machine.listing_total(*kind)?,
                    Which::FabricResource => machine.fabric_resource_entities().len() as u128,
                    Which::Domain => self.domain_catalog()?.count(),
                };
                total = total
                    .checked_add(count)
                    .ok_or_else(|| unsupported("listing count overflow"))?;
            }
            Some(total)
        } else if let (Some(owner), Some(kinds)) = (exact_owner.as_deref(), owner_member_kinds) {
            Some(machine.owned_member_total(owner, &kinds)?)
        } else {
            None
        }
        .and_then(|total| u64::try_from(total).ok())
        .filter(|total| *total <= 9_007_199_254_740_991);
        Ok(self.pager.page_walk(
            PageOperation::Entities,
            PageRequest::Entities(request),
            metadata,
            self.catalog,
            total,
            cancel.clone(),
            |resume, want| {
                // The resume names the kind and the address cursor after the last row given.
                let mut domain_after: Option<(usize, u128)> = None;
                let mut fabric_resource_offset = 0usize;
                let (mut from, mut cursor) = match resume {
                    Some(bytes) if bytes.first() == Some(&DOMAIN_RESUME) => {
                        let invalid = || PageError::InvalidCursor;
                        let class = u32::from_be_bytes(
                            bytes
                                .get(1..5)
                                .ok_or_else(invalid)?
                                .try_into()
                                .map_err(|_| invalid())?,
                        );
                        let instance = u128::from_be_bytes(
                            bytes
                                .get(5..21)
                                .ok_or_else(invalid)?
                                .try_into()
                                .map_err(|_| invalid())?,
                        );
                        domain_after = Some((class as usize, instance));
                        let at = wanted
                            .iter()
                            .position(|(_, k)| matches!(k, Which::Domain))
                            .ok_or(PageError::InvalidCursor)?;
                        (at, None)
                    }
                    Some(bytes) if bytes.first() == Some(&FABRIC_RESOURCE_RESUME) => {
                        let offset = u64::from_be_bytes(
                            bytes[1..]
                                .try_into()
                                .map_err(|_| PageError::InvalidCursor)?,
                        );
                        fabric_resource_offset =
                            usize::try_from(offset).map_err(|_| PageError::InvalidCursor)?;
                        let at = wanted
                            .iter()
                            .position(|(_, kind)| *kind == Which::FabricResource)
                            .ok_or(PageError::InvalidCursor)?;
                        (at, None)
                    }
                    Some(bytes) => {
                        let (kind, cursor) = decode_resume(bytes)?;
                        let at = wanted
                            .iter()
                            .position(|(_, k)| matches!(k, Which::Machine(m) if *m == kind))
                            .ok_or(PageError::InvalidCursor)?;
                        (at, Some(cursor))
                    }
                    None => (0, None),
                };
                let mut rows = Vec::new();
                while from < wanted.len() && rows.len() < want {
                    if cancelled() {
                        return Err(PageError::Cancelled);
                    }
                    let (_, which) = wanted[from];
                    if which == Which::FabricResource {
                        if exact_owner.is_none() {
                            for (index, located) in machine
                                .fabric_resource_entities()
                                .iter()
                                .enumerate()
                                .skip(fabric_resource_offset)
                                .take(want - rows.len())
                            {
                                let mut resume = vec![FABRIC_RESOURCE_RESUME];
                                resume.extend_from_slice(&((index + 1) as u64).to_be_bytes());
                                rows.push(WalkRow {
                                    item: annotate(
                                        self.summary(located)
                                            .map_err(term_session_to_page_error)?,
                                    )?,
                                    resume,
                                });
                            }
                        }
                        from += 1;
                        continue;
                    }
                    let Which::Machine(kind) = which else {
                        if exact_owner.is_some() {
                            // A reachability domain has no owner path.
                            from += 1;
                            continue;
                        }
                        // The declared domains, one entity each, in natural name order.
                        let after = domain_after.take();
                        for ((class, instance), summary) in self
                            .domain_entities(after, want - rows.len())
                            .map_err(term_session_to_page_error)?
                        {
                            let mut resume = vec![DOMAIN_RESUME];
                            resume.extend_from_slice(&(class as u32).to_be_bytes());
                            resume.extend_from_slice(&instance.to_be_bytes());
                            rows.push(WalkRow {
                                item: annotate(summary)?,
                                resume,
                            });
                        }
                        from += 1;
                        cursor = None;
                        continue;
                    };
                    let mut more;
                    loop {
                        if cancelled() {
                            return Err(PageError::Cancelled);
                        }
                        let page = if kind == EntityKind::ServiceResource {
                            machine.page_internal_resources(
                                scope.as_deref(),
                                cursor.as_ref(),
                                want - rows.len(),
                            )
                        } else {
                            machine.page_scoped(
                                &[kind],
                                scope.as_deref(),
                                cursor.as_ref(),
                                want - rows.len(),
                            )
                        }
                        .map_err(|error| match error {
                            TermError::Cursor(_) if cursor.is_some() => PageError::InvalidCursor,
                            TermError::Cursor(message) | TermError::Store(message) => {
                                PageError::Projection(crate::projection::ProjectionError::Io(
                                    std::io::Error::other(message),
                                ))
                            }
                        })?;
                        for located in &page.items {
                            // The position after the last item scanned, kept or not.
                            let here = AddressCursor {
                                address: located.owner.clone(),
                                kind_rank: kind_rank(located.kind),
                                key: located.key.clone(),
                            };
                            let (entity, label) =
                                self.identity(located).map_err(term_session_to_page_error)?;
                            if no_connect
                                && !self
                                    .declares_no_connect(&entity)
                                    .map_err(term_session_to_page_error)?
                            {
                                continue;
                            }
                            if let Some(owner) = &exact_owner {
                                let reference: crate::generated::RtEntityRef =
                                    serde::Deserialize::deserialize(&entity)
                                        .map_err(|_| PageError::RecordIdentity)?;
                                if crate::entities::entity_owner_path(&reference)
                                    != Some(owner.as_str())
                                {
                                    continue;
                                }
                            }
                            let item = self
                                .summary_from_identity(located, entity, label)
                                .map_err(term_session_to_page_error)?;
                            rows.push(WalkRow {
                                item: annotate(item)?,
                                resume: encode_resume(located.kind, &here),
                            });
                        }
                        more = page.next.is_some();
                        cursor = page.next;
                        if !more || rows.len() >= want {
                            break;
                        }
                    }
                    if more && rows.len() >= want {
                        break;
                    }
                    from += 1;
                    cursor = None;
                }
                Ok(rows)
            },
        )?)
    }

    /// Page every captured file, directory and directory-entry record.
    pub fn list_dependencies(
        &self,
        request: &RtListDependenciesRequest,
        cancel: Cancellation,
    ) -> Result<EncodedReply, TermSessionError> {
        self.query_in_snapshot(&request.snapshot, cancel, |cancel| {
            self.list_dependencies_inner(request, cancel)
        })
    }

    pub(crate) fn list_dependencies_inner(
        &self,
        request: &RtListDependenciesRequest,
        cancel: Cancellation,
    ) -> Result<EncodedReply, TermSessionError> {
        let mut rows = std::collections::BTreeMap::new();
        for record in self.snapshot.inputs.dependencies_iter() {
            if cancel.is_cancelled() {
                return Err(TermSessionError::Cancelled);
            }
            let value = serde_json::to_value(record)?;
            let PageKey::Identity(key) = PageOperation::Dependencies.key(&value)? else {
                return Err(PageError::RecordIdentity.into());
            };
            rows.insert(key, value);
        }
        let keys: Vec<String> = rows.keys().cloned().collect();
        let metadata = self.metadata(request.context.as_ref())?;
        Ok(self.pager.page_walk(
            PageOperation::Dependencies,
            PageRequest::Dependencies(request),
            metadata,
            self.catalog,
            Some(keys.len() as u64),
            cancel.clone(),
            |resume, want| {
                let start = match resume {
                    Some(bytes) => {
                        let key =
                            std::str::from_utf8(bytes).map_err(|_| PageError::InvalidCursor)?;
                        keys.partition_point(|k| k.as_str() <= key)
                    }
                    None => 0,
                };
                Ok(keys[start..]
                    .iter()
                    .take(want)
                    .map(|key| WalkRow {
                        item: rows[key].clone(),
                        resume: key.as_bytes().to_vec(),
                    })
                    .collect())
            },
        )?)
    }
}

fn term_session_to_page_error(error: TermSessionError) -> PageError {
    match error {
        TermSessionError::Cancelled => PageError::Cancelled,
        TermSessionError::Page(page) => page,
        TermSessionError::Query(crate::query_facade::QueryError::Projection(projection)) => {
            PageError::Projection(projection)
        }
        TermSessionError::Query(crate::query_facade::QueryError::Cancelled) => PageError::Cancelled,
        TermSessionError::Query(crate::query_facade::QueryError::Page(page)) => page,
        TermSessionError::Query(crate::query_facade::QueryError::Json(err))
        | TermSessionError::Json(err) => PageError::Json(err),
        TermSessionError::Contract(err)
        | TermSessionError::Query(crate::query_facade::QueryError::Contract(err)) => {
            PageError::Contract(err)
        }
        TermSessionError::Term(TermError::Cursor(_)) => PageError::InvalidCursor,
        TermSessionError::Term(TermError::Store(message))
        | TermSessionError::Unsupported(message)
        | TermSessionError::Changed(message) => PageError::Projection(
            crate::projection::ProjectionError::Io(std::io::Error::other(message)),
        ),
        other => PageError::Projection(crate::projection::ProjectionError::Io(
            std::io::Error::other(other.to_string()),
        )),
    }
}

fn kind_rank(kind: EntityKind) -> u8 {
    EntityKind::ALL
        .iter()
        .position(|k| *k == kind)
        .expect("a kind") as u8
}

/// A resume payload: the kind rank, then the address cursor's address and key, length-prefixed.
fn encode_resume(kind: EntityKind, cursor: &AddressCursor) -> Vec<u8> {
    let mut out = vec![kind_rank(kind), cursor.kind_rank];
    for part in [&cursor.address, &cursor.key] {
        out.extend_from_slice(&(part.len() as u32).to_be_bytes());
        out.extend_from_slice(part.as_bytes());
    }
    out
}

fn decode_resume(bytes: &[u8]) -> Result<(EntityKind, AddressCursor), PageError> {
    let invalid = || PageError::InvalidCursor;
    let kind = *EntityKind::ALL
        .get(usize::from(*bytes.first().ok_or_else(invalid)?))
        .ok_or_else(invalid)?;
    let kind_rank = *bytes.get(1).ok_or_else(invalid)?;
    let mut at = 2;
    let mut take = || -> Result<String, PageError> {
        let len = u32::from_be_bytes(
            bytes
                .get(at..at + 4)
                .ok_or_else(invalid)?
                .try_into()
                .map_err(|_| invalid())?,
        ) as usize;
        at += 4;
        let part = bytes.get(at..at + len).ok_or_else(invalid)?;
        at += len;
        String::from_utf8(part.to_vec()).map_err(|_| invalid())
    };
    let address = take()?;
    let key = take()?;
    Ok((
        kind,
        AddressCursor {
            address,
            kind_rank,
            key,
        },
    ))
}

impl TermSession {
    /// Whether the model stores any row of `table` (in any term).
    fn stores_rows_of(&self, table: fabric_model::normalized::Table) -> bool {
        self.machine
            .records()
            .model()
            .rows
            .keys()
            .any(|key| key.table == table)
    }

    /// The count of the devices and internal components of the whole design.
    fn counts(&self) -> Result<(u128, u128), TermSessionError> {
        let below = self.machine.count_below("")?;
        let root = self.machine.view_at("")?;
        let components: u128 = root
            .internal_topology
            .as_ref()
            .map(|topology| {
                topology
                    .instances
                    .iter()
                    .map(|instance| instance.topology.components.len() as u128)
                    .sum()
            })
            .unwrap_or(0);
        Ok((
            below.devices + root.devices.len() as u128,
            below.internal_components + components,
        ))
    }

    /// The shared resolve reply of the current development contract.
    pub fn resolve_metadata(&self, cancel: Cancellation) -> Result<EncodedReply, TermSessionError> {
        self.with_freshness(cancel, |cancel| self.resolve_metadata_inner(cancel))
    }

    fn resolve_metadata_inner(
        &self,
        cancel: Cancellation,
    ) -> Result<EncodedReply, TermSessionError> {
        let (devices, components) = self.counts()?;
        let to_count = |n: u128| {
            u64::try_from(n).map_err(|_| unsupported("a count past 2^64 in the resolve summary"))
        };
        let mut value = self.metadata(None)?;
        let mut dependencies = 0u64;
        for _ in self.snapshot.inputs.dependencies_iter() {
            dependencies += 1;
        }
        value["contract_version"] = json!(crate::contract::CONTRACT_VERSION);
        value["status"] = json!("ok");
        value["engine"] = serde_json::to_value(self.snapshot.engine())?;
        value["validation"] =
            json!({"decode":"passed","identities":"passed","full_report":"not_run"});
        value["summary"] =
            json!({"devices":to_count(devices)?,"internal_components":to_count(components)?});
        value["dependencies"] =
            json!({"count":dependencies,"query_tool":"computwin_list_dependencies"});
        Ok(EncodedReply::encode(
            value,
            <crate::generated::RtResolveResponse as crate::contract::Contract>::SCHEMA,
            crate::contract::DecodeOptions {
                ..self.reply_options()
            },
            &cancel,
        )?)
    }

    pub(crate) fn reply_options(&self) -> crate::contract::DecodeOptions<'static> {
        let (max_bytes, resource_policy) = self.pager.reply_bound();
        crate::contract::DecodeOptions {
            max_bytes,
            resource_policy,
            ..Default::default()
        }
    }

    /// The model-derived part of a brief: the hardware groups (each naming its first entity in
    /// listing order) and the producer's disclosures. Per (term, context) group, never per
    /// placement: a group's count is the placements of its context times what one holds.
    fn brief_core(&self, cancel: &Cancellation) -> Result<Value, TermSessionError> {
        use fabric_model::normalized::Table;
        let records = self.machine.records();
        let mut stand_ins = Vec::new();
        // group key -> (group, count, (kind, path) of the first entity, its kind)
        let mut groups: std::collections::BTreeMap<String, (Value, u128, (u8, String))> =
            Default::default();
        for term_group in self.machine.term_groups() {
            if cancel.is_cancelled() {
                return Err(TermSessionError::Cancelled);
            }
            let placed = records
                .placement(&term_group.example)
                .map_err(|error| TermError::Store(error.to_string()))?;
            let disclosures = records
                .has_disclosure_rows(placed.term, Table::ComponentStandIns)
                .then(|| records.disclosures_at(&term_group.example))
                .transpose()
                .map_err(|error| TermError::Store(error.to_string()))?;
            let view = self.machine.view_at(&term_group.example)?;
            let mut candidates: Vec<(u8, &str, Option<&str>, String, Value)> = Vec::new();
            for device in &view.devices {
                let facts = device.hardware_facts.as_ref();
                candidates.push((
                    0,
                    "device",
                    facts.map(|v| v.specification_id.as_str()),
                    device.path.clone(),
                    json!({
                        "node_kind":device.node_kind,
                        "configured_gpu_count":facts.and_then(|v| v.configured_gpu_count),
                        "capacity_bytes":facts.and_then(|v| v.capacity_bytes),
                    }),
                ));
            }
            if let Some(topology) = &view.internal_topology {
                for instance in &topology.instances {
                    for component in &instance.topology.components {
                        candidates.push((
                            1,
                            "internal_component",
                            component.specification_id.as_deref(),
                            fabric_model::internal_graph::component_path(
                                &instance.owner_path,
                                &component.id,
                            ),
                            json!({
                                "component_kind":component.kind, "core_count":component.core_count,
                                "capacity_bytes":component.capacity_bytes, "pcie":component.pcie,
                                "logical_forwarding":component.forwarding,
                                "port_count":component.ports.len(), "port_modes":component.port_modes,
                            }),
                        ));
                    }
                }
            }
            for (rank, kind, id, path, facts) in candidates {
                let definition = id
                    .and_then(|_| self.machine.bound_specification(&path))
                    .map(crate::resolve::json_digest);
                let stand_in = disclosures
                    .as_ref()
                    .is_some_and(|slice| slice.component_stand_ins.contains_key(&path));
                let group = json!({"entity_kind":kind,"specification_id":id,"facts":facts,
                    "bound_sha256":definition,"stand_in":stand_in});
                let key = serde_json::to_string(&group)?;
                let entry = groups
                    .entry(key)
                    .or_insert_with(|| (group, 0, (rank, path.clone())));
                entry.1 += term_group.count;
                let first = (rank, path);
                let earlier =
                    entry.2 .0.cmp(&first.0).then_with(|| {
                        fabric_model::path_order::compare_paths(&entry.2 .1, &first.1)
                    });
                if earlier.is_gt() {
                    entry.2 = first;
                }
            }
            if let Some(slice) = disclosures {
                let count = usize::try_from(term_group.count)
                    .map_err(|_| unsupported("stand-in count overflows usize"))?;
                for (path, facts) in slice.component_stand_ins {
                    stand_ins.push((path, facts, count));
                }
            }
        }
        let mut hardware_groups = Vec::with_capacity(groups.len());
        for (_, (mut group, count, (rank, path))) in groups {
            let id = group["specification_id"].as_str().map(str::to_owned);
            let definition = id
                .as_ref()
                .and(self.machine.bound_specification(&path))
                .cloned();
            let specification = match &definition {
                Some(definition) => json!({
                    "state": if group["stand_in"] == true { "stand_in" } else { "known" },
                    "id":id, "sha256":crate::resolve::json_digest(definition), "definition":definition}),
                None => json!({"state":"unknown", "id":id, "reason":"not_modeled"}),
            };
            let object = group.as_object_mut().expect("group object");
            for internal in ["specification_id", "bound_sha256", "stand_in"] {
                object.remove(internal);
            }
            group["specification"] = specification;
            group["count"] = json!(u64::try_from(count)
                .map_err(|_| unsupported("a hardware group count past 2^64"))?);
            // The key of the first entity in listing order; `brief` locates it.
            group["example_entity"] = json!({
                "kind": if rank == 0 { "device" } else { "internal_component" },
                "path": path,
            });
            hardware_groups.push(group);
        }
        let mut brief = json!({"hardware_groups":hardware_groups});
        if let Some(summary) = fabric_model::stand_ins::summarize_weighted(
            stand_ins
                .iter()
                .map(|(path, facts, count)| (path.as_str(), facts.as_slice(), *count)),
        )
        .map_err(TermError::Store)?
        {
            brief["stand_ins"] = serde_json::to_value(summary)?;
        }
        if self.stores_rows_of(Table::ComponentOmissions) {
            if let Some(summary) = records
                .omission_summary()
                .map_err(|error| TermError::Store(error.to_string()))?
            {
                brief["omissions"] = serde_json::to_value(summary)?;
            }
        }
        let producer = self.machine.producer();
        if !producer.isolation_findings.is_empty() {
            brief["isolation_findings"] = serde_json::to_value(&producer.isolation_findings)?;
        }
        if !producer.power_budgets.is_empty() {
            brief["power_budgets"] = serde_json::to_value(&producer.power_budgets)?;
        }
        Ok(brief)
    }

    fn brief(&self, cancel: &Cancellation) -> Result<Value, TermSessionError> {
        let core = self.brief_core(cancel)?;
        let mut hardware_groups = core["hardware_groups"]
            .as_array()
            .expect("brief core hardware groups")
            .clone();
        for group in &mut hardware_groups {
            let entity = group
                .as_object_mut()
                .and_then(|group| group.remove("example_entity"))
                .expect("brief core example entity");
            let path = entity["path"].as_str().unwrap_or_default().to_owned();
            let kind = if entity["kind"] == "device" {
                EntityKind::Device
            } else {
                EntityKind::InternalComponent
            };
            let located = self
                .machine
                .locate(kind, &path)?
                .ok_or_else(|| unsupported(format!("example device {path} is not located")))?;
            group["example"] = self.summary(&located)?;
        }
        let mut brief = json!({"format":"computwin.target-programming-brief.v1", "version":1,
            "snapshot":self.handle, "source":self.snapshot.source(),
            "hardware_groups":hardware_groups,
            "runtime":{"state":"unknown", "reason":"no verified runtime contract supplied"}});
        for key in [
            "stand_ins",
            "omissions",
            "isolation_findings",
            "power_budgets",
        ] {
            if let Some(value) = core.get(key) {
                brief[key] = value.clone();
            }
        }
        Ok(brief)
    }

    /// Compact source-bound hardware groups, as `TargetSession::programming_brief`.
    pub fn programming_brief(&self, cancel: Cancellation) -> Result<Value, TermSessionError> {
        self.with_freshness(cancel, |cancel| {
            let brief = self.brief(&cancel)?;
            crate::target_session::conform_document("target-brief.schema.json", &brief)
                .map_err(|error| unsupported(error.to_string()))?;
            Ok(brief)
        })
    }

    /// The compact local programming description, as `TargetSession::describe`.
    pub fn describe(
        &self,
        cancel: Cancellation,
    ) -> Result<crate::target_session::TargetDescription, TermSessionError> {
        self.with_freshness(cancel, |cancel| {
            let brief = self.brief(&cancel)?;
            let resolved = self.resolve_metadata_inner(cancel)?;
            let mut value = resolved.value().clone();
            let fields = value.as_object_mut().expect("resolve metadata object");
            let query_version = fields
                .remove("contract_version")
                .expect("resolve contract version");
            fields.insert("query_contract_version".into(), query_version);
            fields.insert("format".into(), json!("computwin.target-description.v1"));
            fields.insert("version".into(), json!(1));
            fields.insert("hardware_groups".into(), brief["hardware_groups"].clone());
            fields.insert("runtime".into(), brief["runtime"].clone());
            for key in [
                "stand_ins",
                "omissions",
                "isolation_findings",
                "power_budgets",
            ] {
                if let Some(found) = brief.get(key) {
                    fields.insert(key.into(), found.clone());
                }
            }
            crate::target_session::conform_document("target-description.schema.json", &value)
                .map_err(|error| unsupported(error.to_string()))?;
            Ok(crate::target_session::TargetDescription::new(value))
        })
    }
}

#[cfg(test)]
mod listing_catalog_tests {
    use super::*;
    use crate::{
        domains_reader::SUMMARY_BUILDS, input::CaptureLimits,
        term_machine::FABRIC_RESOURCE_LISTING_BUILDS,
    };
    use fabric_engine::model_store;

    #[test]
    fn mixed_kind_cursor_pages_reuse_the_sealed_domain_and_service_catalogs() {
        let design = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/striped-row-800g/design.v");
        let dir = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(
            &design,
            dir.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let path = dir.path().join(model_store::MODEL_FILE);
        let options = ResolveOptions {
            roots: vec![dir.path().to_owned()],
            capture_limits: CaptureLimits::default(),
            engine: serde_json::from_value(
                json!({"version":"native-test","build_id":"native-tests"}),
            )
            .unwrap(),
        };
        let session = TermSession::open(&path, &options, false).unwrap();
        let list = |limit, cursor: Option<Value>| {
            let mut request = json!({
                "contract_version": 1,
                "snapshot": session.snapshot_handle(),
                "kinds": ["device", "reachability_domain", "service_resource"],
                "page_size": limit,
            });
            if let Some(cursor) = cursor {
                request["cursor"] = cursor;
            }
            session
                .list_entities(
                    &serde_json::from_value(request).unwrap(),
                    Cancellation::default(),
                )
                .unwrap()
        };
        let full = list(1000, None);
        let expected = full.value()["items"].as_array().unwrap();
        assert!(expected.len() >= 8);
        assert!(expected
            .iter()
            .any(|item| item["entity"]["kind"] == "reachability_domain"));

        let mut cursor = None;
        SUMMARY_BUILDS.set(0);
        FABRIC_RESOURCE_LISTING_BUILDS.set(0);
        for want in expected.iter().take(8) {
            let page = list(1, cursor);
            let reply = page.value();
            assert_eq!(
                reply["items"].as_array().unwrap(),
                std::slice::from_ref(want)
            );
            assert_eq!(reply["total_count"], full.value()["total_count"]);
            assert!(reply["next_cursor"].is_string());
            cursor = Some(reply["next_cursor"].clone());
        }
        let builds = (SUMMARY_BUILDS.get(), FABRIC_RESOURCE_LISTING_BUILDS.get());
        eprintln!("warm mixed pages rebuilt {builds:?} domain and service catalogs");
        assert_eq!(builds, (0, 0));
    }

    type BeforeCaptureHook = Box<dyn FnOnce(&Path)>;
    std::thread_local! {
        static BEFORE_CAPTURE: std::cell::RefCell<Option<BeforeCaptureHook>> =
            const { std::cell::RefCell::new(None) };
    }

    pub(super) fn run_before_capture_hook(source: &Path) {
        if let Some(hook) = BEFORE_CAPTURE.with(|slot| slot.borrow_mut().take()) {
            hook(source);
        }
    }

    #[cfg(unix)]
    #[test]
    fn frozen_open_captures_coherent_file_identity_across_atomic_rename() {
        let design = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/designs/striped-row-800g/design.v");
        let dir = tempfile::tempdir().unwrap();
        model_store::physical::build_archive(
            &design,
            dir.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let path = dir.path().join(model_store::MODEL_FILE);
        let options = ResolveOptions {
            roots: vec![dir.path().to_owned()],
            capture_limits: CaptureLimits::default(),
            engine: serde_json::from_value(
                json!({"version":"native-test","build_id":"native-tests"}),
            )
            .unwrap(),
        };
        BEFORE_CAPTURE.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(|source: &Path| {
                let replacement = source.with_extension("sqlite.next");
                std::fs::copy(source, &replacement).unwrap();
                std::fs::rename(&replacement, source).unwrap();
            }));
        });
        let session = TermSession::open(&path, &options, true).unwrap();
        session
            .verify_current(Cancellation::default())
            .expect("frozen_files must match the file capture_machine actually read");
    }
}
