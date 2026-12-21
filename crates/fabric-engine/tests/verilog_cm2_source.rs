#![cfg(feature = "verilog")]
//! The CM-2 hypercube showcase, verified by analysis (RT-ARCH-809). A D-dimensional hypercube has
//! 2^D nodes, each one 42U rack holding a 2U single-NIC endpoint and a 1U router; node `n` sits at
//! grid row `n / columns`, column `n % columns` (columns `2^(D/2)`, rows `2^ceil(D/2)`); the
//! endpoint NIC mates router port 0 over 1 m, and dimension `d` of node `n` mates router port
//! `14 - D + d` of node `n ^ (1 << d)` over 2 m. Wiring, hierarchy, scopes, racks, optics and
//! placement are checked against those formulas, the product's graph distances against the
//! hypercube hop distance `popcount(n ^ m)`, and every wrong design must be rejected.
//! No saved expansion is read.
use fabric_model::{CableMedium, FabricDef, PortDirection};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::{fs, path::PathBuf, time::Instant};

include!("support/topology_analysis.rs");

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn grid(dims: u32) -> (usize, usize) {
    (1usize << (dims / 2), 1usize << dims.div_ceil(2))
}

fn node_path(dims: u32, n: usize) -> String {
    let (columns, _) = grid(dims);
    format!(
        "DC/HALL/rows[{}]/row/nodes[{}]/node",
        n / columns,
        n % columns
    )
}

