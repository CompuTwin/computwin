//! The scoped listings of a term session (RT-ARCH-1039, the API contract of the ticket): the
//! response envelope, the runs of a placement's children and the cursor over its own records.
//!
//! A scope is one placement, resolved down the cell chain. Its own records come from
//! [`fabric_engine::scoped_records::ScopedRecords`] (the part rows of that placement through the
//! same materialization as a whole design); its children are runs of cells, never listed per
//! placement. Record paths are relative to the scope; the cursor is the last record's kind rank
//! and path in natural path order.
use crate::term::TermModel;
use anyhow::{bail, Result};
use fabric_model::materialized::{LengthMethod, MaterializeDefaults, MaterializedView, MvStrand};
use fabric_model::normalized::TermKey;
use fabric_model::path_order::compare_paths;
use serde::Deserialize;
use serde_json::{json, Value};
use std::cmp::Ordering;

/// Rows per page when a request names none: a page size, never a function of the model.
pub const DEFAULT_LIMIT: usize = 1000;
/// The most rows a page may ask for.
pub const MAX_LIMIT: usize = 100_000;

/// The part families of a placement, with no connector, strand or BOM records (those come with
/// the route families).
pub(crate) const PARTS: MaterializeDefaults = MaterializeDefaults {
    length_method: LengthMethod::Euclidean,
    slack_pct: 0.0,
    units: "m",
    skip_strands: true,
    skip_bom: true,
    skip_connectors: true,
};

/// The query of a scoped listing.
#[derive(Debug, Default, Deserialize)]
pub struct ScopeQuery {
    pub scope: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
    /// Opt in to placement breadcrumbs and the local component topology on layout reads.
    #[serde(default)]
    pub interior: bool,
}

/// The words of a request the contract refuses; the status is the first word.
#[derive(Debug)]
pub enum ScopeError {
    /// 400
    Bad(String),
    /// 404
    NotFound(String),
}

impl std::fmt::Display for ScopeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Bad(words) | Self::NotFound(words) => f.write_str(words),
        }
    }
}

impl std::error::Error for ScopeError {}

pub(crate) type RackDiagramRows = std::sync::Arc<Vec<Record>>;

/// One record of a listing: its kind rank (the order the families come in), its path relative to
/// the scope and its body.
pub struct Record {
    pub(super) rank: u8,
    /// The path relative to the scope.
    path: String,
    /// The path as the model spells it.
    pub(super) abs: String,
    rack: Option<String>,
    pub(super) body: Value,
}

/// Rewrite path strings in `value` that name a path at or below `scope` as relative to it.
///
/// Traverses nested objects and arrays so every descendant path (`"{scope}/..."`) is rewritten,
/// while disabling exact `text == scope` clearing on non-path enum tags, unit strings, labels,
/// and object names whose `path` does not match `scope`.
pub fn relative(value: &mut Value, scope: &str) {
    if scope.is_empty() {
        return;
    }
    relative_inner(value, scope, true);
}

