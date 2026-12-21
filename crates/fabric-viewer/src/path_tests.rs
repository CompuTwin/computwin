//! Tests of `GET /api/path` logic (RT-ARCH-819 stage a).

use super::*;
use std::path::Path;

fn state(design: &str) -> anyhow::Result<AppState> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let archive = tempfile::tempdir()?;
    fabric_engine::model_store::physical::build_archive(
        &root.join(format!("examples/designs/{design}/design.v")),
        archive.path(),
        fabric_model::optical::ConstraintMode::Strict,
        false,
    )?;
    let (_seal, db) = fabric_engine::model_store::physical::open_archive(archive.path())?;
    let fabric = fabric_engine::model_store::physical::load_primary(&db)?.fabric()?;
    let scope = fabric_engine::native_reachability_scope_contract(&fabric)?;
    AppState::from_fabric_with_reachability_scope(fabric, scope)
}

/// The first and the last `nic0` port by path: two endpoints far apart in the design.
fn far_pair(app: &AppState) -> (String, String) {
    let graph = app.graph().unwrap();
    let mut nics: Vec<String> = graph
        .vertices()
        .map(|v| v.path().to_owned())
        .filter(|p| p.ends_with("nic0"))
        .collect();
    nics.sort();
    (nics[0].clone(), nics[nics.len() - 1].clone())
}

fn ask(from: &str, to: &str) -> PathRequest {
    PathRequest {
        from: from.to_owned(),
        to: to.to_owned(),
        ..Default::default()
    }
}

/// The hop sequence of a response as `(from_path, to_path)` pairs.
fn vertex_pairs(response: &Value) -> Vec<(String, String)> {
    response["hops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hop| {
            (
                hop["from_path"].as_str().unwrap().to_owned(),
                hop["to_path"].as_str().unwrap().to_owned(),
            )
        })
        .collect()
}

type Hops = Vec<(String, String, Vec<String>, Option<u64>)>;

/// The hops `trace_between_with_routing` gives, in the response's shape.
fn engine_hops(app: &AppState, from: &str, to: &str, policy: RoutingPolicy) -> Hops {
    let graph = app.graph().unwrap();
    let view = RoutingView::new(&graph, policy).unwrap();
    let trace = fabric_analysis::trace_between_with_routing(
        &view,
        fabric_analysis::TraceEndpoint::Path(from),
        fabric_analysis::TraceEndpoint::Path(to),
        &FailureSet::new(),
    )
    .unwrap();
    trace
        .segments
        .iter()
        .map(|s| {
            let mut ids = s.public_cable_ids.clone();
            ids.sort_unstable_by(|a, b| fabric_model::path_order::compare_paths(a, b));
            (s.from.path.clone(), s.to.path.clone(), ids, s.length_nm)
        })
        .collect()
}

fn response_hops(response: &Value) -> Hops {
    response["hops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hop| {
            (
                hop["from_path"].as_str().unwrap().to_owned(),
                hop["to_path"].as_str().unwrap().to_owned(),
                hop["cable_ids"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|id| id.as_str().unwrap().to_owned())
                    .collect(),
                hop["length_nm"].as_u64(),
            )
        })
        .collect()
}

#[test]
fn the_route_is_the_engines_trace_on_the_leaf_spine_and_the_datacenter() {
    let mut valley_free_answered = 0;
    for design in ["minimal-leaf-spine", "datacenter"] {
        let app = state(design).unwrap();
        let (from, to) = far_pair(&app);
        for policy in [RoutingPolicy::Any, RoutingPolicy::ValleyFree] {
            let mut request = ask(&from, &to);
            request.routing = Some(policy.name().to_owned());
            let response = match find_path(&app, &request) {
                Ok(response) => response,
                // A design with no tier roles cannot route valley-free; the CLI says the same.
                Err(PathError::BadRequest(message)) if policy == RoutingPolicy::ValleyFree => {
                    assert!(message.contains("valley-free"), "{message}");
                    continue;
                }
                Err(other) => panic!("{design} {policy:?}: {other:?}"),
            };
            assert_eq!(
                response_hops(&response),
                engine_hops(&app, &from, &to, policy),
                "{design} under {}: alternative 0 is the trace",
                policy.name()
            );
            valley_free_answered += usize::from(policy == RoutingPolicy::ValleyFree);
            assert_eq!(response["routing"], policy.name());
            assert_eq!(
                response["totals"]["hops"],
                response["hops"].as_array().unwrap().len()
            );
            assert_eq!(response["from"]["path"], from);
            assert_eq!(response["to"]["path"], to);
        }
    }
    assert!(
        valley_free_answered >= 1,
        "valley-free enumeration was exercised"
    );
}

