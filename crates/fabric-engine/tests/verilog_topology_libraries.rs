#![cfg(feature = "verilog")]
//! Independent native endpoint oracles for authored reusable topology modules.
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
};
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
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&root.join("libraries"), &dir.path().join("libraries"));
    copy_tree(
        &root.join("specifications"),
        &dir.path().join("specifications"),
    );
    fs::write(dir.path().join("design.v"), source).unwrap();
    fs::write(dir.path().join("design.json"),r#"{"format":"computwin.design.v1","top":"design","sources":["design.v"],"library_dirs":["libraries/devices","libraries/topologies"],"specifications":["specifications/illustrative.json"]}"#).unwrap();
    dir
}
struct TopologyModel {
    fabric: fabric_model::FabricDef,
}

fn compile_entry(entry: &Path) -> anyhow::Result<TopologyModel> {
    use fabric_engine::model_store::physical;
    use fabric_model::optical::ConstraintMode;
    let archive = tempfile::tempdir()?;
    match physical::build_archive(entry, archive.path(), ConstraintMode::Strict, false) {
        Ok(_) => {
            let (_, db) = physical::open_archive(archive.path())?;
            let stored = physical::load_primary(&db)?;
            Ok(TopologyModel {
                fabric: stored.fabric()?,
            })
        }
        Err(err) => {
            if let Some(failed) = err.downcast_ref::<physical::FailedChecks>() {
                let only_graph_or_empty = failed
                    .violations
                    .iter()
                    .all(|v| v.invariant == "E7:NonEmptyOutput")
                    && failed
                        .checks
                        .report
                        .checks()
                        .iter()
                        .filter(|r| {
                            !r.passed && r.severity == fabric_validate::CheckSeverity::Error
                        })
                        .all(|r| {
                            matches!(
                                r.check_name(),
                                "E7:NonEmptyOutput"
                                    | "graph.full_mesh_reachability"
                                    | "graph.fabric_only_reachability"
                                    | "graph.no_partitions"
                            )
                        });
                if only_graph_or_empty {
                    let project = fabric_verilog::project::Project::load(entry)?;
                    let (registry, _) = fabric_engine::verilog::read_specifications(&project)?;
                    let mut frontend = fabric_verilog::elaborate::Elaborator::default();
                    frontend.omit_index_copies = true;
                    let mut design = frontend.elaborate_blocks(&project, &Default::default())?;
                    design.order_term_cells()?;
                    let authored = fabric_engine::build::scoped::evaluate(&project, &design)?;
                    let cx = fabric_engine::build::BuildCx::for_compilation(&design, &registry)?
                        .with_scoped(&authored);
                    let model = fabric_engine::build::term_build::portable_cells(
                        &project.root,
                        fabric_engine::build::term_lower(&cx)?,
                    )?;
                    let mut stored = fabric_engine::model_store::StoredModel::new(model)?;
                    stored.bindings = fabric_engine::build::term_build::term_bindings(&cx)?;
                    let rel = fabric_engine::build::term_build::relative_evidence(
                        &project.root,
                        &design.evidence,
                    )?;
                    stored.sources =
                        fabric_engine::build::term_build::sources(&project, &design.evidence, &rel);
                    return Ok(TopologyModel {
                        fabric: stored.fabric()?,
                    });
                }
            }
            Err(err)
        }
    }
}

