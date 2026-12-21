//! Packed pages of normalized part and cable records.
use crate::{
    layout::{compute_layout, compute_layout_from_source, LayoutResponse, PositionKind},
    packed::{build_packed_base_with_layout, PackedBase},
    packed_soa::{
        arrow_ipc_from_columns, build_scoped_connector_columns, encode_packed_cables_from_columns,
        ConnectorColumns,
    },
    term::TermModel,
    term_scope::{
        inventory_cursor, inventory_page_start, limit_of, relative, RackDiagramRows, ScopeError,
        ScopeQuery, PARTS,
    },
};
use anyhow::Result;
use fabric_engine::{
    placement_frame::Pose,
    scoped_records::{Placement, ScopedRecords},
};
use fabric_model::{
    materialized::MvCable, path_order::compare_paths, ConnectorDef, MaterializedView,
};
use fabric_viewer_core::cable_paths::{CableRenderRoute, CableRouteContext};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap};

type Key = (u8, String);

fn bad(error: anyhow::Error) -> ScopeError {
    ScopeError::Bad(format!("{error:#}"))
}

fn after(key: &Key, rank: u8, path: &str) -> std::cmp::Ordering {
    key.0.cmp(&rank).then_with(|| compare_paths(&key.1, path))
}

fn page(
    endpoint: &str,
    scope: &str,
    query: &ScopeQuery,
    mut keys: Vec<Key>,
    limit: usize,
) -> std::result::Result<(Vec<Key>, Option<String>), ScopeError> {
    keys.sort_by(|a, b| after(a, b.0, &b.1));
    let first = inventory_page_start(endpoint, scope, query, &keys, after)?;
    let end = (first + limit).min(keys.len());
    let next = (end < keys.len()).then(|| {
        let (rank, path) = &keys[end - 1];
        inventory_cursor(endpoint, scope, *rank, path)
    });
    Ok((keys.drain(first..end).collect(), next))
}

struct CableTable {
    columns: ConnectorColumns,
    addresses: Vec<String>,
    unplaced: Vec<MvCable>,
    unplaced_connectors: Vec<ConnectorDef>,
    cable_assemblies: Vec<fabric_model::cable_assembly::CableAssemblyDef>,
    owners: Value,
}

impl CableTable {
    fn records(&self) -> Value {
        let c = &self.columns;
        let connectors: Vec<_> = (0..c.packed_count)
            .map(|i| {
                (
                    c.x[i],
                    c.y[i],
                    c.z[i],
                    c.rack_idx[i],
                    c.parent_type[i],
                    c.parent_idx[i],
                )
            })
            .collect();
        let cables: Vec<_> = (0..c.cable_ids.len())
            .map(|i| (c.cable_a[i], c.cable_b[i], c.cable_length_nm[i]))
            .collect();
        let peers: Vec<_> = c.peer_front.iter().zip(&c.peer_back).collect();
        json!({
            "connectors": connectors,
            "connector_addresses": self.addresses,
            "cables": cables,
            "cable_ids": c.cable_ids,
            "panel_peers": peers,
            "cable_segment_type": c.cable_segment_type,
            "cable_cross_x": c.cable_cross_x,
            "cable_weight_kg_per_m": c.cable_weight_kg_per_m,
            "unplaced_cables": self.unplaced,
            "unplaced_connectors": self.unplaced_connectors,
            "cable_assemblies": self.cable_assemblies,
            "string_tables": self.owners,
        })
    }
}

struct CableInputs {
    view: MaterializedView,
    connectors: Vec<ConnectorDef>,
    cable_assemblies: Vec<fabric_model::cable_assembly::CableAssemblyDef>,
}

fn cable_inputs(
    scoped: &ScopedRecords,
    at: &Placement,
    paths: impl IntoIterator<Item = String>,
) -> Result<CableInputs> {
    let mut cable_records = Vec::new();
    let mut connectors = Vec::new();
    let mut cable_assemblies = Vec::new();
    for path in paths {
        if let Some(record) = scoped.cable_assembly(&path)? {
            cable_assemblies.push(record.assembly);
            continue;
        }
        let record = scoped.cable_record(&path, PARTS)?;
        cable_records.push(record.cable);
        connectors.extend(record.routes.connectors);
    }
    let (_, mut view) = scoped.packed_part_context(at, &connectors, PARTS)?;
    reframe_connectors(scoped, &at.address, &mut connectors)?;
    view.cables = cable_records;
    Ok(CableInputs {
        view,
        connectors,
        cable_assemblies,
    })
}