#[test]
fn ids_in_the_response_resolve_in_the_layout_and_the_cable_inventory() {
    let app = state("datacenter").unwrap();
    let (from, to) = far_pair(&app);
    let response = find_path(&app, &ask(&from, &to)).unwrap();
    let layout = app.layout();
    let known: HashSet<&str> = layout
        .devices
        .iter()
        .map(|d| d.path.as_str())
        .chain(layout.panels.iter().map(|p| p.id.as_str()))
        .collect();
    let mut cables = Vec::new();
    for hop in response["hops"].as_array().unwrap() {
        for end in ["from_entity", "to_entity"] {
            let entity = hop[end]
                .as_str()
                .unwrap_or_else(|| panic!("{hop}: {end} is null"));
            assert!(known.contains(entity), "{entity} is a layout entity");
        }
        for id in hop["cable_ids"].as_array().unwrap() {
            cables.push(id.as_str().unwrap().to_owned());
        }
    }
    assert!(!cables.is_empty());
    // The ids are the materialized cable ids of the cable inventory (`/api/fabric/cables`),
    // which the cable-position route and the cable highlighting look up by exact id.
    let inventory: HashSet<&str> = app
        .materialized()
        .cables
        .iter()
        .map(|cable| cable.id.as_str())
        .collect();
    for id in &cables {
        assert!(
            inventory.contains(id.as_str()),
            "{id} is in the cable inventory"
        );
    }
    for entity in response["entities"].as_array().unwrap() {
        assert!(known.contains(entity.as_str().unwrap()));
    }
}

fn cables_of(response: &Value) -> Vec<Value> {
    response["hops"]
        .as_array()
        .unwrap()
        .iter()
        .map(|hop| hop["cable_ids"].clone())
        .collect()
}

#[test]
fn alternatives_count_by_formula_and_are_deterministic() {
    // minimal-leaf-spine: one spine, four parallel links per leaf and spine, so the equal paths
    // between hosts on the two leaves are 4 x 4 (strands of one cable are one path).
    let app = state("minimal-leaf-spine").unwrap();
    let request = ask("hosts[0]/server/nic0", "hosts[7]/server/nic0");
    let first = find_path(&app, &request).unwrap();
    assert_eq!(
        first["alternatives"],
        json!({"index": 0, "count": 16, "complete": true})
    );
    assert_eq!(
        first,
        find_path(&app, &request).unwrap(),
        "two calls are equal"
    );
    let other = find_path(
        &app,
        &PathRequest {
            alternative: 15,
            ..request.clone()
        },
    )
    .unwrap();
    assert_ne!(cables_of(&first), cables_of(&other));
    match find_path(
        &app,
        &PathRequest {
            alternative: 16,
            ..request
        },
    ) {
        Err(PathError::BadRequest(message)) => assert!(message.contains("16"), "{message}"),
        other => panic!("{other:?}"),
    }

    // failure-demo: one link between a leaf and a spine, so the equal paths between two racks
    // are the spines.
    let app = state("failure-demo").unwrap();
    let spines = spine_devices(&app);
    assert!(spines.len() >= 2, "{spines:?}");
    let (from, to) = far_pair(&app);
    let request = ask(&from, &to);
    let zero = find_path(&app, &request).unwrap();
    let count = zero["alternatives"]["count"].as_u64().unwrap() as usize;
    assert_eq!(count, spines.len(), "one equal path per spine");
    let one = find_path(
        &app,
        &PathRequest {
            alternative: 1,
            ..request.clone()
        },
    )
    .unwrap();
    // Index 0 and 1 differ in exactly the spine: every hop that differs touches a spine.
    let (a, b) = (vertex_pairs(&zero), vertex_pairs(&one));
    assert_eq!(a.len(), b.len());
    let differing: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
    assert!(!differing.is_empty());
    // Every hop that differs lies inside the two leaves' forwarding or on a spine: the leaves
    // facing the spine pick another uplink port, the cable and the spine change with it.
    let leaves = [
        zero["hops"][0]["to_entity"].clone(),
        zero["hops"][a.len() - 1]["from_entity"].clone(),
    ];
    let inside = |hop: &Value| {
        ["from_entity", "to_entity"]
            .iter()
            .all(|end| spines.iter().any(|s| hop[end] == s.as_str()) || leaves.contains(&hop[end]))
    };
    for &i in &differing {
        assert!(
            inside(&zero["hops"][i]) && inside(&one["hops"][i]),
            "hop {i}"
        );
    }
    assert!(!differing.contains(&0) && !differing.contains(&(a.len() - 1)));
    let spine_of = |response: &Value| -> BTreeSet<String> {
        response["entities"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e.as_str().unwrap().to_owned())
            .filter(|e| spines.contains(e))
            .collect()
    };
    assert_ne!(spine_of(&zero), spine_of(&one));
    assert_eq!(spine_of(&zero).len(), 1);
}