/// Every violation of the hypercube structure of `dims` dimensions. Empty means the design is right.
fn violations(f: &FabricDef, dims: u32) -> Vec<String> {
    use fabric_model::schema::NodeKind;
    use fabric_model::topology_scope::TopologyScopeRole;
    let mut bad = Vec::new();
    macro_rules! note {
        ($ok:expr, $what:expr) => {
            if !$ok {
                bad.push($what);
            }
        };
    }
    let d = dims as usize;
    let (columns, rows) = grid(dims);
    let nodes = 1usize << d;
    note!(columns * rows == nodes, "grid".into());
    // Inventory: one endpoint, router and rack per node, no panels.
    note!(
        f.computes.len() == nodes && f.switches.len() == nodes,
        "devices".into()
    );
    note!(
        f.racks.len() == nodes && f.panels.is_empty(),
        "racks and panels".into()
    );
    note!(
        f.computes.iter().all(|c| c.height_u == Some(2)
            && c.num_nics == 1
            && c.position_3d.is_none()
            && c.part.is_none())
            && f.switches.iter().all(|s| s.height_u == Some(1)
                && s.ports.len() == 14
                && s.position_3d.is_none()
                && s.part.is_none()),
        "device shape".into()
    );
    bad.extend(
        topo::role_violations(f)
            .into_iter()
            .map(|v| format!("role: {v}")),
    );
    // Wiring: endpoint links and one link per node pair differing in one bit.
    let mut want: BTreeMap<(String, String), u64> = BTreeMap::new();
    for n in 0..nodes {
        let base = format!("{}/rack", node_path(dims, n));
        want.insert(
            topo::sorted_pair(format!("{base}/endpoint/nic0"), format!("{base}/router/p0")),
            1000,
        );
        for bit in 0..d {
            let m = n ^ (1 << bit);
            if n < m {
                let port = 14 - d + bit;
                want.insert(
                    topo::sorted_pair(
                        format!("{base}/router/p{port}"),
                        format!("{}/rack/router/p{port}", node_path(dims, m)),
                    ),
                    2000,
                );
            }
        }
    }
    let mut got: BTreeMap<(String, String), u64> = BTreeMap::new();
    for c in &f.connections {
        note!(
            c.medium == CableMedium::Fiber && c.positions == 2,
            "duplex fiber".into()
        );
        got.insert(topo::ends(c), c.length_nm.map_or(0, |l| l.nm() / 1_000_000));
    }
    note!(
        got.len() == f.connections.len(),
        "duplicate connection".into()
    );
    note!(want.len() == nodes + d * nodes / 2, "formula count".into());
    if got != want {
        let missing = want.keys().find(|k| !got.contains_key(*k));
        let extra = got.keys().find(|k| !want.contains_key(*k));
        let wrong = want
            .iter()
            .find(|(k, v)| got.get(*k).is_some_and(|g| g != *v));
        bad.push(format!(
            "wiring differs: missing {missing:?}, extra {extra:?}, wrong length {wrong:?}"
        ));
    }
    let mut used = BTreeMap::<&str, usize>::new();
    for c in &f.connections {
        *used.entry(&c.src_path).or_default() += 1;
        *used.entry(&c.dst_path).or_default() += 1;
    }
    note!(
        used.values().all(|n| *n == 1),
        "a port is cabled twice".into()
    );
    // Racks: the exact grid position and the physical row; rack units of the two devices.
    for n in 0..nodes {
        let rack = format!("{}/rack", node_path(dims, n));
        let (r, k) = (n / columns, n % columns);
        match f.racks.iter().find(|x| x.id == rack) {
            Some(x) => {
                note!(
                    x.row.as_deref() == Some(format!("DC/HALL/rows[{r}]/row").as_str()),
                    format!("row of {rack}")
                );
                let p = x.position_3d.unwrap();
                note!(
                    (p.x - k as f64 * 1.2).abs() < 1e-9
                        && p.y.abs() < 1e-12
                        && (p.z - r as f64 * 2.4).abs() < 1e-9,
                    format!("position of {rack}")
                );
            }
            None => bad.push(format!("no rack {rack}")),
        }
        let placed = |dev: &str| {
            f.device_rack_placements
                .get(&format!("{rack}/{dev}"))
                .map(|p| (p.rack_path.clone(), p.start_u, p.height_u))
        };
        note!(
            placed("endpoint") == Some((rack.clone(), 41, 2)),
            format!("endpoint placement of {rack}")
        );
        note!(
            placed("router") == Some((rack.clone(), 40, 1)),
            format!("router placement of {rack}")
        );
    }
    note!(
        f.device_rack_placements.len() == 2 * nodes,
        "placements".into()
    );
    bad.extend(
        topo::placement_violations(f)
            .into_iter()
            .map(|v| format!("placement: {v}")),
    );
    // Hierarchy: one typed grid row per physical row, one hypercube-node scope per node.
    let grid_rows: BTreeSet<&str> = f
        .graph_hierarchy
        .iter()
        .filter(|n| n.parent_path.as_deref() == Some("DC/HALL"))
        .map(|n| {
            note!(n.kind == NodeKind::Row, format!("{} is not a Row", n.path));
            n.path.as_str()
        })
        .collect();
    note!(grid_rows.len() == rows, "one typed grid row per row".into());
    let scopes: BTreeSet<&str> = f
        .topology_scopes
        .iter()
        .filter(|(_, role)| **role == TopologyScopeRole::HypercubeNode)
        .map(|(path, _)| path.as_str())
        .collect();
    let want_scopes: BTreeSet<String> = (0..nodes).map(|n| node_path(dims, n)).collect();
    note!(
        f.topology_scopes.len() == nodes
            && scopes
                .iter()
                .copied()
                .eq(want_scopes.iter().map(String::as_str)),
        "one logical scope per hypercube node".into()
    );
    for path in &want_scopes {
        note!(
            f.graph_hierarchy
                .iter()
                .any(|n| &n.path == path && n.kind == NodeKind::TopologyScope),
            format!("scope node {path}")
        );
    }
    // Optics: every port of every device carries one installed 1G SFP/LC optic.
    let ports = f.computes.iter().map(|c| c.ports.len()).sum::<usize>()
        + f.switches.iter().map(|s| s.ports.len()).sum::<usize>();
    note!(
        ports == 15 * nodes && f.transceivers.len() == ports,
        "one optic per port".into()
    );
    note!(
        f.transceivers
            .iter()
            .all(|t| t.catalog_ref.as_deref() == Some("sfp_1g_lc")
                && t.form_factor.as_deref() == Some("SFP")
                && t.capacity_bps == 1_000_000_000),
        "optic kind".into()
    );
    bad.extend(
        topo::transceiver_violations(f)
            .into_iter()
            .map(|v| format!("optics: {v}")),
    );
    note!(
        f.internal_topology.is_none() && f.device_geometry.is_empty(),
        "no invented internals".into()
    );

    let view = match fabric_engine::materialization::materialize(f, Default::default()) {
        Ok(view) => view,
        Err(error) => {
            bad.push(format!("materialization: {error}"));
            return bad;
        }
    };
    note!(
        view.cables.len() == f.connections.len(),
        "one cable per connection".into()
    );
    note!(
        view.connectors.iter().all(|c| c.position.is_none()),
        "connector positions".into()
    );
    note!(
        fabric_trust::validate_materialized(f, &view).is_empty(),
        "validate_materialized".into()
    );

    // The product graph's distances between endpoints agree with the hypercube hop distance.
    if bad.is_empty() {
        let sample: Vec<usize> = (0..nodes).step_by(1.max(nodes / 64)).collect();
        let hosts: Vec<String> = sample
            .iter()
            .map(|n| format!("{}/rack/endpoint/nic0", node_path(dims, *n)))
            .collect();
        let names: Vec<String> = sample
            .iter()
            .map(|n| format!("{}/rack/endpoint", node_path(dims, *n)))
            .collect();
        let router = |n: usize| format!("{}/rack/router", node_path(dims, n));
        let mut edges: Vec<(String, String)> = (0..nodes)
            .map(|n| (format!("{}/rack/endpoint", node_path(dims, n)), router(n)))
            .collect();
        for n in 0..nodes {
            for bit in 0..d {
                if n < n ^ (1 << bit) {
                    edges.push((router(n), router(n ^ (1 << bit))));
                }
            }
        }
        let hops = topo::device_hops(&names, &edges);
        for (i, a) in sample.iter().enumerate() {
            for (j, b) in sample.iter().enumerate() {
                if i != j {
                    note!(
                        hops[i][j] == (a ^ b).count_ones() as usize + 2,
                        format!("formula hops {a}->{b}")
                    );
                }
            }
        }
        bad.extend(topo::distance_violations(f, &hosts, &hops));
    }
    bad
}