fn compile(source: &str) -> anyhow::Result<TopologyModel> {
    let dir = project(source);
    compile_entry(&dir.path().join("design.v"))
}
fn pair(a: String, b: String) -> (String, String) {
    if a < b {
        (a, b)
    } else {
        (b, a)
    }
}
fn endpoints(model: &TopologyModel) -> BTreeSet<(String, String)> {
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

    let set = model
        .fabric
        .connections
        .iter()
        .map(|c| pair(c.src_path.clone(), c.dst_path.clone()))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        set.len(),
        model.fabric.connections.len(),
        "duplicate cable endpoint pair"
    );
    set
}
fn mesh_source(x: usize, y: usize, torus: bool) -> String {
    format!(
        r#"
module design;
 wire [{}:0] attachments;
 genvar r;
 generate for(r=0;r<{};r=r+1) begin: routers
   wire [15:0] p;
   rt_leaf16 router(.p(p));
   assign attachments[r*4+:4]=p[3:0];
 end endgenerate
 {} #(.X({x}),.Y({y}),.LENGTH_MM(2000)) topology(.ports(attachments));
endmodule
"#,
        x * y * 4 - 1,
        x * y,
        if torus {
            "rt_torus_links"
        } else {
            "rt_mesh_links"
        }
    )
}
fn grid_oracle(x: usize, y: usize, wrap: bool, prefix: &str) -> BTreeSet<(String, String)> {
    let mut expected = BTreeSet::new();
    for row in 0..y {
        for col in 0..x {
            let r = row * x + col;
            if col + 1 < x || wrap {
                expected.insert(pair(
                    format!("{prefix}routers[{r}]/router/p0"),
                    format!("{prefix}routers[{}]/router/p1", row * x + (col + 1) % x),
                ));
            }
            if row + 1 < y || wrap {
                expected.insert(pair(
                    format!("{prefix}routers[{r}]/router/p2"),
                    format!("{prefix}routers[{}]/router/p3", ((row + 1) % y) * x + col),
                ));
            }
        }
    }
    expected
}
#[test]
fn mesh_and_torus_use_exact_grid_endpoints_for_boundaries_and_rectangles() {
    for (x, y, wrap) in [
        (1, 1, false),
        (1, 3, false),
        (3, 2, false),
        (2, 2, true),
        (3, 2, true),
    ] {
        let model = compile(&mesh_source(x, y, wrap))
            .unwrap_or_else(|e| panic!("grid {x}x{y} wrap={wrap}: {e:#}"));
        assert_eq!(model.fabric.switches.len(), x * y);
        assert_eq!(endpoints(&model), grid_oracle(x, y, wrap, ""));
        assert!(model
            .fabric
            .connections
            .iter()
            .all(|c| c.length_nm.unwrap().nm() == 2000000000 && c.positions == 2));
    }
}
fn clos_source(k: usize, pods: usize) -> String {
    let h = k / 2;
    format!(
        r#"
module design;
 wire [{n}:0] edge_up, agg_down, agg_up, core_down;
 genvar p,e,a,c;
 generate
  for(p=0;p<{pods};p=p+1) begin: pods
   for(e=0;e<{h};e=e+1) begin: edges
    wire [15:0] pin;
    rt_leaf16 edge(.p(pin));
    assign edge_up[(p*{h}+e)*{h}+:{h}]=pin[8+:{h}];
   end
   for(a=0;a<{h};a=a+1) begin: aggregators
    wire [15:0] pin;
    rt_spine16 aggregation(.p(pin));
    assign agg_down[(p*{h}+a)*{h}+:{h}]=pin[0+:{h}];
    assign agg_up[(p*{h}+a)*{h}+:{h}]=pin[8+:{h}];
   end
  end
  for(c=0;c<{cores};c=c+1) begin: cores
   wire [15:0] pin;
   rt_spine16 core(.p(pin));
   assign core_down[c*{pods}+:{pods}]=pin[0+:{pods}];
  end
 endgenerate
 rt_clos_links #(.K({k}),.PODS({pods}),.LOCAL_LENGTH_MM(2000),.FABRIC_LENGTH_MM(8000))
  topology(.edge_up(edge_up),.agg_down(agg_down),.agg_up(agg_up),.core_down(core_down));
endmodule
"#,
        n = pods * h * h - 1,
        cores = h * h
    )
}
fn clos_oracle(k: usize, pods: usize) -> BTreeSet<(String, String)> {
    let h = k / 2;
    let mut result = BTreeSet::new();
    for p in 0..pods {
        for e in 0..h {
            for a in 0..h {
                result.insert(pair(
                    format!("pods[{p}]/edges[{e}]/edge/p{}", 8 + a),
                    format!("pods[{p}]/aggregators[{a}]/aggregation/p{e}"),
                ));
            }
        }
        for a in 0..h {
            for c in 0..h {
                result.insert(pair(
                    format!("pods[{p}]/aggregators[{a}]/aggregation/p{}", 8 + c),
                    format!("cores[{}]/core/p{p}", a * h + c),
                ));
            }
        }
    }
    result
}
#[test]
fn clos_exact_wiring_handles_partial_pods_and_multiple_radices() {
    for (k, pods) in [(2, 1), (4, 2), (4, 3), (4, 4), (6, 3)] {
        let model = compile(&clos_source(k, pods))
            .unwrap_or_else(|e| panic!("Clos K={k} PODS={pods}: {e:#}"));
        let h = k / 2;
        assert_eq!(model.fabric.switches.len(), 2 * pods * h + h * h);
        assert_eq!(endpoints(&model), clos_oracle(k, pods));
        assert_eq!(
            model
                .fabric
                .connections
                .iter()
                .filter(|c| c.length_nm.unwrap().nm() == 2000000000)
                .count(),
            pods * h * h
        );
        assert_eq!(
            model
                .fabric
                .connections
                .iter()
                .filter(|c| c.length_nm.unwrap().nm() == 8000000000)
                .count(),
            pods * h * h
        );
    }
}