fn relative_inner(value: &mut Value, scope: &str, allow_exact: bool) {
    match value {
        Value::String(text) => {
            if allow_exact && text == scope {
                text.clear();
            } else if let Some(rest) = text.strip_prefix(scope).and_then(|r| r.strip_prefix('/')) {
                *text = rest.to_owned();
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|v| relative_inner(v, scope, allow_exact)),
        Value::Object(map) => relative_object(map, scope, allow_exact),
        _ => {}
    }
}

fn relative_object(map: &mut serde_json::Map<String, Value>, scope: &str, allow_exact: bool) {
    let path_is_scope = map.get("path").and_then(Value::as_str) == Some(scope);
    for (key, val) in map.iter_mut() {
        match key.as_str() {
            // Assembly terminals carry a local terminal `id`; only `termination` clears exact scope matches.
            "terminals" => {
                if let Some(items) = val.as_array_mut() {
                    for terminal in items {
                        if let Some(term_map) = terminal.as_object_mut() {
                            for (tkey, tval) in term_map.iter_mut() {
                                relative_inner(tval, scope, tkey == "termination");
                            }
                        } else {
                            relative_inner(terminal, scope, false);
                        }
                    }
                }
            }
            // Constraint results carry a constraint `id`; only `anchors` clear exact scope matches.
            "constraint_results" => {
                if let Some(items) = val.as_array_mut() {
                    for result in items {
                        if let Some(res_map) = result.as_object_mut() {
                            for (rkey, rval) in res_map.iter_mut() {
                                relative_inner(rval, scope, rkey == "anchors");
                            }
                        } else {
                            relative_inner(result, scope, false);
                        }
                    }
                }
            }
            "name" => relative_inner(val, scope, path_is_scope),
            "tier"
            | "device_type"
            | "device_types"
            | "node_kind"
            | "position_kind"
            | "rack_position_kinds"
            | "device_position_kinds"
            | "panel_position_kinds"
            | "medium"
            | "cable_class"
            | "rack_type"
            | "template"
            | "connector_type"
            | "front_connector"
            | "back_connector"
            | "panel_type"
            | "label"
            | "role"
            | "units"
            | "direction"
            | "polarity"
            | "severity"
            | "constraint"
            | "message"
            | "suggestion"
            | "weight_source"
            | "status"
            | "policy"
            | "specification_id"
            | "form_factor"
            | "lane_mapping_unknown"
            | "violations" => relative_inner(val, scope, false),
            _ => relative_inner(val, scope, allow_exact),
        }
    }
}

fn record_of(rank: u8, key: &str, body: impl serde::Serialize, scope: &str) -> Result<Record> {
    let mut body = serde_json::to_value(body)?;
    let rack = body["rack_id"].as_str().map(str::to_owned);
    relative(&mut body, scope);
    let mut path = key.to_owned();
    let mut holder = Value::String(std::mem::take(&mut path));
    relative(&mut holder, scope);
    Ok(Record {
        rank,
        path: holder.as_str().unwrap_or_default().to_owned(),
        abs: key.to_owned(),
        rack,
        body,
    })
}

struct DiagramSpan {
    skip: u64,
    count: u64,
    offset_m: [f64; 3],
    step_m: [f64; 3],
    last: [f64; 3],
}

/// Fold the world offsets of an unopened rack run, breaking at a grid row.
fn diagram_spans(
    frame: &fabric_engine::scoped_records::FrameRun,
    address: &dyn Fn(&str) -> String,
    ranks: &crate::term_diagram::RackDiagramOrder,
    scope_mm: [i64; 3],
) -> Option<Vec<DiagramSpan>> {
    if frame.authored
        || frame.offset_mm != [0; 3]
        || frame.step_mm != [0; 3]
        || frame.rotation_udeg != 0
    {
        return None;
    }
    let scope_m = scope_mm.map(|mm| mm as f64 / 1000.0);
    let mut spans: Vec<DiagramSpan> = Vec::new();
    for skip in 0..u64::try_from(frame.count).ok()? {
        let name = match frame.first_index {
            Some(first) => frame
                .template
                .replacen("{}", &first.checked_add(skip)?.to_string(), 1),
            None => frame.first.clone(),
        };
        let position = ranks.position(&address(&name))?;
        let world = [position.x, position.y, position.z];
        let offset_m = std::array::from_fn(|i| world[i] - scope_m[i]);
        if let Some(last) = spans.last_mut() {
            let step = std::array::from_fn(|i| offset_m[i] - last.last[i]);
            if last.count == 1 || step == last.step_m {
                last.count += 1;
                last.step_m = step;
                last.last = offset_m;
                continue;
            }
        }
        spans.push(DiagramSpan {
            skip,
            count: 1,
            offset_m,
            step_m: [0.0; 3],
            last: offset_m,
        });
    }
    Some(spans)
}

impl TermModel {
    /// The base term of a term (itself unless it is a variant).
    pub(super) fn base_of(&self, term: TermKey) -> TermKey {
        self.stored
            .model
            .terms
            .get(&term)
            .and_then(|t| t.variant_of)
            .unwrap_or(term)
    }

    /// The scope placement of a request, with the contract's errors.
    pub(super) fn scope_of(
        &self,
        query: &ScopeQuery,
    ) -> std::result::Result<(String, fabric_engine::scoped_records::Placement), ScopeError> {
        let scope = query.scope.clone().unwrap_or_default();
        let scoped = self
            .scoped()
            .map_err(|error| ScopeError::Bad(format!("{error:#}")))?;
        let at = scoped
            .placement(&scope)
            .map_err(|_| ScopeError::NotFound(format!("unknown scope {scope}")))?;
        Ok((scope, at))
    }

    /// The id of a term in the `terms` dictionary: the term, and its context when it has one.
    fn term_key(term: TermKey, context: u32) -> String {
        if context == 0 {
            term.0.to_string()
        } else {
            format!("{}.{context}", term.0)
        }
    }

    /// The concrete placement's direct children, grouped by term context,
    /// frame step and authored placement provenance.
    pub(super) fn runs_and_terms(
        &self,
        scope: &str,
        at: &fabric_engine::scoped_records::Placement,
        rack_templates: bool,
        diagram: Option<(&crate::term_diagram::RackDiagramOrder, [i64; 3])>,
        term_records: &dyn Fn(TermKey, u32, Option<&str>) -> Result<Value>,
    ) -> Result<(Vec<Value>, Value)> {
        let scoped = self.scoped()?;
        let model = &self.stored.model;
        let rack_templates = rack_templates
            && model
                .present
                .contains(&fabric_model::normalized::Table::PlacementFrames);
        let children = scoped.children(at);
        let by_name: std::collections::HashMap<_, _> = children
            .iter()
            .map(|child| (child.name.as_str(), child))
            .collect();
        let address = |name: &str| {
            if scope.is_empty() {
                name.to_owned()
            } else {
                format!("{scope}/{name}")
            }
        };
        let mm = |v: [i64; 3]| v.map(|n| n as f64 / 1000.0);
        let mut runs = Vec::new();
        let mut terms = serde_json::Map::new();
        for frame in scoped.scope_cell_frames(at)? {
            let child = by_name[frame.first.as_str()];
            let kind = self.kind_of(child.term);
            let mut key = Self::term_key(child.term, child.context);
            let concrete = if rack_templates && kind == Some("rack") {
                key.push_str(if frame.authored {
                    ".framed"
                } else {
                    ".unframed"
                });
                Some(address(&frame.first))
            } else {
                None
            };
            if !terms.contains_key(&key) {
                terms.insert(
                    key.clone(),
                    json!({
                        "label": model.terms.get(&child.term).map(|t| t.label.clone()),
                        "records": term_records(child.term, child.context, concrete.as_deref())?,
                    }),
                );
            }
            let run = json!({
                "name": frame.template.rsplit('/').next().unwrap_or_default(),
                "address": address(&frame.template),
                "first": frame.first_index.unwrap_or(0),
                "count": u64::try_from(frame.count).unwrap_or(u64::MAX),
                "term": key,
                "kind": kind,
                "below": child.below.to_string(),
                "frame": {
                    "offset_m": mm(frame.offset_mm),
                    "step_m": mm(frame.step_mm),
                    "rotation_udeg": frame.rotation_udeg,
                },
            });
            let spans = diagram
                .filter(|_| kind == Some("rack"))
                .and_then(|(ranks, scope_mm)| diagram_spans(&frame, &address, ranks, scope_mm));
            if let Some(spans) = spans {
                for span in spans {
                    let mut piece = run.clone();
                    piece["first"] = json!(frame.first_index.unwrap_or(0) + span.skip);
                    piece["count"] = json!(span.count);
                    piece["diagram_frame"] =
                        json!({"offset_m": span.offset_m, "step_m": span.step_m});
                    runs.push(piece);
                }
            } else {
                runs.push(run);
            }
        }
        Ok((runs, Value::Object(terms)))
    }

    /// `GET /api/fabric/base`: the records of the scope placement itself and the runs of its
    /// children. The first root page also discloses the authored physical context.
    pub fn base(&self, query: &ScopeQuery) -> std::result::Result<Value, ScopeError> {
        let page = self.listing(query, "fabric-base", &BASE_FAMILIES, base_records)?;
        with_base_context(page, query, || {
            let facts = &self.stored.model.root_facts;
            let route_inputs = facts
                .get(fabric_engine::build::fixed_routes_terms::STORED_FACT)
                .map(|fact| &fact["inputs"]);
            let fields = BASE_CONTEXT_FIELDS
                .into_iter()
                .filter_map(|name| {
                    facts
                        .get(name)
                        .or_else(|| route_inputs.and_then(|inputs| inputs.get(name)))
                        .map(|value| (name.to_owned(), value.clone()))
                })
                .collect();
            let metadata: BaseContext = serde_json::from_value(Value::Object(fields))?;
            let diagnostics = fabric_model::fixed_routes::context_diagnostics(
                metadata.facility.as_ref(),
                &metadata.pathways,
            );
            let mut fields = serde_json::to_value(metadata)?;
            fields["constraint_results"] = serde_json::to_value(diagnostics)?;
            Ok(fields)
        })
    }

    /// `GET /api/layout`: the layout records of the scope placement itself and the runs of its
    /// children (stage 1: world metres, identity frame).
    pub fn layout(&self, query: &ScopeQuery) -> std::result::Result<Value, ScopeError> {
        let mut page = self.listing(query, "layout", &LAYOUT_FAMILIES, layout_records)?;
        if query.interior {
            page["interior"] = self
                .interior(query.scope.as_deref().unwrap_or_default())
                .map_err(|e| ScopeError::Bad(format!("{e:#}")))?;
            self.attach_rack_layouts(&mut page)
                .map_err(|e| ScopeError::Bad(format!("{e:#}")))?;
        }
        Ok(page)
    }

    /// A cabinet can be drawn by its row while the computers belong to trays
    /// further down the hierarchy. Use the same world-space, rack-local inventory
    /// that positions concrete diagram devices. Keep runs and paging unchanged.
    fn attach_rack_layouts(&self, page: &mut Value) -> Result<()> {
        const MAX_RACKS: usize = 96;
        const MAX_RECORDS: usize = 2048;
        let scope = page["scope"].as_str().unwrap_or_default();
        let join = |owner: &str, local: &str| match (owner, local) {
            ("", _) => local.to_owned(),
            (_, "") => owner.to_owned(),
            _ => format!("{owner}/{local}"),
        };
        let mut racks = std::collections::BTreeSet::new();
        if page["interior"]["chain"]
            .as_array()
            .and_then(|c| c.last())
            .is_some_and(|p| p["kind"] == "rack")
        {
            racks.insert(scope.to_owned());
        }
        for row in page["records"]["racks"].as_array().into_iter().flatten() {
            if let Some(id) = row["id"].as_str() {
                racks.insert(join(scope, id));
            }
        }
        for run in page["runs"].as_array().into_iter().flatten() {
            let key = run["term"].as_str().unwrap_or_default();
            let template = &page["terms"][key]["records"]["racks"];
            let Some(rows) = template.as_array().filter(|r| !r.is_empty()) else {
                continue;
            };
            let count = run["count"].as_u64().unwrap_or_default();
            if count.saturating_mul(rows.len() as u64) > MAX_RACKS as u64 {
                page["interior"]["rack_overview"] = json!(true);
                return Ok(());
            }
            let first = run["first"].as_u64().unwrap_or_default();
            let pattern = run["address"].as_str().unwrap_or_default();
            for i in 0..count {
                let owner = pattern.replace("{}", &(first + i).to_string());
                for row in rows {
                    if let Some(id) = row["id"].as_str() {
                        racks.insert(join(&owner, id));
                    }
                }
            }
            if racks.len() > MAX_RACKS {
                break;
            }
        }
        if racks.is_empty() {
            return Ok(());
        }
        // A large overview stays navigable. Never show just a prefix of the
        // cabinets as populated and leave their identical siblings empty.
        if racks.len() > MAX_RACKS {
            page["interior"]["rack_overview"] = json!(true);
            return Ok(());
        }
        let scoped = self.scoped()?;
        let ranks = self.diagram_racks.get().and_then(Option::as_ref);
        let mut layouts = Vec::new();
        let mut remaining = MAX_RECORDS;
        for rack in racks {
            if rack.is_empty() || scoped.placement(&rack).is_err() {
                continue;
            }
            let rows = self.diagram_rows(scoped, ranks, &rack)?;
            if rows.len() > remaining {
                page["interior"]["rack_overview"] = json!(true);
                return Ok(());
            }
            remaining -= rows.len();
            if !rows.is_empty() {
                let mut records = families_json(&rows, &LAYOUT_FAMILIES);
                // The layout is relative to the cabinet, but /fabric/base
                // lists ports on the placement that actually owns each device.
                for family in ["devices", "unplaced_devices"] {
                    for device in records[family].as_array_mut().into_iter().flatten() {
                        if let Some(local) = device["path"].as_str() {
                            let at = scoped.placement_of_path(&join(&rack, local))?;
                            device["owner"] = Value::String(at.address);
                        }
                    }
                }
                layouts.push(json!({"address": rack, "records": records}));
            }
        }
        page["interior"]["rack_layouts"] = Value::Array(layouts);
        Ok(())
    }

    /// One paged listing of the records of a placement.
    fn listing(
        &self,
        query: &ScopeQuery,
        endpoint: &str,
        families_of: &[&str],
        records_of: fn(&MaterializedView, &str) -> Result<Vec<Record>>,
    ) -> std::result::Result<Value, ScopeError> {
        let limit = limit_of(query)?;
        let (scope, at) = self.scope_of(query)?;
        let bad = |e: anyhow::Error| ScopeError::Bad(format!("{e:#}"));
        let scoped = self.scoped().map_err(bad)?;
        // The placement's own records in the term's own frame, and the absolute frame of the
        // placement; the runs and terms of its children.
        let own = scoped.local_parts(&at, PARTS).map_err(bad)?;
        let mut records = records_of(&own, &scope).map_err(bad)?;
        let pose = scoped.pose_at(&scope).map_err(bad)?;
        let position = pose.position_mm().map_err(bad)?;
        let ranks = (endpoint == "layout")
            .then(|| {
                self.diagram_racks
                    .get_or_init(|| crate::term_diagram::RackDiagramOrder::build(scoped))
                    .as_ref()
            })
            .flatten();
        if endpoint == "layout" {
            let mut positions = std::collections::HashMap::new();
            for row in &mut records {
                self.add_diagram_frame(row, scoped, ranks, pose, &mut positions)
                    .map_err(bad)?;
            }
        }
        let (runs, terms) = self
            .runs_and_terms(
                &scope,
                &at,
                true,
                ranks.map(|ranks| (ranks, position)),
                &|term, context, concrete| {
                    let (prefix, view) = if let Some(address) = concrete {
                        (
                            address.to_owned(),
                            scoped.local_parts(&scoped.placement(address)?, PARTS)?,
                        )
                    } else {
                        let records = scoped.term_records(self.base_of(term), context, PARTS)?;
                        (records.prefix, records.view)
                    };
                    let mut rows = records_of(&view, &prefix)?;
                    let device_name_from_placement =
                        scoped.device_name_from_placement(term, context);
                    for row in &mut rows {
                        let enclosing = |field| {
                            row.body[field].as_str().is_some_and(|owner| {
                                !owner.is_empty()
                                    && prefix
                                        .strip_prefix(owner)
                                        .is_some_and(|path| path.starts_with('/'))
                            })
                        };
                        // The template can name owners within its placement. A
                        // surrounding rack or hall is resolved by the concrete page.
                        let external_rack = enclosing("rack_id");
                        if enclosing("hall_id") {
                            row.body.as_object_mut().unwrap().remove("hall_id");
                        }
                        if external_rack {
                            row.body["rack_id"] = Value::Null;
                        }
                        if device_name_from_placement
                            && row.body["path"].as_str() == Some("")
                            && row.body["device_type"].is_string()
                            && row.body["name"].is_string()
                        {
                            row.body["name"] = Value::Null;
                            row.body["name_from_placement"] = json!(true);
                        }
                    }
                    Ok(families_json(&rows, families_of))
                },
            )
            .map_err(bad)?;
        let counts = self.counts(&at).map_err(bad)?;
        let frame = json!({
            "offset_m": position.map(|n| n as f64 / 1000.0),
            "rotation_udeg": pose.rotation_udeg(),
        });
        paginate(
            endpoint,
            &scope,
            query,
            limit,
            families_of,
            &records,
            runs,
            terms,
            frame,
            &own.units,
            counts,
        )
    }

    /// The counts of the whole subtree of the placement by kind, from the rollup.
    pub(super) fn counts(&self, at: &fabric_engine::scoped_records::Placement) -> Result<Value> {
        let rollup = self.rollup()?;
        let base = self.base_of(at.term);
        let mut counts = serde_json::Map::new();
        for ((term, kind), n) in rollup.iter() {
            if *term == base {
                counts.insert(kind.clone(), Value::String(n.to_string()));
            }
        }
        Ok(Value::Object(counts))
    }
}

impl TermModel {
    /// Diagram-only translation, after the physical frame. Occupancy may be
    /// authored in different device terms of the same rack.
    fn add_diagram_frame(
        &self,
        row: &mut Record,
        scoped: &fabric_engine::scoped_records::ScopedRecords,
        ranks: Option<&crate::term_diagram::RackDiagramOrder>,
        pose: fabric_engine::placement_frame::Pose,
        positions: &mut std::collections::HashMap<String, RackDiagramRows>,
    ) -> Result<()> {
        use fabric_engine::placement_frame::{q60_to_f64, sin_cos};
        if row.body["position_kind"].as_str() != Some("diagram") {
            return Ok(());
        }
        let rack = if row.rank == 0 {
            Some(row.abs.as_str())
        } else {
            row.rack.as_deref()
        };
        let Some(rack) = rack else {
            return Ok(());
        };
        let Some(yaw) = pose.yaw_udeg() else {
            return Ok(());
        };
        if !positions.contains_key(rack) {
            positions.insert(rack.to_string(), self.diagram_rows(scoped, ranks, rack)?);
        }
        let Some(expected) = positions.get(rack).and_then(|rows| {
            rows.iter()
                .find(|record| record.abs == row.abs && record.rank == row.rank)
        }) else {
            return Ok(());
        };
        let coords = |value: &Value| {
            Some([
                value["x"].as_f64()?,
                value["y"].as_f64()?,
                value["z"].as_f64()?,
            ])
        };
        let (Some([x, y, z]), Some(world)) = (coords(&row.body), coords(&expected.body)) else {
            return Ok(());
        };
        let [ox, oy, oz] = pose.position_mm()?.map(|mm| mm as f64 / 1000.0);
        let (sin, cos) = sin_cos(yaw);
        let sin = q60_to_f64(sin);
        let cos = q60_to_f64(cos);
        let projected = [ox + x * cos + z * sin, oy + y, oz + z * cos - x * sin];
        let shift = std::array::from_fn::<_, 3, _>(|i| world[i] - projected[i]);
        if shift.iter().any(|offset| offset.abs() > 1e-12) {
            row.body["diagram_frame"] = json!({"offset_m": shift});
        }
        Ok(())
    }

    pub(super) fn diagram_rows(
        &self,
        scoped: &fabric_engine::scoped_records::ScopedRecords,
        ranks: Option<&crate::term_diagram::RackDiagramOrder>,
        rack: &str,
    ) -> Result<RackDiagramRows> {
        let lock_error = |_| anyhow::anyhow!("the recent rack diagram cache is poisoned");
        if let Some((_, rows)) = self
            .recent_rack_diagram
            .lock()
            .map_err(lock_error)?
            .as_ref()
            .filter(|(address, _)| address == rack)
        {
            return Ok(rows.clone());
        }
        let mut view = scoped.rack_diagram_parts(rack)?;
        let records = match view.racks.first_mut() {
            Some(rack_row) if rack_row.position_3d.is_some() => layout_records(&view, rack)?,
            Some(rack_row) => {
                rack_row.position_3d = ranks.and_then(|ranks| ranks.position(rack));
                if rack_row.position_3d.is_some() {
                    layout_records(&view, rack)?
                } else {
                    Vec::new()
                }
            }
            None => Vec::new(),
        };
        let rows = std::sync::Arc::new(records);
        *self.recent_rack_diagram.lock().map_err(lock_error)? =
            Some((rack.to_string(), rows.clone()));
        Ok(rows)
    }
}

/// The records of a page as `{family: [bodies]}`.
fn families_json(records: &[Record], families_of: &[&str]) -> Value {
    let mut families = serde_json::Map::new();
    for (rank, family) in families_of.iter().enumerate() {
        families.insert(
            (*family).to_owned(),
            Value::Array(
                records
                    .iter()
                    .filter(|r| r.rank as usize == rank)
                    .map(|r| r.body.clone())
                    .collect(),
            ),
        );
    }
    Value::Object(families)
}

/// The families of `fabric/cables`.
const CABLE_FAMILIES: [&str; 5] = [
    "connectors",
    "cables",
    "strands",
    "cable_assemblies",
    "bundles",
];
const CABLE_RECORDS: MaterializeDefaults = MaterializeDefaults {
    skip_strands: false,
    ..PARTS
};

fn strand_record(strand: &MvStrand, scope: &str, concrete: bool) -> Result<Record> {
    let mut row = record_of(2, &strand.id, strand, scope)?;
    if concrete {
        row.body["end_a"]["connector_id"] = json!(&strand.end_a.connector_id);
        row.body["end_b"]["connector_id"] = json!(&strand.end_b.connector_id);
    }
    Ok(row)
}

/// A connector as the cables payload lists it.
fn lean_connector(connector: &fabric_model::ConnectorDef, with_position: bool) -> Value {
    json!({
        "id": connector.id,
        "bind_port": connector.bind_port,
        "parent": connector.parent,
        "parent_index": connector.parent_index,
        "position": if with_position { json!(connector.position) } else { Value::Null },
    })
}

/// A cable as the cables payload lists it.
fn lean_cable(cable: &fabric_model::materialized::MvCable) -> Value {
    json!({
        "id": cable.id,
        "connector_a": cable.connector_a,
        "connector_b": cable.connector_b,
        "strand_count": cable.strand_count,
        "length_m": cable.length_m,
        "medium": cable.medium,
        "bundle": cable.bundle,
        "cable_class": cable.cable_class,
        "weight_kg_per_m": cable.weight_kg_per_m,
        "total_weight_kg": cable.total_weight_kg,
        "weight_source": cable.weight_source,
    })
}

fn assembly_record(
    assembly: &fabric_model::cable_assembly::CableAssemblyDef,
    scope: &str,
    concrete: bool,
) -> Result<Record> {
    let mut row = record_of(3, &assembly.id, Value::Null, scope)?;
    let mut body = serde_json::to_value(assembly)?;
    body["id"] = json!(&row.path);
    if !concrete {
        for terminal in body["terminals"].as_array_mut().unwrap() {
            if let Some(state) = terminal["termination"].as_object_mut() {
                for reference in ["bind_port", "lane_ports", "segment_cable_id"] {
                    if let Some(value) = state.get_mut(reference) {
                        relative(value, scope);
                    }
                }
            }
        }
        if let Some(members) = body.get_mut("members").and_then(Value::as_array_mut) {
            for member in members {
                relative(&mut member["segment_cable_id"], scope);
            }
        }
    }
    row.body = body;
    Ok(row)
}

/// Cable and connector identities are relative to the scope. A page keeps its endpoint
/// references absolute. A reusable template names local bindings relative to the term
/// and has no binding for a port outside that term's placement.
fn cable_records(
    inventory: &fabric_engine::scoped_records::CableInventory,
    scope: &str,
    page_records: bool,
) -> Result<Vec<Record>> {
    let mut out = Vec::new();
    for record in &inventory.cables {
        for connector in &record.routes.connectors {
            let mut row = record_of(
                0,
                &connector.id.to_string(),
                lean_connector(connector, page_records),
                scope,
            )?;
            if page_records {
                row.body["bind_port"] = json!(connector.bind_port);
            } else if !scope.is_empty()
                && connector.bind_port.as_deref().is_some_and(|port| {
                    port != scope
                        && !port
                            .strip_prefix(scope)
                            .is_some_and(|tail| tail.starts_with('/'))
                })
            {
                // The same term can mate to a different external port at each placement.
                row.body["bind_port"] = Value::Null;
            }
            out.push(row);
        }
        let mut row = record_of(1, &record.cable.id, lean_cable(&record.cable), scope)?;
        if page_records {
            row.body["connector_a"] = json!(record.cable.connector_a);
            row.body["connector_b"] = json!(record.cable.connector_b);
        }
        out.push(row);
        for strand in &record.strands {
            out.push(strand_record(strand, scope, page_records)?);
        }
    }
    for assembly in &inventory.assemblies {
        out.push(assembly_record(assembly, scope, page_records)?);
    }
    out.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| compare_paths(&a.path, &b.path))
    });
    out.dedup_by(|a, b| a.rank == b.rank && a.abs == b.abs);
    Ok(out)
}