/// Deliberately wrong designs: every one must be flagged by `violations`.
fn mutations_are_rejected(good: &FabricDef, dims: u32) {
    let reject = |what: &str, change: &dyn Fn(&mut FabricDef)| {
        let mut wrong = good.clone();
        change(&mut wrong);
        assert!(
            !violations(&wrong, dims).is_empty(),
            "{what} must be rejected"
        );
    };
    let endpoint = good
        .connections
        .iter()
        .position(|c| c.src_path.contains("/endpoint/") || c.dst_path.contains("/endpoint/"))
        .unwrap();
    let dimension: Vec<usize> = (0..good.connections.len())
        .filter(|i| {
            good.connections[*i].src_path.contains("/router/")
                && good.connections[*i].dst_path.contains("/router/")
        })
        .collect();
    reject("removed endpoint link", &|f| {
        f.connections.remove(endpoint);
    });
    for (name, at) in [
        ("first", dimension[0]),
        ("last", dimension[dimension.len() - 1]),
    ] {
        reject(&format!("removed {name} dimension link"), &|f| {
            f.connections.remove(at);
        });
    }
    reject("miswired pair: two dimension links trade a far end", &|f| {
        let (a, b) = (dimension[0], dimension[dimension.len() - 1]);
        let (x, y) = (
            f.connections[a].dst_path.clone(),
            f.connections[b].dst_path.clone(),
        );
        assert_ne!(x, y);
        f.connections[a].dst_path = y;
        f.connections[b].dst_path = x;
    });
    reject("a dimension link on the wrong port", &|f| {
        let c = &mut f.connections[dimension[0]];
        let (head, port) = c.src_path.rsplit_once("/p").unwrap();
        let moved = format!("{head}/p{}", port.parse::<usize>().unwrap() - 1);
        c.src_path = moved;
    });
    reject("wrong cable length", &|f| {
        f.connections[dimension[0]].length_nm = Some(fabric_model::Length::from_nm(1_000_000));
    });
    reject("wrong endpoint port role", &|f| {
        f.computes[0].ports[0].direction = PortDirection::Fabric;
    });
    reject("an endpoint recorded at the wrong height", &|f| {
        f.computes[0].height_u = Some(1);
    });
    reject("an endpoint above the rack top", &|f| {
        let key = f.computes[0].path.clone();
        f.device_rack_placements.get_mut(&key).unwrap().start_u = 42;
    });
    reject("overlapping devices", &|f| {
        let key = f.computes[0].path.clone();
        let router = key.replace("/endpoint", "/router");
        f.device_rack_placements.get_mut(&router).unwrap().start_u = 41;
    });
    reject("a rack off its grid position", &|f| {
        f.racks[0].position_3d.as_mut().unwrap().x += 0.1;
    });
    reject("a rack in the wrong row", &|f| {
        f.racks[0].row = Some("DC/HALL/rows[9]/row".into());
    });
    reject("a lost logical node scope", &|f| {
        let key = f.topology_scopes.keys().next().unwrap().clone();
        f.topology_scopes.remove(&key);
    });
    reject("a missing optic", &|f| {
        f.transceivers.pop();
    });
    reject("a wrong optic", &|f| {
        f.transceivers[0].capacity_bps = 10_000_000_000;
    });
    // Wrong arity: the design against another dimension count.
    for wrong in [dims + 1, dims - 1] {
        assert!(
            !violations(good, wrong).is_empty(),
            "wrong dimension count {wrong} must be rejected"
        );
    }
}

