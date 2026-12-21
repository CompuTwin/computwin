//! Columnar (Structure-of-Arrays) packed cable builder.
//!
//! Replaces the FxHashMap-heavy `build_packed_cables` with pre-computed integer arrays.
//! Built once, reused by all packed endpoints — eliminates redundant FxHashMap passes.
//!
//! Performance: for 9.7M connectors (2GW topology), this reduces the packed cable
//! pipeline from ~56s (27s counting + 29s cables) to ~12s (one pass).

use std::sync::Arc;

use crate::packed::{
    build_packed_plan, cable_id_section_lengths, packed_cable_payload_len,
    packed_cable_section_lengths, write_packed_cable_wire_header, HallBuckets, PackedArrowIpc,
    PackedBaseError, PackedCableIdError, PackedCablePayloadKind, PackedMaps, PackedRackRouting,
};
use arrow::array::{Float32Array, StringArray, UInt32Array, UInt8Array};
use arrow::datatypes::{DataType, Field, Schema};
use arrow::ipc::writer::FileWriter as IpcFileWriter;
use arrow::record_batch::RecordBatch;
use fabric_model::{ConnectorDef, MaterializedView};

/// Columnar connector data, built once and reused by all packed builders.
///
/// Pre-computes: visibility filtering, rack/parent resolution, cable pairs, panel peers.
/// All arrays are cache-friendly contiguous memory with integer indices (no string lookups).
pub struct ConnectorColumns {
    /// Number of visible (positioned, non-internal) connectors.
    pub packed_count: usize,
    /// Connector X positions (f32 for cache + Arrow compatibility).
    pub x: Vec<f32>,
    /// Connector Y positions.
    pub y: Vec<f32>,
    /// Connector Z positions.
    pub z: Vec<f32>,
    /// Exact rack index per connector.
    pub rack_idx: Vec<u32>,
    /// Parent type: 0 = device, 1 = panel.
    pub parent_type: Vec<u8>,
    /// Exact parent index per connector.
    pub parent_idx: Vec<u32>,
    /// Cable endpoint A packed indices.
    pub cable_a: Vec<u32>,
    /// Cable endpoint B packed indices.
    pub cable_b: Vec<u32>,
    /// Cable lengths in cm.
    pub cable_length_nm: Vec<u64>,
    /// Exact public materialized cable IDs aligned with the cable columns.
    pub cable_ids: Vec<String>,
    /// Authoritative cable weight per meter, preserving legitimate absence.
    pub cable_weight_kg_per_m: Vec<Option<f32>>,
    /// Panel peer front connector packed indices.
    pub peer_front: Vec<u32>,
    /// Panel peer back connector packed indices.
    pub peer_back: Vec<u32>,
    /// Cable segment type per cable (0=PatchSrc, 1=Trunk, 2=PatchDst, 3=Direct, 255=Unknown).
    pub cable_segment_type: Vec<u8>,
    /// Exact cross-connect X coordinate, absent for same-row and patch segments
    /// and when exact row evidence is unavailable.
    pub cable_cross_x: Vec<Option<f32>>,
}

/// Build PackedMaps from a materialized-correspondent layout response.
pub fn build_packed_maps(
    mv: &MaterializedView,
    layout: &crate::layout::LayoutResponse,
) -> Result<PackedMaps, PackedBaseError> {
    use std::collections::HashMap;
    crate::packed::validate_packed_base_layout(layout)?;
    crate::packed::validate_packed_layout_correspondence(mv, layout)?;
    let mut rack_id_to_idx = HashMap::with_capacity(layout.racks.len());
    for (idx, rack) in layout.racks.iter().enumerate() {
        rack_id_to_idx.insert(rack.id.clone(), idx);
    }
    let mut device_path_to_idx = HashMap::with_capacity(layout.devices.len());
    for (idx, dev) in layout.devices.iter().enumerate() {
        device_path_to_idx.insert(dev.path.clone(), idx);
    }
    let mut panel_id_to_idx = HashMap::with_capacity(layout.panels.len());
    for (idx, panel) in layout.panels.iter().enumerate() {
        panel_id_to_idx.insert(panel.id.clone(), idx);
    }
    Ok(PackedMaps {
        rack_id_to_idx,
        device_path_to_idx,
        panel_id_to_idx,
        rack_routing: mv
            .racks
            .iter()
            .map(|rack| PackedRackRouting {
                x: rack.position_3d.map(|position| position.x as f32),
                hall_id: rack.hall_id.clone(),
                row: rack.row.clone(),
            })
            .collect(),
    })
}