impl TermModel {
    /// `GET /api/fabric/cables`: the connectors and cables the scope placement's own rows hold
    /// (a cable between two scopes belongs to the nearest common ancestor placement), and the
    /// runs and terms of its children. Positions are absolute in the records of the scope and
    /// null in the `terms` entries (a cable's connector positions are not in a term's frame):
    /// `POST /api/packed/cables/positions` answers them by address.
    pub fn cables(&self, query: &ScopeQuery) -> std::result::Result<Value, ScopeError> {
        let limit = limit_of(query)?;
        let (scope, at) = self.scope_of(query)?;
        let bad = |e: anyhow::Error| ScopeError::Bad(format!("{e:#}"));
        let scoped = self.scoped().map_err(bad)?;
        let own = scoped.cable_inventory_at(&at, CABLE_RECORDS).map_err(bad)?;
        let records = cable_records(&own, &scope, true).map_err(bad)?;
        let (runs, terms) = self
            .runs_and_terms(&scope, &at, false, None, &|term, context, _| {
                let prefix = scoped
                    .representative(self.base_of(term), context)
                    .ok_or_else(|| anyhow::anyhow!("cable term has no representative"))?;
                let child = scoped.placement(&prefix)?;
                let inventory = scoped.cable_inventory_at(&child, CABLE_RECORDS)?;
                Ok(families_json(
                    &cable_records(&inventory, &prefix, false)?,
                    &CABLE_FAMILIES,
                ))
            })
            .map_err(bad)?;
        let counts = self.counts(&at).map_err(bad)?;
        let pose = scoped.pose_at(&scope).map_err(bad)?;
        let position = pose.position_mm().map_err(bad)?;
        let frame = json!({
            "offset_m": position.map(|n| n as f64 / 1000.0),
            "rotation_udeg": pose.rotation_udeg(),
        });
        paginate(
            "fabric-cables",
            &scope,
            query,
            limit,
            &CABLE_FAMILIES,
            &records,
            runs,
            terms,
            frame,
            "m",
            counts,
        )
    }
}