fn spine_devices(app: &AppState) -> Vec<String> {
    app.layout()
        .devices
        .iter()
        .filter(|d| d.tier.as_deref() == Some("spine"))
        .map(|d| d.path.clone())
        .collect()
}

#[test]
fn a_failed_spine_removes_exactly_its_alternatives() {
    let app = state("failure-demo").unwrap();
    let (from, to) = far_pair(&app);
    let request = ask(&from, &to);
    let before = find_path(&app, &request).unwrap();
    let count = before["alternatives"]["count"].as_u64().unwrap();
    let spines = spine_devices(&app);
    let spine = before["entities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e.as_str().unwrap().to_owned())
        .find(|e| spines.contains(e))
        .expect("the path crosses a spine");
    let failed = PathRequest {
        fail_scope: vec![spine.clone()],
        ..request.clone()
    };
    let after = find_path(&app, &failed).unwrap();
    assert_eq!(after["alternatives"]["count"].as_u64().unwrap(), count - 1);
    assert_eq!(after["failed"]["scopes"], json!([spine]));
    for index in 0..count - 1 {
        let alternative = find_path(
            &app,
            &PathRequest {
                alternative: index as usize,
                ..failed.clone()
            },
        )
        .unwrap();
        let entities: Vec<&str> = alternative["entities"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e.as_str().unwrap())
            .collect();
        assert!(
            !entities.contains(&spine.as_str()),
            "alternative {index} avoids {spine}"
        );
    }
}

#[test]
fn failures_that_cut_every_path_give_the_stated_error() {
    let app = state("minimal-leaf-spine").unwrap();
    let request = ask("hosts[0]/server/nic0", "hosts[7]/server/nic0");
    let scope = PathRequest {
        fail_scope: vec!["spine".to_owned()],
        ..request.clone()
    };
    match find_path(&app, &scope) {
        Err(PathError::Refused {
            kind,
            message,
            failed,
        }) => {
            assert_eq!(kind, "no_path_failures");
            assert_eq!(
                message,
                "every path between 'hosts[0]/server/nic0' and 'hosts[7]/server/nic0' uses a failed unit (failed: spine)"
            );
            assert_eq!(failed["paths_removed"], true);
        }
        other => panic!("{other:?}"),
    }
    // The CLI's wording for a failed cable: the host's own cable is the only way out.
    let cable = PathRequest {
        fail_cable: vec!["hosts[0]/first_leaf/cable".to_owned()],
        ..request.clone()
    };
    match find_path(&app, &cable) {
        Err(PathError::Refused { kind, message, .. }) => {
            assert_eq!(kind, "no_path_failures");
            assert_eq!(
                message,
                "every path between 'hosts[0]/server/nic0' and 'hosts[7]/server/nic0' uses a failed cable (failed: hosts[0]/first_leaf/cable)"
            );
        }
        other => panic!("{other:?}"),
    }
    // A scope that is nothing in the design is refused with the nearest names.
    let nothing = PathRequest {
        fail_scope: vec!["spin".to_owned()],
        ..request
    };
    match find_path(&app, &nothing) {
        Err(PathError::BadRequest(message)) => {
            assert!(message.contains("Nearest names"), "{message}")
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_unknown_endpoint_names_the_nearest_parts() {
    let app = state("minimal-leaf-spine").unwrap();
    match find_path(&app, &ask("leaf_a/p99", "hosts[7]/server/nic0")) {
        Err(PathError::Refused { kind, message, .. }) => {
            assert_eq!(kind, "endpoint_not_found");
            assert!(
                message.contains("'leaf_a/p99' is not a port of 'leaf_a'"),
                "{message}"
            );
            assert!(message.contains("leaf_a/p0"), "{message}");
        }
        other => panic!("{other:?}"),
    }
    match find_path(&app, &ask("hosts[0]/server", "hosts[7]/server/nic0")) {
        Err(PathError::Refused { message, .. }) => {
            assert!(message.contains("names a device, not a port"), "{message}")
        }
        other => panic!("{other:?}"),
    }
    match find_path(&app, &ask("x/leaf_a/p0", "hosts[7]/server/nic0")) {
        Err(PathError::Refused { message, .. }) => {
            assert!(message.contains("has no part 'x/leaf_a'"), "{message}");
            assert!(message.contains("leaf_a"), "{message}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_cap_bounds_the_enumeration_and_the_order_is_a_prefix() {
    let app = state("minimal-leaf-spine").unwrap();
    let graph = app.graph().unwrap();
    let view = RoutingView::new(&graph, RoutingPolicy::Any).unwrap();
    let source = graph
        .vertex_by_path("hosts[0]/server/nic0")
        .unwrap()
        .index();
    let target = graph
        .vertex_by_path("hosts[7]/server/nic0")
        .unwrap()
        .index();
    let all = view.shortest_paths(source, target, &FailureSet::new(), ALTERNATIVES_CAP);
    assert!(all.complete);
    assert_eq!(all.paths.len(), 16);
    let few = view.shortest_paths(source, target, &FailureSet::new(), 5);
    assert!(!few.complete);
    assert_eq!(few.paths, all.paths[..5]);
    // Derive each path's ordering tuple directly from the graph. This fixture's physical
    // cable names and switch-port order disagree with their storage edge order.
    use fabric_model::path_order::compare_paths;
    let keys: Vec<Vec<_>> = all
        .paths
        .iter()
        .map(|path| {
            path.iter()
                .map(|&(_, to, edge)| {
                    let entered = graph.vertex(to).unwrap().path().to_owned();
                    let edge_row = graph.edge(edge).unwrap();
                    let name = edge_row
                        .attrs_ref()
                        .filter(|_| {
                            edge_row.relation() == fabric_graph::EdgeRelation::PhysicalCable
                        })
                        .and_then(|attrs| {
                            attrs
                                .segment_cable_names
                                .to_vec()
                                .into_iter()
                                .min_by(|a, b| compare_paths(a, b))
                        })
                        .unwrap_or_else(|| entered.clone());
                    (name, entered, edge)
                })
                .collect()
        })
        .collect();
    assert!(
        keys.windows(2).all(|pair| {
            pair[0]
                .iter()
                .zip(&pair[1])
                .map(|(a, b)| {
                    compare_paths(&a.0, &b.0)
                        .then_with(|| compare_paths(&a.1, &b.1))
                        .then_with(|| a.2.cmp(&b.2))
                })
                .find(|order| !order.is_eq())
                .is_some_and(|order| order.is_lt())
        }),
        "strictly ascending by directed hop keys"
    );
    assert_eq!(
        all.paths.first(),
        view.shortest_path(source, target, &FailureSet::new())
            .as_ref()
    );
}

#[test]
fn per_hop_latency_and_loss_say_they_are_unavailable_and_never_zero() {
    let app = state("lane-shuffle-two-stage").unwrap();
    let (from, to) = far_pair(&app);
    let response = find_path(&app, &ask(&from, &to)).unwrap();
    for hop in response["hops"].as_array().unwrap() {
        assert_eq!(
            hop["latency_ps"],
            json!({"unavailable": UNAVAILABLE_FIGURES})
        );
        assert_eq!(hop["loss_mdb"], json!({"unavailable": UNAVAILABLE_FIGURES}));
    }
    assert_eq!(
        response["totals"]["latency_ps"],
        json!({"unavailable": UNAVAILABLE_FIGURES})
    );
}
