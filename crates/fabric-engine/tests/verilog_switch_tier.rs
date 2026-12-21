#![cfg(feature = "verilog")]
//! RT-ARCH-744: a switch's tier is the specification's `switch_tier` unless the Tcl property
//! `RT_SWITCH_TIER` sets it on one instance. Every reader of the tier (the model's switch rows,
//! the tier table, the graph lowering, the checks) sees the effective tier. One specification
//! (`illustrative.leaf16.v1`, tier `leaf`) is used for two instances with two tiers.
use fabric_engine::build::uncomposed::is_uncomposed;
use fabric_engine::model_store::{physical, StoredModel};
use fabric_graph::EdgeSink;
use fabric_model::optical::ConstraintMode;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A design in a temporary directory over the illustrative devices library and specifications.
fn project(hdl: &str, tcl: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("design.v"), hdl).unwrap();
    std::fs::write(dir.path().join("constraints.tcl"), tcl).unwrap();
    std::fs::create_dir(dir.path().join("lib")).unwrap();
    for (from, to) in [
        ("libraries/devices/fabric.v", "lib/fabric.v"),
        ("libraries/topologies/leaf_spine.v", "lib/leaf_spine.v"),
        ("specifications/illustrative.json", "illustrative.json"),
    ] {
        std::fs::copy(repo().join(from), dir.path().join(to)).unwrap();
    }
    let manifest = serde_json::json!({
        "format": "computwin.design.v1", "top": "design", "sources": ["design.v"],
        "library_dirs": ["lib"],
        "specifications": ["illustrative.json"],
        "constraints": ["constraints.tcl"], "parameters": {}, "parameter_domains": {},
        "objectives": []
    });
    std::fs::write(dir.path().join("design.json"), manifest.to_string()).unwrap();
    let entry = dir.path().join("design.v");
    (dir, entry)
}

fn build_reopened(entry: &Path) -> anyhow::Result<(physical::BuiltArchive, StoredModel)> {
    let out = tempfile::tempdir()?;
    let built = physical::build_archive(entry, out.path(), ConstraintMode::Strict, false)?;
    let (_, db) = physical::open_archive(out.path())?;
    let stored = physical::load_primary(&db)?;
    Ok((built, stored))
}

/// Two leaves of one specification and a spine, joined as in `minimal-leaf-spine`.
const TWO_LEAVES: &str = r#"
module design;
    wire [15:0] leaf0, leaf1, spine_ports;
    rt_leaf16 leaf_a(.p(leaf0));
    rt_leaf16 leaf_b(.p(leaf1));
    rt_spine16 spine(.p(spine_ports));
    rt_leaf_spine_links #(.LEAVES(2),.SPINES(1),.LINKS_PER_PAIR(4),.LENGTH_MM(8000)) fabric(
        .leaf_ports({leaf1[11:8],leaf0[11:8]}),.spine_ports(spine_ports[7:0]));
endmodule
"#;

type Rows = Vec<(String, String)>;

/// The switch rows and tier table of the normalized build.
fn tiers_of(entry: &Path) -> anyhow::Result<(Rows, Vec<String>)> {
    let (_, stored) = build_reopened(entry)?;
    let fabric = fabric_engine::build::expand::expand_rows(&stored.model)?;
    Ok((rows(&fabric), table(&fabric)))
}

fn rows(fabric: &fabric_model::FabricDef) -> Rows {
    let mut rows: Rows = fabric
        .switches
        .iter()
        .map(|s| (s.path.clone(), s.tier.clone()))
        .collect();
    rows.sort();
    rows
}

fn table(fabric: &fabric_model::FabricDef) -> Vec<String> {
    fabric.switch_tiers.iter().map(|t| t.name.clone()).collect()
}

fn pair(path: &str, tier: &str) -> (String, String) {
    (path.to_owned(), tier.to_owned())
}

fn error_of(hdl: &str, tcl: &str) -> String {
    let (_dir, entry) = project(hdl, tcl);
    let out = tempfile::tempdir().unwrap();
    match physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false) {
        Ok(_) => panic!("the design must be rejected"),
        Err(error) => format!("{error:#}"),
    }
}

/// Without the property every instance has the specification's tier.
#[test]
fn the_specification_tier_is_the_default() {
    let (_dir, entry) = project(TWO_LEAVES, "");
    let (rows, table) = tiers_of(&entry).unwrap();
    assert_eq!(
        rows,
        vec![
            pair("leaf_a", "leaf"),
            pair("leaf_b", "leaf"),
            pair("spine", "spine")
        ]
    );
    assert_eq!(table, ["leaf", "spine"]);
}

/// One specification, two instances, two tiers: the rows, the tier table and the graph lowering
/// agree.
#[test]
fn one_specification_two_instances_two_tiers() {
    let (_dir, entry) = project(
        TWO_LEAVES,
        "set_property RT_SWITCH_TIER core [get_cells {leaf_b}]\n",
    );
    let (_, stored) = build_reopened(&entry).unwrap();
    let fabric = stored.flat_view().unwrap().fabric;
    assert_eq!(
        rows(&fabric),
        vec![
            pair("leaf_a", "leaf"),
            pair("leaf_b", "core"),
            pair("spine", "spine")
        ]
    );
    assert_eq!(table(&fabric), ["leaf", "spine", "core"]);
    // The graph lowering reads the same tier per switch.
    let (names, seen) = graph_tiers(&fabric);
    assert_eq!(names, ["leaf", "spine", "core"]);
    assert_eq!(seen["leaf_a"], "leaf");
    assert_eq!(seen["leaf_b"], "core");
}

/// The tier table and the tier of each switch as the lowered graph holds them.
fn graph_tiers(
    fabric: &fabric_model::FabricDef,
) -> (Vec<String>, std::collections::BTreeMap<String, String>) {
    let dir = tempfile::TempDir::new().unwrap();
    let cardinality = fabric_engine::graph_lowering_cardinality(fabric).unwrap();
    let mut builder = fabric_graph::GraphBuilder::new_with_exact_lowering_capacity(
        dir.path(),
        fabric_graph::TopologyMetadata {
            name: fabric.name.clone(),
            num_vertices: cardinality.num_vertices,
            estimated_edges: cardinality.num_edges,
        },
        cardinality.num_cables,
    )
    .unwrap();
    let scope = fabric_engine::native_reachability_scope_contract(fabric).unwrap();
    fabric_engine::lower_fabric_to_graph(fabric, scope, &mut builder).unwrap();
    builder.finish().unwrap();
    let graph = fabric_graph::FabricGraph::open(dir.path()).unwrap();
    let names: Vec<String> = graph
        .switch_tiers()
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    let mut seen = std::collections::BTreeMap::new();
    for vertex in graph.vertices() {
        let Some(ordinal) = vertex
            .parent_device()
            .ok()
            .and_then(|d| d.switch_tier_ordinal())
        else {
            continue;
        };
        let path = vertex.path().to_string();
        for switch in &fabric.switches {
            if path.starts_with(&format!("{}/", switch.path)) {
                seen.insert(switch.path.clone(), names[ordinal as usize].clone());
            }
        }
    }
    (names, seen)
}

const POD: &str = r#"
module pod;
    wire [15:0] p; wire n;
    rt_leaf16 leaf(.p(p));
    rt_server s(.uplink(n));
    rt_fiber #(.LENGTH_MM(1000)) cable(.a(n),.b(p[0]));
endmodule
module design; pod a(); pod b(); endmodule
"#;

/// The overridden switch sits in a module with two instances; one instance is overridden by its
/// full path from the top. A root-scope query is a query over the block structure (RT-ARCH-1009);
/// the term track (RT-ARCH-1017) gives the instance its tier through a derived part type, and the
/// rows, saved flat view and graph lowering agree: the one instance has the overridden tier and
/// the other the specification's.
#[test]
fn an_override_of_one_instance_of_a_module_type() {
    let tcl = "set_property RT_SWITCH_TIER spine [get_cells {b/leaf}]\n\
               current_block pod {\n\
                   create_network_domain fabric\n\
                   set_property RT_REACHABILITY_TERMINALS [get_pins {s/uplink}] [get_domains fabric]\n\
               }\n";
    let (_dir, entry) = project(POD, tcl);
    let (_, stored) = build_reopened(&entry)
        .unwrap_or_else(|error| panic!("the term track must carry the tier: {error:#}"));
    let terms = fabric_engine::build::expand::expand_rows(&stored.model).unwrap();
    let saved = stored.flat_view().unwrap().fabric;
    assert_eq!(rows(&terms), rows(&saved));
    assert_eq!(table(&terms), table(&saved));
    assert_eq!(
        rows(&terms),
        vec![pair("a/leaf", "leaf"), pair("b/leaf", "spine")]
    );
    assert_eq!(table(&terms), ["leaf", "spine"]);
    let (_, seen) = graph_tiers(&saved);
    assert_eq!(seen["a/leaf"], "leaf");
    assert_eq!(seen["b/leaf"], "spine");
}

/// RT-ARCH-1017: the term track builds a module-scoped tier itself, with no flat call, and its
/// rows, tier table, and reachability validation checks pass on the two-placement design
/// (`pod` placed twice).
#[test]
fn a_module_scoped_override_builds_as_terms_equal_to_flat() {
    let tcl = "current_block pod {\n\
                   set_property RT_SWITCH_TIER spine [get_cells {leaf}]\n\
                   create_network_domain fabric\n\
                   set_property RT_REACHABILITY_TERMINALS [get_pins {s/uplink}] [get_domains fabric]\n\
               }\n";
    let (_dir, entry) = project(POD, tcl);
    let (built, stored) = build_reopened(&entry)
        .unwrap_or_else(|error| panic!("the term track must carry RT_SWITCH_TIER: {error:#}"));
    let fabric = fabric_engine::build::expand::expand_rows(&stored.model).unwrap();
    let saved = stored.flat_view().unwrap().fabric;
    for id in [
        "graph.full_mesh_reachability",
        "graph.fabric_only_reachability",
        "graph.no_partitions",
        "graph.no_bridges",
    ] {
        let composed = built
            .checks
            .report
            .checks()
            .iter()
            .find(|row| row.check_name() == id)
            .unwrap_or_else(|| panic!("missing check {id}"));
        assert!(
            composed.passed || composed.severity == fabric_validate::CheckSeverity::Info,
            "{id}: {}",
            composed.message
        );
    }
    assert_eq!(rows(&fabric), rows(&saved));
    assert_eq!(table(&fabric), table(&saved));
    assert_eq!(
        rows(&fabric),
        vec![pair("a/leaf", "spine"), pair("b/leaf", "spine")]
    );
    assert_eq!(table(&fabric), ["spine"]);
}