/// Build columnar connector data in a single pass over the connectors array.
///
/// 5 phases:
///   1. Parallel filter + rack/parent resolution (rayon)
///   2. Build SoA arrays + orig→packed mapping
///   3. Mate groups (one FxHashMap pass)
///   4. Cable pairs (array lookups, no FxHashMap)
///   5. Panel peers (small FxHashMap for port ID→packed index)
pub fn build_connector_columns(
    connectors: &[ConnectorDef],
    mv: &MaterializedView,
    maps: &PackedMaps,
) -> Result<ConnectorColumns, PackedCableIdError> {
    build_columns(connectors, mv, maps, None)
}

/// Pack one scoped page, resolving each connector index back to its address.
pub fn build_scoped_connector_columns(
    connectors: &[ConnectorDef],
    mv: &MaterializedView,
    maps: &PackedMaps,
) -> Result<(ConnectorColumns, Vec<String>), PackedCableIdError> {
    let mut addresses = Vec::new();
    let columns = build_columns(connectors, mv, maps, Some(&mut addresses))?;
    Ok((columns, addresses))
}

fn build_columns(
    connectors: &[ConnectorDef],
    mv: &MaterializedView,
    maps: &PackedMaps,
    addresses: Option<&mut Vec<String>>,
) -> Result<ConnectorColumns, PackedCableIdError> {
    let t0 = std::time::Instant::now();

    // One shared strict plan owns filtering, pairing, panel wiring, identity,
    // ownership, coordinate, routing, and optional-weight validation.

    let t1 = std::time::Instant::now();
    let plan = build_packed_plan(connectors, mv, maps, addresses)?;

    tracing::info!(
        "[build_connector_columns] phase 1 (parallel filter): {:.2?} | {} filtered/{} total",
        t1.elapsed(),
        plan.connectors.len(),
        connectors.len()
    );

    let packed_count = plan.connectors.len();
    let mut x = Vec::with_capacity(packed_count);
    let mut y = Vec::with_capacity(packed_count);
    let mut z = Vec::with_capacity(packed_count);
    let mut rack_idx_col = Vec::with_capacity(packed_count);
    let mut parent_type_col = Vec::with_capacity(packed_count);
    let mut parent_idx_col = Vec::with_capacity(packed_count);
    for connector in &plan.connectors {
        x.push(connector.position[0]);
        y.push(connector.position[1]);
        z.push(connector.position[2]);
        rack_idx_col.push(connector.owner.rack_idx);
        parent_type_col.push(connector.owner.parent_type);
        parent_idx_col.push(connector.owner.parent_idx);
    }

    let t4 = std::time::Instant::now();
    let cable_a = plan
        .cables
        .iter()
        .map(|cable| cable.endpoint_a)
        .collect::<Vec<_>>();
    let cable_b = plan
        .cables
        .iter()
        .map(|cable| cable.endpoint_b)
        .collect::<Vec<_>>();
    let cable_length_nm = plan
        .cables
        .iter()
        .map(|cable| cable.length_nm)
        .collect::<Vec<_>>();
    let cable_ids = plan
        .cables
        .iter()
        .map(|cable| cable.cable_id.clone())
        .collect::<Vec<_>>();
    let cable_weight_kg_per_m = plan
        .cables
        .iter()
        .map(|cable| cable.weight_kg_per_m)
        .collect::<Vec<_>>();

    tracing::info!(
        "[build_connector_columns] phase 4 (cables): {:.2?} | {} cables",
        t4.elapsed(),
        cable_a.len()
    );

    let t5 = std::time::Instant::now();
    let peer_front = plan
        .panel_peers
        .iter()
        .map(|peer| peer[0])
        .collect::<Vec<_>>();
    let peer_back = plan
        .panel_peers
        .iter()
        .map(|peer| peer[1])
        .collect::<Vec<_>>();

    tracing::info!(
        "[build_connector_columns] phase 5 (peers): {:.2?} | {} peers",
        t5.elapsed(),
        peer_front.len()
    );

    let t6 = std::time::Instant::now();

    let num_cables = cable_a.len();
    let cable_segment_type = plan
        .cables
        .iter()
        .map(|cable| cable.segment_type as u8)
        .collect::<Vec<_>>();
    let cable_cross_x = plan
        .cables
        .iter()
        .map(|cable| cable.cross_x)
        .collect::<Vec<_>>();

    tracing::info!(
        "[build_connector_columns] phase 6 (routing): {:.2?} | {} cables classified",
        t6.elapsed(),
        num_cables
    );

    tracing::info!(
        "[build_connector_columns] {} packed/{} total connectors, {} cables, {} peers in {:.2?}",
        packed_count,
        connectors.len(),
        cable_a.len(),
        peer_front.len(),
        t0.elapsed()
    );

    Ok(ConnectorColumns {
        packed_count,
        x,
        y,
        z,
        rack_idx: rack_idx_col,
        parent_type: parent_type_col,
        parent_idx: parent_idx_col,
        cable_a,
        cable_b,
        cable_length_nm,
        cable_ids,
        cable_weight_kg_per_m,
        peer_front,
        peer_back,
        cable_segment_type,
        cable_cross_x,
    })
}