fn packed_cable_columns(
    view: &MaterializedView,
    connectors: &[ConnectorDef],
    layout: &LayoutResponse,
) -> Result<(PackedBase, ConnectorColumns, Vec<String>)> {
    let (base, maps) = build_packed_base_with_layout(view, layout)?;
    let (columns, addresses) = build_scoped_connector_columns(connectors, view, &maps)?;
    Ok((base, columns, addresses))
}

fn cable_table(
    scoped: &ScopedRecords,
    at: &Placement,
    paths: impl IntoIterator<Item = String>,
) -> Result<CableTable> {
    let CableInputs {
        view,
        connectors,
        cable_assemblies,
    } = cable_inputs(scoped, at, paths)?;
    let (base, columns, addresses) =
        packed_cable_columns(&view, &connectors, &compute_layout(&view))?;
    let held: BTreeSet<_> = columns.cable_ids.iter().map(String::as_str).collect();
    let unplaced = view
        .cables
        .into_iter()
        .filter(|cable| !held.contains(cable.id.as_str()))
        .collect();
    let packed: BTreeSet<_> = addresses.iter().map(String::as_str).collect();
    let unplaced_connectors = connectors
        .into_iter()
        .filter(|connector| !packed.contains(connector.id.to_string().as_str()))
        .collect();
    Ok(CableTable {
        columns,
        addresses,
        unplaced,
        unplaced_connectors,
        cable_assemblies,
        owners: serde_json::to_value(base.string_tables)?,
    })
}

fn reframe_connectors(
    scoped: &ScopedRecords,
    scope: &str,
    connectors: &mut [ConnectorDef],
) -> Result<()> {
    if scope.is_empty() {
        return Ok(());
    }
    let local = local_point(scoped.pose_at(scope)?)?;
    for connector in connectors {
        if let Some(position) = &mut connector.position {
            [position.x, position.y, position.z] = local([position.x, position.y, position.z]);
        }
    }
    Ok(())
}

fn local_point(pose: Pose) -> Result<impl Fn([f64; 3]) -> [f64; 3]> {
    use fabric_engine::placement_frame::{q60_to_f64, sin_cos};
    let offset = pose.position_mm()?.map(|x| x as f64 / 1000.0);
    let (sin, cos) = sin_cos(pose.rotation_udeg());
    let (sin, cos) = (q60_to_f64(sin), q60_to_f64(cos));
    let matrix = pose.matrix_entries().map(|entries| entries.map(q60_to_f64));
    Ok(move |point: [f64; 3]| {
        let delta = std::array::from_fn::<_, 3, _>(|axis| point[axis] - offset[axis]);
        match matrix {
            Some(matrix) => std::array::from_fn(|axis| {
                (0..3)
                    .map(|world| matrix[world * 3 + axis] * delta[world])
                    .sum()
            }),
            None => [
                cos * delta[0] - sin * delta[2],
                delta[1],
                sin * delta[0] + cos * delta[2],
            ],
        }
    })
}

fn base_keys(scoped: &ScopedRecords, at: &Placement) -> Result<Vec<Key>> {
    let view = scoped.local_parts(at, PARTS)?;
    Ok(view
        .racks
        .into_iter()
        .map(|rack| (0, rack.id))
        .chain(view.devices.into_iter().map(|device| (1, device.path)))
        .chain(view.panels.into_iter().map(|panel| (2, panel.id)))
        .chain(view.rack_equipment.into_iter().map(|part| (3, part.path)))
        .chain(scoped.cable_paths_in(at).into_iter().map(|path| (4, path)))
        .collect())
}

