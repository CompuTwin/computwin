#![cfg(all(feature = "verilog", feature = "graph-lowering"))]
//! Independent native endpoint oracles for reusable Dragonfly and local attachment modules.
use fabric_engine::model_store::physical;
use fabric_model::{optical::ConstraintMode, FabricDef};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}
fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let e = entry.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &target)
        } else {
            fs::copy(e.path(), target).unwrap();
        }
    }
}
fn project(source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&root().join("libraries"), &dir.path().join("libraries"));
    copy_tree(
        &root().join("specifications"),
        &dir.path().join("specifications"),
    );
    fs::write(dir.path().join("design.v"), source).unwrap();
    fs::write(dir.path().join("design.json"),r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"library_dirs":["libraries/devices","libraries/topologies"],"specifications":["specifications/illustrative.json"]}"#).unwrap();
    dir
}
struct DragonflyModel {
    fabric: FabricDef,
}

fn build_entry(entry: &Path) -> anyhow::Result<DragonflyModel> {
    let archive = tempfile::tempdir()?;
    physical::build_archive_with(
        entry,
        archive.path(),
        ConstraintMode::Strict,
        false,
        physical::ArchiveHooks {
            allow_failed_graph_checks: true,
            ..Default::default()
        },
    )?;
    let (_, db) = physical::open_archive(archive.path())?;
    let stored = physical::load_primary(&db)?;
    Ok(DragonflyModel {
        fabric: stored.fabric()?,
    })
}

fn compile(source: &str) -> anyhow::Result<DragonflyModel> {
    let dir = project(source);
    build_entry(&dir.path().join("design.v"))
}
fn pair(a: String, b: String) -> (String, String) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}
fn endpoints(model: &DragonflyModel) -> BTreeSet<(String, String)> {
    let view =
        fabric_engine::materialization::materialize(&model.fabric, Default::default()).unwrap();
    assert_eq!(view.cables.len(), model.fabric.connections.len());
    assert_eq!(view.connectors.len(), view.cables.len() * 2);
    assert_eq!(view.strands.len(), view.cables.len() * 2);
    for cable in &view.cables {
        let connection = model
            .fabric
            .connections
            .iter()
            .find(|connection| connection.cable_name.as_deref() == Some(cable.id.as_str()))
            .expect("materialized physical cable must retain its authored identity");
        assert_eq!(cable.length_m, Some(connection.length_nm.unwrap().meters()));
        assert_eq!(cable.strand_count, connection.positions);
        let ends = [&cable.connector_a, &cable.connector_b].map(|id| {
            let connector = view
                .connectors
                .iter()
                .find(|connector| &connector.id == id)
                .unwrap();
            assert!(
                connector.position.is_none(),
                "unspecified geometry remains unknown"
            );
            connector
                .bind_port
                .clone()
                .expect("real physical connector binds its endpoint")
        });
        assert_eq!(
            pair(ends[0].clone(), ends[1].clone()),
            pair(connection.src_path.clone(), connection.dst_path.clone())
        );
    }

    let result = model
        .fabric
        .connections
        .iter()
        .map(|c| pair(c.src_path.clone(), c.dst_path.clone()))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        result.len(),
        model.fabric.connections.len(),
        "physical cable pair must be unique"
    );
    result
}
fn source(groups: usize, routers: usize, links: usize, global_ports: usize) -> String {
    let network = routers - 1 + global_ports;
    format!(
        r#"
module design;
 wire [{width}:0] network;
 genvar g,r;
 generate for(g=0;g<{groups};g=g+1) begin: groups
  for(r=0;r<{routers};r=r+1) begin: routers
   wire [15:0] p;
   rt_leaf16 router(.p(p));
   assign network[(g*{routers}+r)*{network}+:{network}]=p[0+:{network}];
  end
 end endgenerate
 rt_dragonfly_links #(.GROUPS({groups}),.ROUTERS({routers}),.LINKS_PER_PAIR({links}),
  .GLOBAL_PORTS_PER_ROUTER({global_ports}),.PORTS_PER_ROUTER({network}),
  .LOCAL_LENGTH_MM(2000),.GLOBAL_LENGTH_MM(10000)) topology(.ports(network));
endmodule
"#,
        width = groups * routers * network - 1
    )
}
// Build physical port assignments by consuming each router's next free global
// slot, independently of the HDL's constant-function prefix calculation.
fn oracle(groups: usize, routers: usize, links: usize, prefix: &str) -> BTreeSet<(String, String)> {
    let mut result = BTreeSet::new();
    let port = |g, r, p| format!("{prefix}groups[{g}]/routers[{r}]/router/p{p}");
    for g in 0..groups {
        for a in 0..routers {
            for b in a + 1..routers {
                result.insert(pair(port(g, a, b - 1), port(g, b, a)));
            }
        }
    }
    let mut used = BTreeMap::new();
    for a in 0..groups {
        for b in a + 1..groups {
            for l in 0..links {
                let r = ((a + b) * links + l) % routers;
                let ap = used.entry((a, r)).or_insert(routers - 1);
                let ap_value = *ap;
                *ap += 1;
                let bp = used.entry((b, r)).or_insert(routers - 1);
                let bp_value = *bp;
                *bp += 1;
                result.insert(pair(port(a, r, ap_value), port(b, r, bp_value)));
            }
        }
    }
    result
}
#[test]
fn dragonfly_matches_exact_local_and_global_ports_for_uneven_groups_and_parallel_links() {
    for (g, a, l, h) in [
        (2, 1, 1, 1),
        (4, 4, 1, 1),
        (5, 3, 1, 2),
        (4, 3, 2, 3),
        (3, 2, 2, 2),
    ] {
        let model = compile(&source(g, a, l, h))
            .unwrap_or_else(|e| panic!("G={g} A={a} L={l} H={h}: {e:#}"));
        assert_eq!(model.fabric.switches.len(), g * a);
        assert_eq!(endpoints(&model), oracle(g, a, l, ""));
        assert_eq!(
            model
                .fabric
                .connections
                .iter()
                .filter(|c| c.length_nm.unwrap().nm() == 2000000000)
                .count(),
            g * a * (a - 1) / 2
        );
        assert_eq!(
            model
                .fabric
                .connections
                .iter()
                .filter(|c| c.length_nm.unwrap().nm() == 10000000000)
                .count(),
            g * (g - 1) * l / 2
        );
    }
}