fn check(name: &str, project: &std::path::Path, dims: u32, mutate: bool) {
    use fabric_engine::model_store::physical;
    let started = Instant::now();
    let archive = tempfile::tempdir().unwrap();
    let built = physical::build_archive(project, archive.path(), Default::default(), false)
        .unwrap_or_else(|e| panic!("native {name} must compile: {e:#}"));
    eprintln!("{name}: native build_archive {:?}", started.elapsed());
    let (_, db) = physical::open_archive(archive.path()).unwrap();
    let stored = physical::load_primary(&db).unwrap();
    let tables = stored.component_tables().unwrap();
    let fabric = stored.fabric().unwrap();
    assert_eq!(fabric.computes.len(), 1 << dims);
    assert!(
        tables
            .component_bindings
            .values()
            .flat_map(|b| b["modes"].as_object().unwrap().values())
            .all(|m| m.get("lanes").is_none_or(serde_json::Value::is_null)),
        "authored optical capacity must not invent electrical lane counts"
    );
    assert!(fabric
        .device_hardware_facts
        .values()
        .all(|f| f.configured_gpu_count.is_none() && f.capacity_bytes.is_none()));
    assert_eq!(violations(&fabric, dims), Vec::<String>::new(), "{name}");
    if mutate {
        mutations_are_rejected(&fabric, dims);
    }
    let replay = tempfile::tempdir().unwrap();
    let rebuilt =
        physical::rebuild_matching(project, replay.path(), Default::default(), &built.seal)
            .unwrap();
    assert_eq!(rebuilt, built.seal);
    let (_, reopened_db) = physical::open_archive(replay.path()).unwrap();
    let reopened_fabric = physical::load_primary(&reopened_db)
        .unwrap()
        .fabric()
        .unwrap();
    assert_eq!(
        violations(&reopened_fabric, dims),
        Vec::<String>::new(),
        "{name} reopened"
    );
}

#[test]
fn cm2_full_hypercube_satisfies_its_parameter_derived_structure() {
    check(
        "cm2",
        &root().join("examples/designs/showcase-cm-2/design.v"),
        12,
        false,
    );
}

/// Smaller authored hypercubes through the same reusable modules satisfy the same formulas.
#[test]
fn cm2_generated_populations_satisfy_their_parameter_derived_structure() {
    for dims in [1, 2, 3, 4, 7] {
        let copy = copied(dims, |_, _, _| {});
        check(
            &format!("cm2 D={dims}"),
            &copy.path().join("design.v"),
            dims,
            dims == 3,
        );
    }
}