fn base_table(
    model: &TermModel,
    scoped: &ScopedRecords,
    at: &Placement,
    keys: &[Key],
    concrete: bool,
) -> Result<Value> {
    let own: BTreeSet<_> = keys
        .iter()
        .map(|(kind, path)| (*kind, path.as_str()))
        .collect();
    let (source, mut view) = scoped.packed_part_context(at, &[], PARTS)?;
    view.devices
        .retain(|device| own.contains(&(1, device.path.as_str())));
    view.panels
        .retain(|panel| own.contains(&(2, panel.id.as_str())));
    view.rack_equipment
        .retain(|part| own.contains(&(3, part.path.as_str())));
    view.device_rack_placements.retain(|path, _| {
        [1, 2, 3]
            .into_iter()
            .any(|kind| own.contains(&(kind, path.as_str())))
    });
    view.rack_elevation_absences.retain(|path, _| {
        [1, 2, 3]
            .into_iter()
            .any(|kind| own.contains(&(kind, path.as_str())))
    });
    let racks: BTreeSet<_> = view
        .devices
        .iter()
        .filter_map(|device| device.rack_id.as_deref())
        .chain(view.panels.iter().map(|panel| panel.rack_id.as_str()))
        .chain(
            view.rack_equipment
                .iter()
                .map(|part| part.rack_path.as_str()),
        )
        .collect();
    view.racks
        .retain(|rack| racks.contains(rack.id.as_str()) || own.contains(&(0, rack.id.as_str())));
    view.racks.sort_by(|a, b| compare_paths(&a.id, &b.id));
    view.devices.sort_by(|a, b| compare_paths(&a.path, &b.path));
    view.panels.sort_by(|a, b| compare_paths(&a.id, &b.id));
    view.rack_equipment
        .sort_by(|a, b| compare_paths(&a.path, &b.path));
    let layout = compute_layout_from_source(&view, &source);
    let (mut table, _) = build_packed_base_with_layout(&view, &layout)?;
    if concrete {
        restore_diagram(model, scoped, at, &own, &mut table)?;
    }
    let cable_paths: Vec<_> = keys
        .iter()
        .filter(|(kind, _)| *kind == 4)
        .map(|(_, path)| path.clone())
        .collect();
    if !cable_paths.is_empty() {
        let cables = cable_table(scoped, at, cable_paths)?;
        table.unplaced_cables = cables.unplaced;
        table.counts.cables = cables.columns.cable_ids.len();
        table.counts.connectors = cables.columns.packed_count;
    }
    let mut records = serde_json::to_value(table)?;
    records["owned_racks"] = json!(keys
        .iter()
        .filter(|(kind, _)| *kind == 0)
        .map(|(_, path)| path)
        .collect::<Vec<_>>());
    relative(&mut records, &at.address);
    Ok(records)
}

/// The old renderer lays out all the equipment in a rack together. Once the
/// selected rows have passed the core packing checks, restore the same display
/// points from the shared rack diagram. Only selected racks are visited.
fn restore_diagram(
    model: &TermModel,
    scoped: &ScopedRecords,
    at: &Placement,
    own: &BTreeSet<(u8, &str)>,
    table: &mut PackedBase,
) -> Result<()> {
    let ranks = model
        .diagram_racks
        .get_or_init(|| crate::term_diagram::RackDiagramOrder::build(scoped))
        .as_ref();
    let local = local_point(scoped.pose_at(&at.address)?)?;
    let mut layouts = HashMap::<&str, RackDiagramRows>::new();
    let mut row_of = |rack, path, kind| -> Result<_> {
        if !layouts.contains_key(rack) {
            layouts.insert(rack, model.diagram_rows(scoped, ranks, rack)?);
        }
        let row = layouts[rack]
            .iter()
            .find(|row| row.rank == kind && row.abs == path);
        Ok(row.and_then(|row| {
            let body = &row.body;
            let point = [
                body["x"].as_f64()?,
                body["y"].as_f64()?,
                body["z"].as_f64()?,
            ];
            Some((local(point), body["height"].as_f64()))
        }))
    };
    let names = &table.string_tables;
    for (i, rack) in table.racks.iter_mut().enumerate() {
        let address = names.rack_ids[i].as_str();
        if own.contains(&(0, address)) {
            if let Some(([x, _, z], height)) = row_of(address, address, 0)? {
                if table.rack_position_kinds[i] == PositionKind::Diagram {
                    rack[0] = x;
                    rack[1] = z;
                }
                if let Some(height) = height {
                    rack[3] = height;
                }
            }
        }
    }
    for (i, device) in table.devices.iter_mut().enumerate() {
        if table.device_position_kinds[i] == PositionKind::Diagram {
            let rack = names.rack_ids[device[0] as usize].as_str();
            if let Some((point, _)) = row_of(rack, names.device_paths[i].as_str(), 1)? {
                device[1..4].copy_from_slice(&point);
            }
        }
    }
    for (i, panel) in table.panels.iter_mut().enumerate() {
        if table.panel_position_kinds[i] == PositionKind::Diagram {
            let rack = names.rack_ids[panel[0] as usize].as_str();
            if let Some((point, _)) = row_of(rack, names.panel_ids[i].as_str(), 2)? {
                panel[1..4].copy_from_slice(&point);
            }
        }
    }
    for part in &mut table.rack_equipment {
        if part.position_kind == PositionKind::Diagram {
            if let Some(([x, y, z], _)) = row_of(part.rack_id.as_str(), part.path.as_str(), 3)? {
                part.bounds.center.x += x - part.x;
                part.bounds.center.y += y - part.y;
                part.bounds.center.z += z - part.z;
                [part.x, part.y, part.z] = [x, y, z];
            }
        }
    }
    Ok(())
}