/// Historical bundle membership is already resolved by the checked cable pairing.
/// Its concrete owner is the deepest common hierarchy node of the member endpoints.
/// An empty declaration can only belong to the namespace in its name, or the root.
fn historical_bundle_records(
    view: &MaterializedView,
    fabric: &fabric_model::FabricDef,
    scope: &str,
) -> Result<Vec<Record>> {
    use anyhow::Context;
    use std::collections::HashMap;

    if view.bundles.is_empty() {
        return Ok(Vec::new());
    }
    let hierarchy = fabric_model::GraphHierarchyIndex::build(&fabric.graph_hierarchy)
        .map_err(anyhow::Error::msg)?;
    let cables: HashMap<_, _> = view
        .cables
        .iter()
        .filter(|cable| cable.bundle.is_some())
        .map(|cable| (cable.id.as_str(), cable))
        .collect();
    let connectors: HashMap<_, _> = view.connectors.iter().map(|end| (&end.id, end)).collect();
    let mut port_owners = HashMap::new();
    for device in &view.devices {
        for port in device.all_ports() {
            port_owners.insert(port.path.as_str(), device.path.as_str());
        }
    }
    let mut face_owners = HashMap::new();
    for panel in &view.panels {
        for face in panel.ports_front.iter().chain(&panel.ports_back) {
            face_owners.insert(face.as_str(), panel.id.as_str());
        }
    }
    for optic in &view.transceivers {
        if let Some(device) = optic.device_path.as_deref() {
            for face in &optic.connectors {
                face_owners.insert(face.as_str(), device);
            }
        }
    }

    let owner_of = |bundle: &fabric_model::MvBundle| -> Result<&str> {
        if bundle.cables.is_empty() {
            return Ok(bundle
                .id
                .rmatch_indices('/')
                .find_map(|(index, _)| hierarchy.node(&bundle.id[..index]).ok())
                .map_or("", |node| node.path.as_str()));
        }
        let mut common: Option<Vec<&str>> = None;
        for id in &bundle.cables {
            let cable = cables
                .get(id.as_str())
                .with_context(|| format!("bundle '{}' has no cable '{id}'", bundle.id))?;
            for end_id in [&cable.connector_a, &cable.connector_b] {
                let end = connectors
                    .get(end_id)
                    .with_context(|| format!("bundled cable '{id}' has no connector '{end_id}'"))?;
                let owner = end
                    .bind_port
                    .as_deref()
                    .and_then(|port| port_owners.get(port).or_else(|| face_owners.get(port)))
                    .or_else(|| face_owners.get(end_id.to_string().as_str()));
                let Some(node) = owner.and_then(|path| hierarchy.node(path).ok()) else {
                    return Ok("");
                };
                let chain: Vec<_> = std::iter::once(node)
                    .chain(
                        hierarchy
                            .ancestors(&node.path)
                            .map_err(anyhow::Error::msg)?,
                    )
                    .map(|node| node.path.as_str())
                    .collect();
                match &mut common {
                    Some(common) => common.retain(|path| chain.contains(path)),
                    None => common = Some(chain),
                }
            }
        }
        Ok(common
            .and_then(|chain| chain.first().copied())
            .unwrap_or(""))
    };

    let mut records = Vec::new();
    for bundle in &view.bundles {
        if owner_of(bundle)? == scope {
            let mut row = record_of(4, &bundle.id, Value::Null, scope)?;
            let mut body = serde_json::to_value(bundle)?;
            body["id"] = json!(row.path);
            row.body = body;
            records.push(row);
        }
    }
    Ok(records)
}