fn local_source(nodes: usize, endpoints: usize, nics: usize, ports: usize) -> String {
    format!(
        r#"
(* blackbox, rt_spec="test.multinic.v1" *)
module multi_server(inout wire [{nic_last}:0] uplink); endmodule
module design;
 wire [{node_last}:0] router_ports;
 wire [{end_last}:0] endpoint_ports;
 genvar r,e;
 generate
 for(r=0;r<{nodes};r=r+1) begin: routers
  wire [15:0] p;
  rt_leaf16 router(.p(p));
  assign router_ports[r*{ports}+:{ports}]=p[0+:{ports}];
 end
 for(e=0;e<{endpoints};e=e+1) begin: endpoints
  multi_server server(.uplink(endpoint_ports[e*{nics}+:{nics}]));
 end
 endgenerate
 rt_local_endpoint_links #(.NODES({nodes}),.ENDPOINTS({endpoints}),.NICS_PER_ENDPOINT({nics}),
  .PORTS_PER_NODE({ports}),.LENGTH_MM(2000)) attachment(.endpoint_ports(endpoint_ports),.node_ports(router_ports));
endmodule
"#,
        nic_last = nics - 1,
        node_last = nodes * ports - 1,
        end_last = endpoints * nics - 1
    )
}
fn compile_local(
    nodes: usize,
    endpoints: usize,
    nics: usize,
    ports: usize,
) -> anyhow::Result<DragonflyModel> {
    let dir = project(&local_source(nodes, endpoints, nics, ports));
    let file = dir.path().join("specifications/illustrative.json");
    let mut registry: serde_json::Value =
        serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let mut computer = registry["components"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "illustrative.server.v1")
        .unwrap()
        .clone();
    computer["id"] = serde_json::json!("test.multinic.v1");
    computer["interfaces"]["uplink"]["binding"]["terminals"] =
        serde_json::json!((0..nics).map(|n| format!("nic{n}")).collect::<Vec<_>>());
    computer["terminals"]=serde_json::json!((0..nics).map(|n|serde_json::json!({"id":format!("nic{n}"),"modes":["eth100"],"logical_index":n,"connector":"LcDuplex"})).collect::<Vec<_>>());
    registry["components"]
        .as_array_mut()
        .unwrap()
        .push(computer);
    fs::write(file, serde_json::to_vec(&registry).unwrap()).unwrap();
    build_entry(&dir.path().join("design.v"))
}
#[test]
fn local_endpoint_attachment_preserves_whole_computer_ownership_and_exact_capacity() {
    for (nodes, computers, nics, ports) in [
        (4, 1, 4, 4),
        (4, 1, 4, 5),
        (4, 4, 1, 1),
        (4, 5, 2, 4),
        (4, 9, 1, 3),
    ] {
        let model = compile_local(nodes, computers, nics, ports)
            .unwrap_or_else(|e| panic!("N={nodes} E={computers} NICs={nics} P={ports}: {e:#}"));
        assert_eq!(model.fabric.computes.len(), computers);
        let expected = (0..computers)
            .flat_map(|e| {
                (0..nics).map(move |n| {
                    pair(
                        format!("endpoints[{e}]/server/nic{n}"),
                        format!("routers[{}]/router/p{}", e % nodes, (e / nodes) * nics + n),
                    )
                })
            })
            .collect();
        assert_eq!(endpoints(&model), expected);
    }
}