#[derive(Serialize)]
pub(crate) struct ScopedCablePositions {
    cables: Vec<ScopedCablePosition>,
    not_found: Vec<String>,
}

#[derive(Serialize)]
struct ScopedCablePosition {
    cable_id: String,
    ax: f32,
    ay: f32,
    az: f32,
    bx: f32,
    by: f32,
    bz: f32,
    length_nm: u64,
    segment_type: u8,
    parent_type_a: u8,
    parent_type_b: u8,
    rack_id_a: String,
    rack_id_b: String,
    routing: CableRenderRoute,
}

impl TermModel {
    pub(crate) fn packed_cable_positions(&self, ids: Vec<String>) -> Result<ScopedCablePositions> {
        let scoped = self.scoped()?;
        let paths: BTreeSet<_> = ids
            .iter()
            .filter(|path| scoped.has_cable_at(path))
            .cloned()
            .collect();
        if paths.is_empty() {
            return Ok(ScopedCablePositions {
                cables: Vec::new(),
                not_found: ids,
            });
        }
        let root = scoped.placement("")?;
        let CableInputs {
            view, connectors, ..
        } = cable_inputs(scoped, &root, paths)?;
        let mut layout = compute_layout(&view);
        let (_, columns, _) = packed_cable_columns(&view, &connectors, &layout)?;
        if columns.cable_ids.is_empty() {
            return Ok(ScopedCablePositions {
                cables: Vec::new(),
                not_found: ids,
            });
        }
        // The renderer needs each selected row's real rack clearance, including
        // equipment whose cables were not among the requested identities.
        let ranks = self
            .diagram_racks
            .get_or_init(|| crate::term_diagram::RackDiagramOrder::build(scoped))
            .as_ref();
        for rack in &mut layout.racks {
            let rows = self.diagram_rows(scoped, ranks, &rack.id)?;
            if let Some(row) = rows.iter().find(|row| row.rank == 0 && row.abs == rack.id) {
                let body = &row.body;
                if rack.position_kind == PositionKind::Diagram {
                    if let (Some(x), Some(y), Some(z)) =
                        (body["x"].as_f64(), body["y"].as_f64(), body["z"].as_f64())
                    {
                        [rack.x, rack.y, rack.z] = [x, y, z];
                    }
                }
                if let Some(height) = body["height"].as_f64() {
                    rack.height = height;
                }
            }
        }
        let routes = CableRouteContext::new(&view, &layout);
        let by_id: HashMap<_, _> = columns
            .cable_ids
            .iter()
            .enumerate()
            .map(|(i, id)| (id.as_str(), i))
            .collect();
        let mut cables = Vec::new();
        let mut not_found = Vec::new();
        let point = |i| [columns.x[i], columns.y[i], columns.z[i]];
        for id in ids {
            let Some(&i) = by_id.get(id.as_str()) else {
                not_found.push(id);
                continue;
            };
            let a = columns.cable_a[i] as usize;
            let b = columns.cable_b[i] as usize;
            let start = point(a);
            let end = point(b);
            let [ax, ay, az] = start;
            let [bx, by, bz] = end;
            let ra = columns.rack_idx[a];
            let rb = columns.rack_idx[b];
            let routing = routes.resolve(
                &id,
                start.map(f64::from),
                end.map(f64::from),
                ra,
                rb,
                columns.cable_cross_x[i],
            );
            cables.push(ScopedCablePosition {
                cable_id: id,
                ax,
                ay,
                az,
                bx,
                by,
                bz,
                length_nm: columns.cable_length_nm[i],
                segment_type: columns.cable_segment_type[i],
                parent_type_a: columns.parent_type[a],
                parent_type_b: columns.parent_type[b],
                rack_id_a: layout.racks[ra as usize].id.clone(),
                rack_id_b: layout.racks[rb as usize].id.clone(),
                routing,
            });
        }
        Ok(ScopedCablePositions { cables, not_found })
    }
}