/// `GET /api/fabric/cables` of a flat session: the same listing from the materialized view.
pub fn flat_cables(
    view: &MaterializedView,
    fabric: &fabric_model::FabricDef,
    query: &ScopeQuery,
) -> std::result::Result<Value, ScopeError> {
    let limit = limit_of(query)?;
    let scope = query.scope.clone().unwrap_or_default();
    let bad = |e: anyhow::Error| ScopeError::Bad(format!("{e:#}"));
    // The filters of the whole payload: no NVLink-internal connector, and no unplaced connector
    // that no cable names.
    let internal = fabric_viewer_core::packed::internal_bind_ports(view);
    let referenced: std::collections::HashSet<_> = view
        .cables
        .iter()
        .flat_map(|c| [&c.connector_a, &c.connector_b])
        .collect();
    let mut records = Vec::new();
    let mut retained = std::collections::HashSet::new();
    for connector in &view.connectors {
        if connector.position.is_none() && !referenced.contains(&connector.id) {
            continue;
        }
        if let Some(port) = &connector.bind_port {
            if fabric_viewer_core::packed::is_internal_bind_port(port, &internal) {
                continue;
            }
        }
        retained.insert(&connector.id);
        let mut row = record_of(
            0,
            &connector.id.to_string(),
            json!({
                "id": connector.id,
                "bind_port": connector.bind_port,
                "parent": connector.parent,
                "parent_index": connector.parent_index,
                "position": connector.position,
            }),
            &scope,
        )
        .map_err(bad)?;
        row.body["bind_port"] = json!(connector.bind_port);
        records.push(row);
    }
    for cable in &view.cables {
        if retained.contains(&cable.connector_a) && retained.contains(&cable.connector_b) {
            let mut row = record_of(1, &cable.id, lean_cable(cable), &scope).map_err(bad)?;
            row.body["connector_a"] = json!(cable.connector_a);
            row.body["connector_b"] = json!(cable.connector_b);
            records.push(row);
            let mapping = view.binary_cable_position_maps.get(&cable.id);
            let strands = fabric_engine::materialization::mv_strands_of(cable, mapping)
                .map_err(|error| bad(error.into()))?;
            for strand in &strands {
                records.push(strand_record(strand, &scope, true).map_err(bad)?);
            }
        }
    }
    for assembly in &view.cable_assemblies {
        records.push(assembly_record(assembly, &scope, true).map_err(bad)?);
    }
    records.retain(|r| {
        scope.is_empty()
            || r.abs == scope
            || r.abs
                .strip_prefix(&scope)
                .is_some_and(|rest| rest.starts_with('/'))
    });
    records.extend(historical_bundle_records(view, fabric, &scope).map_err(bad)?);
    records.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| compare_paths(&a.path, &b.path))
    });
    paginate(
        "fabric-cables",
        &scope,
        query,
        limit,
        &CABLE_FAMILIES,
        &records,
        Vec::new(),
        json!({}),
        json!({"offset_m": [0.0, 0.0, 0.0], "rotation_udeg": 0}),
        &view.units,
        json!({"connectors": view.connectors.len(), "cables": view.cables.len()}),
    )
}