#[test]
fn shipped_topology_projects_match_native_endpoint_oracles() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    for (name, expected) in [
        ("mesh", grid_oracle(3, 2, false, "")),
        ("torus", grid_oracle(3, 2, true, "")),
        ("clos", clos_oracle(4, 3)),
    ] {
        let entry = root.join(format!("examples/designs/{name}/design.v"));
        assert!(entry.is_file(), "missing runnable {name} project");
        let model = compile_entry(&entry).unwrap_or_else(|error| panic!("{name}: {error:#}"));
        assert_eq!(endpoints(&model), expected, "{name}");
    }
}
#[test]
fn distinct_grid_specializations_keep_independent_physical_planes() {
    let a = mesh_source(3, 2, false).replace("module design;", "module plane_a;");
    let b = mesh_source(2, 2, true).replace("module design;", "module plane_b;");
    let model = compile(&format!(
        "{a}\n{b}\nmodule design; plane_a a(); plane_b b(); endmodule"
    ))
    .unwrap();
    let mut expected = grid_oracle(3, 2, false, "a/");
    expected.extend(grid_oracle(2, 2, true, "b/"));
    assert_eq!(endpoints(&model), expected);
    assert_eq!(model.fabric.switches.len(), 10);
}

#[test]
fn leaf_spine_parallel_links_bind_distinct_asymmetric_device_ports() {
    let model = compile(
        r#"
module design;
 wire [3:0] leaf_up, spine_down;
 genvar s;
 wire [15:0] leaf_p;
 rt_leaf16 leaf(.p(leaf_p));
 // Deliberately reverse the leaf's physical port order.
 assign leaf_up={leaf_p[8],leaf_p[9],leaf_p[10],leaf_p[11]};
 generate for(s=0;s<2;s=s+1) begin: spines
  wire [15:0] p;
  rt_spine16 spine(.p(p));
  assign spine_down[s*2+:2]=p[2+:2];
 end endgenerate
 rt_leaf_spine_links #(.LEAVES(1),.SPINES(2),.LINKS_PER_PAIR(2),.LENGTH_MM(3000))
  topology(.leaf_ports(leaf_up),.spine_ports(spine_down));
endmodule
"#,
    )
    .unwrap();
    let expected = [(11, 0, 2), (10, 0, 3), (9, 1, 2), (8, 1, 3)]
        .into_iter()
        .map(|(l, s, p)| pair(format!("leaf/p{l}"), format!("spines[{s}]/spine/p{p}")))
        .collect();
    assert_eq!(endpoints(&model), expected);
    assert!(model
        .fabric
        .connections
        .iter()
        .all(|c| c.length_nm.unwrap().nm() == 3000000000));
}

#[test]
fn invalid_topology_dimensions_fail_instead_of_silently_dropping_links() {
    for (module, params, diagnostic) in [
        (
            "rt_mesh_links",
            ".X(0),.Y(2),.LENGTH_MM(2000)",
            "rt_error_invalid_grid_dimensions_or_length",
        ),
        (
            "rt_mesh_links",
            ".X(2),.Y(2),.LENGTH_MM(0)",
            "rt_error_invalid_grid_dimensions_or_length",
        ),
        (
            "rt_torus_links",
            ".X(1),.Y(3),.LENGTH_MM(2000)",
            "rt_error_invalid_grid_dimensions_or_length",
        ),
        (
            "rt_grid_links",
            ".X(2),.Y(2),.WRAP(2),.LENGTH_MM(2000)",
            "rt_error_invalid_grid_dimensions_or_length",
        ),
        (
            "rt_clos_links",
            ".K(3),.PODS(2),.LOCAL_LENGTH_MM(2000),.FABRIC_LENGTH_MM(8000)",
            "rt_error_invalid_clos_dimensions_or_length",
        ),
        (
            "rt_clos_links",
            ".K(4),.PODS(5),.LOCAL_LENGTH_MM(2000),.FABRIC_LENGTH_MM(8000)",
            "rt_error_invalid_clos_dimensions_or_length",
        ),
        (
            "rt_clos_links",
            ".K(4),.PODS(0),.LOCAL_LENGTH_MM(2000),.FABRIC_LENGTH_MM(8000)",
            "rt_error_invalid_clos_dimensions_or_length",
        ),
        (
            "rt_clos_links",
            ".K(4),.H(3),.PODS(2),.LOCAL_LENGTH_MM(2000),.FABRIC_LENGTH_MM(8000)",
            "rt_error_invalid_clos_dimensions_or_length",
        ),
    ] {
        let source = format!("module design; {module} #({params}) topology(); endmodule");
        let error = compile(&source)
            .err()
            .expect("invalid dimensions must fail");
        assert!(
            format!("{error:#}").contains(diagnostic),
            "{module} {params}: {error:#}"
        );
    }
}
