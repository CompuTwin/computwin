use fabric_model::{schema::NodeKind, FabricDef, GraphHierarchyNodeDef};
use fabric_viewer::hierarchy::{children, HierarchyQuery};
use serde_json::json;

fn node(path: &str, parent: Option<&str>, kind: NodeKind, order: u32) -> GraphHierarchyNodeDef {
    GraphHierarchyNodeDef {
        local_id: format!("local-{order}"),
        path: path.into(),
        parent_path: parent.map(str::to_owned),
        kind,
        logical_plane_ordinal: None,
        sibling_order: order,
        traversal_order: order,
    }
}
fn fixture() -> FabricDef {
    let mut f = FabricDef::new("navigation");
    f.graph_hierarchy = vec![
        node("hall", None, NodeKind::Hall, 0),
        node("row", Some("hall"), NodeKind::Row, 1),
        node("rack", Some("row"), NodeKind::Rack, 2),
        node("tray", Some("rack"), NodeKind::Tray, 3),
        node("board-a", Some("tray"), NodeKind::Compute, 4),
        node("board-b", Some("tray"), NodeKind::Compute, 5),
    ];
    f.internal_topology = Some(serde_json::from_value(json!({"instances":[
        {"owner_path":"board-a","template":"same","topology":{"components":[{"id":"chip","kind":"cpu_package"},{"id":"core-0","kind":"core","parent_component":"chip"},{"id":"core-1","kind":"core","parent_component":"chip"}],"links":[]}},
        {"owner_path":"board-b","template":"same","topology":{"components":[{"id":"chip","kind":"cpu_package"},{"id":"other","kind":"core","parent_component":"chip"}],"links":[]}}
    ],"fabric_links":[],"fabric":{},"hierarchy":[]})).unwrap());
    f
}
fn query(
    path: &str,
    component: Option<&str>,
    offset: usize,
    limit: Option<usize>,
) -> HierarchyQuery {
    HierarchyQuery {
        path: path.into(),
        session: None,
        component: component.map(str::to_owned),
        offset,
        limit,
    }
}
#[test]
fn scoped_navigation_preserves_exact_identity_and_page_boundaries() {
    let f = fixture();
    let tray = children(&f, &query("rack", None, 0, None)).unwrap();
    assert_eq!(tray["children"][0]["path"], "tray");
    assert_eq!(tray["coverage"], "modeled");
    assert_eq!(tray["format"], "computwin.viewer-hierarchy.v1");
    assert_eq!(tray["internal_topology"], "not_modeled");
    let chips = children(&f, &query("board-a", None, 0, None)).unwrap();
    assert_eq!(chips["children"][0]["component_id"], "chip");
    assert_eq!(chips["internal_topology"], "modeled");
    let page = children(&f, &query("board-a", Some("chip"), 0, Some(1))).unwrap();
    assert_eq!(page["children"][0]["component_id"], "core-0");
    assert_eq!(page["children"][0]["owner_path"], "board-a");
    assert_eq!(page["children"][0]["geometry"], "unknown");
    assert_eq!(page["next_offset"], 1);
    let next = children(&f, &query("board-a", Some("chip"), 1, Some(1))).unwrap();
    assert_eq!(next["children"][0]["component_id"], "core-1");
    assert!(next["next_offset"].is_null());
    assert!(children(&f, &query("board-b", Some("core-0"), 0, None)).is_err());
    assert!(children(&f, &query("missing", None, 0, None)).is_err());
    assert!(children(&f, &query("board-a", Some("chip"), 0, Some(0))).is_err());
}

#[test]
fn rejects_malformed_component_and_hierarchy_parents() {
    let mut f = fixture();
    f.graph_hierarchy[3].parent_path = Some("missing".into());
    assert!(children(&f, &query("tray", None, 0, None)).is_err());
    f.graph_hierarchy[3].parent_path = Some("board-a".into());
    assert!(children(&f, &query("tray", None, 0, None)).is_err());
    let mut f = fixture();
    let topology = &mut f.internal_topology.as_mut().unwrap().instances[0].topology;
    topology.components[1].parent_component = Some("not-present".into());
    assert!(children(&f, &query("board-a", Some("chip"), 0, None)).is_err());
    let mut f = fixture();
    let topology = &mut f.internal_topology.as_mut().unwrap().instances[0].topology;
    topology.components[0].parent_component = Some("core-0".into());
    assert!(children(&f, &query("board-a", Some("chip"), 0, None)).is_err());
}

#[tokio::test]
async fn http_pages_are_bound_to_one_viewer_session() {
    use axum::{
        body::Body,
        http::{Request, StatusCode},
        routing::get,
        Router,
    };
    use http_body_util::BodyExt;
    use tower::ServiceExt;
    let mut fabric = FabricDef::new("http-hierarchy");
    fabric.graph_hierarchy = vec![
        node("hall", None, NodeKind::Hall, 0),
        node("row", Some("hall"), NodeKind::Row, 1),
    ];
    let original = fabric_viewer::state::AppState::from_fabric(fabric.clone()).unwrap();
    let replacement = fabric_viewer::state::AppState::from_fabric(fabric).unwrap();
    let state = fabric_viewer::server::ReadonlyServerState {
        legacy: Some(original),
        term: None,
    };
    let next_state = fabric_viewer::server::ReadonlyServerState {
        legacy: Some(replacement),
        term: None,
    };
    let next_router = Router::new()
        .route(
            "/api/hierarchy/children",
            get(fabric_viewer::api::get_hierarchy_children),
        )
        .with_state(next_state);
    let router = Router::new()
        .route(
            "/api/hierarchy/children",
            get(fabric_viewer::api::get_hierarchy_children),
        )
        .with_state(state);
    let first = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/hierarchy/children?path=hall&limit=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let body = first.into_body().collect().await.unwrap().to_bytes();
    let first: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(first["children"][0]["path"], "row");
    assert_eq!(first["format"], "computwin.viewer-hierarchy.v1");
    let token = first["session"].as_str().unwrap();
    let valid = router
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/hierarchy/children?path=hall&offset=1&session={token}"
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(valid.status(), StatusCode::OK);
    let missing = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/hierarchy/children?path=hall&offset=1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
    let missing_component = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/hierarchy/children?path=hall&component=chip")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_component.status(), StatusCode::BAD_REQUEST);
    let after_reload = next_router
        .oneshot(
            Request::builder()
                .uri(format!("/api/hierarchy/children?path=hall&session={token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(after_reload.status(), StatusCode::CONFLICT);
    let stale = router
        .oneshot(
            Request::builder()
                .uri("/api/hierarchy/children?path=hall&session=old")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stale.status(), StatusCode::CONFLICT);
}