#[test]
fn per_router_capacity_rejects_aggregate_pass_local_fail_cases() {
    // Three groups of two routers have two global links per group. A one-port
    // budget per router passes aggregate capacity, but group 1/router 1 needs 2.
    let error = compile(&source(3, 2, 1, 1))
        .err()
        .expect("overloaded global router must fail");
    assert!(
        format!("{error:#}").contains("rt_error_dragonfly_router_global_capacity"),
        "{error:#}"
    );
    let model = compile(&source(3, 2, 1, 2)).unwrap();
    assert_eq!(endpoints(&model), oracle(3, 2, 1, ""));
    // RT-ARCH-118: four routers have four total free ports, but the sole
    // four-NIC computer is owned by router 0 and cannot borrow the others'.
    let error = compile_local(4, 1, 4, 1)
        .err()
        .expect("local endpoint router must fit all NICs");
    assert!(
        format!("{error:#}").contains("rt_error_local_endpoint_router_capacity"),
        "{error:#}"
    );
}

#[test]
fn dragonfly_specializations_do_not_join_independent_planes() {
    let a = source(4, 4, 1, 1).replace("module design;", "module plane_a;");
    let b = source(3, 2, 2, 2).replace("module design;", "module plane_b;");
    let model = compile(&format!(
        "{a}\n{b}\nmodule design; plane_a a(); plane_b b(); endmodule"
    ))
    .unwrap();
    let mut expected = oracle(4, 4, 1, "a/");
    expected.extend(oracle(3, 2, 2, "b/"));
    assert_eq!(endpoints(&model), expected);
    assert_eq!(model.fabric.switches.len(), 22);
}