/// The page size of a request, with the contract's errors.
pub(super) fn limit_of(query: &ScopeQuery) -> std::result::Result<usize, ScopeError> {
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT);
    if limit == 0 {
        return Err(ScopeError::Bad("limit must be positive".into()));
    }
    if limit > MAX_LIMIT {
        return Err(ScopeError::Bad(format!(
            "limit must be at most {MAX_LIMIT}"
        )));
    }
    Ok(limit)
}

pub(super) fn inventory_cursor(endpoint: &str, scope: &str, rank: u8, path: &str) -> String {
    format!("{endpoint}|{scope}|{rank}|{path}")
}

/// Find the record after a cursor in the same endpoint's ordered listing.
pub(super) fn inventory_page_start<T>(
    endpoint: &str,
    scope: &str,
    query: &ScopeQuery,
    records: &[T],
    compare: impl Fn(&T, u8, &str) -> Ordering,
) -> std::result::Result<usize, ScopeError> {
    let Some(cursor) = query.cursor.as_deref() else {
        return Ok(0);
    };
    let bad = || ScopeError::Bad("cursor does not belong to this scope".into());
    let mut parts = cursor.splitn(4, '|');
    if (parts.next(), parts.next()) != (Some(endpoint), Some(scope)) {
        return Err(bad());
    }
    let rank = parts
        .next()
        .and_then(|part| part.parse().ok())
        .ok_or_else(bad)?;
    let path = parts.next().ok_or_else(bad)?;
    let anchor = records
        .binary_search_by(|record| compare(record, rank, path))
        .map_err(|_| bad())?;
    if anchor + 1 == records.len() {
        return Err(bad());
    }
    Ok(anchor + 1)
}

/// The page of `records` (already in listing order) that `query` asks for, in the envelope of the
/// contract. A term session and a flat session both end here.
#[allow(clippy::too_many_arguments)]
fn paginate(
    endpoint: &str,
    scope: &str,
    query: &ScopeQuery,
    limit: usize,
    families_of: &[&str],
    records: &[Record],
    runs: Vec<Value>,
    terms: Value,
    frame: Value,
    units: &str,
    counts: Value,
) -> std::result::Result<Value, ScopeError> {
    let first = inventory_page_start(endpoint, scope, query, records, compare_after)?;
    let end = (first + limit).min(records.len());
    let next = (end < records.len()).then(|| {
        let anchor = &records[end - 1];
        inventory_cursor(endpoint, scope, anchor.rank, &anchor.path)
    });
    let families = families_json(&records[first..end], families_of);
    Ok(json!({
        "format": format!("computwin.viewer-{endpoint}.v1"),
        "scope": scope,
        "frame": frame,
        "units": units,
        "terms": terms,
        "runs": runs,
        "records": families,
        "counts": counts,
        "page": {"limit": limit, "next_cursor": next},
    }))
}

/// Root physical metadata is independent of the record cursor and repeated placements.
const BASE_CONTEXT_FIELDS: [&str; 4] = ["facility", "pathways", "route_policies", "cable_classes"];

#[derive(Default, Deserialize, serde::Serialize)]
#[serde(default)]
struct BaseContext {
    facility: Option<fabric_model::physical::FacilitySpec>,
    pathways: Vec<fabric_model::physical::Pathway>,
    route_policies: Vec<fabric_model::physical::RoutePolicySpec>,
    cable_classes: std::collections::BTreeMap<String, fabric_model::physical::CableClassSpec>,
}

fn with_base_context(
    mut page: Value,
    query: &ScopeQuery,
    fields: impl FnOnce() -> Result<Value>,
) -> std::result::Result<Value, ScopeError> {
    if page["scope"].as_str() == Some("") && query.cursor.is_none() {
        let mut context = fields().map_err(|error| ScopeError::Bad(format!("{error:#}")))?;
        page.as_object_mut()
            .unwrap()
            .append(context.as_object_mut().unwrap());
    }
    Ok(page)
}