#[test]
fn a_real_cable_outside_the_pod_domains_remains_outside_at_zero_budget() {
    let hdl = POD.replace(
        "module design; pod a(); pod b(); endmodule",
        r#"module design;
            pod a(); pod b();
            wire [15:0] left_ports, right_ports;
            rt_leaf16 orphan_left(.p(left_ports));
            rt_leaf16 orphan_right(.p(right_ports));
            rt_fiber #(.LENGTH_MM(1000)) orphan_cable(.a(left_ports[0]),.b(right_ports[0]));
        endmodule"#,
    );
    let (_dir, entry) = project(&hdl, POD_DOMAIN);
    let warn_out = tempfile::tempdir().unwrap();
    let Err(error) =
        physical::build_archive(&entry, warn_out.path(), ConstraintMode::Strict, false)
    else {
        panic!("the structural skeleton accepted a cable outside the domains");
    };
    assert!(is_uncomposed(&error), "{error:#}");
    let words = format!("{error:#}");
    assert!(
        words.contains("model validation (") && !words.contains("budget 0"),
        "{words}"
    );
    assert!(
        words.contains("2 cabled links are outside every declared domain"),
        "{words}"
    );
}

/// Reject: a value that is not a tier, with the tiers the specification vocabulary has.
#[test]
fn an_unknown_tier_is_rejected_with_the_valid_tiers() {
    let error = error_of(
        TWO_LEAVES,
        "set_property RT_SWITCH_TIER middle [get_cells {leaf_b}]\n",
    );
    assert!(error.contains("unknown switch tier middle"), "{error}");
    for tier in [
        "access",
        "endpoint",
        "leaf",
        "spine",
        "core",
        "processor",
        "compute",
    ] {
        assert!(error.contains(tier), "{tier}: {error}");
    }
}

/// Reject: the property on a part that is not a switch.
#[test]
fn a_tier_on_a_part_that_is_no_switch_is_rejected() {
    let hdl = "module design; rt_server s(); endmodule\n";
    let error = error_of(hdl, "set_property RT_SWITCH_TIER leaf [get_cells {s}]\n");
    assert!(
        error.contains("RT_SWITCH_TIER requires a fabric switch"),
        "{error}"
    );
}

/// The terms of a saved model as (label, digest) pairs, in term order: two builds with the same
/// pairs have the same types and the same rows in each.
fn term_pairs(model: &fabric_model::normalized::Model) -> Vec<(String, String)> {
    model
        .terms
        .iter()
        .map(|(key, term)| {
            (
                term.label.clone(),
                fabric_engine::model_store::term_digest(model, *key).unwrap(),
            )
        })
        .collect()
}

const POD_DOMAIN: &str = "current_block pod {\n\
                              create_network_domain fabric\n\
                              set_property RT_REACHABILITY_TERMINALS [get_pins {s/uplink}] [get_domains fabric]\n\
                          }\n";

/// RT-ARCH-1017 law: the loop form (one clause per cell) and the equivalent clause on a set of the
/// cells build the same types: equal (label, digest) lists, and equal expanded rows.
#[test]
fn a_loop_of_tier_clauses_and_one_set_clause_build_the_same_model() {
    let looped = format!(
        "foreach c [list a/leaf b/leaf] {{ set_property RT_SWITCH_TIER spine [get_cells $c] }}\n{POD_DOMAIN}"
    );
    let set = format!(
        "set_property RT_SWITCH_TIER spine [get_cells -regexp {{^(a|b)/leaf$}}]\n{POD_DOMAIN}"
    );
    let (_d1, entry_loop) = project(POD, &looped);
    let (_d2, entry_set) = project(POD, &set);
    let (_, by_loop) = build_reopened(&entry_loop).unwrap();
    let (_, by_set) = build_reopened(&entry_set).unwrap();
    assert_eq!(term_pairs(&by_loop.model), term_pairs(&by_set.model));
    let loop_fabric = by_loop.flat_view().unwrap().fabric;
    let terms = fabric_engine::build::expand::expand_rows(&by_set.model).unwrap();
    assert_eq!(rows(&terms), rows(&loop_fabric));
    assert_eq!(
        rows(&terms),
        vec![pair("a/leaf", "spine"), pair("b/leaf", "spine")]
    );
}

/// RT-ARCH-1017 law: a clause on the set of every switch of a design with a million placements of
/// the switch's module makes as many derived types as the depth of the hierarchy, never one per
/// placement. The path runs on the term track alone (no flat build, no listing of placements).
#[test]
fn a_set_clause_over_a_million_switches_makes_a_derived_type_per_level() {
    let hdl = r#"
module pod;
    wire [15:0] p; wire n;
    rt_leaf16 leaf(.p(p));
    rt_server s(.uplink(n));
    rt_fiber #(.LENGTH_MM(1000)) cable(.a(n),.b(p[0]));
endmodule
module mid;
    genvar j;
    generate for (j = 0; j < 1000; j = j + 1) begin : pods
        pod p();
    end endgenerate
endmodule
module design;
    genvar i;
    generate for (i = 0; i < 1000; i = i + 1) begin : mids
        mid m();
    end endgenerate
endmodule
"#;
    let tcl = format!(
        "set_property RT_SWITCH_TIER spine [get_cells -regexp {{^mids\\[[0-9]+\\]/m/pods\\[[0-9]+\\]/p/leaf$}}]\n{POD_DOMAIN}"
    );
    let (_dir, entry) = project(hdl, &tcl);
    let project = fabric_verilog::project::Project::load(&entry).unwrap();
    let mut elaborator = fabric_verilog::elaborate::Elaborator::default();
    elaborator.limits.timeout = std::time::Duration::from_secs(900);
    elaborator.limits.max_expansion = 10_000_000;
    elaborator.omit_index_copies = true;
    let blocks = elaborator
        .elaborate_blocks(&project, &Default::default())
        .unwrap();
    assert_eq!(blocks.tree.flat_instances(), 1000 * (1 + 1000 * 4) as u128);
    let (registry, _) = fabric_engine::verilog::read_specifications(&project).unwrap();
    let evaluated = fabric_engine::build::scoped::evaluate(&project, &blocks).unwrap();
    let (derived, _) =
        fabric_engine::build::specialize::switch_tiers(&blocks, &evaluated, &registry)
            .unwrap()
            .expect("the clause sets a tier");
    let made: Vec<&String> = derived
        .tree
        .types
        .keys()
        .filter(|name| name.contains("@#") || name.contains("@["))
        .collect();
    // The part, the pod above it and the mid above that: one derived type per level, however
    // many placements the set spans.
    assert_eq!(made.len(), 3, "{made:?}");
    assert!(made.iter().any(|n| n.ends_with("@#switch_tier=spine")));
    // The placements are counted, never listed: the derived part is placed once per pod.
    let spine = made
        .iter()
        .find(|n| n.ends_with("@#switch_tier=spine"))
        .unwrap();
    assert_eq!(derived.tree.types[*spine].placements, 1_000_000);
}

/// Law 2 (RT-ARCH-1017): an invalid tier clause is rejected with exact diagnostic wording for a
/// target that names no cell (at the root and in a block) and for a target that is no switch.
#[test]
fn an_invalid_tier_clause_has_the_same_words_on_both_tracks() {
    let domain = "current_block pod {\n\
                      create_network_domain fabric\n\
                      set_property RT_REACHABILITY_TERMINALS [get_pins {s/uplink}] [get_domains fabric]\n\
                  }\n";
    let cases = [
        (
            format!("set_property RT_SWITCH_TIER spine [get_cells {{nosuch/leaf}}]\n{domain}"),
            "property RT_SWITCH_TIER requires at least one target",
        ),
        (
            format!("{domain}current_block pod {{ set_property RT_SWITCH_TIER spine [get_cells {{nosuch}}] }}\n"),
            "property RT_SWITCH_TIER requires at least one target",
        ),
        (
            format!("set_property RT_SWITCH_TIER spine [get_cells {{a/s}}]\n{domain}"),
            "RT_SWITCH_TIER requires a fabric switch",
        ),
    ];
    for (tcl, expected_substr) in cases {
        let error = error_of(POD, &tcl);
        assert!(
            error.contains(expected_substr),
            "expected {expected_substr:?} in {error} for {tcl}"
        );
    }
}

/// Reject: a command outside the supported subset fails naming it.
#[test]
fn an_unsupported_tcl_command_fails_by_name() {
    let error = error_of(TWO_LEAVES, "set_false_path -from [get_cells {leaf_a}]\n");
    assert!(
        error.contains("invalid command name \"set_false_path\""),
        "{error}"
    );
}

// ---------------------------------------------------------------------------------------------
// RT-ARCH-970: the saved model. The tests above read the rows `computwin build` builds; these read
// what `computwin build` publishes in `model.sqlite` and what a reload of it holds, so a tier the
// saved model cannot hold cannot hide.

/// Two leaves and two spines of ONE specification, the tier of the spines set by constraints:
/// four instances of `rt_leaf16` with no links (rejected by `E7:NonEmptyOutput`), and its wired
/// counterpart.
const FOUR_OF_ONE: &str = r#"
module design;
    wire [15:0] l0, l1, s0, s1;
    rt_leaf16 leaf0(.p(l0));
    rt_leaf16 leaf1(.p(l1));
    rt_leaf16 spine0(.p(s0));
    rt_leaf16 spine1(.p(s1));
endmodule
"#;

