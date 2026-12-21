//! The viewer's source from a sealed term model (RT-ARCH-1039): requests answered from the
//! stored terms by address, with no flat `FabricDef`.
//!
//! Every row of a term is stored relative to one placement of it ([`fabric_model::normalized::REL`]).
//! A path is read by resolving it down the cell chain (including placement variants) and
//! reading, at each level of the chain, the rows of that level's term made absolute at the
//! placement path of that level. The cost is the depth of the path times the rows of the terms
//! on it, never the placements.
use crate::hierarchy::{hierarchy_row, page, HierarchyQuery};
use anyhow::{ensure, Context, Result};
use fabric_engine::model_store::StoredModel;
use fabric_engine::term_graph::{
    local_graph::LocalGraphs,
    physical_cuts::{wired_optical_partition, WiredComponents},
    TermGraphs,
};
use fabric_model::normalized::{absolutize, RowKey, Table, TermKey};
use serde_json::Value;
use std::borrow::Cow;
use std::sync::OnceLock;

enum ViewWiring {
    Loaded,
    Physical(OnceLock<std::result::Result<TermGraphs, String>>),
}

/// A historical graph admitted with the normalized model and the panel identities it can fail.
pub struct HistoricalCompanion {
    pub graph: std::sync::Arc<fabric_graph::FabricGraph>,
    pub panel_names: Vec<String>,
}

/// A verified store and the loaded terms of a sealed term model.
pub struct TermModel {
    pub(crate) stored: std::sync::Arc<StoredModel>,
    wiring: ViewWiring,
    companion: Option<HistoricalCompanion>,
    /// The scoped record builder over the same model (built on first use).
    scoped: std::sync::OnceLock<
        std::result::Result<fabric_engine::scoped_records::ScopedRecords, String>,
    >,
    routes: std::sync::OnceLock<
        std::result::Result<fabric_engine::term_graph::local_graph::LocalGraphs, String>,
    >,
    intact_components: OnceLock<Option<WiredComponents>>,
    cable_cuts: std::sync::OnceLock<
        std::result::Result<fabric_engine::term_graph::cable_impact::CableCutIndex, String>,
    >,
    pub(crate) diagram_racks: std::sync::OnceLock<Option<crate::term_diagram::RackDiagramOrder>>,
    /// Adjacent scope requests commonly display equipment in the same rack.
    pub(crate) recent_rack_diagram:
        std::sync::Mutex<Option<(String, crate::term_scope::RackDiagramRows)>>,
    /// Per-instance token for correlating navigation across a viewer reload.
    pub navigation_session: std::sync::Arc<str>,
}

impl TermModel {
    pub fn from_shared(stored: std::sync::Arc<StoredModel>) -> Self {
        Self {
            stored,
            wiring: ViewWiring::Loaded,
            companion: None,
            scoped: std::sync::OnceLock::new(),
            routes: std::sync::OnceLock::new(),
            intact_components: OnceLock::new(),
            cable_cuts: std::sync::OnceLock::new(),
            diagram_racks: std::sync::OnceLock::new(),
            recent_rack_diagram: std::sync::Mutex::new(None),
            navigation_session: crate::state::new_navigation_session(),
        }
    }

    pub fn with_companion(mut self, companion: HistoricalCompanion) -> Self {
        self.companion = Some(companion);
        self
    }

    pub fn companion(&self) -> Option<&HistoricalCompanion> {
        self.companion.as_ref()
    }

    /// Resolve wiring from the admitted physical records when its first consumer asks.
    pub fn from_physical_records(stored: std::sync::Arc<StoredModel>) -> Self {
        let mut model = Self::from_shared(stored);
        model.wiring = ViewWiring::Physical(OnceLock::new());
        model
    }

