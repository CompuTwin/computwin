use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

use bytes::Bytes;

use fabric_analysis::FailureSimulator;

use fabric_engine::detail::{
    diagnose_compute_detail, diagnose_panel_detail, diagnose_switch_detail, ComputeDetailResponse,
    PanelDetailResponse, SwitchDetailResponse,
};

use crate::server::ReadonlyServerState;

/// A device detail answered from the terms: the body, 404 for an address with no such device, 500
/// for a model that cannot build it (the flat handlers' statuses).
async fn from_terms<T: Send + 'static>(
    term: std::sync::Arc<crate::term::TermModel>,
    what: &'static str,
    target: String,
    build: impl FnOnce(&crate::term::TermModel) -> anyhow::Result<Option<T>> + Send + 'static,
) -> Result<T, StatusCode> {
    tokio::task::spawn_blocking(move || build(&term))
        .await
        .map_err(|error| {
            tracing::error!(%target, %error, "{what} task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .map_err(|error| {
            tracing::error!(%target, %error, "{what} failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .ok_or(StatusCode::NOT_FOUND)
}

/// Extract the legacy AppState from ReadonlyServerState, returning 503 if unavailable.
fn legacy(state: &ReadonlyServerState) -> Result<&crate::state::AppState, StatusCode> {
    state.legacy.as_ref().ok_or(StatusCode::SERVICE_UNAVAILABLE)
}

/// A failed viewer response: a bare status, or a packed view that failed
/// closed, which says why in a plain-text body (for example a design with an
/// unknown cable length the 3D payload cannot show, RT-ARCH-794).
pub enum PackedFailure {
    Status(StatusCode),
    FailedClosed(String),
}

impl From<StatusCode> for PackedFailure {
    fn from(status: StatusCode) -> Self {
        Self::Status(status)
    }
}

impl IntoResponse for PackedFailure {
    fn into_response(self) -> axum::response::Response {
        match self {
            Self::Status(status) => status.into_response(),
            Self::FailedClosed(message) => (
                StatusCode::INTERNAL_SERVER_ERROR,
                [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
                message,
            )
                .into_response(),
        }
    }
}

fn packed_internal(error: impl std::fmt::Display) -> PackedFailure {
    let message = format!("packed viewer response failed closed: {error}");
    tracing::error!("{message}");
    PackedFailure::FailedClosed(message)
}

/// Run blocking work off the async workers.
///
/// Lazy builds (the logical trace, the graph, the packed encodings) and the
/// per-request detail builders take milliseconds to minutes. Run inline they
/// would hold a runtime worker, and every other request, `/healthz` and the
/// idle-shutdown timer queue behind them (RT-ARCH-760).
async fn blocking<T, F>(app: &crate::state::AppState, work: F) -> anyhow::Result<T>
where
    F: FnOnce(&crate::state::AppState) -> T + Send + 'static,
    T: Send + 'static,
{
    let app = app.clone();
    tokio::task::spawn_blocking(move || work(&app))
        .await
        .map_err(|error| anyhow::anyhow!("viewer blocking task failed: {error}"))
}

/// Serve a lazily built, cached body. The body is an Arc-backed [`Bytes`]:
/// each response shares the cached allocation instead of copying it.
async fn cached_body(
    app: &crate::state::AppState,
    cached: fn(&crate::state::AppState) -> anyhow::Result<&Bytes>,
    content_type: &'static str,
) -> Result<([(header::HeaderName, &'static str); 1], Bytes), PackedFailure> {
    let body = blocking(app, move |app| cached(app).cloned())
        .await
        .map_err(packed_internal)?
        .map_err(packed_internal)?;
    Ok(([(header::CONTENT_TYPE, content_type)], body))
}

#[derive(Default, Deserialize)]
pub struct LogicalQuery {
    pub max_links: Option<usize>,
    pub scope: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Deserialize)]
pub struct DevicePathQuery {
    pub path: String,
}

/// Scoped children of an exact physical or internal model identity.
pub async fn get_hierarchy_children(
    State(state): State<ReadonlyServerState>,
    Query(query): Query<crate::hierarchy::HierarchyQuery>,
) -> Result<Json<serde_json::Value>, StatusCode> {
    // A term session answers from its terms; any other from the flat fabric.
    let token = match &state.term {
        Some(term) => term.navigation_session.clone(),
        None => legacy(&state)?.navigation_session.clone(),
    };
    if (query.offset > 0 || query.component.is_some()) && query.session.is_none() {
        return Err(StatusCode::BAD_REQUEST);
    }
    if query
        .session
        .as_deref()
        .is_some_and(|given| given != token.as_ref())
    {
        return Err(StatusCode::CONFLICT);
    }
    let result = match &state.term {
        Some(term) => term.hierarchy_children(&query),
        None => crate::hierarchy::children(legacy(&state)?.fabric(), &query),
    };
    let mut result = result.map_err(|_| StatusCode::BAD_REQUEST)?;
    result["session"] = serde_json::json!(token.as_ref());
    Ok(Json(result))
}

/// GET /api/fabric — pre-computed materialized view filtered for 3D rendering.
///
/// Physical NVSwitch trays are included; GPUs and internal NVLink
/// connectors/strands are excluded to keep the response small. The JSON string is
/// pre-serialized at startup so this handler does zero serialization work.
pub async fn get_fabric(
    State(state): State<ReadonlyServerState>,
) -> Result<Response, PackedFailure> {
    if state.term.is_some() {
        return Ok((
            StatusCode::NOT_FOUND,
            "removed: read /api/fabric/base, /api/layout and /api/fabric/cables by scope=<address>",
        )
            .into_response());
    }
    let app = legacy(&state)?;
    Ok(
        cached_body(app, crate::state::AppState::fabric_json, "application/json")
            .await?
            .into_response(),
    )
}

/// GET /api/fabric/base: the records of one placement (`scope`) and the runs of its children, paged
/// by an address cursor (RT-ARCH-1039). A flat session answers the whole payload as before.
pub async fn get_fabric_base(
    State(state): State<ReadonlyServerState>,
    Query(query): Query<crate::term_scope::ScopeQuery>,
) -> Result<Response, PackedFailure> {
    if let Some(term) = state.term.clone() {
        let answer = tokio::task::spawn_blocking(move || term.base(&query))
            .await
            .map_err(packed_internal)?;
        return Ok(scope_response(answer));
    }
    let app = legacy(&state)?;
    let materialized = app.materialized();
    Ok(scope_response(crate::term_scope::flat_base(
        materialized,
        &query,
    )))
}

/// A scoped answer as an HTTP response: the JSON, or the contract's error words.
fn scope_response(answer: Result<serde_json::Value, crate::term_scope::ScopeError>) -> Response {
    match answer {
        Ok(value) => Json(value).into_response(),
        Err(crate::term_scope::ScopeError::Bad(words)) => (
            StatusCode::BAD_REQUEST,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            words,
        )
            .into_response(),
        Err(crate::term_scope::ScopeError::NotFound(words)) => (
            StatusCode::NOT_FOUND,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            words,
        )
            .into_response(),
    }
}

/// GET /api/fabric/cables — connectors + cables for progressive loading.
pub async fn get_fabric_cables(
    State(state): State<ReadonlyServerState>,
    Query(query): Query<crate::term_scope::ScopeQuery>,
) -> Result<Response, PackedFailure> {
    if let Some(term) = state.term.clone() {
        let answer = tokio::task::spawn_blocking(move || term.cables(&query))
            .await
            .map_err(packed_internal)?;
        return Ok(scope_response(answer));
    }
    let app = legacy(&state)?;
    Ok(scope_response(crate::term_scope::flat_cables(
        app.materialized(),
        app.fabric(),
        &query,
    )))
}

/// GET /api/packed/base — the scope's packed geometry and child term tables.
pub async fn get_packed_base(
    State(state): State<ReadonlyServerState>,
    Query(query): Query<crate::term_scope::ScopeQuery>,
) -> Result<Response, PackedFailure> {
    if let Some(term) = state.term.clone() {
        let page = tokio::task::spawn_blocking(move || term.packed_base(&query))
            .await
            .map_err(packed_internal)?;
        return Ok(scope_response(page));
    }
    let app = legacy(&state)?;
    cached_body(
        app,
        crate::state::AppState::packed_base_json,
        "application/json",
    )
    .await
    .map(IntoResponse::into_response)
}

/// GET /api/packed/cables — scoped columns or the selected page's RTCB table.
pub async fn get_packed_cables(
    State(state): State<ReadonlyServerState>,
    Query(query): Query<crate::term_scope::ScopeQuery>,
    headers: HeaderMap,
) -> Result<Response, PackedFailure> {
    if let Some(term) = state.term.clone() {
        let binary = headers
            .get(header::ACCEPT)
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| {
                value
                    .split(',')
                    .any(|part| part.trim() == "application/octet-stream")
            });
        use crate::term_packed::CablePageEncoding;
        let encoding = if binary {
            CablePageEncoding::Rtcb
        } else {
            CablePageEncoding::Json
        };
        let mut response = scoped_packed_cables(term, query, encoding).await?;
        response
            .headers_mut()
            .append(header::VARY, HeaderValue::from_static("Accept"));
        return Ok(response);
    }
    let app = legacy(&state)?;
    cached_body(
        app,
        crate::state::AppState::packed_cables_binary,
        "application/octet-stream",
    )
    .await
    .map(IntoResponse::into_response)
}

async fn scoped_packed_cables(
    term: std::sync::Arc<crate::term::TermModel>,
    query: crate::term_scope::ScopeQuery,
    encoding: crate::term_packed::CablePageEncoding,
) -> Result<Response, PackedFailure> {
    use crate::term_packed::PackedCablePage;
    let page = tokio::task::spawn_blocking(move || term.packed_cables(&query, encoding))
        .await
        .map_err(packed_internal)?;
    Ok(match page {
        Ok(PackedCablePage::Json(json)) => Json(json).into_response(),
        Ok(PackedCablePage::Binary { bytes, scope, next }) => {
            let mut response =
                ([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response();
            response.headers_mut().insert(
                "x-computwin-scope",
                HeaderValue::from_str(&scope).map_err(packed_internal)?,
            );
            if let Some(cursor) = next {
                response.headers_mut().insert(
                    "x-computwin-next-cursor",
                    HeaderValue::from_str(&cursor).map_err(packed_internal)?,
                );
            }
            response
        }
        Err(error) => scope_response(Err(error)),
    })
}

/// GET /api/packed/cables.arrow — Arrow IPC bundle (connectors + cables + panel_peers).
///
/// 12-byte header (3 × u32 LE sizes) + 3 Arrow IPC blobs.  No internal compression —
/// HTTP brotli/gzip handles the wire.  DuckDB-WASM ingests via insertArrowTable()
/// (columnar→columnar copy, no Parquet page decoding overhead).
pub async fn get_packed_arrow_ipc(
    State(state): State<ReadonlyServerState>,
    Query(query): Query<crate::term_scope::ScopeQuery>,
) -> Result<Response, PackedFailure> {
    if let Some(term) = state.term.clone() {
        return scoped_packed_cables(term, query, crate::term_packed::CablePageEncoding::Arrow)
            .await;
    }
    let app = legacy(&state)?.clone();
    let bin = tokio::task::spawn_blocking(move || app.packed_arrow_ipc_binary())
        .await
        .map_err(packed_internal)?
        .map_err(packed_internal)?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], bin).into_response())
}

/// GET /api/packed/cables/hall/:hall_idx — binary cable chunk for one hall.
pub async fn get_packed_cables_hall(
    State(state): State<ReadonlyServerState>,
    Path(hall_idx): Path<usize>,
) -> Result<Response, PackedFailure> {
    if state.term.is_some() {
        return Ok((
            StatusCode::NOT_FOUND,
            "removed: a hall is a scope, use scope=<address>",
        )
            .into_response());
    }
    let app = legacy(&state)?.clone();
    let chunk = tokio::task::spawn_blocking(move || app.hall_cable_chunk(hall_idx))
        .await
        .map_err(packed_internal)?
        .map_err(packed_internal)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream")], chunk).into_response())
}

#[derive(Deserialize)]
pub struct CablePositionRequest {
    #[serde(default)]
    pub cable_ids: Vec<String>,
}

#[derive(Serialize)]
pub struct CablePositionsResponse {
    pub cables: Vec<CablePosition>,
    pub not_found: Vec<String>,
}

#[derive(Serialize)]
pub struct CablePosition {
    pub cable_id: String,
    pub cable_index: usize,
    pub ax: f32,
    pub ay: f32,
    pub az: f32,
    pub bx: f32,
    pub by: f32,
    pub bz: f32,
    pub length_nm: u64,
    pub segment_type: u8,
    pub parent_type_a: u8,
    pub parent_type_b: u8,
    pub rack_idx_a: u32,
    pub rack_idx_b: u32,
    /// Ordered geometry and provenance; clients must not replace absent routes
    /// with invented tray runs or endpoint diagonals.
    pub routing: fabric_viewer_core::cable_paths::CableRenderRoute,
}

pub fn resolve_cable_positions(
    app: &crate::state::AppState,
    cable_ids: &[String],
) -> anyhow::Result<CablePositionsResponse> {
    let packed_index_by_id: HashMap<&str, usize> = app
        .packed_cable_ids()?
        .iter()
        .enumerate()
        .map(|(index, id)| (id.as_str(), index))
        .collect();
    let materialized_by_id: HashMap<&str, &fabric_model::materialized::MvCable> = app
        .materialized
        .cables
        .iter()
        .map(|cable| (cable.id.as_str(), cable))
        .collect();
    let mut cables = Vec::new();
    let mut not_found = Vec::new();
    let routes =
        fabric_viewer_core::cable_paths::CableRouteContext::new(&app.materialized, app.layout());
    for cable_id in cable_ids {
        let (Some(&cable_index), Some(cable)) = (
            packed_index_by_id.get(cable_id.as_str()),
            materialized_by_id.get(cable_id.as_str()).copied(),
        ) else {
            not_found.push(cable_id.clone());
            continue;
        };
        let Some(a) = app.materialized_connector(&cable.connector_a) else {
            not_found.push(cable_id.clone());
            continue;
        };
        let Some(b) = app.materialized_connector(&cable.connector_b) else {
            not_found.push(cable_id.clone());
            continue;
        };
        let (Some(pa), Some(pb)) = (a.position.as_ref(), b.position.as_ref()) else {
            not_found.push(cable_id.clone());
            continue;
        };
        let metadata = app.packed_cable_api_metadata(cable_index)?;
        cables.push(CablePosition {
            cable_id: cable.id.clone(),
            cable_index,
            ax: pa.x as f32,
            ay: pa.y as f32,
            az: pa.z as f32,
            bx: pb.x as f32,
            by: pb.y as f32,
            bz: pb.z as f32,
            length_nm: metadata.length_nm,
            segment_type: metadata.segment_type,
            parent_type_a: metadata.parent_type_a,
            parent_type_b: metadata.parent_type_b,
            rack_idx_a: metadata.rack_idx_a,
            rack_idx_b: metadata.rack_idx_b,
            routing: routes.resolve(
                &cable.id,
                [
                    f64::from(pa.x as f32),
                    f64::from(pa.y as f32),
                    f64::from(pa.z as f32),
                ],
                [
                    f64::from(pb.x as f32),
                    f64::from(pb.y as f32),
                    f64::from(pb.z as f32),
                ],
                metadata.rack_idx_a,
                metadata.rack_idx_b,
                metadata.cross_x,
            ),
        });
    }
    Ok(CablePositionsResponse { cables, not_found })
}

/// POST /api/packed/cables/positions — resolve public cable ids to renderable positions.
pub async fn resolve_packed_cable_positions(
    State(state): State<ReadonlyServerState>,
    Json(request): Json<CablePositionRequest>,
) -> Result<Response, PackedFailure> {
    if request.cable_ids.len() > 512 {
        return Err(StatusCode::BAD_REQUEST.into());
    }
    let cable_ids = request.cable_ids;
    if let Some(term) = state.term.clone() {
        let positions = tokio::task::spawn_blocking(move || term.packed_cable_positions(cable_ids))
            .await
            .map_err(packed_internal)?
            .map_err(packed_internal)?;
        return Ok(Json(positions).into_response());
    }
    let app = legacy(&state)?;
    let positions = blocking(app, move |app| resolve_cable_positions(app, &cable_ids))
        .await
        .map_err(packed_internal)?
        .map_err(packed_internal)?;
    Ok(Json(positions).into_response())
}

/// `GET /api/detail?kind=&address=`: full metadata for one entity on click, named by its address.
/// `cable` names the cable that holds a connector that is not a panel face.
#[derive(Deserialize)]
pub struct EntityDetailQuery {
    pub kind: String,
    pub address: String,
    pub cable: Option<String>,
}

pub async fn get_entity_detail(
    State(state): State<ReadonlyServerState>,
    Query(query): Query<EntityDetailQuery>,
) -> Result<Json<crate::packed::EntityDetail>, PackedFailure> {
    if let Some(term) = state.term.clone() {
        let target = query.address.clone();
        return from_terms(term, "entity detail", target, move |t| {
            t.entity_detail(&query.kind, &query.address, query.cable.as_deref())
        })
        .await
        .map(Json)
        .map_err(PackedFailure::from);
    }
    let app = legacy(&state)?;
    blocking(app, move |app| {
        app.entity_detail(&query.kind, &query.address)
    })
    .await
    .map_err(packed_internal)?
    .map_err(packed_internal)?
    .map(Json)
    .ok_or(StatusCode::NOT_FOUND.into())
}

/// GET /api/layout — pre-computed rack/device/panel positions for 3D rendering.
pub async fn get_layout(
    State(state): State<ReadonlyServerState>,
    Query(query): Query<crate::term_scope::ScopeQuery>,
) -> Result<Response, StatusCode> {
    if let Some(term) = state.term.clone() {
        let answer = tokio::task::spawn_blocking(move || term.layout(&query))
            .await
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        return Ok(scope_response(answer));
    }
    let app = legacy(&state)?;
    Ok(scope_response(crate::term_scope::flat_layout(
        app.materialized(),
        &query,
    )))
}

/// GET /api/path: the path between two endpoints, hop by hop (RT-ARCH-819 stage a). The graph
/// build and the search are blocking work and run off the async workers.
pub async fn get_path(
    State(state): State<ReadonlyServerState>,
    axum::extract::RawQuery(query): axum::extract::RawQuery,
) -> Response {
    use crate::path::{find_path, PathError, PathRequest};
    let error = |status: StatusCode, body: serde_json::Value| (status, Json(body)).into_response();
    let request = match PathRequest::parse(query.as_deref().unwrap_or("")) {
        Ok(request) => request,
        Err(PathError::BadRequest(message)) => {
            return error(
                StatusCode::BAD_REQUEST,
                serde_json::json!({"error": message}),
            )
        }
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    let answer = match (state.term, state.legacy) {
        (Some(term), legacy) => {
            tokio::task::spawn_blocking(move || {
                let result = crate::term_path::find_path(&term, &request);
                // A companion graph can supply missing route evidence and additional aliases.
                if matches!(
                    &result,
                    Err(PathError::Unavailable(_)
                        | PathError::Refused {
                            kind: "endpoint_not_found",
                            ..
                        })
                ) {
                    if let Some(companion) = term.companion() {
                        return crate::path::find_companion_path(&term, companion, &request);
                    }
                    if let Some(app) = legacy {
                        return find_path(&app, &request);
                    }
                }
                result
            })
            .await
            .map_err(|error| anyhow::anyhow!("viewer blocking task failed: {error}"))
        }
        (None, Some(app)) => blocking(&app, move |app| find_path(app, &request)).await,
        (None, None) => {
            return error(
                StatusCode::SERVICE_UNAVAILABLE,
                serde_json::json!({"error": "viewer state is unavailable"}),
            );
        }
    };
    match answer {
        Ok(Ok(body)) => Json(body).into_response(),
        Ok(Err(PathError::BadRequest(message))) => error(
            StatusCode::BAD_REQUEST,
            serde_json::json!({"error": message}),
        ),
        Ok(Err(PathError::Unavailable(message))) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            serde_json::json!({"error": message}),
        ),
        Ok(Err(PathError::Refused {
            kind,
            message,
            failed,
        })) => error(
            StatusCode::UNPROCESSABLE_ENTITY,
            serde_json::json!({"error": message, "kind": kind, "failed": failed}),
        ),
        Err(task) => {
            tracing::error!(%task, "path task failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                serde_json::json!({"error": format!("path task failed: {task}")}),
            )
        }
    }
}

/// GET /api/logical — aggregated device-to-device logical topology.
pub async fn get_logical(
    State(state): State<ReadonlyServerState>,
    Query(query): Query<LogicalQuery>,
) -> Result<Response, StatusCode> {
    if let Some(term) = state.term.clone() {
        let scoped = crate::term_scope::ScopeQuery {
            scope: query.scope,
            cursor: query.cursor,
            limit: query.limit.or(query.max_links),
            interior: false,
        };
        let answer =
            tokio::task::spawn_blocking(move || crate::logical::saved::topology(&term, &scoped))
                .await
                .map_err(|task| {
                    tracing::error!(%task, "logical topology task failed");
                    StatusCode::INTERNAL_SERVER_ERROR
                })?;
        return match answer {
            Ok(payload) => Ok(Json(payload).into_response()),
            Err(error) => match error.downcast::<crate::term_scope::ScopeError>() {
                Ok(error) => Ok(scope_response(Err(error))),
                Err(error) => {
                    tracing::error!(%error, "logical topology traversal failed");
                    Err(StatusCode::INTERNAL_SERVER_ERROR)
                }
            },
        };
    }
    let app = legacy(&state)?;
    let limit = crate::logical::LogicalQueryLimit(query.max_links.unwrap_or(5_000));
    let topology = blocking(app, move |app| app.logical_topology(limit))
        .await
        .map_err(|error| {
            tracing::error!(%error, "logical topology task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .map_err(|error| {
            tracing::error!(%error, "logical topology traversal failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    Ok(Json(&*topology).into_response())
}

/// GET /api/logical/link/:link_id — exact physical cable path for a logical link.
pub async fn get_logical_link(
    State(state): State<ReadonlyServerState>,
    Path(link_id): Path<String>,
) -> Result<Json<crate::logical::LogicalLinkDetail>, StatusCode> {
    let id = link_id.clone();
    let lookup = match state.term.clone() {
        Some(term) => {
            tokio::task::spawn_blocking(move || crate::logical::saved::detail(&term, &id))
                .await
                .map_err(anyhow::Error::from)
        }
        None => blocking(legacy(&state)?, move |app| app.logical_link_detail(&id)).await,
    };
    lookup
        .map_err(|error| {
            tracing::error!(%link_id, %error, "logical link task failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .map_err(|error| {
            if matches!(
                error.downcast_ref::<crate::logical::LogicalLinkIdError>(),
                Some(crate::logical::LogicalLinkIdError::UnknownDerivation { .. })
            ) {
                tracing::warn!(%link_id, %error, "rejected unsupported logical link id");
                return StatusCode::BAD_REQUEST;
            }
            tracing::error!(%link_id, %error, "logical link traversal failed");
            StatusCode::INTERNAL_SERVER_ERROR
        })?
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

/// GET /api/panel/:id — panel wiring detail.
pub async fn get_panel(
    State(state): State<ReadonlyServerState>,
    Path(id): Path<String>,
) -> Result<Json<PanelDetailResponse>, StatusCode> {
    if let Some(term) = state.term.clone() {
        let target = id.clone();
        return from_terms(term, "panel detail", target.clone(), move |t| {
            t.panel_detail(&target)
        })
        .await
        .map(Json);
    }
    let app = legacy(&state)?;
    let target = id.clone();
    blocking(app, move |app| {
        diagnose_panel_detail(&target, app.diagnostic_rendering_context())
    })
    .await
    .map_err(|error| {
        tracing::error!(panel_id = %id, %error, "panel detail task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?
    .map_err(|error| {
        tracing::error!(panel_id = %id, %error, "panel detail traversal failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?
    .map(Json)
    .ok_or(StatusCode::NOT_FOUND)
}

/// GET /api/compute/:path — compute node detail.
pub async fn get_compute(
    State(state): State<ReadonlyServerState>,
    Path(path): Path<String>,
) -> Result<Json<ComputeDetailResponse>, StatusCode> {
    if let Some(term) = state.term.clone() {
        let target = path.clone();
        return from_terms(term, "compute detail", target.clone(), move |t| {
            t.compute_detail(&target)
        })
        .await
        .map(Json);
    }
    let app = legacy(&state)?;
    let target = path.clone();
    blocking(app, move |app| {
        diagnose_compute_detail(&target, app.diagnostic_rendering_context())
    })
    .await
    .map_err(|error| {
        tracing::error!(compute_path = %path, %error, "compute detail task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?
    .map_err(|error| {
        tracing::error!(compute_path = %path, %error, "compute detail traversal failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?
    .map(Json)
    .ok_or(StatusCode::NOT_FOUND)
}

/// GET /api/switch/:path — switch port detail.
pub async fn get_switch(
    State(state): State<ReadonlyServerState>,
    Path(path): Path<String>,
) -> Result<Json<SwitchDetailResponse>, StatusCode> {
    if let Some(term) = state.term.clone() {
        let target = path.clone();
        return from_terms(term, "switch detail", target.clone(), move |t| {
            t.switch_detail(&target)
        })
        .await
        .map(Json);
    }
    let app = legacy(&state)?;
    let target = path.clone();
    blocking(app, move |app| {
        diagnose_switch_detail(&target, app.diagnostic_rendering_context())
    })
    .await
    .map_err(|error| {
        tracing::error!(switch_path = %path, %error, "switch detail task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?
    .map_err(|error| {
        tracing::error!(switch_path = %path, %error, "switch detail traversal failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?
    .map(Json)
    .ok_or(StatusCode::NOT_FOUND)
}

/// GET /api/switch-detail?path=... — switch port detail for paths containing slashes.
pub async fn get_switch_detail(
    State(state): State<ReadonlyServerState>,
    Query(query): Query<DevicePathQuery>,
) -> Result<Json<SwitchDetailResponse>, StatusCode> {
    if let Some(term) = state.term.clone() {
        let target = query.path.clone();
        return from_terms(term, "switch detail", target.clone(), move |t| {
            t.switch_detail(&target)
        })
        .await
        .map(Json);
    }
    let app = legacy(&state)?;
    let target = query.path.clone();
    blocking(app, move |app| {
        diagnose_switch_detail(&target, app.diagnostic_rendering_context())
    })
    .await
    .map_err(|error| {
        tracing::error!(switch_path = %query.path, %error, "switch detail task failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?
    .map_err(|error| {
        tracing::error!(switch_path = %query.path, %error, "switch detail traversal failed");
        StatusCode::INTERNAL_SERVER_ERROR
    })?
    .map(Json)
    .ok_or(StatusCode::NOT_FOUND)
}

/// Cable cut simulation request.
#[derive(Deserialize)]
pub struct CableCutRequest {
    pub cable_id: String,
}

/// Cable cut simulation response.
#[derive(Debug, Serialize)]
pub struct CableCutResponse {
    pub cable_id: String,
    pub isolated_vertices: u64,
    pub lost_pairs: u64,
    /// Required in-domain compute pairs lost between surviving endpoints,
    /// the same count the CLI reports (RT-ARCH-763).
    pub lost_required_pairs: u64,
    pub original_components: usize,
    pub resulting_components: usize,
    pub causes_partition: bool,
    pub severity: f64,
}

/// A failed cable-cut simulation: the status and a plain-text reason, so the
/// caller (and the server log) can act on it.
#[derive(Debug)]
pub struct CableCutFailure {
    pub status: StatusCode,
    pub reason: String,
}

impl CableCutFailure {
    fn new(status: StatusCode, reason: impl std::fmt::Display) -> Self {
        Self {
            status,
            reason: reason.to_string(),
        }
    }
}

impl IntoResponse for CableCutFailure {
    fn into_response(self) -> Response {
        (
            self.status,
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            self.reason,
        )
            .into_response()
    }
}

/// POST /api/simulate/cable-cut — simulate cutting a cable.
///
/// The cable id mapping, the lazy graph build and the simulation are blocking
/// work and run off the async workers.
pub async fn simulate_cable_cut(
    State(state): State<ReadonlyServerState>,
    Json(req): Json<CableCutRequest>,
) -> Result<Json<CableCutResponse>, CableCutFailure> {
    if let Some(model) = state.term {
        return tokio::task::spawn_blocking(move || {
            let counts = model.cut_cable(&req.cable_id).map_err(|error| {
                let status =
                    if error.is::<fabric_engine::term_graph::physical_hops::UnknownPublicCable>() {
                        StatusCode::NOT_FOUND
                    } else {
                        StatusCode::UNPROCESSABLE_ENTITY
                    };
                CableCutFailure::new(status, format!("{error:#}"))
            })?;
            Ok(Json(CableCutResponse {
                cable_id: req.cable_id,
                isolated_vertices: counts.isolated_vertices,
                lost_pairs: counts.lost_pairs,
                lost_required_pairs: counts.lost_required_pairs,
                original_components: counts.original_components,
                resulting_components: counts.resulting_components,
                causes_partition: counts.causes_partition,
                severity: if counts.total_vertices == 0 {
                    0.0
                } else {
                    counts.isolated_vertices as f64 / counts.total_vertices as f64
                },
            }))
        })
        .await
        .map_err(|error| CableCutFailure::new(StatusCode::INTERNAL_SERVER_ERROR, error))?;
    }
    let app = legacy(&state)
        .map_err(|status| CableCutFailure::new(status, "viewer state is unavailable"))?;
    blocking(app, move |app| cut_cable(app, req.cable_id))
        .await
        .map_err(|error| {
            tracing::error!(%error, "cable-cut simulation task failed");
            CableCutFailure::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("cable-cut simulation task failed: {error}"),
            )
        })?
        .map(Json)
}

fn cut_cable(
    app: &crate::state::AppState,
    cable_id: String,
) -> Result<CableCutResponse, CableCutFailure> {
    let graph_cable_id = app
        .graph_cable_id_for_public_id(&cable_id)
        .map_err(|error| {
            use crate::state::CableResolutionError;
            let status = match error {
                CableResolutionError::PublicCableNotFound { .. } => {
                    tracing::warn!(%cable_id, %error, "unknown public cable id");
                    StatusCode::NOT_FOUND
                }
                CableResolutionError::SimulationUnavailable { .. } => {
                    tracing::warn!(%cable_id, %error, "cable simulation unavailable");
                    StatusCode::SERVICE_UNAVAILABLE
                }
                CableResolutionError::MappingFailed { .. } => {
                    tracing::error!(%cable_id, %error, "cable id mapping failed");
                    StatusCode::INTERNAL_SERVER_ERROR
                }
            };
            CableCutFailure::new(status, &error)
        })?;
    let graph = app.graph().map_err(|error| {
        tracing::error!(%cable_id, error = %format!("{error:#}"), "cable-cut graph build failed");
        CableCutFailure::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("cable-cut graph build failed: {error:#}"),
        )
    })?;
    let simulator = FailureSimulator::new(&graph).map_err(|error| {
        tracing::error!(%cable_id, %error, "graph has no reachability scope");
        CableCutFailure::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("graph has no reachability scope: {error}"),
        )
    })?;
    let impact = simulator
        .simulate_cable_cut(graph_cable_id)
        .map_err(|error| {
            tracing::error!(%cable_id, %error, "resolved cable is absent from GraphIR");
            CableCutFailure::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("resolved cable is absent from GraphIR: {error}"),
            )
        })?;
    let total = graph.num_vertices();

    Ok(CableCutResponse {
        cable_id,
        isolated_vertices: impact.isolated_vertices,
        lost_pairs: impact.lost_pairs,
        lost_required_pairs: impact.lost_required_pairs,
        original_components: impact.original_components,
        resulting_components: impact.resulting_components,
        causes_partition: impact.causes_partition,
        severity: impact.severity(total),
    })
}

// ─── Drift Dashboard ────────────────────────────────────────────

#[derive(Clone, Serialize)]
pub struct DriftResponse {
    pub available: bool,
    pub generated_at: Option<String>,
    pub lens: Option<String>,
    pub summary: Option<DriftSummaryJson>,
    pub diffs: Vec<DriftDiffJson>,
}

#[derive(Clone, Serialize)]
pub struct DriftSummaryJson {
    pub matched: usize,
    pub missing: usize,
    pub unexpected: usize,
    pub conflicts: usize,
    pub stale: usize,
    pub total_desired: usize,
    pub total_observed: usize,
}

#[derive(Clone, Serialize)]
pub struct DriftDiffJson {
    pub index: usize,
    pub diff_type: String,
    pub description: String,
    pub src: String,
    pub dst: String,
    pub cable_ids: Vec<String>,
    pub details: serde_json::Value,
}

/// GET /api/drift — drift dashboard data.
pub async fn get_drift(
    State(state): State<ReadonlyServerState>,
) -> Result<Json<DriftResponse>, PackedFailure> {
    // A session of the terms alone has no observed state loaded: no drift is available, which is
    // what a flat session without observed state says (RT-ARCH-1039).
    if state.legacy.is_none() && state.term.is_some() {
        return Ok(Json(DriftResponse::unavailable()));
    }
    let app = legacy(&state)?;
    Ok(Json(build_drift_response(app).map_err(packed_internal)?))
}

pub fn build_drift_response(app: &crate::state::AppState) -> anyhow::Result<DriftResponse> {
    use fabric_reconcile::Diff;

    Ok(match &app.drift {
        Some(drift) => {
            drift.validate()?;
            let diffs: Vec<DriftDiffJson> = drift
                .plan
                .diffs
                .iter()
                .zip(drift.diff_cable_map.iter())
                .enumerate()
                .map(|(i, (diff, cable_ids))| {
                    let (diff_type, description, src, dst, details) = match diff {
                        Diff::Missing {
                            related: _,
                            description,
                            desired_src,
                            desired_dst,
                            run: _,
                        } => (
                            "missing",
                            description.clone(),
                            desired_src.clone(),
                            desired_dst.clone(),
                            serde_json::json!({}),
                        ),
                        Diff::Unexpected {
                            description,
                            observed_src,
                            observed_dst,
                            cable_id,
                            ..
                        } => (
                            "unexpected",
                            description.clone(),
                            observed_src.clone(),
                            observed_dst.clone(),
                            serde_json::json!({ "cable_id": cable_id }),
                        ),
                        Diff::Conflict {
                            description,
                            desired_src,
                            desired_dst,
                            field,
                            desired_value,
                            observed_value,
                            ..
                        } => (
                            "conflict",
                            description.clone(),
                            desired_src.clone(),
                            desired_dst.clone(),
                            serde_json::json!({
                                "field": field,
                                "desired_value": desired_value,
                                "observed_value": observed_value,
                            }),
                        ),
                        Diff::Stale {
                            description,
                            observed_src,
                            observed_dst,
                            days_since_seen,
                            ..
                        } => (
                            "stale",
                            description.clone(),
                            observed_src.clone(),
                            observed_dst.clone(),
                            serde_json::json!({ "days_since_seen": days_since_seen }),
                        ),
                    };
                    DriftDiffJson {
                        index: i,
                        diff_type: diff_type.to_string(),
                        description,
                        src,
                        dst,
                        cable_ids: cable_ids.clone(),
                        details,
                    }
                })
                .collect();

            let s = &drift.plan.summary;
            DriftResponse {
                available: true,
                generated_at: Some(drift.plan.generated_at.to_rfc3339()),
                lens: Some(format!("{:?}", drift.plan.lens)),
                summary: Some(DriftSummaryJson {
                    matched: s.matched,
                    missing: s.missing,
                    unexpected: s.unexpected,
                    conflicts: s.conflicts,
                    stale: s.stale,
                    total_desired: s.total_desired,
                    total_observed: s.total_observed,
                }),
                diffs,
            }
        }
        None => DriftResponse::unavailable(),
    })
}

impl DriftResponse {
    /// The answer when no observed state is loaded.
    pub fn unavailable() -> Self {
        Self {
            available: false,
            generated_at: None,
            lens: None,
            summary: None,
            diffs: Vec::new(),
        }
    }
}

#[cfg(test)]
mod cable_render_route_tests {
    use super::*;
    use fabric_model::{MvCableRoute, MvRouteStatus, Pathway, PathwaySegment};

    /// Native Verilog authors rack positions but no connector coordinates, so
    /// this fixture places each device, panel and connector at a deterministic
    /// point inside the rack that owns it. That is exactly the evidence the
    /// cable-position endpoint consumes; it is not a hardware fact.
    fn minimal_state() -> crate::state::AppState {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let archive = tempfile::tempdir().unwrap();
        fabric_engine::model_store::physical::build_archive(
            &root.join("tests/fixtures/verilog/panel-racks/design.v"),
            archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let (_seal, db) =
            fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let mut fabric = fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        let racks: HashMap<String, fabric_model::PositionDef> = fabric
            .racks
            .iter()
            .map(|rack| {
                (
                    rack.id.clone(),
                    rack.position_3d.expect("authored rack position"),
                )
            })
            .collect();
        let owner = |path: &str| {
            *racks
                .iter()
                .find(|(id, _)| path.starts_with(&format!("{id}/")))
                .map(|(_, position)| position)
                .expect("fixture terminals are owned by a rack")
        };
        let place = |path: &str, ordinal: usize| {
            let rack = owner(path);
            fabric_model::PositionDef {
                x: rack.x,
                y: 0.2 + 0.1 * ordinal as f64,
                z: rack.z,
            }
        };
        for (ordinal, compute) in fabric.computes.iter_mut().enumerate() {
            compute.position_3d = Some(place(&compute.path, ordinal));
        }
        for (ordinal, switch) in fabric.switches.iter_mut().enumerate() {
            switch.position_3d = Some(place(&switch.path, ordinal));
        }
        for (ordinal, panel) in fabric.panels.iter_mut().enumerate() {
            panel.position_3d = Some(place(&panel.id, ordinal));
        }
        for (ordinal, connector) in fabric.connectors.iter_mut().enumerate() {
            let rack = owner(
                connector
                    .bind_port
                    .as_deref()
                    .expect("fixture connectors bind a rack-owned terminal"),
            );
            connector.position = Some(fabric_model::PositionDef {
                x: rack.x + 0.01 * ordinal as f64,
                y: 1.0,
                z: rack.z,
            });
        }
        crate::state::AppState::from_fabric_with_reachability_scope(
            fabric,
            fabric_graph::ReachabilityScopeContract::Global,
        )
        .unwrap()
    }

    fn positions(app: &crate::state::AppState) -> serde_json::Value {
        let ids: Vec<_> = app
            .materialized
            .cables
            .iter()
            .map(|cable| cable.id.clone())
            .collect();
        serde_json::to_value(resolve_cable_positions(app, &ids).unwrap()).unwrap()
    }

    #[test]
    fn minimal_cables_follow_engine_layout_instead_of_endpoint_diagonals() {
        let app = minimal_state();
        let value = positions(&app);
        let cables = value["cables"].as_array().unwrap();
        assert_eq!(cables.len(), 12);
        let mut cross_rack = 0;
        for cable in cables {
            assert_eq!(
                cable["routing"]["kind"], "layout_guidance",
                "{}",
                cable["cable_id"]
            );
            let points: Vec<[f64; 3]> =
                serde_json::from_value(cable["routing"]["points"].clone()).unwrap();
            assert!(points.len() > 2, "a run must contain the engine's bends");
            assert_eq!(
                points.first().unwrap(),
                &[
                    cable["ax"].as_f64().unwrap(),
                    cable["ay"].as_f64().unwrap(),
                    cable["az"].as_f64().unwrap(),
                ]
            );
            assert_eq!(
                points.last().unwrap(),
                &[
                    cable["bx"].as_f64().unwrap(),
                    cable["by"].as_f64().unwrap(),
                    cable["bz"].as_f64().unwrap(),
                ]
            );
            for span in points.windows(2) {
                assert_eq!(
                    (0..3)
                        .filter(|&axis| (span[0][axis] - span[1][axis]).abs() > 1e-6)
                        .count(),
                    1,
                    "layout runs must use orthogonal segments: {span:?}"
                );
            }
            if cable["rack_idx_a"] != cable["rack_idx_b"] {
                cross_rack += 1;
                assert!(
                    points.iter().any(|point| point[1] > 2.0),
                    "cross-rack runs clear the cabinet tops"
                );
            }
        }
        assert_eq!(cross_rack, 4, "the four trunks are the cross-rack runs");
    }

    fn assigned_state(
        blocked: bool,
        missing_segment: bool,
    ) -> (crate::state::AppState, Vec<[f64; 3]>) {
        let app = minimal_state();
        let original = positions(&app);
        let cable = &original["cables"][0];
        let points = vec![
            [
                cable["ax"].as_f64().unwrap(),
                cable["ay"].as_f64().unwrap(),
                cable["az"].as_f64().unwrap(),
            ],
            [-4.0, 4.5, 0.7],
            [-4.0, 4.5, 8.3],
            [2.0, 4.5, 8.3],
            [
                cable["bx"].as_f64().unwrap(),
                cable["by"].as_f64().unwrap(),
                cable["bz"].as_f64().unwrap(),
            ],
        ];
        let mut mv = (*app.materialized).clone();
        mv.pathways.push(Pathway {
            id: Some("pathway/opaque".into()),
            name: "Authored detour".into(),
            pathway_type: "tray".into(),
            description: None,
            room: None,
            max_kg_per_m: None,
            max_fill_ratio: None,
            segments: vec![PathwaySegment {
                id: Some("segment/exact".into()),
                polyline: points.clone(),
                blocked,
                ..Default::default()
            }],
        });
        mv.cable_routes.push(MvCableRoute {
            cable_id: cable["cable_id"].as_str().unwrap().into(),
            policy: None,
            pathway_segments: vec![if missing_segment {
                "missing"
            } else {
                "segment/exact"
            }
            .into()],
            length_m: None,
            status: MvRouteStatus::Valid,
            violations: vec![],
        });
        (
            crate::state::AppState::from_materialized_view(mv).unwrap(),
            points,
        )
    }

    #[test]
    fn assigned_pathway_bends_are_preserved_and_other_cables_are_not_assigned_by_proximity() {
        let (app, expected) = assigned_state(false, false);
        let value = positions(&app);
        let cable = &value["cables"][0];
        assert_eq!(cable["routing"]["kind"], "assigned_pathway");
        assert_eq!(cable["routing"]["points"], serde_json::json!(expected));
        assert_eq!(
            cable["routing"]["pathway_segments"],
            serde_json::json!(["segment/exact"])
        );
        assert_eq!(value["cables"][1]["routing"]["kind"], "unavailable");
        assert!(value["cables"][1]["routing"]["points"]
            .as_array()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn blocked_or_missing_assigned_segments_do_not_fall_back_to_a_diagonal() {
        for (blocked, missing) in [(true, false), (false, true)] {
            let (app, _) = assigned_state(blocked, missing);
            let value = positions(&app);
            let route = &value["cables"][0]["routing"];
            assert_eq!(route["kind"], "unavailable");
            assert!(route["points"].as_array().unwrap().is_empty());
            assert!(!route["reason"].as_str().unwrap().is_empty());
        }
    }
}

#[cfg(test)]
mod cable_cut_tests {
    use super::*;

    fn expanded_panel_state() -> crate::state::AppState {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .expect("workspace root");
        let archive = tempfile::tempdir().expect("archive dir");
        fabric_engine::model_store::physical::build_archive(
            &root.join("tests/fixtures/verilog/panel-racks/design.v"),
            archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .expect("compile panel-routed native fixture");
        let (_seal, db) =
            fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let fabric = fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        crate::state::AppState::from_fabric_with_reachability_scope(
            fabric,
            fabric_graph::ReachabilityScopeContract::Global,
        )
        .expect("build exact viewer state with explicit test scope")
    }

    /// Same-domain compute pairs connected before cutting `cable` and not
    /// after, by BFS over the graph adjacency minus the cut edges.
    fn oracle_lost_required_pairs(
        graph: &fabric_graph::FabricGraph,
        cable: fabric_graph::CableId,
    ) -> u64 {
        let cut = graph.fail_cable(cable).expect("cable failure set");
        let scope = graph.reachability_scope().expect("typed scope");
        let n = graph.num_vertices() as u32;
        let label = |skip_cut: bool| {
            let mut label = vec![u32::MAX; n as usize];
            for start in 0..n {
                if label[start as usize] != u32::MAX {
                    continue;
                }
                label[start as usize] = start;
                let mut queue = vec![start];
                while let Some(u) = queue.pop() {
                    for (w, edge) in graph.neighbors_with_edges(u) {
                        if skip_cut && cut.edges.contains(edge) {
                            continue;
                        }
                        if label[w as usize] == u32::MAX {
                            label[w as usize] = start;
                            queue.push(w);
                        }
                    }
                }
            }
            label
        };
        let (before, after) = (label(false), label(true));
        let computes: Vec<u32> = (0..n).filter(|&v| scope.domain_of(v).is_some()).collect();
        let mut lost = 0;
        for (i, &a) in computes.iter().enumerate() {
            for &b in &computes[i + 1..] {
                if scope.domain_of(a) == scope.domain_of(b)
                    && before[a as usize] == before[b as usize]
                    && after[a as usize] != after[b as usize]
                {
                    lost += 1;
                }
            }
        }
        lost
    }

    /// RT-ARCH-763: the viewer reports the same required compute pairs as the
    /// CLI. The chosen cable must lose pairs, so the check cannot pass on a
    /// zero-loss cable.
    #[tokio::test]
    async fn cable_cut_response_reports_required_compute_pairs() {
        let app = expanded_panel_state();
        let graph = app.graph().expect("graph");
        let (public_id, expected) = app
            .materialized
            .cables
            .iter()
            .find_map(|cable| {
                let graph_cable = app.graph_cable_id_for_public_id(&cable.id).ok()?;
                let lost = oracle_lost_required_pairs(&graph, graph_cable);
                (lost > 0).then(|| (cable.id.clone(), lost))
            })
            .expect("a public cable whose cut loses required compute pairs");
        let state = ReadonlyServerState {
            legacy: Some(app),
            term: None,
        };

        let Json(response) = simulate_cable_cut(
            State(state),
            Json(CableCutRequest {
                cable_id: public_id,
            }),
        )
        .await
        .expect("cable cut");
        let json = serde_json::to_value(&response).unwrap();
        assert_eq!(json["lost_required_pairs"], expected, "{json}");
    }

    /// RT-ARCH-760: a cached response body is the cached allocation itself, not
    /// a copy made per request. Compares the address of the body a handler
    /// serves with the address of the cache.
    #[tokio::test]
    async fn cached_bodies_are_served_without_copying() {
        use http_body_util::BodyExt;

        async fn served(response: impl IntoResponse) -> Bytes {
            response
                .into_response()
                .into_body()
                .collect()
                .await
                .expect("collect body")
                .to_bytes()
        }

        let app = expanded_panel_state();
        let state = ReadonlyServerState {
            legacy: Some(app.clone()),
            term: None,
        };
        let cases = [
            (
                "/api/fabric",
                app.fabric_json().unwrap().as_ptr(),
                served(get_fabric(State(state.clone())).await.ok().unwrap()).await,
            ),
            (
                "/api/packed/base",
                app.packed_base_json().unwrap().as_ptr(),
                served(
                    get_packed_base(State(state.clone()), Query(Default::default()))
                        .await
                        .ok()
                        .unwrap(),
                )
                .await,
            ),
            (
                "/api/packed/cables",
                app.packed_cables_binary().unwrap().as_ptr(),
                served(
                    get_packed_cables(
                        State(state.clone()),
                        Query(Default::default()),
                        HeaderMap::new(),
                    )
                    .await
                    .ok()
                    .unwrap(),
                )
                .await,
            ),
        ];
        for (route, cached, body) in cases {
            assert!(!body.is_empty(), "{route} served an empty body");
            assert_eq!(body.as_ptr(), cached, "{route} copied its cached body");
        }
        // The default logical topology is shared, not cloned, per request.
        let limit = crate::logical::LogicalQueryLimit::default();
        assert!(std::sync::Arc::ptr_eq(
            &app.logical_topology(limit).unwrap(),
            &app.logical_topology(limit).unwrap()
        ));
    }

    /// Holds one lazy build open on a blocking thread, then proves a
    /// current-thread runtime (one worker) still serves other requests until
    /// the build is released.
    async fn serves_other_requests_during_build<F, Fut>(
        app: crate::state::AppState,
        install_hook: impl FnOnce(&crate::state::AppState, crate::state::BuildHook),
        slow_request: F,
    ) where
        F: FnOnce(ReadonlyServerState) -> Fut,
        Fut: std::future::Future<Output = StatusCode> + Send + 'static,
    {
        use std::sync::atomic::{AtomicBool, Ordering};
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let entered_tx = std::sync::Mutex::new(Some(entered_tx));
        let release_rx = std::sync::Mutex::new(release_rx);
        let stalled = std::sync::Arc::new(AtomicBool::new(false));
        let hook_stalled = std::sync::Arc::clone(&stalled);
        install_hook(
            &app,
            std::sync::Arc::new(move || {
                if let Some(entered) = entered_tx.lock().unwrap().take() {
                    let _ = entered.send(());
                }
                let released = release_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .is_ok();
                if !released {
                    // Nothing could serve the other request while this build ran.
                    hook_stalled.store(true, Ordering::SeqCst);
                }
            }),
        );
        let state = ReadonlyServerState {
            legacy: Some(app),
            term: None,
        };
        let slow = tokio::spawn(slow_request(state.clone()));
        entered_rx.await.expect("the build started");

        let other = tokio::time::timeout(std::time::Duration::from_secs(2), async {
            let layout = get_layout(State(state.clone()), Query(Default::default()))
                .await
                .ok()
                .unwrap();
            let base = get_fabric_base(State(state.clone()), Query(Default::default()))
                .await
                .ok()
                .unwrap();
            (
                layout.into_response().status(),
                base.into_response().status(),
            )
        })
        .await;
        release_tx.send(()).unwrap();
        let status = slow.await.expect("slow request task");
        assert!(
            !stalled.load(Ordering::SeqCst),
            "the build held the only runtime worker, so no other request was served"
        );
        let (layout, base) = other.expect("another request is served mid-build");
        assert_eq!((layout, base), (StatusCode::OK, StatusCode::OK));
        assert_eq!(status, StatusCode::OK);
    }

    /// RT-ARCH-760: the first graph-dependent request builds the graph on a
    /// blocking thread; the runtime serves other requests meanwhile.
    #[tokio::test]
    async fn a_slow_graph_build_does_not_block_other_requests() {
        let app = expanded_panel_state();
        let public_id = app
            .materialized
            .cables
            .iter()
            .find(|cable| app.graph_cable_id_for_public_id(&cable.id).is_ok())
            .expect("a simulable cable")
            .id
            .clone();
        serves_other_requests_during_build(
            app,
            |app, hook| app.set_graph_build_hook(hook),
            |state| async move {
                match simulate_cable_cut(
                    State(state),
                    Json(CableCutRequest {
                        cable_id: public_id,
                    }),
                )
                .await
                {
                    Ok(_) => StatusCode::OK,
                    Err(failure) => failure.status,
                }
            },
        )
        .await;
    }

    /// RT-ARCH-760: the logical trace (67 s on datacenter) runs on a blocking
    /// thread; the runtime serves other requests meanwhile.
    #[tokio::test]
    async fn a_slow_logical_trace_does_not_block_other_requests() {
        serves_other_requests_during_build(
            expanded_panel_state(),
            |app, hook| app.set_logical_trace_build_hook(hook),
            |state| async move {
                match get_logical(State(state), Query(LogicalQuery::default())).await {
                    Ok(response) => response.status(),
                    Err(status) => status,
                }
            },
        )
        .await;
    }

    /// A graph build that fails is answered with its reason, not a bare 500.
    #[tokio::test]
    async fn a_failed_graph_build_reports_its_reason() {
        let mut app = expanded_panel_state();
        // No authoritative reachability scope: the graph cannot be built.
        app.lazy_graph = app.lazy_graph.without_scope();
        let public_id = app
            .materialized
            .cables
            .iter()
            .find(|cable| app.graph_cable_id_for_public_id(&cable.id).is_ok())
            .expect("a mapped cable")
            .id
            .clone();
        let failure = simulate_cable_cut(
            State(ReadonlyServerState {
                legacy: Some(app),
                term: None,
            }),
            Json(CableCutRequest {
                cable_id: public_id,
            }),
        )
        .await
        .expect_err("the graph build fails without a reachability scope");
        assert_eq!(failure.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert!(
            failure
                .reason
                .contains("no authoritative persisted reachability scope"),
            "{}",
            failure.reason
        );
        let response = failure.into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = http_body_util::BodyExt::collect(response.into_body())
            .await
            .unwrap()
            .to_bytes();
        assert!(String::from_utf8_lossy(&body).contains("cable-cut graph build failed"));
    }

    #[tokio::test]
    async fn cable_cut_handler_returns_not_found_for_unknown_public_id() {
        let app = expanded_panel_state();
        let public_id = app
            .materialized
            .cables
            .first()
            .expect("public cable")
            .id
            .clone();
        let state = ReadonlyServerState {
            legacy: Some(app),
            term: None,
        };

        let result = simulate_cable_cut(
            State(state),
            Json(CableCutRequest {
                cable_id: format!("{public_id}x"),
            }),
        )
        .await;

        assert!(matches!(
            result,
            Err(CableCutFailure {
                status: StatusCode::NOT_FOUND,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn cable_cut_handler_reports_materialized_only_simulation_unavailable() {
        let exact = expanded_panel_state();
        let public_id = exact
            .materialized
            .cables
            .first()
            .expect("public cable")
            .id
            .clone();
        let materialized = (*exact.materialized).clone();
        let materialized_only = crate::state::AppState::from_materialized_view(materialized)
            .expect("load materialized-only detail state");
        let state = ReadonlyServerState {
            legacy: Some(materialized_only),
            term: None,
        };

        let result = simulate_cable_cut(
            State(state),
            Json(CableCutRequest {
                cable_id: public_id,
            }),
        )
        .await;

        assert!(matches!(
            result,
            Err(CableCutFailure {
                status: StatusCode::SERVICE_UNAVAILABLE,
                ..
            })
        ));
    }

    #[tokio::test]
    async fn packed_construction_error_is_cached_and_served_as_http_500() {
        let mut app = expanded_panel_state();
        let mut unowned = app
            .fabric
            .connectors
            .first()
            .expect("connector template")
            .clone();
        unowned.position = Some(fabric_model::PositionDef {
            x: 0.0,
            y: 1.0,
            z: 0.0,
        });
        unowned.id = fabric_model::connector_id::direct("unowned", "packed-regression");
        unowned.bind_port = None;
        unowned.parent = None;
        unowned.parent_index = None;
        unowned.mate_key = None;
        std::sync::Arc::make_mut(&mut app.fabric)
            .connectors
            .push(unowned);

        let first = app
            .packed_cables_binary()
            .expect_err("unowned connector must fail packed construction")
            .to_string();
        let second = app
            .packed_cables_binary()
            .expect_err("cached packed failure must remain an error")
            .to_string();
        assert_eq!(first, second, "the cached Result must preserve the failure");

        let result = get_packed_cables(
            State(ReadonlyServerState {
                legacy: Some(app),
                term: None,
            }),
            Query(Default::default()),
            HeaderMap::new(),
        )
        .await;
        let Err(PackedFailure::FailedClosed(message)) = result else {
            panic!("a packed construction failure must fail closed with its reason");
        };
        assert!(message.contains(&first), "{message}");
        let response = PackedFailure::FailedClosed(message).into_response();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}

#[cfg(test)]
mod compute_detail_tests {
    use super::*;

    const TRAY: &str = "DC/HALL/ROW_0/RACK_0/gb200_tray_s0_0";

    fn nvl72_one_rack_state() -> crate::state::AppState {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .expect("workspace root");
        let archive = tempfile::tempdir().expect("archive dir");
        fabric_engine::model_store::physical::build_archive(
            &root.join("examples/designs/nvl72-one-rack/design.v"),
            archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .expect("compile native NVL72 design");
        let (_seal, db) =
            fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let fabric = fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        crate::state::AppState::from_fabric(fabric).expect("build native viewer state")
    }

    async fn compute(
        app: &crate::state::AppState,
        path: &str,
    ) -> Result<serde_json::Value, StatusCode> {
        let state = ReadonlyServerState {
            legacy: Some(app.clone()),
            term: None,
        };
        let Json(response) = get_compute(State(state), Path(path.to_string())).await?;
        Ok(serde_json::to_value(&response).unwrap())
    }

    /// RT-ARCH-755: GPU trays of a native design have NVLink detail; the
    /// handler used to answer 500 because GPUs are not SwitchDefs.
    #[tokio::test]
    async fn compute_handler_serves_native_nvl72_gpu_tray_detail() {
        let app = nvl72_one_rack_state();
        let json = compute(&app, TRAY).await.expect("GPU tray detail");
        let summary = &json["nvlink_summary"];
        assert_eq!(summary["gpu_count"], 4, "{summary}");
        assert_eq!(summary["nvswitch_count"], 0);
        assert_eq!(summary["total_nvlink_lanes"], 72);
        let tray = app
            .diagnostic_rendering_context()
            .fabric_for_diagnostic_rendering()
            .computes
            .iter()
            .find(|compute| compute.path == TRAY)
            .expect("tray compute");
        let nvlink_ports: std::collections::HashSet<&str> = tray
            .nvlink_ports
            .iter()
            .map(|port| port.path.as_str())
            .collect();
        let gpus = summary["gpus"].as_array().expect("gpus");
        assert_eq!(gpus.len(), 4);
        for (i, gpu) in gpus.iter().enumerate() {
            assert_eq!(gpu["path"], format!("{TRAY}/gpus[{i}]/chip"));
            let connections = gpu["nvlink_connections"].as_array().expect("connections");
            assert_eq!(connections.len(), 18, "{gpu}");
            let switches: std::collections::HashSet<&str> = connections
                .iter()
                .map(|c| c["nvswitch_path"].as_str().unwrap())
                .collect();
            assert_eq!(switches.len(), 18, "{gpu}");
            for connection in connections {
                assert!(
                    nvlink_ports.contains(connection["gpu_port"].as_str().unwrap()),
                    "{connection}"
                );
            }
        }
        let nics = json["nics"].as_array().expect("nics");
        assert_eq!(nics.len(), 8);
        assert!(
            nics.iter().all(|nic| !nic["connected_to"].is_null()),
            "{nics:?}"
        );

        assert_eq!(
            compute(&app, "DC/HALL/ROW_0/RACK_0/missing").await,
            Err(StatusCode::NOT_FOUND)
        );

        let reloaded = crate::state::AppState::from_materialized_view(app.materialized().clone())
            .expect("strict materialized reload");
        let reloaded_json = compute(&reloaded, TRAY)
            .await
            .expect("reloaded tray detail");
        assert_eq!(reloaded_json["nvlink_summary"], *summary);
    }

    /// C04 with node0's and node1's gpu7 joined by one NVLink bridge
    /// instead of their NVSwitch cables (a scratch copy of the fixture).
    fn c04_bridge_state() -> crate::state::AppState {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(std::path::Path::parent)
            .expect("workspace root");
        let fixture = root.join("tests/fixtures/verilog/progression/C04");
        let scratch = tempfile::tempdir().expect("scratch project");
        for name in ["design.json", "specifications.json", "constraints.tcl"] {
            std::fs::copy(fixture.join(name), scratch.path().join(name)).unwrap();
        }
        std::fs::copy(
            root.join("libraries/topologies/full_bipartite.v"),
            scratch.path().join("full_bipartite.v"),
        )
        .unwrap();
        let manifest = std::fs::read_to_string(scratch.path().join("design.json")).unwrap();
        std::fs::write(
            scratch.path().join("design.json"),
            manifest.replace(
                "../../../../../libraries/topologies/full_bipartite.v",
                "full_bipartite.v",
            ),
        )
        .unwrap();
        let design = std::fs::read_to_string(fixture.join("design.v"))
            .unwrap()
            .replace(" nvlink_cable nv_0_7(.a(gpu_nv0[7]), .b(nv[7]));\n", "")
            .replace(
                " nvlink_cable nv_1_7(.a(gpu_nv1[7]), .b(nv[15]));\n",
                " nvlink_cable nv_0_7(.a(gpu_nv0[7]), .b(gpu_nv1[7]));\n",
            );
        std::fs::write(scratch.path().join("design.v"), design).unwrap();
        let archive = tempfile::tempdir().expect("archive dir");
        fabric_engine::model_store::physical::build_archive(
            &scratch.path().join("design.v"),
            archive.path(),
            fabric_model::optical::ConstraintMode::Strict,
            false,
        )
        .expect("compile bridged C04");
        let (_seal, db) =
            fabric_engine::model_store::physical::open_archive(archive.path()).unwrap();
        let fabric = fabric_engine::model_store::physical::load_primary(&db)
            .unwrap()
            .fabric()
            .unwrap();
        crate::state::AppState::from_fabric(fabric).expect("build bridged viewer state")
    }

    /// RT-ARCH-766 F4: a GPU-to-GPU NVLink bridge is served, not a 500.
    #[tokio::test]
    async fn compute_handler_serves_gpu_to_gpu_bridge_detail() {
        let app = c04_bridge_state();
        let rack = "DC/HALL/COMPUTE_ROW/COMPUTE_RACK0";
        let json = compute(&app, &format!("{rack}/node0"))
            .await
            .expect("bridged compute detail");
        let bridge = &json["nvlink_summary"]["gpus"][7]["nvlink_connections"][0];
        assert_eq!(bridge["gpu_port"], format!("{rack}/node0/nv7"), "{bridge}");
        assert_eq!(bridge["peer_kind"], "gpu", "{bridge}");
        assert_eq!(
            bridge["peer_path"],
            format!("{rack}/node1/gpu7"),
            "{bridge}"
        );
        assert_eq!(bridge["peer_port"], format!("{rack}/node1/nv7"), "{bridge}");
    }
}