fn validate_connector_columns(cols: &ConnectorColumns) -> Result<(), PackedCableIdError> {
    let require_len = |column: &'static str, expected: usize, actual: usize| {
        if expected == actual {
            Ok(())
        } else {
            Err(PackedCableIdError::ColumnCountMismatch {
                column,
                cable_rows: expected,
                column_rows: actual,
            })
        }
    };
    let n = cols.packed_count;
    for (name, actual) in [
        ("connector.x", cols.x.len()),
        ("connector.y", cols.y.len()),
        ("connector.z", cols.z.len()),
        ("connector.rack_idx", cols.rack_idx.len()),
        ("connector.parent_type", cols.parent_type.len()),
        ("connector.parent_idx", cols.parent_idx.len()),
    ] {
        require_len(name, n, actual)?;
    }
    let cable_rows = cols.cable_a.len();
    for (name, actual) in [
        ("cable_b", cols.cable_b.len()),
        ("length_nm", cols.cable_length_nm.len()),
        ("cable_id", cols.cable_ids.len()),
        ("weight_kg_per_m", cols.cable_weight_kg_per_m.len()),
        ("segment_type", cols.cable_segment_type.len()),
        ("cross_x", cols.cable_cross_x.len()),
    ] {
        require_len(name, cable_rows, actual)?;
    }
    require_len(
        "panel_peer_back",
        cols.peer_front.len(),
        cols.peer_back.len(),
    )?;
    cable_id_section_lengths(&cols.cable_ids)?;
    for i in 0..n {
        if !cols.x[i].is_finite() || !cols.y[i].is_finite() || !cols.z[i].is_finite() {
            return Err(PackedCableIdError::ConnectorCoordinate {
                connector_id: format!("column-row-{i}"),
                field: "x/y/z",
                value: f64::NAN,
            });
        }
        if cols.rack_idx[i] == u32::MAX || cols.parent_idx[i] == u32::MAX {
            return Err(PackedCableIdError::ConnectorOwner {
                connector_id: format!("column-row-{i}"),
                failure: crate::packed::ConnectorOwnerFailure::MissingField {
                    field: "rack or parent index",
                },
            });
        }
        if !matches!(cols.parent_type[i], 0 | 1) {
            return Err(PackedCableIdError::ConnectorOwner {
                connector_id: format!("column-row-{i}"),
                failure: crate::packed::ConnectorOwnerFailure::MissingField {
                    field: "valid parent type",
                },
            });
        }
    }

    for i in 0..cable_rows {
        if cols.cable_a[i] as usize >= n || cols.cable_b[i] as usize >= n {
            return Err(PackedCableIdError::CableContract {
                cable_id: cols.cable_ids[i].clone(),
                mate_key: "columnar".into(),
                reason: "connector index is outside the connector column".into(),
            });
        }
        if cols.cable_length_nm[i] == 0 {
            return Err(PackedCableIdError::CableContract {
                cable_id: cols.cable_ids[i].clone(),
                mate_key: "columnar".into(),
                reason: "length_nm is zero".into(),
            });
        }
        if cols.cable_weight_kg_per_m[i].is_some_and(|weight| !weight.is_finite() || weight <= 0.0)
            || cols.cable_cross_x[i].is_some_and(|cross_x| !cross_x.is_finite())
        {
            return Err(PackedCableIdError::CableContract {
                cable_id: cols.cable_ids[i].clone(),
                mate_key: "columnar".into(),
                reason: "optional weight or cross_x contains an invalid present value".into(),
            });
        }
        crate::cable_routing::CableSegmentType::try_from(cols.cable_segment_type[i])
            .map_err(|code| PackedCableIdError::InvalidSegmentCode { row_index: i, code })?;
    }
    for i in 0..cols.peer_front.len() {
        if cols.peer_front[i] as usize >= n || cols.peer_back[i] as usize >= n {
            return Err(PackedCableIdError::PanelWiring {
                panel_id: "columnar".into(),
                reason: format!("panel peer row {i} references a connector outside the column"),
            });
        }
    }
    Ok(())
}