const FOUR_OF_ONE_WIRED: &str = r#"
module design;
    wire [15:0] l0, l1, s0, s1;
    rt_leaf16 leaf0(.p(l0));
    rt_leaf16 leaf1(.p(l1));
    rt_leaf16 spine0(.p(s0));
    rt_leaf16 spine1(.p(s1));
    rt_fiber #(.LENGTH_MM(8000)) up00(.a(l0[0]),.b(s0[0]));
    rt_fiber #(.LENGTH_MM(8000)) up01(.a(l0[1]),.b(s1[0]));
    rt_fiber #(.LENGTH_MM(8000)) up10(.a(l1[0]),.b(s0[1]));
    rt_fiber #(.LENGTH_MM(8000)) up11(.a(l1[1]),.b(s1[1]));
endmodule
"#;

const SPINES: &str = "set_property RT_SWITCH_TIER spine [get_cells {spine0}]\n\
                      set_property RT_SWITCH_TIER spine [get_cells {spine1}]\n";

/// The switch rows `(path, tier)` of the saved `model.sqlite` after reopening, and its bound
/// `specifications` table.
fn saved_rows(entry: &Path) -> (Rows, std::collections::BTreeMap<String, serde_json::Value>) {
    let (_, reopened) = build_reopened(entry).unwrap();
    let fabric = reopened.flat_view().unwrap().fabric;
    (rows(&fabric), reopened.bindings.specifications)
}

/// The reproduction: an unwired four-switch design fails `E7:NonEmptyOutput`, while the wired
/// saved model gives each of the four instances its tier without duplicating definitions per
/// instance.
#[test]
fn the_saved_model_gives_each_instance_its_tier() {
    let (_dir, unwired) = project(FOUR_OF_ONE, SPINES);
    let unwired_out = tempfile::tempdir().unwrap();
    let Err(error) =
        physical::build_archive(&unwired, unwired_out.path(), ConstraintMode::Strict, false)
    else {
        panic!("zero-connection design must fail E7:NonEmptyOutput");
    };
    assert!(
        format!("{error:#}").contains("[E7:NonEmptyOutput]"),
        "{error:#}"
    );

    let expected = vec![
        pair("leaf0", "leaf"),
        pair("leaf1", "leaf"),
        pair("spine0", "spine"),
        pair("spine1", "spine"),
    ];
    let wired = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/verilog/switch-tier-instances/design.json");
    let (_, reopened) = build_reopened(&wired).unwrap();
    let fabric = reopened.flat_view().unwrap().fabric;
    assert_eq!(rows(&fabric), expected);
    assert_eq!(table(&fabric), ["leaf", "spine"]);
    // Never one stored definition per instance: two switch definitions and one cable.
    assert_eq!(reopened.bindings.specifications.len(), 3);
    assert_eq!(
        reopened.bindings.specifications["illustrative.leaf16.v1#switch_tier=spine"]["switch_tier"],
        "spine"
    );
}

/// The saved model and the expanded rows in memory agree, with and without an override.
#[test]
fn the_saved_model_agrees_with_the_rows_in_memory() {
    for tcl in [
        "",
        "set_property RT_SWITCH_TIER core [get_cells {leaf_b}]\n",
    ] {
        let (_dir, entry) = project(TWO_LEAVES, tcl);
        let (built, _) = tiers_of(&entry).unwrap();
        assert_eq!(saved_rows(&entry).0, built, "{tcl:?}");
    }
}

/// One copy per distinct (specification, tier), shared by every instance that carries the
/// override; an override equal to the authored tier makes no copy at all.
#[test]
fn instances_with_one_override_share_one_bound_specification() {
    let tcl = format!("{SPINES}set_property RT_SWITCH_TIER leaf [get_cells {{leaf1}}]\n");
    let (_dir, entry) = project(FOUR_OF_ONE_WIRED, &tcl);
    let (_, reopened) = build_reopened(&entry).unwrap();
    let tables = reopened.component_tables().unwrap();
    let spec_of = |name: &str| {
        tables.component_bindings[&tables.components[name]]["specification_id"]
            .as_str()
            .unwrap()
    };
    assert_eq!(tables.components["spine0"], tables.components["spine1"]);
    assert_eq!(spec_of("leaf0"), spec_of("leaf1"));
    assert_ne!(spec_of("leaf0"), spec_of("spine0"));
}

/// The stored keys: the authored definition under its id, the overridden one under the id and
/// the tier.
#[test]
fn the_stored_keys_of_an_overridden_definition() {
    let (_dir, entry) = project(FOUR_OF_ONE_WIRED, SPINES);
    let (_, specifications) = saved_rows(&entry);
    let keys: Vec<&str> = specifications
        .keys()
        .map(String::as_str)
        .filter(|k| k.starts_with("illustrative.leaf16.v1"))
        .collect();
    assert_eq!(
        keys,
        [
            "illustrative.leaf16.v1",
            "illustrative.leaf16.v1#switch_tier=spine"
        ]
    );
}

/// RT-ARCH-1017 (T4): the term track searches the authored parameter assignments. Two pods place
/// a cable of length `L`, the manifest gives `L` the domain {2000, 1000}; both assignments are
/// feasible and tie, so the canonical first (1000) is selected and the saved model records one
/// outcome per assignment.
#[test]
fn the_term_track_searches_the_parameter_assignments_like_flat() {
    let hdl = r#"
module pod #(parameter L = 1000);
    wire [15:0] p; wire n;
    rt_leaf16 leaf(.p(p));
    rt_server s(.uplink(n));
    rt_fiber #(.LENGTH_MM(L)) cable(.a(n),.b(p[0]));
endmodule
module design #(parameter L = 1000); pod #(.L(L)) a(); pod #(.L(L)) b(); endmodule
"#;
    let (dir, entry) = project(hdl, POD_DOMAIN);
    let manifest = dir.path().join("design.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    value["parameter_domains"] = serde_json::json!({"L": [2000, 1000]});
    std::fs::write(&manifest, value.to_string()).unwrap();
    let (_, stored) = build_reopened(&entry)
        .unwrap_or_else(|error| panic!("the term track must search the assignments: {error:#}"));
    let raw = fabric_engine::term_graph::producer_fact(&stored, "resolution")
        .unwrap()
        .expect("a search records its outcomes");
    let found: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(raw).unwrap();
    assert_eq!(
        found.selected.get("L"),
        Some(&fabric_verilog::project::ParameterValue::Integer(1000))
    );
    assert_eq!(found.candidates.len(), 2);
    assert_eq!(
        found
            .candidates
            .iter()
            .map(|c| (
                c.parameters.get("L").cloned(),
                c.feasible,
                c.constraint_warnings
            ))
            .collect::<Vec<_>>(),
        vec![
            (
                Some(fabric_verilog::project::ParameterValue::Integer(1000)),
                true,
                0
            ),
            (
                Some(fabric_verilog::project::ParameterValue::Integer(2000)),
                true,
                0
            ),
        ]
    );
}

/// A design whose pod fires a library guard (`rt_error_*`) when `L` is below `floor`: a hard
/// rejection decided while elaborating each assignment. The domain lists the guarded value FIRST
/// in canonical order, so a "first assignment wins" would show.
fn guarded_search(floor: u32, domain: &[u32]) -> (tempfile::TempDir, PathBuf) {
    let hdl = format!(
        r#"
module pod #(parameter L = 1000);
    wire [15:0] p; wire n;
    generate if (L < {floor}) begin : too_short
        rt_error_pod_length_below_authored_range guard();
    end endgenerate
    rt_leaf16 leaf(.p(p));
    rt_server s(.uplink(n));
    rt_fiber #(.LENGTH_MM(L)) cable(.a(n),.b(p[0]));
endmodule
module design #(parameter L = 1000); pod #(.L(L)) a(); pod #(.L(L)) b(); endmodule
"#
    );
    let (dir, entry) = project(&hdl, POD_DOMAIN);
    let manifest = dir.path().join("design.json");
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    value["parameter_domains"] = serde_json::json!({ "L": domain });
    std::fs::write(&manifest, value.to_string()).unwrap();
    (dir, entry)
}

/// RT-ARCH-1017 (T4): the selection between an infeasible and a feasible assignment. L = 1000 is
/// first in canonical order and fires the guard; L = 2000 is feasible and selected.
#[test]
fn the_term_track_selects_the_feasible_assignment_behind_an_infeasible_one() {
    let (_dir, entry) = guarded_search(1500, &[2000, 1000]);
    let (_, stored) = build_reopened(&entry)
        .unwrap_or_else(|error| panic!("the term track must skip the infeasible one: {error:#}"));
    let raw = fabric_engine::term_graph::producer_fact(&stored, "resolution")
        .unwrap()
        .expect("a search records its outcomes");
    let found: fabric_engine::verilog_resolution::ResolutionEvidence =
        serde_json::from_value(raw).unwrap();
    assert_eq!(
        found.selected.get("L"),
        Some(&fabric_verilog::project::ParameterValue::Integer(2000))
    );
    let outcomes: Vec<_> = found
        .candidates
        .iter()
        .map(|c| {
            (
                c.parameters.get("L").cloned(),
                c.feasible,
                c.rejection.is_some(),
            )
        })
        .collect();
    assert_eq!(
        outcomes,
        vec![
            (
                Some(fabric_verilog::project::ParameterValue::Integer(1000)),
                false,
                true
            ),
            (
                Some(fabric_verilog::project::ParameterValue::Integer(2000)),
                true,
                false
            ),
        ],
        "the infeasible assignment is first"
    );
}

/// RT-ARCH-1017 (T4): when every assignment is infeasible the build reports `Infeasible` with
/// per-assignment outcomes.
#[test]
fn the_term_track_reports_an_all_infeasible_search_like_flat() {
    let (_dir, entry) = guarded_search(5000, &[2000, 1000]);
    let out = tempfile::tempdir().unwrap();
    let term = physical::build_archive(&entry, out.path(), ConstraintMode::Strict, false)
        .err()
        .expect("the term track finds no feasible assignment");
    let Some(fabric_engine::verilog_resolution::ResolutionFailure::Infeasible(candidates)) =
        term.downcast_ref::<fabric_engine::verilog_resolution::ResolutionFailure>()
    else {
        panic!("expected ResolutionFailure::Infeasible, got: {term:#}");
    };
    assert_eq!(candidates.len(), 2);
    for (candidate, expected_l) in candidates.iter().zip([1000_i64, 2000_i64]) {
        assert_eq!(
            candidate.parameters.get("L"),
            Some(&fabric_verilog::project::ParameterValue::Integer(
                expected_l
            ))
        );
        assert!(!candidate.feasible);
        assert!(
            candidate
                .rejection
                .as_deref()
                .is_some_and(|r| r.contains("rt_error_pod_length_below_authored_range")),
            "{:?}",
            candidate.rejection
        );
    }
}

#[test]
fn a_specialized_repeated_body_keeps_scope_membership_after_detachment() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            compose_saved_contracts, compose_saved_contracts_without_lane_sharing,
        },
    };
    use std::fs;

    for changed in ["b", "a"] {
        let first = format!(
            r#"
set_property RT_SWITCH_TIER spine [get_cells {changed}/leaf]
current_block pod {{
    create_network_domain fabric
    set_property RT_REACHABILITY_TERMINALS [get_pins s/uplink] [get_domains fabric]
}}
set p [create_plane repeated]
set q [create_plane witness]
set_property RT_PLANE_ELEMENTS [get_cells b/leaf] $q
set c [create_contract exact]
set_property RT_CONTRACT_PLANES [get_planes -glob *] $c
set_property RT_CONTRACT_DISJOINT {{switch cable}} $c
set_property RT_CONTRACT_SEVERITY warning $c
"#
        );
        let literal = format!(
            "{first}\nforeach name {{a b}} {{ set_property RT_PLANE_ELEMENTS [get_cells $name/cable] $p }}"
        );
        let (project, entry) = project(POD, &literal);
        let (_, lit_saved) = build_reopened(&entry).unwrap();
        let expected = compose_saved_contracts_without_lane_sharing(&lit_saved)
            .unwrap()
            .expect("literal isolation contracts");
        let contract = &expected.contracts[0];
        assert_eq!(contract.plane_switches["a/leaf"], [0]);
        assert_eq!(contract.plane_switches["b/leaf"], [0, 1]);
        assert!(expected
            .findings
            .iter()
            .any(|finding| finding.element.as_deref() == Some("b/leaf")));
        assert!(expected
            .findings
            .iter()
            .any(|finding| finding.assembly == ["b/cable"]));
        let scoped = format!(
            "{first}\ncurrent_block pod {{ set_property RT_PLANE_ELEMENTS [get_cells cable] [get_planes repeated] }}"
        );
        let script = project.path().join("constraints.tcl");
        fs::write(&script, &scoped).unwrap();
        let manifest = project.path().join("design.json");

        let flats = model_store::flat_expansions_on_this_thread();
        let out = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            out.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        assert!(sealed.seal.graph.is_none());
        assert_eq!(sealed.checks.producer.plane_contracts, expected.contracts);
        assert_eq!(sealed.checks.producer.isolation_findings, expected.findings);
        let (_, db) = model_store::physical::open_archive(out.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let capture = &saved.producer["constraint_evaluation"];
        let scopes = capture["plane_scopes"].as_object().unwrap();
        let [bound] = scopes.values().collect::<Vec<_>>().try_into().unwrap();
        assert_eq!(bound.as_array().unwrap().len(), 2);
        assert_eq!(
            compose_saved_contracts(&saved).unwrap().as_ref(),
            Some(&expected)
        );

        let wrong = scoped.replace("[get_cells cable]", "[get_crossbars s]");
        fs::write(&script, wrong).unwrap();
        let wrong_out = tempfile::tempdir().unwrap();
        let native = model_store::physical::build_archive(
            &manifest,
            wrong_out.path(),
            ConstraintMode::Strict,
            false,
        )
        .err()
        .expect("non-switch crossbar rejected");
        let literal_err = error_of(
            POD,
            &literal.replace("[get_cells $name/cable]", "[get_crossbars $name/s]"),
        );
        assert!(
            literal_err.contains("crossbar a/s is not a specified switch"),
            "{literal_err}"
        );
        assert_eq!(format!("{native:#}"), literal_err);
        project.close().unwrap();
        assert!(!manifest.exists());
        assert_eq!(compose_saved_contracts(&saved).unwrap(), Some(expected));
        let mut invalid = saved;
        let scopes = invalid.producer.get_mut("constraint_evaluation").unwrap()["plane_scopes"]
            .as_object_mut()
            .unwrap();
        scopes.values_mut().next().unwrap()[0]["definition"] = "elsewhere".into();
        assert_eq!(compose_saved_contracts(&invalid).unwrap(), None);
        assert_eq!(model_store::flat_expansions_on_this_thread(), flats);
    }
}