/// `GET /api/fabric/base` of a flat session: the same listing from the materialized view of the
/// whole design. The scope is a subtree filter and there are no runs.
pub fn flat_base(
    view: &MaterializedView,
    query: &ScopeQuery,
) -> std::result::Result<Value, ScopeError> {
    let page = flat_listing(
        view,
        query,
        "fabric-base",
        &BASE_FAMILIES,
        base_records,
        |view| {
            json!({
                "racks": view.racks.len(),
                "panels": view.panels.len(),
                "devices": view.devices.len(),
                "transceivers": view.transceivers.len(),
            })
        },
    )?;
    with_base_context(page, query, || {
        Ok(json!({
            "facility": view.facility,
            "pathways": view.pathways,
            "route_policies": view.route_policies,
            "cable_classes": view.cable_classes,
            "constraint_results": view.constraint_results,
        }))
    })
}

/// `GET /api/layout` of a flat session.
pub fn flat_layout(
    view: &MaterializedView,
    query: &ScopeQuery,
) -> std::result::Result<Value, ScopeError> {
    flat_listing(
        view,
        query,
        "layout",
        &LAYOUT_FAMILIES,
        layout_records,
        |_| json!({}),
    )
}

fn flat_listing(
    view: &MaterializedView,
    query: &ScopeQuery,
    endpoint: &str,
    families_of: &[&str],
    records_of: fn(&MaterializedView, &str) -> Result<Vec<Record>>,
    counts: fn(&MaterializedView) -> Value,
) -> std::result::Result<Value, ScopeError> {
    let limit = limit_of(query)?;
    let scope = query.scope.clone().unwrap_or_default();
    let records: Vec<Record> = records_of(view, &scope)
        .map_err(|e| ScopeError::Bad(format!("{e:#}")))?
        .into_iter()
        .filter(|r| {
            scope.is_empty()
                || r.abs == scope
                || r.abs
                    .strip_prefix(&scope)
                    .is_some_and(|rest| rest.starts_with('/'))
        })
        .collect();
    if !scope.is_empty() && records.is_empty() {
        return Err(ScopeError::NotFound(format!("unknown scope {scope}")));
    }
    paginate(
        endpoint,
        &scope,
        query,
        limit,
        families_of,
        &records,
        Vec::new(),
        json!({}),
        json!({"offset_m": [0.0, 0.0, 0.0], "rotation_udeg": 0}),
        &view.units,
        counts(view),
    )
}

fn compare_after(record: &Record, rank: u8, path: &str) -> Ordering {
    record
        .rank
        .cmp(&rank)
        .then_with(|| compare_paths(&record.path, path))
}

/// The record families of `base`, in the order a listing gives them.
const BASE_FAMILIES: [&str; 5] = [
    "racks",
    "panels",
    "devices",
    "transceivers",
    "rack_equipment",
];

/// The record families of `layout`.
const LAYOUT_FAMILIES: [&str; 5] = [
    "racks",
    "devices",
    "panels",
    "rack_equipment",
    "unplaced_devices",
];

/// The layout records of a placement, in listing order.
fn layout_records(view: &MaterializedView, scope: &str) -> Result<Vec<Record>> {
    let layout = fabric_viewer_core::layout::compute_layout(view);
    let mut out = Vec::new();
    for rack in &layout.racks {
        out.push(record_of(0, &rack.id, rack, scope)?);
    }
    for device in &layout.devices {
        out.push(record_of(1, &device.path, device, scope)?);
    }
    for panel in &layout.panels {
        out.push(record_of(2, &panel.id, panel, scope)?);
    }
    for equipment in &layout.rack_equipment {
        out.push(record_of(3, &equipment.path, equipment, scope)?);
    }
    for device in &layout.unplaced_devices {
        out.push(record_of(4, &device.path, device, scope)?);
    }
    out.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| compare_paths(&a.path, &b.path))
    });
    if out
        .windows(2)
        .any(|w| w[0].rank == w[1].rank && w[0].path == w[1].path)
    {
        bail!("two records of one family have the same path");
    }
    Ok(out)
}