/// Rows a column payload carries: all of them, or listed global rows.
#[derive(Clone, Copy)]
enum ColumnRows<'a> {
    All(usize),
    Listed(&'a [u32]),
}

impl ColumnRows<'_> {
    fn len(self) -> usize {
        match self {
            Self::All(rows) => rows,
            Self::Listed(rows) => rows.len(),
        }
    }

    fn get(self, row: usize) -> usize {
        match self {
            Self::All(_) => row,
            Self::Listed(rows) => rows[row] as usize,
        }
    }
}

/// Append an optional f32 column (canonical zero for absence) and its
/// presence bitmap without building an intermediate bitmap.
fn append_optional_f32_rows(buf: &mut Vec<u8>, values: &[Option<f32>], rows: ColumnRows<'_>) {
    for row in 0..rows.len() {
        let value = values[rows.get(row)].unwrap_or(0.0);
        buf.extend_from_slice(&value.to_le_bytes());
    }
    for start in (0..rows.len()).step_by(8) {
        let mut byte = 0u8;
        for row in start..(start + 8).min(rows.len()) {
            if values[rows.get(row)].is_some() {
                byte |= 1 << (row - start);
            }
        }
        buf.push(byte);
    }
}

/// Write one RTCB payload straight from validated columns.
///
/// Callers validate `cols` first; the row lists must be in bounds.
fn encode_column_payload(
    cols: &ConnectorColumns,
    kind: PackedCablePayloadKind,
    connectors: ColumnRows<'_>,
    cables: ColumnRows<'_>,
    peers: ColumnRows<'_>,
) -> Result<Vec<u8>, PackedCableIdError> {
    let (nc, ncab, npp) = (connectors.len(), cables.len(), peers.len());
    let id_bytes_len = (0..ncab)
        .try_fold(0usize, |sum, row| {
            sum.checked_add(cols.cable_ids[cables.get(row)].len())
        })
        .filter(|&len| len <= u32::MAX as usize)
        .ok_or(PackedCableIdError::SectionTooLarge)?;
    let lengths = packed_cable_section_lengths(kind, nc, ncab, npp, id_bytes_len)
        .ok_or(PackedCableIdError::SectionTooLarge)?;
    let size = packed_cable_payload_len(&lengths)?;
    let mut buf = Vec::with_capacity(size);
    write_packed_cable_wire_header(&mut buf, kind, [nc, ncab, npp], lengths)?;

    for row in 0..nc {
        let i = connectors.get(row);
        if kind != PackedCablePayloadKind::Full {
            buf.extend_from_slice(&(i as u32).to_le_bytes());
        }
        for value in [cols.x[i], cols.y[i], cols.z[i]] {
            buf.extend_from_slice(&value.to_le_bytes());
        }
        buf.extend_from_slice(&cols.rack_idx[i].to_le_bytes());
        buf.push(cols.parent_type[i]);
        buf.extend_from_slice(&[0; 3]);
        buf.extend_from_slice(&cols.parent_idx[i].to_le_bytes());
    }
    for row in 0..ncab {
        let i = cables.get(row);
        for value in [cols.cable_a[i], cols.cable_b[i]] {
            buf.extend_from_slice(&value.to_le_bytes());
        }
        buf.extend_from_slice(&cols.cable_length_nm[i].to_le_bytes());
    }
    for row in 0..npp {
        let i = peers.get(row);
        buf.extend_from_slice(&cols.peer_front[i].to_le_bytes());
        buf.extend_from_slice(&cols.peer_back[i].to_le_bytes());
    }
    for row in 0..ncab {
        buf.push(cols.cable_segment_type[cables.get(row)]);
    }
    buf.extend(std::iter::repeat_n(0u8, (4 - ncab % 4) % 4));
    append_optional_f32_rows(&mut buf, &cols.cable_cross_x, cables);
    append_optional_f32_rows(&mut buf, &cols.cable_weight_kg_per_m, cables);
    let mut offset = 0u32;
    buf.extend_from_slice(&offset.to_le_bytes());
    for row in 0..ncab {
        // Bounded by the u32 id_bytes_len check above.
        offset += cols.cable_ids[cables.get(row)].len() as u32;
        buf.extend_from_slice(&offset.to_le_bytes());
    }
    for row in 0..ncab {
        buf.extend_from_slice(cols.cable_ids[cables.get(row)].as_bytes());
    }

    if buf.len() != size {
        return Err(PackedCableIdError::SectionLengthMismatch);
    }
    Ok(buf)
}