#[test]
fn closed_plane_copies_keep_complete_findings_without_rebuilding_each_route() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            compose_saved_contracts, compose_saved_contracts_without_lane_sharing,
            isolation_closed_owner_attempts, isolation_placed_route_rows,
        },
    };
    use std::fs;

    let mut materialized = Vec::new();
    for copies in [2, 4] {
        let hdl = format!(
            r#"
module pod;
    wire [15:0] p; wire n, m;
    rt_leaf16 leaf(.p(p));
    rt_server s(.uplink(n));
    rt_server t(.uplink(m));
    rt_fiber #(.LENGTH_MM(1000)) first(.a(n),.b(p[0]));
    rt_fiber #(.LENGTH_MM(1000)) second(.a(m),.b(p[1]));
endmodule
module design;
  genvar i;
  generate for (i=0; i<{copies}; i=i+1) begin: copies
      pod p();
  end endgenerate
endmodule
"#
        );
        let prefix = r#"
current_block pod {
    set d [create_network_domain local]
    set_property RT_REACHABILITY_TERMINALS [concat [get_pins s/uplink] [get_pins t/uplink]] $d
}
set a [create_plane routed]
set b [create_plane observer]
set c [create_contract exact]
set_property RT_CONTRACT_PLANES [get_planes -glob *] $c
set_property RT_CONTRACT_DISJOINT {switch} $c
set_property RT_CONTRACT_SEVERITY warning $c
"#;
        let literal = format!(
            r#"{prefix}
for {{set i 0}} {{$i < {copies}}} {{incr i}} {{
    set p [format {{copies[%d]/p}} $i]
    set_property RT_PLANE_ELEMENTS [concat [get_cells $p/first] [get_cells $p/second]] $a
    set_property RT_PLANE_ELEMENTS [get_cells $p/leaf] $b
}}
"#
        );
        let (project, entry) = project(&hdl, &literal);
        let (_, lit_saved) = build_reopened(&entry).unwrap();
        let expected = compose_saved_contracts_without_lane_sharing(&lit_saved)
            .unwrap()
            .expect("literal isolation contracts");
        let record = &expected.contracts[0];
        assert_eq!(record.endpoints, 2 * copies);
        assert_eq!(record.pairs, record.endpoints * (record.endpoints - 1) / 2);
        assert_eq!(record.classes, copies);
        assert_eq!(record.min_connected, 0);
        assert_eq!(expected.findings.len() as u64, 3 * copies);
        let shared = expected
            .findings
            .iter()
            .find(|finding| finding.element.is_some())
            .unwrap();
        assert_eq!(shared.sample_pair, ["copies[0]/p/s", "copies[0]/p/t"]);
        let scoped = format!(
            r#"{prefix}
current_block pod {{
    set_property RT_PLANE_ELEMENTS [concat [get_cells first] [get_cells second]] [get_planes routed]
    set_property RT_PLANE_ELEMENTS [get_cells leaf] [get_planes observer]
}}
"#
        );
        fs::write(project.path().join("constraints.tcl"), scoped).unwrap();
        let manifest = project.path().join("design.json");

        let flat = model_store::flat_expansions_on_this_thread();
        let before = isolation_placed_route_rows();
        let local = isolation_closed_owner_attempts();
        let tmp = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            tmp.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        materialized.push(isolation_placed_route_rows() - before);
        assert_eq!(isolation_closed_owner_attempts() - local, 1);
        assert_eq!(sealed.checks.producer.plane_contracts, expected.contracts);
        assert_eq!(sealed.checks.producer.isolation_findings, expected.findings);
        assert!(sealed.seal.graph.is_none());
        project.close().unwrap();
        let (_, db) = model_store::physical::open_archive(tmp.path()).unwrap();
        let archive = model_store::physical::load_primary(&db).unwrap();
        let before = isolation_placed_route_rows();
        assert_eq!(
            compose_saved_contracts(&archive).unwrap().as_ref(),
            Some(&expected)
        );
        assert_eq!(isolation_placed_route_rows() - before, 2);
        let before = isolation_placed_route_rows();
        assert_eq!(
            compose_saved_contracts_without_lane_sharing(&archive).unwrap(),
            Some(expected)
        );
        assert_eq!(isolation_placed_route_rows() - before, 2 * copies as usize);
        assert_eq!(model_store::flat_expansions_on_this_thread(), flat);
    }
    assert_eq!(
        materialized,
        [2, 2],
        "placed route tables must follow relative ownership"
    );
}

#[test]
fn a_plane_owner_wired_to_its_parent_keeps_the_placed_report() {
    check_parent_wired_plane_owner(&[]);
}

#[test]
fn a_nested_plane_owner_wired_to_its_parent_keeps_the_placed_report() {
    check_parent_wired_plane_owner(&["frame"]);
}

#[test]
fn repeated_cross_owner_plane_routes_are_proved_in_their_enclosing_scope() {
    let frames = ["z_first", "a_second", "m_third", "b_last"];
    for copies in [2, 4] {
        check_parent_wired_plane_owner(&frames[..copies]);
    }
}

fn check_parent_wired_plane_owner(frames: &[&str]) {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            compose_saved_contracts, compose_saved_contracts_without_lane_sharing,
            isolation_closed_owner_attempts, isolation_placed_route_rows,
        },
    };
    use fabric_model::normalized::Table;
    use std::fs;

    let hdl = r#"