/// The own records of a placement, in listing order (family, then natural path order).
fn base_records(view: &MaterializedView, scope: &str) -> Result<Vec<Record>> {
    let internal: std::collections::HashSet<&str> = view
        .devices
        .iter()
        .filter(|d| matches!(d.node_kind, fabric_model::schema::NodeKind::Gpu))
        .map(|d| d.path.as_str())
        .collect();
    let mut out = Vec::new();
    for rack in &view.racks {
        out.push(record_of(0, &rack.id, rack, scope)?);
    }
    for panel in &view.panels {
        out.push(record_of(1, &panel.id, panel, scope)?);
    }
    for device in view
        .devices
        .iter()
        .filter(|d| !internal.contains(d.path.as_str()))
    {
        out.push(record_of(2, &device.path, device, scope)?);
    }
    for transceiver in view.transceivers.iter().filter(|t| {
        t.device_path
            .as_deref()
            .map_or(true, |path| !internal.contains(path))
    }) {
        out.push(record_of(3, &transceiver.id, transceiver, scope)?);
    }
    for equipment in &view.rack_equipment {
        out.push(record_of(4, &equipment.path, equipment, scope)?);
    }
    out.sort_by(|a, b| {
        a.rank
            .cmp(&b.rank)
            .then_with(|| compare_paths(&a.path, &b.path))
    });
    if out.is_empty() {
        return Ok(out);
    }
    if out
        .windows(2)
        .any(|w| w[0].rank == w[1].rank && w[0].path == w[1].path)
    {
        bail!("two records of one family have the same path");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_model::cable_assembly::{
        AssemblyTerminalRole, AssemblyTermination, CableAssemblyDef, CableAssemblyTerminal,
    };
    use fabric_model::materialized::{
        MvCable, MvDevice, MvPatchPanel, MvRack, MvTrayPosition, PanelPortIndexing,
    };
    use fabric_model::schema::NodeKind;
    use fabric_model::{CableMedium, PortDef, PortDirection};

    #[test]
    fn relative_preserves_enum_and_unit_values_when_scope_matches_them() {
        let device = MvDevice {
            hardware_facts: Some(fabric_model::DeviceHardwareFacts {
                port_capacity_partitions: vec![fabric_model::PortCapacityPartition {
                    id: "leaf/sw0/cage0".into(),
                    form_factor: "leaf".into(),
                    capacity_bps: 400_000_000_000,
                    slices: vec![fabric_model::PortCapacitySlice {
                        terminal: "leaf/sw0/p0".into(),
                        capacity_bps: 400_000_000_000,
                    }],
                    lane_mapping_unknown: "leaf".into(),
                    faces: Vec::new(),
                }],
                specification_id: "leaf".into(),
                configured_gpu_count: None,
                capacity_bytes: None,
                inventory_complete: true,
                source: None,
            }),
            path: "leaf/sw0".into(),
            name: "leaf".into(),
            device_type: "switch".into(),
            node_kind: NodeKind::Switch,
            tier: Some("leaf".into()),
            rack_id: Some("leaf/rack0".into()),
            num_ports: 1,
            ports: vec![PortDef {
                index: 0,
                path: "leaf/sw0/p0".into(),
                direction: PortDirection::Up,
            }],
            nvlink_ports: Vec::new(),
            position: None,
            height_u: Some(1),
            part: None,
        };
        let mut dev_val = serde_json::to_value(&device).unwrap();
        relative(&mut dev_val, "leaf");
        assert_eq!(dev_val["path"], "sw0");
        assert_eq!(dev_val["rack_id"], "rack0");
        assert_eq!(dev_val["ports"][0]["path"], "sw0/p0");
        assert_eq!(dev_val["tier"], "leaf");
        assert_eq!(dev_val["name"], "leaf");
        assert_eq!(
            dev_val["hardware_facts"]["port_capacity_partitions"][0]["id"],
            "sw0/cage0"
        );
        assert_eq!(
            dev_val["hardware_facts"]["port_capacity_partitions"][0]["slices"][0]["terminal"],
            "sw0/p0"
        );
        assert_eq!(
            dev_val["hardware_facts"]["port_capacity_partitions"][0]["form_factor"],
            "leaf"
        );
        assert_eq!(
            dev_val["hardware_facts"]["port_capacity_partitions"][0]["lane_mapping_unknown"],
            "leaf"
        );
        assert_eq!(dev_val["hardware_facts"]["specification_id"], "leaf");

        let mut equipment = json!({
            "path": "site/r0/tray0",
            "name": "site/r0/tray0",
            "node_kind": "tray",
            "position_kind": "diagram",
            "role": "module_tray"
        });
        relative(&mut equipment, "site/r0");
        assert_eq!(equipment["path"], "tray0");
        assert_eq!(equipment["name"], "tray0");
        assert_eq!(equipment["node_kind"], "tray");
        assert_eq!(equipment["position_kind"], "diagram");
        assert_eq!(equipment["role"], "module_tray");

        let mut dev_switch = serde_json::to_value(&device).unwrap();
        relative(&mut dev_switch, "switch");
        assert_eq!(dev_switch["device_type"], "switch");
        assert_eq!(dev_switch["node_kind"], "switch");

        let mut cable = serde_json::to_value(&MvCable {
            id: "fiber/cab0".into(),
            connector_a: fabric_model::connector_id::direct("fiber/a", "fiber/b"),
            connector_b: fabric_model::connector_id::direct("fiber/b", "fiber/a"),
            strand_count: 1,
            length_m: Some(1.0),
            length_unknown: None,
            bundle: Some("fiber/b0".into()),
            mate_key: "fiber/mk".into(),
            part: None,
            medium: CableMedium::Fiber,
            cable_class: Some("fiber".into()),
            weight_kg_per_m: None,
            total_weight_kg: None,
            weight_source: None,
            polarity: None,
        })
        .unwrap();
        relative(&mut cable, "fiber");
        assert_eq!(cable["id"], "cab0");
        assert_eq!(cable["bundle"], "b0");
        assert_eq!(cable["medium"], "fiber");
        assert_eq!(cable["cable_class"], "fiber");

        let rack = MvRack {
            id: "r0/rack0".into(),
            hall_id: Some("r0/hall".into()),
            row: Some("r0".into()),
            position: Some(0),
            position_3d: None,
            rack_type: "rack".into(),
            template: Some("rack".into()),
        };
        let mut rack_val = serde_json::to_value(&rack).unwrap();
        relative(&mut rack_val, "r0");
        assert_eq!(rack_val["id"], "rack0");
        assert_eq!(rack_val["hall_id"], "hall");
        assert_eq!(rack_val["row"], "");
        let mut rack_kind_val = serde_json::to_value(&rack).unwrap();
        relative(&mut rack_kind_val, "rack");
        assert_eq!(rack_kind_val["rack_type"], "rack");
        assert_eq!(rack_kind_val["template"], "rack");

        let panel = MvPatchPanel {
            row_layout: None,
            port_indexing: PanelPortIndexing::Ordered,
            geometry: None,
            id: "tray/panel0".into(),
            rack_id: "tray/rack0".into(),
            positions: 1,
            connector_type: "panel".into(),
            front_connector: Some("panel".into()),
            back_connector: None,
            panel_type: "panel".into(),
            label: Some("panel".into()),
            back_positions: None,
            wiring: None,
            position_3d: None,
            height_u: None,
            tray: Some(MvTrayPosition {
                tray_id: "tray/t0".into(),
                position: 0,
            }),
            ports_front: vec!["tray/panel0/f0".into()],
            ports_back: vec!["tray/panel0/b0".into()],
        };
        let mut panel_val = serde_json::to_value(&panel).unwrap();
        relative(&mut panel_val, "panel");
        assert_eq!(panel_val["connector_type"], "panel");
        assert_eq!(panel_val["front_connector"], "panel");
        assert_eq!(panel_val["panel_type"], "panel");
        assert_eq!(panel_val["label"], "panel");

        let mut packed_like = json!({
            "rack_position_kinds": ["diagram"],
            "device_position_kinds": ["diagram"],
            "panel_position_kinds": ["diagram"],
            "string_tables": {
                "rows": ["diagram/row0"],
                "device_types": ["diagram"],
                "rack_ids": ["diagram/r0"],
                "device_paths": ["diagram/d0"],
                "panel_ids": ["diagram/p0"],
                "hall_names": ["diagram/h0"]
            },
            "owned_racks": ["diagram/r0"]
        });
        relative(&mut packed_like, "diagram");
        assert_eq!(packed_like["rack_position_kinds"], json!(["diagram"]));
        assert_eq!(packed_like["device_position_kinds"], json!(["diagram"]));
        assert_eq!(packed_like["panel_position_kinds"], json!(["diagram"]));
        assert_eq!(packed_like["string_tables"]["rows"], json!(["row0"]));
        assert_eq!(
            packed_like["string_tables"]["device_types"],
            json!(["diagram"])
        );
        assert_eq!(packed_like["string_tables"]["rack_ids"], json!(["r0"]));
        assert_eq!(packed_like["string_tables"]["device_paths"], json!(["d0"]));
        assert_eq!(packed_like["string_tables"]["panel_ids"], json!(["p0"]));
        assert_eq!(packed_like["string_tables"]["hall_names"], json!(["h0"]));
        assert_eq!(packed_like["owned_racks"], json!(["r0"]));

        let mut assembly = serde_json::to_value(&CableAssemblyDef {
            schema_version: 1,
            id: "common/asm0".into(),
            part: None,
            medium: CableMedium::Fiber,
            length_nm: None,
            terminals: vec![CableAssemblyTerminal {
                id: "common".into(),
                role: AssemblyTerminalRole::Common,
                connector_type: Some("Mpo12".into()),
                positions: 12,
                termination: AssemblyTermination::Mated {
                    bind_port: "common/p0".into(),
                    lane_ports: vec!["common/p0".into()],
                },
            }],
            strands: Vec::new(),
            members: Vec::new(),
        })
        .unwrap();
        relative(&mut assembly, "common");
        assert_eq!(assembly["id"], "asm0");
        assert_eq!(assembly["terminals"][0]["id"], "common");
        assert_eq!(assembly["terminals"][0]["termination"]["bind_port"], "p0");
    }
}