impl TermModel {
    pub(crate) fn packed_base(&self, query: &ScopeQuery) -> std::result::Result<Value, ScopeError> {
        let endpoint = "packed-base";
        let limit = limit_of(query)?;
        let (scope, at) = self.scope_of(query)?;
        let scoped = self.scoped().map_err(bad)?;
        let (keys, next) = page(
            endpoint,
            &scope,
            query,
            base_keys(scoped, &at).map_err(bad)?,
            limit,
        )?;
        let records = base_table(self, scoped, &at, &keys, true).map_err(bad)?;
        let (runs, terms) = self
            .runs_and_terms(&scope, &at, true, None, &|term, context, concrete| {
                let address = match concrete {
                    Some(address) => address.to_owned(),
                    None => scoped
                        .representative(self.base_of(term), context)
                        .ok_or_else(|| anyhow::anyhow!("packed term has no representative"))?,
                };
                let child = scoped.placement(&address)?;
                base_table(self, scoped, &child, &base_keys(scoped, &child)?, false)
            })
            .map_err(bad)?;
        let counts = self.counts(&at).map_err(bad)?;
        envelope(
            scoped, endpoint, &scope, limit, next, records, runs, terms, counts,
        )
        .map_err(bad)
    }

    pub(crate) fn packed_cables(
        &self,
        query: &ScopeQuery,
        encoding: CablePageEncoding,
    ) -> std::result::Result<PackedCablePage, ScopeError> {
        let endpoint = match encoding {
            CablePageEncoding::Json | CablePageEncoding::Rtcb => "packed-cables",
            CablePageEncoding::Arrow => "packed-cables-arrow",
        };
        let limit = limit_of(query)?;
        let (scope, at) = self.scope_of(query)?;
        let scoped = self.scoped().map_err(bad)?;
        let keys = scoped
            .cable_paths_in(&at)
            .into_iter()
            .map(|path| (0, path))
            .collect();
        let (keys, next) = page(endpoint, &scope, query, keys, limit)?;
        let table =
            cable_table(scoped, &at, keys.into_iter().map(|(_, path)| path)).map_err(bad)?;
        let bytes = match encoding {
            CablePageEncoding::Json => None,
            CablePageEncoding::Rtcb => Some(
                encode_packed_cables_from_columns(&table.columns)
                    .map_err(|error| bad(error.into()))?,
            ),
            CablePageEncoding::Arrow => Some(
                arrow_ipc_from_columns(&table.columns)
                    .map_err(|error| ScopeError::Bad(format!("{error:#}")))?
                    .bundle,
            ),
        };
        if let Some(bytes) = bytes {
            return Ok(PackedCablePage::Binary { bytes, scope, next });
        }
        let (runs, terms) = self
            .runs_and_terms(&scope, &at, false, None, &|term, context, _| {
                let address = scoped
                    .representative(self.base_of(term), context)
                    .ok_or_else(|| anyhow::anyhow!("packed term has no representative"))?;
                let child = scoped.placement(&address)?;
                let mut rows =
                    cable_table(scoped, &child, scoped.cable_paths_in(&child))?.records();
                relative(&mut rows, &address);
                Ok(rows)
            })
            .map_err(bad)?;
        let counts = self.counts(&at).map_err(bad)?;
        let json = envelope(
            scoped,
            endpoint,
            &scope,
            limit,
            next,
            table.records(),
            runs,
            terms,
            counts,
        )
        .map_err(bad)?;
        Ok(PackedCablePage::Json(json))
    }
}

pub(crate) enum CablePageEncoding {
    Json,
    Rtcb,
    Arrow,
}

pub(crate) enum PackedCablePage {
    Json(Value),
    Binary {
        bytes: Vec<u8>,
        scope: String,
        next: Option<String>,
    },
}

#[allow(clippy::too_many_arguments)]
fn envelope(
    scoped: &ScopedRecords,
    endpoint: &str,
    scope: &str,
    limit: usize,
    next: Option<String>,
    records: Value,
    runs: Vec<Value>,
    terms: Value,
    counts: Value,
) -> Result<Value> {
    let pose = scoped.pose_at(scope)?;
    let frame = json!({
        "offset_m": pose.position_mm()?.map(|mm| mm as f64 / 1000.0),
        "rotation_udeg": pose.rotation_udeg(),
    });
    Ok(json!({
        "format": format!("computwin.viewer-{endpoint}.v1"),
        "scope": scope,
        "frame": frame,
        "units": "m",
        "terms": terms,
        "runs": runs,
        "records": records,
        "counts": counts,
        "page": {"limit": limit, "next_cursor": next},
    }))
}