module pod(inout uplink);
    wire [15:0] p; wire n, m;
    rt_leaf16 leaf(.p(p));
    rt_server s(.uplink(n));
    rt_server t(.uplink(m));
    rt_fiber #(.LENGTH_MM(1000)) first(.a(n),.b(p[0]));
    rt_fiber #(.LENGTH_MM(1000)) second(.a(m),.b(p[1]));
    rt_fiber #(.LENGTH_MM(1000)) shared(.a(p[8]),.b(uplink));
endmodule
module design;
    wire [15:0] outside_pins;
    rt_spine16 outside(.p(outside_pins));
    pod a(.uplink(outside_pins[0]));
    pod b(.uplink(outside_pins[1]));
endmodule
"#;
    let hdl = if frames.is_empty() {
        hdl.to_owned()
    } else {
        let instances = frames
            .iter()
            .map(|frame| format!("wire_scope {frame}();"))
            .collect::<Vec<_>>()
            .join(" ");
        format!(
            "{}\nmodule design; {instances} endmodule\n",
            hdl.replace("module design;", "module wire_scope;"),
        )
    };
    let copies = frames.len().max(1);
    let scopes = if frames.is_empty() {
        vec![String::new()]
    } else {
        frames.iter().map(|frame| format!("{frame}/")).collect()
    };
    let domains: String = scopes
        .iter()
        .enumerate()
        .map(|(index, scope)| {
            format!(
                "set d [create_network_domain together_{index}]\n\
                 set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {{^{scope}[ab]/[st]/uplink$}}] $d\n"
            )
        })
        .collect();
    let contract = r#"
set a [create_plane routed]
set b [create_plane observer]
set c [create_contract exact]
set_property RT_CONTRACT_PLANES [get_planes -glob *] $c
set_property RT_CONTRACT_DISJOINT {switch} $c
set_property RT_CONTRACT_SEVERITY warning $c
set_property RT_CONTRACT_MIN_PLANES 1 $c
set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c
"#;
    let explicit = r#"
foreach p {a b} {
    set p PREFIX$p
    set_property RT_PLANE_ELEMENTS [concat [get_cells $p/first] [get_cells $p/second] [get_cells $p/shared]] $a
    set_property RT_PLANE_ELEMENTS [get_cells $p/leaf] $b
}
"#;
    let explicit: String = scopes
        .iter()
        .map(|scope| explicit.replace("PREFIX", scope))
        .collect();
    let (project, entry) = project(&hdl, &format!("{domains}{contract}{explicit}"));
    let (_, lit_saved) = build_reopened(&entry).unwrap();
    let expected = compose_saved_contracts_without_lane_sharing(&lit_saved)
        .unwrap()
        .expect("literal isolation contracts");
    let record = &expected.contracts[0];
    let endpoints = 4 * copies as u64;
    assert_eq!(
        (record.endpoints, record.pairs, record.min_connected),
        (
            endpoints,
            endpoints * (endpoints - 1) / 2,
            u32::from(copies == 1)
        )
    );
    for scope in &scopes {
        let outside = format!("{scope}outside");
        assert_eq!(record.plane_switches[&outside], [1]);
        assert!(expected.findings.iter().any(|finding| {
            finding.kind == fabric_model::isolation::IsolationFindingKind::SingleFailure
                && finding.element.as_deref() == Some(outside.as_str())
                && finding.pairs_affected == Some(4)
        }));
    }
    let scoped = r#"
current_block pod {
    set_property RT_PLANE_ELEMENTS [concat [get_cells first] [get_cells second] [get_cells shared]] [get_planes routed]
    set_property RT_PLANE_ELEMENTS [get_cells leaf] [get_planes observer]
}
"#;
    fs::write(
        project.path().join("constraints.tcl"),
        format!("{domains}{contract}{scoped}"),
    )
    .unwrap();
    let manifest = project.path().join("design.json");

    let flat = model_store::flat_expansions_on_this_thread();
    let before = isolation_placed_route_rows();
    let local = isolation_closed_owner_attempts();
    let tmp = tempfile::tempdir().unwrap();
    let sealed =
        model_store::physical::build_archive(&manifest, tmp.path(), ConstraintMode::Strict, false)
            .unwrap();
    let source_rows = isolation_placed_route_rows() - before;
    let source_attempts = isolation_closed_owner_attempts() - local;
    assert_eq!(sealed.checks.producer.plane_contracts, expected.contracts);
    assert_eq!(sealed.checks.producer.isolation_findings, expected.findings);
    let seal = sealed.seal;
    project.close().unwrap();
    let (_, db) = model_store::physical::open_archive(tmp.path()).unwrap();
    let mut archive = model_store::physical::load_primary(&db).unwrap();
    let before = isolation_placed_route_rows();
    let saved_local = isolation_closed_owner_attempts();
    assert_eq!(
        compose_saved_contracts(&archive).unwrap().as_ref(),
        Some(&expected)
    );
    let saved_rows = isolation_placed_route_rows() - before;
    let saved_attempts = isolation_closed_owner_attempts() - saved_local;
    eprintln!(
        "RT1713 archive copies={copies} file={} model={}",
        seal.sha256, seal.model_id
    );
    let before = isolation_placed_route_rows();
    assert_eq!(
        compose_saved_contracts_without_lane_sharing(&archive)
            .unwrap()
            .as_ref(),
        Some(&expected)
    );

    let placed_rows = isolation_placed_route_rows() - before;
    assert_eq!(placed_rows, 6 * copies);

    // The parent up-runs remain authoritative even when a child port stub is missing.
    let term = archive
        .model
        .terms
        .iter()
        .find_map(|(&key, term)| (term.label == "pod").then_some(key))
        .unwrap();
    let row = archive
        .model
        .rows
        .iter_mut()
        .find_map(|(key, row)| (key.term == term && key.table == Table::Nets).then_some(row))
        .unwrap();
    assert!(!row["stubs"].as_array().unwrap().is_empty());
    row["stubs"] = serde_json::json!([]);
    let exact = compose_saved_contracts_without_lane_sharing(&archive).unwrap_err();
    assert_eq!(
        exact.to_string(),
        "port uplink bit 0 reaches no net of its term"
    );
    let before = isolation_placed_route_rows();
    let declined = compose_saved_contracts(&archive).unwrap_err();
    assert_eq!(format!("{declined:#}"), format!("{exact:#}"));
    assert_eq!(isolation_placed_route_rows() - before, 0);
    eprintln!(
        "RT1713 copies={copies} source={source_rows} saved={saved_rows} placed={placed_rows}"
    );
    assert_eq!([source_rows, saved_rows], [6, 6]);
    assert_eq!(
        [source_attempts, saved_attempts],
        [if copies > 1 { 1 } else { 0 }; 2],
        "an open pod can only be judged inside its closed enclosing frame when that frame repeats"
    );
    assert_eq!(model_store::flat_expansions_on_this_thread(), flat);
}