/// Encode the full RTCB packed-cable payload straight from the columns.
///
/// One validation pass (including the cable-ID duplicate check), then one
/// exact-capacity output buffer: no per-row copies.
pub fn encode_packed_cables_from_columns(
    cols: &ConnectorColumns,
) -> Result<Vec<u8>, PackedCableIdError> {
    let t0 = std::time::Instant::now();
    validate_connector_columns(cols)?;
    let buf = encode_column_payload(
        cols,
        PackedCablePayloadKind::Full,
        ColumnRows::All(cols.packed_count),
        ColumnRows::All(cols.cable_a.len()),
        ColumnRows::All(cols.peer_front.len()),
    )?;
    tracing::info!(
        "[encode_packed_cables_from_columns] {} connectors, {} cables, {} panel_peers → {:.1} MB in {:.2?}",
        cols.packed_count,
        cols.cable_a.len(),
        cols.peer_front.len(),
        buf.len() as f64 / 1_048_576.0,
        t0.elapsed()
    );
    Ok(buf)
}

/// The length of every column, in declaration order.
fn connector_column_lengths(cols: &ConnectorColumns) -> Vec<usize> {
    vec![
        cols.packed_count,
        cols.x.len(),
        cols.y.len(),
        cols.z.len(),
        cols.rack_idx.len(),
        cols.parent_type.len(),
        cols.parent_idx.len(),
        cols.cable_a.len(),
        cols.cable_b.len(),
        cols.cable_length_nm.len(),
        cols.cable_ids.len(),
        cols.cable_weight_kg_per_m.len(),
        cols.peer_front.len(),
        cols.peer_back.len(),
        cols.cable_segment_type.len(),
        cols.cable_cross_x.len(),
    ]
}

impl HallBuckets {
    /// Bucket validated columns into `halls` (hall index → rack indices).
    pub fn from_columns(
        cols: &ConnectorColumns,
        halls: &[Vec<usize>],
    ) -> Result<Self, PackedCableIdError> {
        validate_connector_columns(cols)?;
        Ok(Self::new(
            connector_column_lengths(cols),
            halls,
            cols.rack_idx.iter().map(|&rack| Some(rack as usize)),
            cols.cable_a
                .iter()
                .zip(&cols.cable_b)
                .map(|(&a, &b)| [a, b]),
            cols.peer_front
                .iter()
                .zip(&cols.peer_back)
                .map(|(&front, &back)| [front, back]),
        ))
    }
}

/// Encode one hall's cable chunk (RTCB payload kind 2) from the columns.
///
/// Chunks use GLOBAL connector and cable indices so the frontend can merge
/// them into one array; membership follows [`HallBuckets`]. Returns `None`
/// for an unknown hall. `buckets` must come from [`HallBuckets::from_columns`]
/// over columns of the same shape; any other shape is an error.
pub fn encode_hall_chunk_from_columns(
    cols: &ConnectorColumns,
    buckets: &HallBuckets,
    hall_idx: usize,
) -> Result<Option<Vec<u8>>, PackedCableIdError> {
    let (Some(connectors), Some(cables), Some(peers)) = (
        buckets.connectors.get(hall_idx),
        buckets.cables.get(hall_idx),
        buckets.peers.get(hall_idx),
    ) else {
        return Ok(None);
    };
    // Buckets are built only by `from_columns`, which validated the columns
    // and bounded every row by them; equal lengths keep every row in bounds.
    if buckets.column_lengths != connector_column_lengths(cols) {
        return Err(PackedCableIdError::SectionLengthMismatch);
    }
    encode_column_payload(
        cols,
        PackedCablePayloadKind::HallChunk,
        ColumnRows::Listed(connectors),
        ColumnRows::Listed(cables),
        ColumnRows::Listed(peers),
    )
    .map(Some)
}