    fn wiring(&self) -> Result<Cow<'_, TermGraphs>> {
        match &self.wiring {
            ViewWiring::Loaded => Ok(Cow::Borrowed(&self.stored.graph)),
            ViewWiring::Physical(cache) => cache
                .get_or_init(|| {
                    fabric_engine::term_graph::derive::derive(&self.stored)
                        .map_err(|error| format!("{error:#}"))
                })
                .as_ref()
                .map(Cow::Borrowed)
                .map_err(|error| anyhow::anyhow!("{error}")),
        }
    }

    pub(crate) fn cut_cable(
        &self,
        name: &str,
    ) -> Result<fabric_engine::term_graph::cable_impact::CableCutCounts> {
        let cuts = self
            .cable_cuts
            .get_or_init(|| {
                let graph = self.wiring().map_err(|error| format!("{error:#}"))?;
                fabric_engine::term_graph::cable_impact::CableCutIndex::with_graph(
                    &self.stored,
                    &graph,
                )
                .map_err(|error| format!("{error:#}"))
            })
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        cuts.cut(&self.stored.model, name)
    }

    /// The rollup of the model: counts by kind below one placement of each term.
    pub(crate) fn rollup(&self) -> Result<&std::collections::BTreeMap<(TermKey, String), u128>> {
        Ok(self.scoped()?.rollup())
    }

    /// The scoped record builder of the model.
    pub(crate) fn scoped(&self) -> Result<&fabric_engine::scoped_records::ScopedRecords> {
        self.scoped
            .get_or_init(|| {
                fabric_engine::scoped_records::ScopedRecords::new(self.stored.clone())
                    .map_err(|error| format!("{error:#}"))
            })
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))
    }

    pub(crate) fn packet_path_usage(
        &self,
    ) -> Result<Option<fabric_engine::build::paths::PlainCablePathUsage>> {
        use fabric_engine::build::paths::prove_plain_cable_path_usage_from;
        let graph = self.wiring()?;
        prove_plain_cable_path_usage_from(
            &self.stored,
            &[graph.packed("tg_link")],
            &[graph.packed("tg_closed")],
        )
    }

    pub(crate) fn nearby_route_graph(&self, from: &str, to: &str) -> Option<LocalGraphs> {
        let tables = &self.stored.model.present;
        if self.routes.get().is_some()
            || !matches!(&self.wiring, ViewWiring::Physical(_))
            || !tables.contains(&Table::DomainDecls)
            || !tables.contains(&Table::TopoLogicalLinks)
        {
            return None;
        }
        // An inconclusive projection defers to the complete route reader, which
        // reports its own evidence and errors for unsupported or malformed inputs.
        let components = self
            .intact_components
            .get_or_init(|| wired_optical_partition(&self.stored, 0).ok().flatten())
            .as_ref()?;
        let mut graph = components
            .nearby_route_graph(&self.stored, from, to)
            .ok()??;
        fabric_engine::term_graph::local_graph::classify_unranked_compute_interiors(
            &mut graph,
            &self.stored.model,
        );
        Some(graph)
    }

    pub(crate) fn route_graphs(
        &self,
    ) -> Result<&fabric_engine::term_graph::local_graph::LocalGraphs> {
        use fabric_engine::term_graph::local_graph::{
            classify_unranked_compute_interiors, rows_with_logical_incidence, LocalGraphs,
        };
        self.routes
            .get_or_init(|| {
                let model = &self.stored.model;
                let graph = self.wiring().map_err(|error| format!("{error:#}"))?;
                if graph.row_count("tg_chain") == 0
                    && model.rows.keys().any(|key| key.table == Table::Cables)
                {
                    return Err("the model does not carry its closed cable routes".to_owned());
                }
                let rows = rows_with_logical_incidence(model, &graph)
                    .map_err(|error| format!("{error:#}"))?;
                drop(graph);
                let mut graphs = LocalGraphs::from_owned_rows(rows, i64::from(model.root.0))
                    .map_err(|error| format!("{error:#}"))?;
                classify_unranked_compute_interiors(&mut graphs, model);
                Ok(graphs)
            })
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))
    }

    /// The part kind of a term, when it has one.
    pub(crate) fn kind_of(&self, term: TermKey) -> Option<&str> {
        let key = RowKey {
            term: self.base_of(term),
            table: Table::Nets,
            key: String::new(),
        };
        self.stored.model.rows.get(&key)?.get("kind")?.as_str()
    }

    fn levels(&self, path: &str) -> Result<Vec<(TermKey, String)>> {
        let placement = self.scoped()?.placement(path)?;
        let mut levels = vec![(self.stored.model.root, String::new())];
        let mut at = String::new();
        for cell in placement.chain {
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(&cell.local);
            levels.push((cell.term, at.clone()));
        }
        Ok(levels)
    }

    /// The rows of `table` of `term`, in key order, made absolute at `placement`.
    fn rows(
        &self,
        term: TermKey,
        table: Table,
        placement: &str,
    ) -> impl Iterator<Item = Value> + '_ {
        let start = RowKey {
            term,
            table,
            key: String::new(),
        };
        let placement = placement.to_owned();
        self.stored
            .model
            .rows
            .range(start..)
            .take_while(move |(k, _)| k.term == term && k.table == table)
            .map(move |(_, row)| absolutize(row.clone(), &placement))
    }

    /// A switch record enclosing a route vertex may give its internal hub a tier.
    pub(crate) fn switch_owns_part(&self, part: &str) -> Result<bool> {
        self.scoped()?.switch_owns_part(part)
    }

    /// The placement chain is authoritative. A generated cell name may contain
    /// slashes that are not independently navigable scopes.
    pub(super) fn interior(&self, scope: &str) -> Result<Value> {
        use fabric_model::internal_topology::InternalTopologyInstance;
        use serde_json::json;

        let levels = self.levels(scope)?;
        let chain: Vec<_> = levels
            .iter()
            .skip(1)
            .map(|(term, path)| json!({"address": path, "kind": self.kind_of(*term)}))
            .collect();
        let mut result = json!({"chain": chain});
        if scope.is_empty() {
            return Ok(result);
        }
        // Resolve the nearest exact topology owner, including a structural
        // wrapper between the device and the first component. Never flatten
        // or expand a sibling device to construct this view.
        for (term, placement) in levels.iter().rev() {
            for row in self.rows(*term, Table::TopoInstances, placement) {
                let Some(owner) = row["owner_path"].as_str() else {
                    continue;
                };
                if !levels.iter().any(|(_, path)| path == owner) {
                    continue;
                }
                let Some(relative) = scope.strip_prefix(owner) else {
                    continue;
                };
                let relative = relative.trim_start_matches('/');
                let inside = |id: &str| {
                    relative.is_empty()
                        || id == relative
                        || id
                            .strip_prefix(relative)
                            .is_some_and(|rest| rest.starts_with('/'))
                };
                let instance: InternalTopologyInstance = serde_json::from_value(row)?;
                let topology = &instance.topology;
                let mut parts = topology.components.iter().filter(|part| inside(&part.id));
                let mut links = topology
                    .links
                    .iter()
                    .filter(|link| inside(&link.from.component) || inside(&link.to.component));
                // These are supplemental facts. Omit an over-budget attachment
                // set as a whole so a partial net cannot look like a pair.
                let components: Vec<_> = parts
                    .by_ref()
                    .take(512)
                    .map(|part| {
                        json!({
                            "id": part.id, "kind": part.kind, "parent": part.parent_component,
                            "ports": part.ports, "specification_id": part.specification_id,
                            "placement": part.placement,
                            "capacity_bytes": part.capacity_bytes.map(|n| n.to_string()),
                            "core_count": part.core_count.map(|n| n.to_string())
                        })
                    })
                    .collect();
                let attachments: Vec<_> = links.by_ref().take(2048).collect();
                result["owner"] = json!(instance.owner_path);
                if parts.next().is_some() || links.next().is_some() {
                    result["truncated"] = json!(true);
                } else {
                    result["components"] = json!(components);
                    result["links"] = json!(attachments);
                }
                return Ok(result);
            }
        }
        Ok(result)
    }

    /// `GET /api/hierarchy/children`, as the flat fabric answers it.
    pub fn hierarchy_children(&self, query: &HierarchyQuery) -> Result<Value> {
        ensure!(!query.path.is_empty(), "missing hierarchy path");
        ensure!(query.limit != Some(0), "limit must be positive");
        let levels = self.levels(&query.path)?;
        let text = |row: &Value, field: &str| row[field].as_str().map(str::to_owned);
        let racks =
            fabric_engine::build::rack_hierarchy::RackHierarchy::from_model(&self.stored.model)?;
        let mut node_exists = racks
            .as_ref()
            .map(|group| group.node(&query.path))
            .transpose()?
            .flatten()
            .is_some();
        let mut rows = Vec::new();
        let mut instances = Vec::new();
        for (term, placement) in &levels {
            for row in self.rows(*term, Table::GraphHierarchy, placement) {
                if text(&row, "path").as_deref() == Some(query.path.as_str()) {
                    node_exists = true;
                }
                if query.component.is_none()
                    && text(&row, "parent_path").as_deref() == Some(query.path.as_str())
                {
                    rows.push(hierarchy_row(
                        &text(&row, "path").unwrap_or_default(),
                        &text(&row, "local_id").unwrap_or_default(),
                        &row["kind"],
                    ));
                }
            }
            for row in self.rows(*term, Table::TopoInstances, placement) {
                if text(&row, "owner_path").as_deref() == Some(query.path.as_str()) {
                    instances.push(
                        serde_json::from_value::<
                            fabric_model::internal_topology::InternalTopologyInstance,
                        >(row)
                        .context("a topology instance row of the model")?,
                    );
                }
            }
        }
        ensure!(node_exists, "unknown hierarchy node {}", query.path);
        ensure!(instances.len() <= 1, "duplicate internal topology owner");
        if query.component.is_none() {
            if let Some(racks) = racks.as_ref().filter(|group| group.parent() == query.path) {
                return crate::hierarchy::page_with_children(
                    query,
                    racks.len(),
                    |rank| {
                        let rack = racks.at(rank)?;
                        Ok(hierarchy_row(
                            &rack.path,
                            &rack.local_id,
                            &serde_json::json!(rack.kind),
                        ))
                    },
                    instances.first(),
                );
            }
            if let Some(order) = fabric_engine::build::hierarchy_order::saved_children_order(
                &self.stored.model,
                &levels,
                &query.path,
                rows.len(),
                |index| rows[index]["path"].as_str().unwrap_or_default(),
            )? {
                rows = order
                    .into_iter()
                    .map(|index| std::mem::take(&mut rows[index]))
                    .collect();
            }
        }
        page(query, rows, instances.first())
    }
}