#[test]
fn closed_plane_thresholds_keep_class_and_cut_order() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            compose_saved_contracts, compose_saved_contracts_without_lane_sharing,
            isolation_placed_route_rows,
        },
    };
    use fabric_model::isolation::IsolationFindingKind::{PairBelowMin, SingleFailure};
    use std::fs;

    let scopes = ["z_first", "a_later", "m_later", "b_last"];
    let mut materialized = Vec::new();
    for copies in [1, 2, 4] {
        let placed = &scopes[..copies];
        let hdl = format!(
            r#"
module pod;
  wire [15:0] left_bus, right_bus;
  wire s_io,t_io,u_io,v_io;
  rt_leaf16 left(.p(left_bus));
  rt_leaf16 right(.p(right_bus));
  rt_server s(.uplink(s_io));
  rt_server t(.uplink(t_io));
  rt_server u(.uplink(u_io));
  rt_server v(.uplink(v_io));
  rt_fiber #(.LENGTH_MM(1000)) z_s(.a(s_io),.b(left_bus[0]));
  rt_fiber #(.LENGTH_MM(1000)) z_u(.a(u_io),.b(left_bus[1]));
  rt_fiber #(.LENGTH_MM(1000)) a_t(.a(t_io),.b(right_bus[0]));
  rt_fiber #(.LENGTH_MM(1000)) a_v(.a(v_io),.b(right_bus[1]));
endmodule
module design;
  {}
endmodule
"#,
            placed
                .iter()
                .map(|p| format!("pod {p}();"))
                .collect::<Vec<_>>()
                .join("\n  ")
        );
        let prefix = r#"
current_block pod {
  set d [create_network_domain left_pair]
  set_property RT_REACHABILITY_TERMINALS [concat [get_pins s/uplink] [get_pins u/uplink]] $d
  set d [create_network_domain right_pair]
  set_property RT_REACHABILITY_TERMINALS [concat [get_pins t/uplink] [get_pins v/uplink]] $d
}
set a [create_plane z_rail]
set b [create_plane m_rail]
set replay [create_plane a_replay]
"#;
        let mut prefix = prefix.to_owned();
        for (name, k, m) in [("boundary", 3, 2), ("failure", 1, 1)] {
            prefix.push_str(&format!(
                r#"
set c [create_contract {name}]
set_property RT_CONTRACT_PLANES [list $a $b $replay] $c
set_property RT_CONTRACT_DISJOINT {{switch cable}} $c
set_property RT_CONTRACT_SEVERITY warning $c
set_property RT_CONTRACT_JUDGE_ENDPOINT_LOCAL true $c
set_property RT_CONTRACT_MIN_PLANES {k} $c
set_property RT_CONTRACT_MAX_PLANES_LOST {m} $c
"#
            ));
        }
        let mut literal = prefix.clone();
        for p in placed {
            literal.push_str(&format!(
                "\nset_property RT_PLANE_ELEMENTS [concat [get_cells {p}/z_s] [get_cells {p}/z_u]] $a\n\
                 set_property RT_PLANE_ELEMENTS [concat [get_cells {p}/a_t] [get_cells {p}/a_v]] $b\n\
                 set_property RT_PLANE_ELEMENTS [concat [get_cells {p}/z_s] [get_cells {p}/z_u]] $replay\n"
            ));
        }
        let (project, entry) = project(&hdl, &literal);
        let (_, lit_saved) = build_reopened(&entry).unwrap();
        let expected = compose_saved_contracts_without_lane_sharing(&lit_saved)
            .unwrap()
            .expect("literal isolation contracts");
        assert!(expected
            .contracts
            .iter()
            .all(|c| c.planes == ["a_replay", "m_rail", "z_rail"]));
        let mut ordered = placed.to_vec();
        ordered.sort_unstable();
        let endpoints = 4 * copies as u64;
        let mut groups = expected.findings.iter().filter(|f| f.kind == PairBelowMin);
        let zero = groups.next().unwrap();
        let sample = if copies == 1 {
            [format!("{}/t", ordered[0]), format!("{}/s", ordered[0])]
        } else {
            [format!("{}/s", ordered[0]), format!("{}/s", ordered[1])]
        };
        assert_eq!(zero.contract, "boundary");
        assert_eq!(zero.connected_planes, Some(0));
        assert_eq!(zero.sample_pair, sample);
        assert_eq!(
            zero.count_of_pairs,
            Some(endpoints * (endpoints - 1) / 2 - endpoints / 2)
        );
        let one = groups.next().unwrap();
        assert_eq!(one.connected_planes, Some(1));
        assert_eq!(one.count_of_pairs, Some(endpoints / 4));
        let two = groups.next().unwrap();
        assert_eq!(two.connected_planes, Some(2));
        assert_eq!(two.count_of_pairs, Some(endpoints / 4));
        assert_eq!(groups.next().unwrap().sample_pair, sample);
        assert!(groups.next().is_none());
        let failures: Vec<_> = expected
            .findings
            .iter()
            .filter(|f| f.kind == SingleFailure)
            .collect();
        assert_eq!(failures.len(), 6 * copies);
        assert!(failures.iter().all(|f| f.contract == "failure"));
        assert!(failures
            .iter()
            .filter(|f| f.planes_lost.len() == 2)
            .all(|f| {
                f.planes_lost == ["a_replay", "z_rail"]
                    && f.message
                        .contains("violates max_planes_lost 1 and min_planes 1")
            }));
        assert_eq!(
            failures.iter().filter(|f| f.planes_lost.len() == 2).count(),
            3 * copies
        );
        let cables: Vec<_> = failures
            .iter()
            .filter(|f| f.element_kind.as_deref() == Some("cable"))
            .map(|f| f.element.as_deref().unwrap())
            .collect();
        let expected_cables: Vec<_> = [["z_s", "z_u"], ["a_t", "a_v"]]
            .into_iter()
            .flat_map(|rail| {
                ordered
                    .iter()
                    .flat_map(move |p| rail.map(|c| format!("{p}/{c}")))
            })
            .collect();
        assert_eq!(cables, expected_cables);
        if copies == 1 {
            continue;
        }
        let scoped = format!(
            r#"{prefix}
current_block pod {{
  set_property RT_PLANE_ELEMENTS [concat [get_cells z_s] [get_cells z_u]] [get_planes z_rail]
  set_property RT_PLANE_ELEMENTS [concat [get_cells a_t] [get_cells a_v]] [get_planes m_rail]
  set_property RT_PLANE_ELEMENTS [concat [get_cells z_s] [get_cells z_u]] [get_planes a_replay]
}}
"#
        );
        fs::write(project.path().join("constraints.tcl"), scoped).unwrap();
        let manifest = project.path().join("design.json");

        let before = isolation_placed_route_rows();
        let flat = model_store::flat_expansions_on_this_thread();
        let tmp = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            tmp.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let source_rows = isolation_placed_route_rows() - before;
        assert_eq!(sealed.checks.producer.plane_contracts, expected.contracts);
        assert_eq!(
            sealed.checks.producer.isolation_findings, expected.findings,
            "ordered source threshold findings"
        );
        assert!(sealed.seal.graph.is_none());
        project.close().unwrap();
        let (_, db) = model_store::physical::open_archive(tmp.path()).unwrap();
        let archive = model_store::physical::load_primary(&db).unwrap();
        let before = isolation_placed_route_rows();
        assert_eq!(
            compose_saved_contracts(&archive).unwrap().as_ref(),
            Some(&expected)
        );
        let saved_rows = isolation_placed_route_rows() - before;
        let before = isolation_placed_route_rows();
        assert_eq!(
            compose_saved_contracts_without_lane_sharing(&archive).unwrap(),
            Some(expected)
        );
        assert_eq!(isolation_placed_route_rows() - before, 8 * copies);
        assert_eq!(model_store::flat_expansions_on_this_thread(), flat);
        materialized.push([source_rows, saved_rows]);
    }
    assert_eq!(
        materialized,
        [[8, 8]; 2],
        "threshold route tables must follow relative ownership"
    );
}

#[test]
fn open_plane_pods_share_a_head_but_follow_their_actual_exterior_spine() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            check_isolation_placed_ranges, compose_saved_contracts,
            compose_saved_contracts_without_lane_sharing, isolation_lane_walk_counts,
            isolation_outer_route_count, isolation_placed_route_rows,
        },
    };
    use std::fmt::Write as _;

    let mut measured = Vec::new();
    for (copies, swapped, shared) in [
        (2usize, false, false),
        (2, true, false),
        (6, true, false),
        (2, false, true),
    ] {
        let exterior_of = |index| {
            if shared {
                0
            } else if swapped {
                copies - index - 1
            } else {
                index
            }
        };
        let mut hdl = String::from(
            r#"
module pod(inout uplink);
    wire [15:0] p; wire n, m;
    rt_leaf16 leaf(.p(p));
    rt_server s(.uplink(n));
    rt_server t(.uplink(m));
    rt_fiber #(.LENGTH_MM(1000)) first(.a(n),.b(p[0]));
    rt_fiber #(.LENGTH_MM(1000)) second(.a(m),.b(p[1]));
    rt_fiber #(.LENGTH_MM(1000)) shared(.a(p[8]),.b(uplink));
endmodule
module design;
"#,
        );
        let mut tcl = String::new();
        for index in 0..copies {
            let mate = exterior_of(index);
            if !shared || index == 0 {
                writeln!(
                    hdl,
                    "wire [15:0] pins_{index};\nrt_spine16 exterior_{index}(.p(pins_{index}));",
                )
                .unwrap();
            }
            writeln!(
                hdl,
                "pod inside_{index}(.uplink(pins_{mate}[{}]));",
                index + 1
            )
            .unwrap();
            writeln!(
                tcl,
                "set d [create_network_domain scope_{index}]\n\
                set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {{^inside_{index}/[st]/uplink$}}] $d\n\
                set_property RT_PLANE_FROM_DOMAIN $d [create_plane plane_{index}]"
            )
            .unwrap();
        }
        hdl.push_str("endmodule\n");
        tcl.push_str(
            r#"
set c [create_contract separated]
set_property RT_CONTRACT_PLANES [get_planes -glob *] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
set_property RT_CONTRACT_MIN_PLANES 1 $c
set_property RT_CONTRACT_SEVERITY warning $c
"#,
        );
        let (dir, _) = project(&hdl, &tcl);
        let manifest = dir.path().join("design.json");

        let expansions = model_store::flat_expansions_on_this_thread();

        let outer = isolation_outer_route_count();
        let rows = isolation_placed_route_rows();
        let rooted = isolation_lane_walk_counts()[0];
        let archive = tempfile::tempdir().unwrap();
        let sealed = check_isolation_placed_ranges(|| {
            model_store::physical::build_archive(
                &manifest,
                archive.path(),
                ConstraintMode::Strict,
                false,
            )
        })
        .unwrap();
        let source_outer = isolation_outer_route_count() - outer;
        let source_rows = isolation_placed_route_rows() - rows;
        let source_roots = isolation_lane_walk_counts()[0] - rooted;

        dir.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let expected = compose_saved_contracts_without_lane_sharing(&saved)
            .unwrap()
            .expect("placed isolation contracts");
        assert_eq!(expected.contracts[0].endpoints as usize, copies * 2);
        assert_eq!(expected.contracts[0].classes as usize, copies);
        let exteriors = if shared { 1 } else { copies };
        assert_eq!(
            expected.contracts[0].plane_switches.len(),
            copies + exteriors
        );
        let common_switch = expected.findings.iter().find(|row| {
            row.kind == fabric_model::isolation::IsolationFindingKind::SharedElement
                && row.element.as_deref() == Some("exterior_0")
        });
        if shared {
            assert_eq!(expected.findings.len(), 5);
            assert_eq!(common_switch.unwrap().planes, ["plane_0", "plane_1"]);
        } else {
            assert_eq!(expected.findings.len(), 1);
            assert!(common_switch.is_none());
        }
        assert_eq!(sealed.checks.producer.plane_contracts, expected.contracts);
        assert_eq!(sealed.checks.producer.isolation_findings, expected.findings);

        let outer = isolation_outer_route_count();
        let rows = isolation_placed_route_rows();
        let rooted = isolation_lane_walk_counts()[0];
        assert_eq!(
            check_isolation_placed_ranges(|| compose_saved_contracts(&saved))
                .unwrap()
                .as_ref(),
            Some(&expected)
        );
        let saved_outer = isolation_outer_route_count() - outer;
        let saved_rows = isolation_placed_route_rows() - rows;
        let saved_roots = isolation_lane_walk_counts()[0] - rooted;
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);

        let fabric = saved.fabric().unwrap();
        for index in 0..copies {
            let mate = exterior_of(index);
            let inside = format!("inside_{index}/leaf/p8");
            let outside = format!("exterior_{mate}/p{}", index + 1);
            assert!(
                fabric
                    .connections
                    .iter()
                    .any(
                        |route| route.src_path == inside && route.dst_path == outside
                            || route.src_path == outside && route.dst_path == inside
                    ),
                "{inside} -> {outside}"
            );
        }

        eprintln!(
            "open frames copies={copies} swapped={swapped} shared={shared} outer={source_outer}/{saved_outer} rooted={source_roots}/{saved_roots} rows={source_rows}/{saved_rows}"
        );
        assert_eq!([source_rows, saved_rows], [3 * copies; 2]);
        assert_eq!(
            [source_roots, saved_roots],
            [if shared { 41 } else { 28 * copies }; 2]
        );
        measured.push([source_outer, saved_outer]);
    }
    assert_eq!(measured, [[2, 2], [2, 2], [6, 6], [1, 1]]);
}