#[test]
fn invalid_dragonfly_dimensions_and_local_attachment_parameters_fail_explicitly() {
    for(params,diagnostic)in[
  (".GROUPS(1),.ROUTERS(2),.LINKS_PER_PAIR(1),.GLOBAL_PORTS_PER_ROUTER(1),.PORTS_PER_ROUTER(2),.LOCAL_LENGTH_MM(2000),.GLOBAL_LENGTH_MM(10000)","rt_error_invalid_dragonfly_dimensions_ports_or_length"),
  (".GROUPS(3),.ROUTERS(2),.LINKS_PER_PAIR(3),.GLOBAL_PORTS_PER_ROUTER(3),.PORTS_PER_ROUTER(4),.LOCAL_LENGTH_MM(2000),.GLOBAL_LENGTH_MM(10000)","rt_error_invalid_dragonfly_dimensions_ports_or_length"),
  (".GROUPS(3),.ROUTERS(2),.LINKS_PER_PAIR(1),.GLOBAL_PORTS_PER_ROUTER(2),.PORTS_PER_ROUTER(2),.LOCAL_LENGTH_MM(2000),.GLOBAL_LENGTH_MM(10000)","rt_error_invalid_dragonfly_dimensions_ports_or_length"),
  (".GROUPS(3),.ROUTERS(2),.LINKS_PER_PAIR(1),.GLOBAL_PORTS_PER_ROUTER(2),.PORTS_PER_ROUTER(3),.LOCAL_LENGTH_MM(2000),.GLOBAL_LENGTH_MM(0)","rt_error_invalid_dragonfly_dimensions_ports_or_length"),
 ]{
  let source=format!("module design; rt_dragonfly_links #({params}) topology(); endmodule");
  let error=compile(&source).err().expect("invalid Dragonfly must fail");
  assert!(format!("{error:#}").contains(diagnostic),"{params}: {error:#}");
 }
    for params in [
        ".NODES(0),.ENDPOINTS(1),.NICS_PER_ENDPOINT(1),.PORTS_PER_NODE(1),.LENGTH_MM(2000)",
        ".NODES(1),.ENDPOINTS(0),.NICS_PER_ENDPOINT(1),.PORTS_PER_NODE(1),.LENGTH_MM(2000)",
        ".NODES(1),.ENDPOINTS(1),.NICS_PER_ENDPOINT(0),.PORTS_PER_NODE(1),.LENGTH_MM(2000)",
    ] {
        let source =
            format!("module design; rt_local_endpoint_links #({params}) attachment(); endmodule");
        let error = compile(&source)
            .err()
            .expect("invalid local endpoint attachment must fail");
        assert!(
            format!("{error:#}").contains("rt_error_invalid_local_endpoint_dimensions_or_length"),
            "{params}: {error:#}"
        );
    }
}

#[test]
fn shipped_dragonfly_has_exact_connections_and_graph_cable_identity() {
    use fabric_graph::EdgeSink;
    let entry = root().join("examples/designs/dragonfly/design.v");
    assert!(entry.is_file(), "missing runnable Dragonfly project");
    let model = build_entry(&entry).unwrap();
    assert_eq!(model.fabric.switches.len(), 16);
    assert_eq!(model.fabric.computes.len(), 128);
    let mut expected = oracle(4, 4, 1, "");
    for g in 0..4 {
        for e in 0..32 {
            expected.insert(pair(
                format!("groups[{g}]/endpoints[{e}]/server/nic0"),
                format!("groups[{g}]/routers[{}]/router/p{}", e % 4, 4 + e / 4),
            ));
        }
    }
    assert_eq!(endpoints(&model), expected);
    assert_eq!(model.fabric.connections.len(), 158);
    let output = tempfile::tempdir().unwrap();
    let fabric = &model.fabric;
    let count = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        output.path(),
        fabric_graph::TopologyMetadata {
            name: model.fabric.name.clone(),
            num_vertices: count.num_vertices,
            estimated_edges: count.num_edges,
        },
        count.num_cables,
    )
    .unwrap();
    fabric_engine::lower_fabric_to_graph(
        fabric,
        fabric_graph::ReachabilityScopeContract::Global,
        &mut builder,
    )
    .unwrap();
    builder.finish().unwrap();
    let graph = fabric_graph::FabricGraph::open(output.path()).unwrap();
    for connection in &model.fabric.connections {
        let name = connection.cable_name.as_deref().unwrap();
        let id = graph
            .cable_id_by_name(name)
            .unwrap_or_else(|e| panic!("lost authored cable {name}: {e}"));
        let edges = graph
            .edges()
            .filter(|edge| edge.cable_id() == Some(id))
            .collect::<Vec<_>>();
        assert_eq!(edges.len(), usize::from(connection.positions));
        for edge in edges {
            let (a, b) = edge.endpoints().unwrap();
            assert_eq!(
                pair(a.path().to_owned(), b.path().to_owned()),
                pair(connection.src_path.clone(), connection.dst_path.clone())
            );
            assert_eq!(edge.length_nm(), Some(connection.length_nm.unwrap().nm()));
        }
    }
}