fn copied(dims: u32, edit: impl Fn(&mut String, &mut String, &mut Value)) -> tempfile::TempDir {
    let temp = tempfile::tempdir().unwrap();
    let project = root().join("examples/designs/showcase-cm-2");
    fs::copy(project.join("design.v"), temp.path().join("design.v")).unwrap();
    let mut constraints = fs::read_to_string(project.join("constraints.tcl")).unwrap();
    let mut library = fs::read_to_string(root().join("libraries/devices/cm2_source.v")).unwrap();
    let mut spec: Value = serde_json::from_slice(
        &fs::read(root().join("specifications/configured/showcase-cm-2.json")).unwrap(),
    )
    .unwrap();
    edit(&mut constraints, &mut library, &mut spec);
    fs::write(temp.path().join("constraints.tcl"), constraints).unwrap();
    fs::create_dir(temp.path().join("lib")).unwrap();
    fs::write(temp.path().join("lib/cm2_source.v"), library).unwrap();
    fs::copy(
        root().join("libraries/topologies/hypercube_ports.v"),
        temp.path().join("lib/hypercube_ports.v"),
    )
    .unwrap();
    fs::write(
        temp.path().join("spec.json"),
        serde_json::to_vec(&spec).unwrap(),
    )
    .unwrap();
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(project.join("design.json")).unwrap()).unwrap();
    manifest["library_dirs"] = json!(["lib"]);
    manifest["specifications"] = json!(["spec.json"]);
    manifest["parameters"] = json!({"DIMENSIONS": dims});
    fs::write(
        temp.path().join("design.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    temp
}

#[test]
fn cm2_dimensions_beyond_the_authored_router_are_rejected() {
    for dims in [0, 13] {
        let copy = copied(dims, |_, _, _| {});
        let out = tempfile::tempdir().unwrap();
        let error = format!(
            "{:#}",
            fabric_engine::model_store::physical::build_archive(
                &copy.path().join("design.v"),
                out.path(),
                Default::default(),
                false,
            )
            .err()
            .expect("dimension outside the original router must reject")
        );
        assert!(
            error.contains("rt_error_cm2_dimensions_outside_authored_router"),
            "D={dims}: {error}"
        );
    }
}

/// Logical nodes cannot be silently retyped as a second physical Row.
#[test]
fn cm2_logical_node_retyped_as_nested_physical_row_rejects() {
    let copy = copied(2, |_, _, spec| {
        let node = spec["components"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|c| c["id"] == "configured.cm2.node.v1")
            .unwrap();
        node["kind"] = json!("row");
        node.as_object_mut().unwrap().remove("topology_scope");
    });
    let out = tempfile::tempdir().unwrap();
    let error = format!(
        "{:#}",
        fabric_engine::model_store::physical::build_archive(
            &copy.path().join("design.v"),
            out.path(),
            Default::default(),
            false,
        )
        .err()
        .expect("row nested in a row must reject")
    );
    assert!(
        error.contains("facility scope DC/HALL/rows[0]/row/nodes[0]/node has incompatible parent DC/HALL/rows[0]/row"),
        "{error}"
    );
}

/// Restoring the original endpoint base (U42 for a 2U device in a 42U rack) rejects natively;
/// the native placement is the top two units (U41-U42).
///
/// The contradiction is between authored facts: 42U racks and a 2U endpoint cannot hold an
/// endpoint whose base is U42.
#[test]
fn cm2_original_endpoint_overflow_rejects_natively() {
    let (capacity, endpoint_height) = (42u32, 2u32);
    let control = copied(2, |_, _, _| {});
    let control_out = tempfile::tempdir().unwrap();
    fabric_engine::model_store::physical::build_archive(
        &control.path().join("design.v"),
        control_out.path(),
        Default::default(),
        false,
    )
    .unwrap();
    let (_, db) = fabric_engine::model_store::physical::open_archive(control_out.path()).unwrap();
    let fabric = fabric_engine::model_store::physical::load_primary(&db)
        .unwrap()
        .fabric()
        .unwrap();
    let endpoint = &fabric.computes[0];
    assert_eq!(endpoint.height_u, Some(endpoint_height));
    let placed = &fabric.device_rack_placements[&endpoint.path];
    assert_eq!(
        placed.start_u + placed.height_u - 1,
        capacity,
        "the endpoint takes the rack's top units"
    );
    let copy = copied(2, |constraints, _, _| {
        let line = "set_property RT_RACK_U 41 [get_cells endpoint]";
        assert_eq!(constraints.matches(line).count(), 1);
        *constraints = constraints.replace(line, "set_property RT_RACK_U 42 [get_cells endpoint]");
    });
    let out = tempfile::tempdir().unwrap();
    let error = format!(
        "{:#}",
        fabric_engine::model_store::physical::build_archive(
            &copy.path().join("design.v"),
            out.path(),
            Default::default(),
            false,
        )
        .err()
        .expect("an endpoint above the rack top must reject")
    );
    assert!(
        error.contains("rack/endpoint occupies U42..U43, exceeding")
            && error.contains("capacity 42"),
        "{error}"
    );
    eprintln!("original endpoint slot rejection: {error}");
}