#[test]
fn disjoint_root_exteriors_share_each_open_plane_route_class() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            compose_saved_contracts, compose_saved_contracts_without_lane_sharing,
            isolation_closed_owner_attempts, isolation_placed_route_rows,
        },
    };
    use std::fmt::Write as _;

    #[derive(Clone, Copy, PartialEq)]
    enum Layout {
        Separate,
        Pairs,
        MovedTransit,
        LiteralPairs,
        AllowedPair,
        NestedPairs,
        Chain,
        Ring,
        MirroredChain,
        PartialChain,
        CrossingChain,
    }
    use Layout::*;
    let separate = [
        (4usize, false, false, false, false, 2),
        (8, true, false, false, false, 2),
        (8, true, true, false, false, 3),
        (4, false, false, true, false, 2),
        (12, true, false, true, false, 2),
        (12, true, false, true, true, 2),
    ]
    .into_iter()
    .map(|(n, shift, pin, split, reverse, k)| (n, Separate, shift, pin, split, reverse, k));
    let linked = [
        (4, Pairs, 1),
        (8, Pairs, 1),
        (8, MovedTransit, 2),
        (4, LiteralPairs, 1),
        (8, LiteralPairs, 1),
        (8, AllowedPair, 2),
        (16, NestedPairs, 1),
        (4, Chain, 2),
        (8, Chain, 2),
        (6, Ring, 2),
        (6, MirroredChain, 2),
        (8, PartialChain, 2),
        (6, CrossingChain, 2),
    ]
    .into_iter()
    .map(|(n, layout, k)| {
        (
            n,
            layout,
            matches!(
                layout,
                LiteralPairs | Chain | Ring | MirroredChain | PartialChain | CrossingChain
            ),
            false,
            true,
            matches!(
                layout,
                AllowedPair | Chain | Ring | MirroredChain | PartialChain | CrossingChain
            ),
            k,
        )
    });
    let mut measured = Vec::new();
    for (groups, layout, shifted, moved_pins, split_names, reverse_names, expect_classes) in
        separate.chain(linked)
    {
        let joined = layout != Separate;
        let ring = layout == Ring;
        let chain = matches!(
            layout,
            Chain | Ring | MirroredChain | PartialChain | CrossingChain
        );
        let transit = if ring {
            groups
        } else if chain {
            groups - 1
        } else if joined {
            groups / 2
        } else {
            0
        };
        let mut hdl = String::from(
            r#"
module pod(inout uplink);
    wire [15:0] p; wire n, m;
    rt_leaf16 leaf(.p(p));
    rt_server s(.uplink(n));
    rt_server t(.uplink(m));
    rt_fiber #(.LENGTH_MM(1000)) first(.a(n),.b(p[0]));
    rt_fiber #(.LENGTH_MM(1000)) second(.a(m),.b(p[1]));
    rt_fiber #(.LENGTH_MM(1000)) shared(.a(p[8]),.b(uplink));
endmodule
module design;
    genvar group;
"#,
        );
        let class = usize::from(shifted);
        let (exterior, pins, offset) = if split_names {
            writeln!(hdl, "wire [{}:0] all_pins;", groups * 16 - 1).unwrap();
            for group in 0..groups {
                let suffix = if reverse_names {
                    groups - 1 - group
                } else {
                    group
                };
                writeln!(
                    hdl,
                    "rt_spine16 outside_{suffix}(.p(all_pins[{} +: 16]));",
                    group * 16
                )
                .unwrap();
            }
            ("", "all_pins", "16*group + ")
        } else {
            (
                "wire [15:0] pins; rt_spine16 outside(.p(pins));",
                "pins",
                "",
            )
        };
        let extra_pin = if moved_pins {
            "3 + ((group / 2) % 2) * 4"
        } else {
            "3"
        };
        writeln!(
            hdl,
            r#"
    generate for (group=0; group<{groups}; group=group+1) begin: groups
        {exterior}
        pod a(.uplink({pins}[{offset}1]));
        if (((group + {class}) % 2) == 0) begin: extra
            pod b(.uplink({pins}[{offset}{extra_pin}]));
        end
    end endgenerate
endmodule
"#
        )
        .unwrap();
        if joined {
            let link_count = transit;
            let landing = if layout == MovedTransit {
                "15-(j%2)"
            } else {
                "15"
            };
            let wrap = format!("16*((j+1)%{groups})+15");
            let (left, right) = if chain {
                (
                    "16*j+14".to_owned(),
                    if ring { wrap.as_str() } else { "16*(j+1)+15" },
                )
            } else {
                (format!("32*j+{landing}"), "32*j+31")
            };
            let bridges = format!(
                "end endgenerate
                 genvar j;
                 generate for (j=0; j<{link_count}; j=j+1) begin: bridges
                     rt_fiber #(.LENGTH_MM(3000)) transit(.a(all_pins[{left}]), .b(all_pins[{right}]));
                 end endgenerate
                 endmodule"
            );
            hdl = hdl.replace("end endgenerate\nendmodule", &bridges);
        }
        let mut tcl = String::new();
        for group in 0..groups {
            if (joined && group % 2 != 0) || (chain && group != 0) {
                continue;
            }
            let selector = if chain {
                "[0-9]+".to_owned()
            } else if joined {
                format!("({group}|{})", group + 1)
            } else {
                group.to_string()
            };
            writeln!(
                tcl,
                "set d [create_network_domain scope_{group}]\n\
                 set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {{^groups\\[{selector}\\]/(a|extra/b)/[st]/uplink$}}] $d"
            )
            .unwrap();
        }
        tcl.push_str(
            r#"
set a [create_plane routed]
set b [create_plane observer]
current_block pod {
    set_property RT_PLANE_ELEMENTS [concat [get_cells first] [get_cells second] [get_cells shared]] [get_planes routed]
    set_property RT_PLANE_ELEMENTS [get_cells leaf] [get_planes observer]
}
set c [create_contract complete]
set_property RT_CONTRACT_PLANES [get_planes -glob *] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
set_property RT_CONTRACT_MIN_PLANES 1 $c
set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c
set_property RT_CONTRACT_SEVERITY warning $c
"#,
        );
        if joined {
            tcl.push_str(
                r#"set_property RT_PLANE_ELEMENTS [get_cells -regexp {^bridges\[[0-9]+\]/transit$}] [get_planes routed]
"#,
            );
        }
        if matches!(
            layout,
            LiteralPairs | Chain | Ring | MirroredChain | PartialChain | CrossingChain
        ) {
            let start = tcl.find("current_block pod {").unwrap();
            let end = start + tcl[start..].find("\n}").unwrap() + 2;
            tcl.replace_range(
                start..end,
                r#"set_property RT_PLANE_ELEMENTS [get_cells -regexp {^groups\[[0-9]+\]/(a|extra/b)/(first|second|shared)$}] [get_planes routed]
set_property RT_PLANE_ELEMENTS [get_cells -regexp {^groups\[[0-9]+\]/(a|extra/b)/leaf$}] [get_planes observer]"#,
            );
        }
        if layout == AllowedPair {
            tcl.push_str(
                "set_property RT_CONTRACT_ALLOW_SHARED [get_cells {groups[0]/a/leaf}] $c\n",
            );
        }
        if layout == NestedPairs {
            hdl = hdl
                .replace(
                    "module design;",
                    "module enclosure(inout uplink); pod inner(.uplink(uplink)); endmodule\nmodule design;",
                )
                .replace("pod a(.uplink", "enclosure a(.uplink")
                .replace("pod b(.uplink", "enclosure b(.uplink");
            tcl = tcl.replace("(a|extra/b)/[st]", "(a|extra/b)/inner/[st]");
        }
        if matches!(layout, MirroredChain | PartialChain | CrossingChain) {
            tcl = tcl.replace(
                "set a [create_plane routed]",
                "create_plane mirror\nset a [create_plane routed]",
            );
            let cables = if layout != PartialChain {
                "(first|second|shared)"
            } else {
                "(first|shared)"
            };
            writeln!(
                tcl,
                r"set_property RT_PLANE_ELEMENTS [get_cells -regexp {{^groups\[[0-9]+\]/(a|extra/b)/{cables}$}}] [get_planes mirror]"
            )
            .unwrap();
            tcl.push_str(
                r"set_property RT_PLANE_ELEMENTS [get_cells -regexp {^bridges\[[0-9]+\]/transit$}] [get_planes mirror]
set_property RT_PLANE_ELEMENTS [get_cells -glob outside_*] [get_planes routed]
set_property RT_PLANE_ELEMENTS [get_cells -glob outside_*] [get_planes mirror]
",
            );
        }
        if layout == CrossingChain {
            tcl = tcl
                .replace(
                    "[get_cells -glob outside_*] [get_planes routed]",
                    "[get_cells -glob outside_*] [get_planes observer]",
                )
                .replace(
                    "set_property RT_PLANE_ELEMENTS [get_cells -glob outside_*] [get_planes mirror]",
                    "set_property RT_CONTRACT_ALLOW_SHARED [get_cells {bridges[0]/transit}] $c",
                );
        }
        let (source, _) = project(&hdl, &tcl);
        let pods = groups + groups / 2;
        let manifest = source.path().join("design.json");

        let expansions = model_store::flat_expansions_on_this_thread();
        let rows = isolation_placed_route_rows();
        let attempts = isolation_closed_owner_attempts();
        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &manifest,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let source_rows = isolation_placed_route_rows() - rows;
        let source_attempts = isolation_closed_owner_attempts() - attempts;
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let model = &saved.model;
        assert_eq!(model.cells_of(model.root).len(), groups + pods + transit);
        assert_eq!(
            model
                .cells_of(model.root)
                .iter()
                .all(|cell| cell.name.contains('/')),
            !split_names
        );

        let rows = isolation_placed_route_rows();
        let expected = compose_saved_contracts_without_lane_sharing(&saved)
            .unwrap()
            .expect("placed isolation contracts");
        assert_eq!(isolation_placed_route_rows() - rows, 3 * pods + transit);
        assert_eq!(expected.contracts[0].endpoints as usize, 2 * pods);
        assert_eq!(expected.contracts[0].plane_switches.len(), groups + pods);
        assert_eq!(sealed.checks.producer.plane_contracts, expected.contracts);
        assert_eq!(sealed.checks.producer.isolation_findings, expected.findings);

        let rows = isolation_placed_route_rows();
        let attempts = isolation_closed_owner_attempts();
        assert_eq!(
            compose_saved_contracts(&saved).unwrap().as_ref(),
            Some(&expected)
        );
        let saved_rows = isolation_placed_route_rows() - rows;
        let saved_attempts = isolation_closed_owner_attempts() - attempts;
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);

        let fabric = saved.fabric().unwrap();
        assert_eq!(fabric.connections.len(), 3 * pods + transit);
        let has_port_seven = fabric.connections.iter().any(|row| {
            row.src_path.ends_with("/outside/p7") || row.dst_path.ends_with("/outside/p7")
        });
        assert_eq!(has_port_seven, moved_pins);
        if joined {
            let changed = fabric
                .connections
                .iter()
                .any(|row| row.src_path.ends_with("/p14") || row.dst_path.ends_with("/p14"));
            assert_eq!(changed, layout == MovedTransit || chain);
        }

        eprintln!(
            "open route classes groups={groups} shifted={shifted} source={source_rows} saved={saved_rows} placed={} attempts={source_attempts}/{saved_attempts} findings={} cuts={}",
            3 * pods + transit,
            expected.findings.len(),
            expected.contracts[0].cuts.len()
        );
        let expected_rows = match expect_classes {
            0 => 3 * pods,
            1 => 10,
            2 if chain => 9,
            2 if joined => 20,
            2 => 9,
            3 => 15,
            _ => unreachable!(),
        };
        assert_eq!([source_attempts, saved_attempts], [expect_classes; 2]);
        measured.push(([source_rows, saved_rows], [expected_rows; 2]));
    }
    for (actual, expected) in measured {
        assert_eq!(actual, expected);
    }
}