/// Build Arrow IPC bundle directly from ConnectorColumns.
///
/// 3 tables (connectors, cables, panel_peers) serialized as Arrow IPC (FileWriter
/// format).  No internal compression — the columnar layout compresses well under
/// HTTP brotli/gzip, and DuckDB-WASM ingests via `insertArrowTable()` (fast
/// columnar→columnar copy).
pub fn arrow_ipc_from_columns(
    cols: &ConnectorColumns,
) -> Result<PackedArrowIpc, Box<dyn std::error::Error + Send + Sync>> {
    let t0 = std::time::Instant::now();
    validate_connector_columns(cols)?;

    // Connectors IPC — includes idx column (0-based row index) for DuckDB queries.
    let conn_ipc = {
        let n = cols.packed_count;
        let n_i32 = i32::try_from(n).map_err(|_| PackedCableIdError::IndexOverflow {
            field: "Arrow connector row count",
            value: n,
        })?;
        let idx_col: Vec<i32> = (0..n_i32).collect();

        let schema = Arc::new(Schema::new(vec![
            Field::new("idx", DataType::Int32, false),
            Field::new("x", DataType::Float32, false),
            Field::new("y", DataType::Float32, false),
            Field::new("z", DataType::Float32, false),
            Field::new("rack_idx", DataType::UInt32, false),
            Field::new("parent_type", DataType::UInt8, false),
            Field::new("parent_idx", DataType::UInt32, false),
        ]));

        let batch = RecordBatch::try_new(
            Arc::clone(&schema),
            vec![
                Arc::new(arrow::array::Int32Array::from(idx_col)),
                Arc::new(Float32Array::from(cols.x.clone())),
                Arc::new(Float32Array::from(cols.y.clone())),
                Arc::new(Float32Array::from(cols.z.clone())),
                Arc::new(UInt32Array::from(cols.rack_idx.clone())),
                Arc::new(UInt8Array::from(cols.parent_type.clone())),
                Arc::new(UInt32Array::from(cols.parent_idx.clone())),
            ],
        )?;

        let mut buf = Vec::new();
        let mut writer = IpcFileWriter::try_new(&mut buf, &schema)?;
        writer.write(&batch)?;
        writer.finish()?;
        buf
    };

    // Cables IPC — includes idx column, segment_type, and cross_x.
    let cables_ipc = {
        let nc = cols.cable_a.len();
        let nc_i32 = i32::try_from(nc).map_err(|_| PackedCableIdError::IndexOverflow {
            field: "Arrow cable row count",
            value: nc,
        })?;
        let cable_idx_col: Vec<i32> = (0..nc_i32).collect();

        let schema = Arc::new(Schema::new(vec![
            Field::new("idx", DataType::Int32, false),
            Field::new("conn_a", DataType::UInt32, false),
            Field::new("conn_b", DataType::UInt32, false),
            Field::new("length_nm", DataType::UInt64, false),
            Field::new("segment_type", DataType::UInt8, false),
            Field::new("cross_x", DataType::Float32, true),
            Field::new("weight_kg_per_m", DataType::Float32, true),
            Field::new("cable_id", DataType::Utf8, false),
        ]));

        let batch = RecordBatch::try_new(
            Arc::clone(&schema),
            vec![
                Arc::new(arrow::array::Int32Array::from(cable_idx_col)),
                Arc::new(UInt32Array::from(cols.cable_a.clone())),
                Arc::new(UInt32Array::from(cols.cable_b.clone())),
                Arc::new(arrow::array::UInt64Array::from(
                    cols.cable_length_nm.clone(),
                )),
                Arc::new(UInt8Array::from(cols.cable_segment_type.clone())),
                Arc::new(Float32Array::from(cols.cable_cross_x.clone())),
                Arc::new(Float32Array::from(cols.cable_weight_kg_per_m.clone())),
                Arc::new(StringArray::from(cols.cable_ids.clone())),
            ],
        )?;

        let mut buf = Vec::new();
        let mut writer = IpcFileWriter::try_new(&mut buf, &schema)?;
        writer.write(&batch)?;
        writer.finish()?;
        buf
    };

    // Panel peers IPC
    let peers_ipc = {
        let schema = Arc::new(Schema::new(vec![
            Field::new("front_idx", DataType::UInt32, false),
            Field::new("back_idx", DataType::UInt32, false),
        ]));

        let batch = RecordBatch::try_new(
            Arc::clone(&schema),
            vec![
                Arc::new(UInt32Array::from(cols.peer_front.clone())),
                Arc::new(UInt32Array::from(cols.peer_back.clone())),
            ],
        )?;

        let mut buf = Vec::new();
        let mut writer = IpcFileWriter::try_new(&mut buf, &schema)?;
        writer.write(&batch)?;
        writer.finish()?;
        buf
    };

    // Bundle: header (3 × u32 LE) + 3 IPC blobs
    let conn_ipc_len =
        u32::try_from(conn_ipc.len()).map_err(|_| PackedCableIdError::WireValueTooLarge {
            field: "Arrow connector IPC byte length",
            value: conn_ipc.len(),
        })?;
    let cables_ipc_len =
        u32::try_from(cables_ipc.len()).map_err(|_| PackedCableIdError::WireValueTooLarge {
            field: "Arrow cable IPC byte length",
            value: cables_ipc.len(),
        })?;
    let peers_ipc_len =
        u32::try_from(peers_ipc.len()).map_err(|_| PackedCableIdError::WireValueTooLarge {
            field: "Arrow panel-peer IPC byte length",
            value: peers_ipc.len(),
        })?;
    let total = 12usize
        .checked_add(conn_ipc.len())
        .and_then(|value| value.checked_add(cables_ipc.len()))
        .and_then(|value| value.checked_add(peers_ipc.len()))
        .ok_or(PackedCableIdError::PayloadLengthOverflow)?;
    let mut bundle = Vec::with_capacity(total);
    bundle.extend_from_slice(&conn_ipc_len.to_le_bytes());
    bundle.extend_from_slice(&cables_ipc_len.to_le_bytes());
    bundle.extend_from_slice(&peers_ipc_len.to_le_bytes());
    bundle.extend_from_slice(&conn_ipc);
    bundle.extend_from_slice(&cables_ipc);
    bundle.extend_from_slice(&peers_ipc);

    let num_connectors = cols.packed_count;
    let num_cables = cols.cable_a.len();
    let num_panel_peers = cols.peer_front.len();

    tracing::info!(
        "[arrow_ipc_from_columns] {} connectors, {} cables, {} panel_peers → {:.1} MB in {:.2?}",
        num_connectors,
        num_cables,
        num_panel_peers,
        bundle.len() as f64 / 1_048_576.0,
        t0.elapsed()
    );

    Ok(PackedArrowIpc {
        bundle,
        num_connectors,
        num_cables,
        num_panel_peers,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::packed::{encode_packed_cables_binary, PackedCables};

    #[test]
    fn soa_conversion_matches_row_oriented_wire_encoding() {
        let columns = ConnectorColumns {
            packed_count: 2,
            x: vec![1.0, 4.0],
            y: vec![2.0, 5.0],
            z: vec![3.0, 6.0],
            rack_idx: vec![0, 1],
            parent_type: vec![0, 1],
            parent_idx: vec![0, 0],
            cable_a: vec![0; 5],
            cable_b: vec![1; 5],
            cable_length_nm: vec![100, 200, 300, 400, 500],
            cable_ids: vec![
                "opaque-mate-key".to_string(),
                "patch.src.fabric.segment42".to_string(),
                "trunk.fabric.segment42".to_string(),
                "光繊維.α".to_string(),
                "direct-without-digits".to_string(),
            ],
            cable_weight_kg_per_m: vec![
                Some(0.5),
                Some(0.25),
                Some(0.125),
                Some(0.75),
                Some(0.375),
            ],
            peer_front: Vec::new(),
            peer_back: Vec::new(),
            cable_segment_type: vec![0, 1, 2, 3, 255],
            cable_cross_x: vec![None, Some(12.5), None, Some(24.5), None],
        };
        let rows = PackedCables {
            connectors: vec![
                [1.0, 2.0, 3.0, 0.0, 0.0, 0.0],
                [4.0, 5.0, 6.0, 1.0, 1.0, 0.0],
            ],
            cables: vec![
                [0.0, 1.0, 100.0],
                [0.0, 1.0, 200.0],
                [0.0, 1.0, 300.0],
                [0.0, 1.0, 400.0],
                [0.0, 1.0, 500.0],
            ],
            panel_peers: Vec::new(),
            cable_segment_type: vec![0, 1, 2, 3, 255],
            cable_cross_x: vec![None, Some(12.5), None, Some(24.5), None],
            cable_weight_kg_per_m: vec![
                Some(0.5),
                Some(0.25),
                Some(0.125),
                Some(0.75),
                Some(0.375),
            ],
            cable_ids: columns.cable_ids.clone(),
        };

        assert_eq!(
            encode_packed_cables_from_columns(&columns).expect("encode columns"),
            encode_packed_cables_binary(&rows).expect("encode rows")
        );
    }

    #[test]
    fn arrow_ipc_rejects_misaligned_columns_before_indexing() {
        let columns = ConnectorColumns {
            packed_count: 1,
            x: Vec::new(),
            y: vec![0.0],
            z: vec![0.0],
            rack_idx: vec![0],
            parent_type: vec![0],
            parent_idx: vec![0],
            cable_a: Vec::new(),
            cable_b: Vec::new(),
            cable_length_nm: Vec::new(),
            cable_ids: Vec::new(),
            cable_weight_kg_per_m: Vec::new(),
            peer_front: Vec::new(),
            peer_back: Vec::new(),
            cable_segment_type: Vec::new(),
            cable_cross_x: Vec::new(),
        };

        let error = match arrow_ipc_from_columns(&columns) {
            Ok(_) => panic!("Arrow serving must validate every column before indexing"),
            Err(error) => error,
        };
        assert!(error.to_string().contains("connector.x"));
    }

    #[test]
    fn columnar_panel_peers_reject_out_of_bounds_connectors() {
        let columns = ConnectorColumns {
            packed_count: 1,
            x: vec![0.0],
            y: vec![0.0],
            z: vec![0.0],
            rack_idx: vec![0],
            parent_type: vec![1],
            parent_idx: vec![0],
            cable_a: Vec::new(),
            cable_b: Vec::new(),
            cable_length_nm: Vec::new(),
            cable_ids: Vec::new(),
            cable_weight_kg_per_m: Vec::new(),
            peer_front: vec![0],
            peer_back: vec![1],
            cable_segment_type: Vec::new(),
            cable_cross_x: Vec::new(),
        };

        assert!(matches!(
            encode_packed_cables_from_columns(&columns),
            Err(PackedCableIdError::PanelWiring { .. })
        ));
    }
}

#[cfg(test)]
mod allocation_tests {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;

    use super::*;

    thread_local! {
        static TRACK_ALLOCATIONS: Cell<bool> = const { Cell::new(false) };
        static ALLOCATION_COUNT: Cell<usize> = const { Cell::new(0) };
    }

    fn record_test_thread_allocation() {
        let _ = TRACK_ALLOCATIONS.try_with(|tracking| {
            if tracking.get() {
                let _ = ALLOCATION_COUNT.try_with(|count| count.set(count.get() + 1));
            }
        });
    }

    struct ThreadCountingAllocator;

    unsafe impl GlobalAlloc for ThreadCountingAllocator {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            record_test_thread_allocation();
            unsafe { System.alloc(layout) }
        }

        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            record_test_thread_allocation();
            unsafe { System.alloc_zeroed(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }

        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            record_test_thread_allocation();
            unsafe { System.realloc(ptr, layout, new_size) }
        }
    }

    #[global_allocator]
    static TEST_ALLOCATOR: ThreadCountingAllocator = ThreadCountingAllocator;

    struct AllocationTrackingGuard;

    impl Drop for AllocationTrackingGuard {
        fn drop(&mut self) {
            let _ = TRACK_ALLOCATIONS.try_with(|tracking| tracking.set(false));
        }
    }

    fn allocations_during<T>(operation: impl FnOnce() -> T) -> (T, usize) {
        TRACK_ALLOCATIONS.with(|tracking| tracking.set(false));
        ALLOCATION_COUNT.with(|count| count.set(0));
        TRACK_ALLOCATIONS.with(|tracking| tracking.set(true));
        let guard = AllocationTrackingGuard;
        let value = operation();
        let allocations = ALLOCATION_COUNT.with(Cell::get);
        drop(guard);
        (value, allocations)
    }

    /// Valid columns: `cables` cables between two connectors, every fourth
    /// with a cross-connect X, and one panel peer.
    fn columns(cables: usize) -> ConnectorColumns {
        ConnectorColumns {
            packed_count: 2,
            x: vec![1.0, 4.0],
            y: vec![2.0, 5.0],
            z: vec![3.0, 6.0],
            rack_idx: vec![0, 1],
            parent_type: vec![0, 1],
            parent_idx: vec![0, 0],
            cable_a: vec![0; cables],
            cable_b: vec![1; cables],
            cable_length_nm: (1..=cables as u64).collect(),
            cable_ids: (0..cables).map(|row| format!("cable-{row}")).collect(),
            cable_weight_kg_per_m: vec![Some(0.5); cables],
            peer_front: vec![1],
            peer_back: vec![0],
            cable_segment_type: vec![3; cables],
            cable_cross_x: (0..cables)
                .map(|row| (row % 4 == 0).then_some(row as f32))
                .collect(),
        }
    }

    #[test]
    fn rtcb_encoding_from_columns_does_not_allocate_per_cable_row() {
        let (small, large) = (columns(64), columns(4_096));
        let (small_bytes, small_allocations) =
            allocations_during(|| encode_packed_cables_from_columns(&small).expect("encode 64"));
        let (large_bytes, large_allocations) =
            allocations_during(|| encode_packed_cables_from_columns(&large).expect("encode 4096"));
        assert!(large_bytes.len() > small_bytes.len());
        assert_eq!(
            small_allocations, large_allocations,
            "RTCB encoding from columns must not allocate per cable row"
        );
    }
}