/// Each repeated pod reaches two physical parent switches. Both rails extend
/// through the entire design, so the second landing can bypass a cut on the first.
#[test]
fn repeated_pods_with_two_physical_landing_switches_share_routes() {
    use fabric_engine::{
        model_store,
        verilog_isolation::{
            compose_saved_contracts, compose_saved_contracts_without_lane_sharing,
            isolation_placed_route_rows,
        },
    };
    use std::fs;
    for (groups, dual, shared_plane, wrapped) in [
        (4, false, false, false),
        (8, false, false, false),
        (4, true, false, false),
        (4, true, true, false),
        (4, false, false, true),
        (8, false, false, true),
    ] {
        let (spine, leaf, fiber, hosts, ports) = if dual {
            (
                "rt_nvidia_qm9700_spine",
                "rt_nvidia_qm9700_leaf",
                "rt_hardware_fiber_infiniband",
                "rt_hardware_host_infiniband s(.p(s_ports)), t(.p(t_ports));",
                64,
            )
        } else {
            (
                "rt_spine16",
                "rt_leaf16",
                "rt_fiber",
                "rt_server s(.uplink(s_ports[0])), t(.uplink(t_ports[0]));",
                16,
            )
        };
        let hdl = format!(
            r#"
module pod(inout left, right);
    wire [{last}:0] p;
    wire [1:0] s_ports, t_ports;
    {hosts}
    {leaf} leaf(.p(p));
    {fiber} #(.LENGTH_MM(1000)) first(.a(s_ports[0]),.b(p[0]));
    {fiber} #(.LENGTH_MM(1000)) second(.a(t_ports[0]),.b(p[1]));
    {extra}
    {fiber} #(.LENGTH_MM(1000)) x(.a(p[8]),.b(left));
    {fiber} #(.LENGTH_MM(1000)) y(.a({ypin}),.b(right));
endmodule
module design;
    wire [{width}:0] xp,yp;
    genvar i;
    generate for(i=0;i<{groups};i=i+1) begin: pods
        {spine} outside_x(.p(xp[{ports}*i+:{ports}])), outside_y(.p(yp[{ports}*i+:{ports}]));
        pod branch(.left(xp[{ports}*i]),.right(yp[{ports}*i]));
    end endgenerate
    generate for(i=0;i<{bridges};i=i+1) begin: bridges
        {fiber} #(.LENGTH_MM(1000)) x(.a(xp[{ports}*i+14]),.b(xp[{ports}*(i+1)+15]));
        {fiber} #(.LENGTH_MM(1000)) y(.a(yp[{ports}*i+14]),.b(yp[{ports}*(i+1)+15]));
    end endgenerate
endmodule"#,
            extra = if dual {
                r"wire [63:0] q;
    rt_nvidia_qm9700_leaf second_leaf(.p(q));
    rt_hardware_fiber_infiniband #(.LENGTH_MM(1000)) mirror_first(.a(s_ports[1]),.b(q[2]));
    rt_hardware_fiber_infiniband #(.LENGTH_MM(1000)) mirror_second(.a(t_ports[1]),.b(q[3]));
    rt_hardware_fiber_infiniband #(.LENGTH_MM(1000)) between(.a(p[10]),.b(q[10]));"
            } else {
                ""
            },
            ypin = if dual { "q[9]" } else { "p[9]" },
            last = ports - 1,
            width = ports * groups - 1,
            bridges = groups - 1
        );
        let mut tcl = String::from(
            r#"
create_plane routed
create_plane observer
current_block pod {
    set_property RT_PLANE_ELEMENTS [concat [get_cells first] [get_cells second] [get_cells x] [get_cells y]] [get_planes routed]
    set_property RT_PLANE_ELEMENTS [get_cells leaf] [get_planes observer]
}
set_property RT_PLANE_ELEMENTS [get_cells -regexp {^bridges\[[0-9]+\]/[xy]$}] [get_planes routed]
"#,
        );
        if dual {
            tcl.push_str(
                r"current_block pod {
    set_property RT_PLANE_ELEMENTS [get_cells between] [get_planes routed]
}
",
            );
            tcl.push_str(
                r#"
create_plane mirror
current_block pod {
    set_property RT_PLANE_ELEMENTS [concat [get_cells mirror_first] [get_cells mirror_second] [get_cells between] [get_cells x] [get_cells y]] [get_planes mirror]
}
set_property RT_PLANE_ELEMENTS [get_cells -regexp {^bridges\[[0-9]+\]/[xy]$}] [get_planes mirror]
"#,
            );
        }
        tcl.push_str(
            r#"
create_network_domain physical
set_property RT_REACHABILITY_TERMINALS [get_pins -regexp {^pods\[[0-9]+\]/branch/[st]/p\[[0-3]\]$}] [get_domains physical]
set c [create_contract fabric]
set_property RT_CONTRACT_PLANES [get_planes -glob *] $c
set_property RT_CONTRACT_DISJOINT {switch cable} $c
set_property RT_CONTRACT_MIN_PLANES 1 $c
set_property RT_CONTRACT_MAX_PLANES_LOST 1 $c
set_property RT_CONTRACT_SEVERITY warning $c
"#,
        );
        if shared_plane {
            tcl = tcl
                .replace("create_plane mirror", "")
                .replace("[get_planes mirror]", "[get_planes routed]");
        }
        let interface = if dual { r"p\[[01]\]" } else { "uplink" };
        tcl = tcl.replace(r"p\[[0-3]\]", interface);
        let hdl = if wrapped {
            tcl = tcl
                .replace("^pods", "^frame/pods")
                .replace("^bridges", "^frame/bridges");
            hdl.replace("module design;", "module enclosure;")
                + "\nmodule design; enclosure frame(); endmodule"
        } else {
            hdl
        };
        let (source, entry) = project(&hdl, &tcl);
        if dual {
            fs::copy(
                repo().join("libraries/devices/hardware_reference.v"),
                source.path().join("lib/fabric.v"),
            )
            .unwrap();
            fs::copy(
                repo().join("specifications/configured/hardware-reference.json"),
                source.path().join("illustrative.json"),
            )
            .unwrap();
        }
        let representative = if dual { 7 } else { 4 };
        let placed = representative * groups + 2 * (groups - 1);
        let expansions = model_store::flat_expansions_on_this_thread();
        let start = isolation_placed_route_rows();
        let archive = tempfile::tempdir().unwrap();
        let sealed = model_store::physical::build_archive(
            &entry,
            archive.path(),
            ConstraintMode::Strict,
            false,
        )
        .unwrap();
        let source_rows = isolation_placed_route_rows() - start;
        source.close().unwrap();
        let (_, db) = model_store::physical::open_archive(archive.path()).unwrap();
        let saved = model_store::physical::load_primary(&db).unwrap();
        let start = isolation_placed_route_rows();
        let expected = compose_saved_contracts_without_lane_sharing(&saved)
            .unwrap()
            .expect("placed isolation contracts");
        assert_eq!(isolation_placed_route_rows() - start, placed);
        assert_eq!(expected.contracts[0].endpoints as usize, 2 * groups);
        assert_eq!(sealed.checks.producer.plane_contracts, expected.contracts);
        assert_eq!(sealed.checks.producer.isolation_findings, expected.findings);

        let start = isolation_placed_route_rows();
        assert_eq!(
            compose_saved_contracts(&saved).unwrap().as_ref(),
            Some(&expected)
        );
        let saved_rows = isolation_placed_route_rows() - start;
        assert_eq!(model_store::flat_expansions_on_this_thread(), expansions);
        assert_eq!(saved.fabric().unwrap().connections.len(), placed);
        eprintln!(
            "multi-landing groups={groups} dual={dual} same-plane={shared_plane} wrapped={wrapped} routes={source_rows}/{saved_rows} placed={placed} findings={} cuts={}",
            expected.findings.len(),
            expected.contracts[0].cuts.len()
        );
        assert_eq!([source_rows, saved_rows], [representative; 2]);
    }
}
